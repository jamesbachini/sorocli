use anyhow::{anyhow, Context, Result};
use serde::Deserialize;
use std::fs;
use std::path::Path;
use tokio::sync::mpsc;

use crate::git;
use crate::llm::{self, LlmEvent, LlmRequest};
use crate::repo::context::build_context;
use crate::repo::detect_contracts;
use crate::state::config::Config;
use crate::state::PendingApproval;
use crate::tools::{self, ToolEvent, ToolKind};
use crate::tui::events::AppEvent;

#[derive(Debug, Deserialize)]
struct EditFlowOutput {
    summary: String,
    diff: String,
}

pub async fn run_edit_flow(
    repo: &Path,
    prompt: String,
    cfg: &Config,
    tx: mpsc::Sender<AppEvent>,
    yolo: bool,
    provider_label: &str,
) -> Result<Option<PendingApproval>> {
    let summary = detect_contracts(repo)?;
    let context = build_context(repo, &summary, true, 300_000)?;

    let system = "You are a Soroban smart contract editor. Output only valid JSON.".to_string();
    let user = format!("Task: {}\nReturn JSON with keys: summary, diff (unified diff). Apply minimal changes only.", prompt);

    let (llm_tx, mut llm_rx) = mpsc::channel::<LlmEvent>(128);
    let cfg_clone = cfg.clone();
    tokio::spawn(async move {
        let _ = llm::stream_chat(
            &cfg_clone,
            LlmRequest {
                system,
                user,
                context,
                max_tokens: 1600,
                temperature: 0.2,
            },
            llm_tx,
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

    let parsed: EditFlowOutput = serde_json::from_str(&output)
        .map_err(|e| anyhow!("Failed to parse LLM JSON: {e}"))?;

    if parsed.diff.trim().is_empty() {
        let _ = tx
            .send(AppEvent::Status(
                "No changes produced; skipping apply/build steps.".to_string(),
            ))
            .await;
        return Ok(None);
    }

    apply_diff(repo, &parsed.diff, tx.clone()).await?;

    let tools_result = run_tools(repo, tx.clone()).await;

    let prompt_hash = git::hash_prompt(&prompt);
    let _ = git::commit_all(repo, &format!("sorocli: {}", parsed.summary), provider_label, &prompt_hash)?;

    if let Err(err) = tools_result {
        return Err(err);
    }

    if !yolo && (prompt.to_lowercase().contains("deploy") || prompt.to_lowercase().contains("mainnet")) {
        let wasm_path = summary
            .contracts
            .first()
            .map(|c| {
                let wasm_name = c.name.replace('-', "_");
                c.path
                    .join("target")
                    .join("wasm32-unknown-unknown")
                    .join("release")
                    .join(format!("{}.wasm", wasm_name))
                    .display()
                    .to_string()
            })
            .unwrap_or_else(|| "target/wasm32-unknown-unknown/release/contract.wasm".to_string());
        return Ok(Some(PendingApproval {
            description: "Deploy to mainnet".to_string(),
            command: vec![
                "stellar".to_string(),
                "contract".to_string(),
                "deploy".to_string(),
                "--network".to_string(),
                "mainnet".to_string(),
                "--wasm".to_string(),
                wasm_path,
            ],
            diff: None,
        }));
    }

    Ok(None)
}

async fn apply_diff(repo: &Path, diff: &str, tx: mpsc::Sender<AppEvent>) -> Result<()> {
    let tmp = repo.join(".sorocli_edit.patch");
    fs::write(&tmp, diff).with_context(|| "Failed to write patch")?;
    let (tool_tx, mut tool_rx) = mpsc::channel::<ToolEvent>(64);
    let tx_clone = tx.clone();
    tokio::spawn(async move {
        while let Some(event) = tool_rx.recv().await {
            let _ = tx_clone.send(AppEvent::Tool(event)).await;
        }
    });
    let cmd = vec!["git".to_string(), "apply".to_string(), tmp.display().to_string()];
    let _ = tools::run_command(&cmd, repo, ToolKind::GitApply, tool_tx).await?;
    let _ = fs::remove_file(&tmp);
    Ok(())
}

async fn run_tools(repo: &Path, tx: mpsc::Sender<AppEvent>) -> Result<()> {
    let (tool_tx, mut tool_rx) = mpsc::channel::<ToolEvent>(128);
    let tx_clone = tx.clone();
    tokio::spawn(async move {
        while let Some(event) = tool_rx.recv().await {
            let _ = tx_clone.send(AppEvent::Tool(event)).await;
        }
    });

    let cmd = vec!["cargo".to_string(), "test".to_string()];
    let result = tools::run_command(&cmd, repo, ToolKind::CargoTest, tool_tx.clone()).await?;
    if result.status != 0 {
        let _ = tx.send(AppEvent::Error("cargo test failed".to_string())).await;
        return Err(anyhow!("cargo test failed"));
    }

    let cmd = vec!["stellar".to_string(), "contract".to_string(), "build".to_string()];
    let result = tools::run_command(&cmd, repo, ToolKind::StellarBuild, tool_tx.clone()).await?;
    if result.status != 0 {
        let _ = tx.send(AppEvent::Error("stellar contract build failed".to_string())).await;
        return Err(anyhow!("stellar contract build failed"));
    }
    Ok(())
}
