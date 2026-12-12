use super::*;
use anyhow::{Context, anyhow, bail};
use model_signin::{ChatGpt, FileTokenStore, OpenRouter, device_id, rig::chatgpt_config};
use rig_core::{completion::CompletionRequest, providers::openrouter};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::runtime::Runtime;

/// Construct and use on the dedicated model thread. Sign-in has a local
/// callback only for the duration of a user-initiated handshake.
pub struct Live {
    rt: Runtime,
    chat: ChatGpt,
    router: OpenRouter,
    dir: PathBuf,
    http: reqwest::Client,
}

impl Live {
    pub fn new(dir: PathBuf) -> Result<Self> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let store = FileTokenStore::new(&dir);
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(70))
            .build()?;
        Ok(Self {
            rt,
            chat: ChatGpt::new(store.clone(), "Job Index"),
            router: OpenRouter::new(store),
            dir,
            http,
        })
    }

    /// Report local presence without refreshing, probing, or reading a secret.
    pub fn connected(&self, p: Provider) -> bool {
        let key = match p {
            Provider::ChatGpt => model_signin::chatgpt::STORE_KEY,
            Provider::OpenRouter => model_signin::openrouter::STORE_KEY,
        };
        FileTokenStore::new(&self.dir).path(key).is_file()
    }

    pub fn connect(
        &self,
        p: Provider,
        open: impl FnOnce(String),
        cancel: &AtomicBool,
    ) -> Result<()> {
        self.rt.block_on(async {
            let flow = async {
                match p {
                    Provider::ChatGpt => {
                        let sign = self.chat.sign_in(&device_id(&self.dir)?).await?;
                        open(sign.url().to_owned());
                        sign.finish().await?;
                    }
                    Provider::OpenRouter => {
                        let sign = self.router.sign_in().await?;
                        open(sign.url().to_owned());
                        sign.finish().await?;
                    }
                }
                Ok::<_, model_signin::Error>(())
            };
            let stop = async {
                while !cancel.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            };
            tokio::select! {
                _ = stop => bail!("Sign-in cancelled."),
                result = tokio::time::timeout(Duration::from_secs(300), flow) => match result {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(model_signin::Error::PortInUse(port))) => bail!("Sign-in port {port} is busy. Close other pending sign-ins first."),
                    Ok(Err(model_signin::Error::Store(_))) => bail!("Could not save credentials. Check local folder permissions."),
                    Err(_) => bail!("Sign-in timed out. Start again."),
                    _ => bail!("{} did not complete sign-in. Check the browser and try again.",p.name()),
                }
            }
        })
    }

    pub fn disconnect(&self, p: Provider) -> Result<()> {
        self.rt
            .block_on(async {
                match p {
                    Provider::ChatGpt => self.chat.sign_out().await,
                    Provider::OpenRouter => self.router.sign_out().await,
                }
            })
            .map_err(|_| anyhow!("Could not remove this sign-in."))
    }

    async fn key(&self) -> Result<String> {
        Ok(self
            .router
            .credential()
            .await
            .ok()
            .flatten()
            .context("Connect OpenRouter in Model access.")?
            .access)
    }
}

impl Live {
    pub(super) fn complete(
        &self,
        provider: Provider,
        req: CompletionRequest,
        limit: u64,
        timeout: Duration,
    ) -> Result<Reply<rig_core::completion::CompletionResponse>> {
        self.rt.block_on(async {
            let run = async {
                let name = provider.generation_model();
                let response = match provider {
                    Provider::ChatGpt => {
                        let token = self
                            .chat
                            .access_token()
                            .await
                            .ok()
                            .flatten()
                            .context("Reconnect ChatGPT in Model access.")?;
                        chatgpt_config(token)
                            .client()
                            .responses(name)
                            .call(req)
                            .await
                    }
                    Provider::OpenRouter => {
                        openrouter::new(self.key().await?)
                            .completion(name)
                            .call(req.max_tokens(limit))
                            .await
                    }
                }
                .map_err(|_| {
                    anyhow!(
                        "{} did not return a completion. Check sign-in, model access and limits.",
                        provider.name()
                    )
                })?;
                Ok(Reply {
                    usage: Usage {
                        input: response.usage.input_tokens,
                        output: response.usage.output_tokens,
                        usd: response.raw.pointer("/usage/cost").and_then(Value::as_f64),
                    },
                    value: response,
                })
            };
            tokio::time::timeout(timeout, run)
                .await
                .context("Model request timed out. The request may have been billed.")?
        })
    }
}
impl Transport for Live {
    fn generate(&self, r: Generation<'_>) -> Result<Reply<String>> {
        let req = CompletionRequest::new(r.input.to_owned()).preamble(r.instructions);
        let reply = self.complete(r.provider, req, 8192, Duration::from_secs(120))?;
        Ok(Reply {
            value: reply.value.text(),
            usage: reply.usage,
        })
    }

    fn decisions(&self, model: Classifier, batch: &Batch) -> Result<Reply<Value>> {
        batch.validate()?;
        self.rt.block_on(async {
            let body = serde_json::json!({
                "model":model.id(), "state":batch.state, "questions":batch.questions
            });
            let mut resp = self
                .http
                .post("https://openrouter.ai/api/v1/systemone")
                .bearer_auth(self.key().await?)
                .json(&body)
                .send()
                .await
                .map_err(|_| {
                    anyhow!("No decision reply. Check connection and usage before retrying.")
                })?;
            let status = resp.status();
            ensure!(
                status.is_success(),
                "OpenRouter returned {status}. Check access, credits and model limits."
            );
            let mut bytes = Vec::new();
            while let Some(chunk) = resp
                .chunk()
                .await
                .map_err(|_| anyhow!("Incomplete decision reply."))?
            {
                ensure!(
                    bytes.len() + chunk.len() <= 2_000_000,
                    "Decision reply too large."
                );
                bytes.extend_from_slice(&chunk);
            }
            let mut json: Value =
                serde_json::from_slice(&bytes).map_err(|_| anyhow!("Invalid decision reply."))?;
            let usage = &json["usage"];
            let usage = Usage {
                input: usage["prompt_tokens"]
                    .as_u64()
                    .or(usage["input_tokens"].as_u64()),
                output: usage["completion_tokens"]
                    .as_u64()
                    .or(usage["output_tokens"].as_u64()),
                usd: usage["cost"].as_f64(),
            };
            Ok(Reply {
                value: json["answers"].take(),
                usage,
            })
        })
    }
}
