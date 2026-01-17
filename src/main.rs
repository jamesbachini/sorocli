use anyhow::Result;
use clap::Parser;
use std::path::PathBuf;

mod commands;
mod flows;
mod git;
mod llm;
mod repo;
mod state;
mod tools;
mod tui;

#[derive(Parser, Debug)]
#[command(name = "sorocli", version, about = "Soroban TUI agent")]
struct Args {
    #[arg(long)]
    yolo: bool,
    #[arg(long)]
    repo: Option<PathBuf>,
    #[arg(long)]
    new: Option<String>,
    #[arg(long)]
    edit: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let repo_path = args
        .repo
        .clone()
        .unwrap_or_else(|| std::env::current_dir().expect("cwd"));

    git::ensure_repo(&repo_path)?;

    let mut cfg = state::config::load_config().unwrap_or_default();
    if args.yolo {
        cfg.yolo = Some(true);
    }

    let usage = state::usage::load_usage().unwrap_or_default();

    let mode = if args.new.is_some() {
        state::Mode::New
    } else if args.edit {
        state::Mode::Edit
    } else {
        state::Mode::Edit
    };

    let provider_label = format!("{:?}:{}", cfg.provider, cfg.model.clone().unwrap_or_default());

    let mut session = state::SessionState {
        repo_path: repo_path.clone(),
        mode,
        yolo: cfg.yolo.unwrap_or(false),
        network: cfg.network.clone().unwrap_or_else(|| "testnet".to_string()),
        provider_label,
        repo_summary: None,
        pending_approval: None,
        last_tool_result: None,
        new_contract_name: args.new.clone(),
    };

    tui::run(&mut session, &mut cfg, usage).await?;
    Ok(())
}
