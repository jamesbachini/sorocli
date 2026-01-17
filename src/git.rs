use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::Command;

pub fn is_git_repo(path: &Path) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(path)
        .arg("rev-parse")
        .arg("--is-inside-work-tree")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn ensure_repo(path: &Path) -> Result<()> {
    if is_git_repo(path) {
        return Ok(());
    }
    Command::new("git")
        .arg("-C")
        .arg(path)
        .arg("init")
        .output()
        .with_context(|| "Failed to git init")?;
    Command::new("git")
        .arg("-C")
        .arg(path)
        .arg("add")
        .arg("-A")
        .output()
        .with_context(|| "Failed to git add")?;
    Command::new("git")
        .arg("-C")
        .arg(path)
        .arg("commit")
        .arg("-m")
        .arg("chore: initial commit")
        .output()
        .with_context(|| "Failed to git commit")?;
    Ok(())
}

pub fn git_status_porcelain(path: &Path) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(path)
        .arg("status")
        .arg("--porcelain")
        .output()
        .with_context(|| "Failed to git status")?;
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn commit_all(path: &Path, summary: &str, provider_label: &str, prompt_hash: &str) -> Result<bool> {
    let status = git_status_porcelain(path)?;
    if status.trim().is_empty() {
        return Ok(false);
    }
    Command::new("git")
        .arg("-C")
        .arg(path)
        .arg("add")
        .arg("-A")
        .output()
        .with_context(|| "Failed to git add")?;
    let body = format!("provider: {}\nprompt_hash: {}\n", provider_label, prompt_hash);
    Command::new("git")
        .arg("-C")
        .arg(path)
        .arg("commit")
        .arg("-m")
        .arg(summary)
        .arg("-m")
        .arg(body)
        .output()
        .with_context(|| "Failed to git commit")?;
    Ok(true)
}

pub fn undo_last(path: &Path) -> Result<()> {
    Command::new("git")
        .arg("-C")
        .arg(path)
        .arg("reset")
        .arg("--hard")
        .arg("HEAD~1")
        .output()
        .with_context(|| "Failed to git reset")?;
    Ok(())
}

pub fn git_diff(path: &Path) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(path)
        .arg("diff")
        .output()
        .with_context(|| "Failed to git diff")?;
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn hash_prompt(prompt: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(prompt.as_bytes());
    let digest = hasher.finalize();
    hex::encode(&digest[..8])
}
