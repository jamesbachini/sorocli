use anyhow::{anyhow, Result};
use serde::Deserialize;
use tokio::sync::mpsc;

use crate::llm::{self, LlmEvent, LlmRequest};
use crate::repo::context::ContextPack;
use crate::state::config::Config;
use crate::tui::events::AppEvent;

#[derive(Debug, Deserialize, Clone)]
pub struct SecurityOutput {
    security_review_md: String,
    #[serde(default)]
    diff: Option<String>,
}

impl SecurityOutput {
    pub fn diff(&self) -> Option<String> {
        self.diff.clone()
    }

    pub fn review(&self) -> &str {
        &self.security_review_md
    }
}

pub async fn run_security_review(
    cfg: &Config,
    context: ContextPack,
    tx: mpsc::Sender<AppEvent>,
) -> Result<SecurityOutput> {
    let system = "You are a Soroban smart contract security reviewer.".to_string();
    let user = "Find security issues, common Soroban bugs, logic errors, missing auth/invariants, TTL/storage pitfalls. Return JSON with keys security_review_md and optional diff (unified diff) with safe fixes only.".to_string();

    let (llm_tx, mut llm_rx) = mpsc::channel::<LlmEvent>(128);
    let llm_tx_clone = llm_tx.clone();
    let cfg_clone = cfg.clone();
    tokio::spawn(async move {
        let _ = llm::stream_chat(
            &cfg_clone,
            LlmRequest {
                system,
                user,
                context,
                max_tokens: 1200,
                temperature: 0.2,
            },
            llm_tx_clone,
        )
        .await;
    });

    let mut output = String::new();
    while let Some(event) = llm_rx.recv().await {
        match event {
            LlmEvent::Delta(delta) => {
                output.push_str(&delta);
                let _ = tx.send(AppEvent::Llm(LlmEvent::Delta(delta))).await;
            }
            LlmEvent::Done(usage) => {
                let _ = tx.send(AppEvent::Llm(LlmEvent::Done(usage))).await;
                break;
            }
            LlmEvent::Error(msg) => {
                let _ = tx.send(AppEvent::Llm(LlmEvent::Error(msg.clone()))).await;
                return Err(anyhow!(msg));
            }
        }
    }

    if output.trim().is_empty() {
        return Err(anyhow!("LLM produced no output"));
    }

    let parsed: SecurityOutput = serde_json::from_str(&output)
        .map_err(|e| anyhow!("Failed to parse security review JSON: {e}"))?;
    let _ = tx
        .send(AppEvent::Status("Security review completed.".to_string()))
        .await;
    Ok(parsed)
}
