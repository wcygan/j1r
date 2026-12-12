//! Budget the whole user turn. Code inside a tool cannot refill its budget.
//! Terminal states fence every late event, including provider replies.
pub const MODEL_LIMIT: u8 = 6;
pub const READ_LIMIT: u8 = 24;
pub const PROGRAM_LIMIT: u8 = 3;
pub const TURN_SECONDS: u64 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Done,
    Stopped,
    Limited,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Ready,
    Waiting,
    Tools,
    Ended(End),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Request,
    Calls,
    Read,
    Program,
    Returned,
    Answer,
    Stop,
    Timeout,
    Failed,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Run {
    phase: Phase,
    pub calls: u8,
    pub programs: u8,
    pub reads: u8,
}

impl Run {
    pub fn end(self) -> Option<End> {
        match self.phase {
            Phase::Ended(reason) => Some(reason),
            _ => None,
        }
    }

    pub fn transition(self, event: Event) -> Self {
        use Event::*;
        use Phase::*;
        let mut next = self;
        next.phase = match (self.phase, event) {
            (Ended(_), _) => return self,
            (_, Stop) => Ended(End::Stopped),
            (_, Timeout) => Ended(End::Limited),
            (_, Failed) => Ended(End::Failed),
            (Ready, Request) if self.calls < MODEL_LIMIT => {
                next.calls += 1;
                Waiting
            }
            (Waiting, Calls) => Tools,
            (Tools, Read) if self.reads < READ_LIMIT => {
                next.reads += 1;
                Tools
            }
            (Tools, Program) if self.programs < PROGRAM_LIMIT => {
                next.programs += 1;
                Tools
            }
            (Tools, Returned) => Ready,
            (Waiting | Tools, Answer) => Ended(End::Done),
            (Tools, Read | Program) | (Ready, Request) => Ended(End::Limited),
            // A duplicate notification has no effect. A caller must check
            // that a permission actually advanced before performing I/O.
            _ => return self,
        };
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Event::*;
    #[test]
    fn exhaust_transitions_and_fence_late_replies() {
        let events = [
            Request, Calls, Read, Program, Returned, Answer, Stop, Timeout, Failed,
        ];
        let ready = Run::default();
        let waiting = ready.transition(Request);
        let running = waiting.transition(Calls);
        let phases = [ready, waiting, running];
        for (i, state) in phases.iter().enumerate() {
            for event in events {
                let out = state.transition(event);
                match event {
                    Stop => assert_eq!(out.end(), Some(End::Stopped)),
                    Failed => assert_eq!(out.end(), Some(End::Failed)),
                    Timeout => assert_eq!(out.end(), Some(End::Limited)),
                    Request if i == 0 => assert_eq!(out, waiting),
                    Calls if i == 1 => assert_eq!(out, running),
                    Read if i == 2 => assert_eq!(out.reads, 1),
                    Program if i == 2 => assert_eq!(out.programs, 1),
                    Returned if i == 2 => assert_eq!(out.phase, Phase::Ready),
                    Answer if i > 0 => assert_eq!(out.end(), Some(End::Done)),
                    _ => assert_eq!(*state, out),
                }
                if out.end().is_some() {
                    for late in events {
                        assert_eq!(out, out.transition(late));
                    }
                }
            }
        }
    }
    #[test]
    fn quotas_are_per_message_and_do_not_reset_between_scripts() {
        let mut run = Run::default();
        for _ in 0..MODEL_LIMIT {
            run = run
                .transition(Request)
                .transition(Calls)
                .transition(Returned);
        }
        assert_eq!(run.transition(Request).end(), Some(End::Limited));
        for (event, cap) in [(Program, PROGRAM_LIMIT), (Read, READ_LIMIT)] {
            run = Run::default().transition(Request).transition(Calls);
            for _ in 0..cap {
                run = run.transition(event);
                assert!(run.end().is_none());
            }
            run = run
                .transition(Returned)
                .transition(Request)
                .transition(Calls);
            assert_eq!(run.transition(event).end(), Some(End::Limited));
        }
    }
}
