use anyhow::{anyhow, Context, Result};
use serde::Deserialize;
use std::fs;
use std::path::Path;
use tokio::sync::mpsc;

use crate::git;
use crate::llm::{self, LlmEvent, LlmRequest};
use crate::repo::context::{ContextEntry, ContextPack};
use crate::state::PendingApproval;
use crate::state::config::Config;
use crate::tui::events::AppEvent;

#[derive(Debug, Deserialize)]
struct NewFlowOutput {
    spec_md: String,
    lib_rs: String,
    tests_rs: String,
    readme_md: String,
}

pub async fn run_new_flow(
    repo: &Path,
    contract_name: &str,
    prompt: String,
    cfg: &Config,
    tx: mpsc::Sender<AppEvent>,
    _yolo: bool,
    provider_label: &str,
) -> Result<Option<PendingApproval>> {
    let (agents_content, should_write_agents) = load_or_default_agents(repo)?;
    let mut entries = Vec::new();
    entries.push(ContextEntry {
        label: "AGENTS.md".to_string(),
        content: agents_content.clone(),
    });
    let context = ContextPack {
        entries,
        omitted: Vec::new(),
        over_budget: false,
    };
    let system = "You are a Soroban smart contract generator. Output only valid JSON.".to_string();
    let user = format!("Requirements: {}\nReturn JSON with keys: spec_md, lib_rs, tests_rs, readme_md. Use soroban-sdk = \"23.2.1\" and create a minimal but complete contract with tests.", prompt);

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
                max_tokens: 2000,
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

    let parsed: NewFlowOutput = serde_json::from_str(&output)
        .map_err(|e| anyhow!("Failed to parse LLM JSON: {e}"))?;

    init_workspace(repo, contract_name)?;
    write_workspace_files(repo, contract_name, &parsed)?;
    if should_write_agents {
        fs::write(repo.join("AGENTS.md"), agents_content).with_context(|| "Failed to write AGENTS.md")?;
    }

    let prompt_hash = git::hash_prompt(&prompt);
    let _ = git::commit_all(repo, "sorocli: new workspace", provider_label, &prompt_hash)?;
    Ok(None)
}

fn load_or_default_agents(repo: &Path) -> Result<(String, bool)> {
    let path = repo.join("AGENTS.md");
    if path.exists() {
        let content = fs::read_to_string(&path).with_context(|| "Failed to read AGENTS.md")?;
        return Ok((content, false));
    }
    Ok((default_agents(), true))
}

fn default_agents() -> String {
    "# AGENTS\n\n- Use soroban-sdk 23.2.1\n- Keep storage/auth invariants explicit\n- No secrets in repo\n- Run: cargo test; stellar contract build; stellar contract deploy --network testnet\n".to_string()
}

fn init_workspace(repo: &Path, contract_name: &str) -> Result<()> {
    let contracts_dir = repo.join("contracts").join(contract_name);
    fs::create_dir_all(contracts_dir.join("src"))?;
    fs::create_dir_all(contracts_dir.join("tests"))?;

    let workspace_toml = repo.join("Cargo.toml");
    if !workspace_toml.exists() {
        let ws = format!(
            "[workspace]\nmembers = [\"contracts/{}\"]\nresolver = \"2\"\n",
            contract_name
        );
        fs::write(&workspace_toml, ws)?;
    }

    let cargo_toml = contracts_dir.join("Cargo.toml");
    let cargo = format!(
        "[package]\nname = \"{}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[dependencies]\nsoroban-sdk = \"23.2.1\"\n",
        contract_name
    );
    fs::write(cargo_toml, cargo)?;
    fs::write(contracts_dir.join("src").join("lib.rs"), "")?;
    fs::write(contracts_dir.join("tests").join("tests.rs"), "")?;
    Ok(())
}

fn write_workspace_files(repo: &Path, contract_name: &str, out: &NewFlowOutput) -> Result<()> {
    let contract_dir = repo.join("contracts").join(contract_name);
    fs::write(repo.join("SPEC.md"), &out.spec_md)?;
    fs::write(repo.join("README.md"), &out.readme_md)?;
    fs::write(contract_dir.join("src").join("lib.rs"), &out.lib_rs)?;
    fs::write(contract_dir.join("tests").join("tests.rs"), &out.tests_rs)?;
    Ok(())
}
