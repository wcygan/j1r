use super::{
    History, Sandbox, Task, Trace, clip,
    codemode::RESULT_BYTES,
    lifecycle::{End, Event, MODEL_LIMIT, Run, TURN_SECONDS},
    sessions::current,
    tools::{self, Desk, Program},
};
use crate::{
    models::{
        self, Permit,
        chat::{Call, Chat, Prompt, Response},
    },
    now,
    store::Store,
};
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const INSTRUCTIONS: &str = include_str!("instructions.txt");
const MAX_RETURNED: usize = 72_000;

#[derive(Clone)]
pub struct Progress {
    pub turn: i64,
    pub message: String,
    pub step: Option<Trace>,
}

struct Exchange<'a> {
    desk: Desk<'a>,
    sandbox: &'a Sandbox,
    run: Run,
    turn: i64,
    trace: Vec<Trace>,
    returned: usize,
    progress: &'a mut dyn FnMut(Progress),
}

enum Outcome {
    Complete,
    Calls(Vec<Call>),
    InvalidSelection(anyhow::Error),
}

impl Exchange<'_> {
    fn advance(&mut self, event: Event) -> Result<()> {
        if self.desk.stop.load(Ordering::Acquire) {
            self.run = self.run.transition(Event::Stop);
        }
        if Instant::now() >= self.desk.deadline {
            self.run = self.run.transition(Event::Timeout);
        }
        let before = self.run;
        self.run = self.run.transition(event);
        match self.run.end() {
            Some(End::Stopped) => bail!("Stopped. No further requests will run."),
            Some(End::Limited) => {
                bail!("Reached this message’s time or tool limit. Try a narrower search.")
            }
            _ => ensure!(before != self.run, "This step is no longer active."),
        }
        Ok(())
    }
    fn notify(&mut self, message: impl Into<String>, step: Option<Trace>) {
        if let Some(t) = &step {
            self.trace.push(t.clone());
        }
        (self.progress)(Progress {
            turn: self.turn,
            message: message.into(),
            step,
        });
    }

    fn read(&mut self, db: &Store, name: &str, args: Value, program: bool) -> Result<Value> {
        self.advance(Event::Read)?;
        let (data, trace) = self.desk.read(db, name, args, program)?;
        self.notify(trace.detail.clone(), Some(trace));
        Ok(data)
    }

    fn accept(&mut self, tx: &rusqlite::Connection, mut response: Response) -> Result<Outcome> {
        current(tx, self.desk.task.profile, self.turn)?;
        ensure!(
            !response.calls.is_empty() || !response.text.trim().is_empty(),
            "The model returned an incomplete reply. No partial tool ran."
        );
        ensure!(
            response.calls.len() <= 8,
            "Too many simultaneous calls. Try a narrower search."
        );
        let (message, cards) = if response.calls.is_empty() {
            (response.text, vec![])
        } else {
            self.advance(Event::Calls)?;
            if response.calls.len() != 1 || response.calls[0].name != "show_jobs" {
                return Ok(Outcome::Calls(response.calls));
            }
            self.advance(Event::Read)?;
            let args = response.calls.pop().unwrap().args;
            match self.desk.cards(tx, args) {
                Ok(pair) => pair,
                Err(e) if e.downcast_ref::<rusqlite::Error>().is_none() => {
                    return Ok(Outcome::InvalidSelection(e));
                }
                Err(e) => return Err(e),
            }
        };
        self.advance(Event::Answer)?;
        Store::finish_agent(tx, self.turn, End::Done, &message, &self.trace, &cards)?;
        Ok(Outcome::Complete)
    }

    fn tool(&mut self, db: &Store, call: Call) -> Result<Value> {
        match call.name.as_str() {
            "show_jobs" => {
                self.advance(Event::Read)?;
                bail!("Call show_jobs on its own, after inspecting the results.")
            }
            "codemode" => {
                self.advance(Event::Program)?;
                let p: Program = tools::parse(call.args)?;
                ensure!(
                    p.code.len() <= super::codemode::CODE_BYTES,
                    "Use a smaller program."
                );
                let mut trace = Trace::new("Code Mode", "Local JavaScript");
                trace.code = Some(p.code.clone());
                self.notify("Comparing jobs locally…", Some(trace));
                let sandbox = self.sandbox;
                let stop = self.desk.stop;
                let deadline = self.desk.deadline;
                sandbox.execute(&p.code, stop, deadline, |method, args| {
                    self.read(db, method, args, true)
                })
            }
            _ => self.read(db, &call.name, call.args, false),
        }
    }

    fn run(&mut self, db: &mut Store, chat: &mut impl Chat, input: &str) -> Result<()> {
        let task = self.desk.task;
        let tools = tools::definitions();
        let mut permit = Permit::new(usize::from(MODEL_LIMIT));
        let mut results = Vec::new();
        loop {
            self.advance(Event::Request)?;
            current(&db.db, task.profile, self.turn)?;
            self.notify(
                format!(
                    "{} · Request {} of {MODEL_LIMIT}",
                    task.provider.name(),
                    self.run.calls
                ),
                None,
            );
            // A Stop press after the progress event still precedes dispatch.
            if self.desk.stop.load(Ordering::Acquire) || Instant::now() >= self.desk.deadline {
                self.advance(Event::Timeout)?;
            }
            let timeout = self
                .desk
                .deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_secs(75));
            let response = models::dispatch(
                db,
                &mut permit,
                "Agent",
                task.provider,
                task.provider.generation_model(),
                || {
                    chat.reply(Prompt {
                        provider: task.provider,
                        instructions: INSTRUCTIONS,
                        input,
                        tools: &tools,
                        results: &results,
                        timeout,
                    })
                },
                |tx, response| self.accept(tx, response),
            )?;
            results.clear();
            let calls = match response {
                Outcome::Complete => return Ok(()),
                Outcome::InvalidSelection(problem) => {
                    results.push(self.feedback(Err(problem))?);
                    vec![]
                }
                Outcome::Calls(calls) => calls,
            };
            for call in calls {
                let outcome = self.tool(db, call);
                if self.run.end().is_some()
                    || self.desk.stop.load(Ordering::Acquire)
                    || Instant::now() >= self.desk.deadline
                {
                    self.advance(Event::Returned)?;
                }
                results.push(self.feedback(outcome)?);
            }
            db.checkpoint_agent(self.turn, &self.trace)?;
            self.advance(Event::Returned)?;
        }
    }

    fn feedback(&mut self, outcome: Result<Value>) -> Result<String> {
        let data = match outcome {
            Ok(value) => {
                let encoded = json!({"untrusted":value}).to_string();
                if encoded.len() > RESULT_BYTES + 32 {
                    json!({"error":"Result too large. Ask for fewer records or filter in Code Mode."}).to_string()
                } else {
                    encoded
                }
            }
            Err(problem) => {
                let why = tool_problem(&problem);
                self.notify(
                    "Checking the request…",
                    Some(Trace::new("Tool stopped", &why)),
                );
                json!({"error":why}).to_string()
            }
        };
        self.returned += data.len();
        if self.returned > MAX_RETURNED {
            self.run = self.run.transition(Event::Timeout);
            bail!("Reached this message’s result limit. Try a narrower search.");
        }
        Ok(data)
    }
}

fn tool_problem(e: &anyhow::Error) -> String {
    if e.downcast_ref::<std::io::Error>().is_some() || e.downcast_ref::<rusqlite::Error>().is_some()
    {
        "The local operation failed. Try a different read.".into()
    } else {
        clip(&e.to_string(), 360)
    }
}

impl Store {
    /// The Send press issues one bounded authorization. The caller never
    /// retries a network error or resumes an unfinished message on startup.
    pub fn ask(
        &mut self,
        task: &Task,
        chat: &mut impl Chat,
        worker: &Sandbox,
        stop: &AtomicBool,
        mut progress: impl FnMut(Progress),
    ) -> Result<History> {
        let prior = if let Some(id) = task.thread {
            self.agent_history(task.profile, Some(id))?.turns
        } else {
            vec![]
        };
        let (thread, turn) = self.begin_agent(task)?;
        let mut exchange = Exchange {
            desk: Desk {
                task,
                at: now(),
                stop,
                deadline: Instant::now() + Duration::from_secs(TURN_SECONDS),
                known: Default::default(),
                inspected: Default::default(),
            },
            sandbox: worker,
            run: Run::default(),
            turn,
            trace: vec![],
            returned: 0,
            progress: &mut progress,
        };
        let response = exchange
            .desk
            .initial(self, &prior)
            .and_then(|input| exchange.run(self, chat, &input));
        if let Err(e) = response {
            if stop.load(Ordering::Acquire) {
                exchange.run = exchange.run.transition(Event::Stop);
            }
            exchange.run = exchange.run.transition(Event::Failed);
            let message = if exchange.run.end() == Some(End::Stopped) {
                "Stopped. No further requests will run.".to_string()
            } else {
                clip(&e.to_string(), 500)
            };
            let end = match exchange.run.end() {
                Some(End::Stopped) => End::Stopped,
                Some(End::Limited) => End::Limited,
                _ => End::Failed,
            };
            Store::finish_agent(&self.db, turn, end, &message, &exchange.trace, &[])?;
        }
        self.agent_history(task.profile, Some(thread))
    }
}
