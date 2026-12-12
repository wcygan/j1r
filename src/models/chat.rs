//! A model asks for typed tools. Its SDK messages (including call identities)
//! live only for this exchange. Features own the inputs, tools and policy.
use super::{Live, Provider, Reply};
use anyhow::{Result, ensure};
use rig_core::completion::{
    CompletionRequest, Message, ToolDefinition,
    message::{ToolCall, ToolName, ToolResultContent},
};
use serde_json::Value;
use std::{sync::Arc, time::Duration};

pub struct Function {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
}
#[derive(Clone, Debug)]
pub struct Call {
    pub name: String,
    pub args: Value,
}
#[derive(Default, Debug)]
pub struct Response {
    pub text: String,
    pub calls: Vec<Call>,
}
pub struct Prompt<'a> {
    pub provider: Provider,
    pub instructions: &'a str,
    pub input: &'a str,
    pub tools: &'a [Function],
    /// One result per call in the previous reply, in the original order.
    pub results: &'a [String],
    pub timeout: Duration,
}

pub trait Chat {
    fn reply(&mut self, request: Prompt<'_>) -> Result<Reply<Response>>;
}

pub struct Conversation<'a> {
    client: &'a Live,
    messages: Messages,
}

#[derive(Default)]
struct Messages {
    history: Vec<Arc<Message>>,
    pending: Vec<ToolCall>,
}

impl Live {
    pub fn conversation(&self) -> Conversation<'_> {
        Conversation {
            client: self,
            messages: Messages::default(),
        }
    }
}

impl Chat for Conversation<'_> {
    fn reply(&mut self, p: Prompt<'_>) -> Result<Reply<Response>> {
        let (req, prompt) = self.messages.request(&p)?;
        let reply = self.client.complete(p.provider, req, 4096, p.timeout)?;
        Ok(self.messages.receive(prompt, reply))
    }
}

impl Messages {
    fn request(&mut self, p: &Prompt<'_>) -> Result<(CompletionRequest, Message)> {
        ensure!(p.results.len() == self.pending.len(), "Missing tool reply");
        if p.results.is_empty() {
            self.history.clear();
        }
        let prompt = if self.history.is_empty() {
            Message::user(p.input)
        } else {
            Message::tool_results(
                self.pending
                    .iter()
                    .zip(p.results)
                    .map(|(call, result)| call.result(vec![ToolResultContent::text(result)]))
                    .collect(),
            )
        };
        let definitions = p.tools.iter().map(|t| {
            ToolDefinition::new(
                ToolName::new(t.name).expect("static tool name"),
                t.description,
                t.parameters.clone(),
            )
        });
        let req = CompletionRequest::new(prompt.clone())
            .messages(self.history.iter().cloned())
            .preamble(p.instructions)
            .tools(definitions);
        Ok((req, prompt))
    }
    fn receive(
        &mut self,
        prompt: Message,
        reply: Reply<rig_core::completion::CompletionResponse>,
    ) -> Reply<Response> {
        let Reply { value: r, usage } = reply;
        self.history.push(Arc::new(prompt));
        if let Some(message) = r.message() {
            self.history.push(Arc::new(message));
        }
        // Never execute partial function calls from an aborted provider turn.
        if r.error.is_some() || r.aborted.is_some() || r.unfinished_calls().next().is_some() {
            return Reply {
                value: Response::default(),
                usage,
            };
        }
        self.pending = r.tool_calls().cloned().collect();
        let calls = self
            .pending
            .iter()
            .map(|call| Call {
                name: call.function.name.as_str().to_owned(),
                args: Value::Object(call.function.arguments.clone()),
            })
            .collect();
        Reply {
            value: Response {
                text: r.text(),
                calls,
            },
            usage,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rig_core::{
        providers::openai::wire::{OPENROUTER, OpenAIConfig},
        wire::{Body, Mode, Wire, WireFrame, decode_reply},
    };
    use serde_json::json;

    #[test]
    fn router_roundtrip_pairs_batched_results_with_the_original_call_ids() -> Result<()> {
        let wire = OpenAIConfig::with_key(&OPENROUTER, "fixture")
            .chat(Provider::OpenRouter.generation_model());
        let tools = [Function {
            name: "search_jobs",
            description: "Read jobs",
            parameters: json!({"type":"object"}),
        }];
        let mut state = Messages::default();
        let mut p = Prompt {
            provider: Provider::OpenRouter,
            instructions: "Only local jobs",
            input: "Compare jobs",
            tools: &tools,
            results: &[],
            timeout: Duration::from_secs(2),
        };
        let (req, prompt) = state.request(&p)?;
        let frame=WireFrame::Text(json!({
            "id":"r1","object":"chat.completion","model":"openai/gpt-6-luna",
            "choices":[{"index":0,"finish_reason":"tool_calls",
            "message":{"role":"assistant","content":null,"tool_calls":[
                {"id":"call_A","type":"function","function":{"name":"search_jobs","arguments":"{\"days\":3}"}},
                {"id":"call_B","type":"function","function":{"name":"search_jobs","arguments":"{\"days\":5}"}}
            ]}}]
        }).to_string());
        let r = decode_reply(&wire, &req, Mode::Unary, [frame]).unwrap();
        let out = state.receive(
            prompt,
            Reply {
                value: r,
                usage: Default::default(),
            },
        );
        assert_eq!(out.value.calls.len(), 2);
        assert_eq!(out.value.calls[1].args["days"], 5);
        assert!(state.request(&p).is_err());
        let data = ["first".to_owned(), "second".to_owned()];
        p.results = &data;
        let (next, _) = state.request(&p)?;
        let encoded = wire.encode(next, Mode::Unary).unwrap();
        let Body::Bytes(bytes) = encoded.request.body() else {
            panic!("expected JSON")
        };
        let body: Value = serde_json::from_slice(bytes)?;
        assert_eq!(body["tools"][0]["function"]["name"], "search_jobs");
        let messages = body["messages"].as_array().unwrap();
        let results: Vec<_> = messages.iter().filter(|m| m["role"] == "tool").collect();
        assert_eq!(results.len(), 2);
        for (i, id) in ["call_A", "call_B"].iter().enumerate() {
            assert_eq!(results[i]["tool_call_id"], *id);
            assert_eq!(results[i]["content"], data[i]);
        }
        Ok(())
    }
}
