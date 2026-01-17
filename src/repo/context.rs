use anyhow::Result;
use std::path::{Path, PathBuf};

use crate::git;
use crate::repo::{is_secret_path, read_file, ContractCrate, RepoSummary};

#[derive(Debug, Clone)]
pub struct ContextEntry {
    pub label: String,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct ContextPack {
    pub entries: Vec<ContextEntry>,
    pub omitted: Vec<String>,
    pub over_budget: bool,
}

pub fn build_context(root: &Path, summary: &RepoSummary, include_diff: bool, budget_bytes: usize) -> Result<ContextPack> {
    let mut entries = Vec::new();
    let mut omitted = Vec::new();
    let mut used = 0usize;
    let mut over_budget = false;

    let agents = root.join("AGENTS.md");
    if agents.exists() {
        let content = read_file(&agents)?;
        used += content.len();
        entries.push(ContextEntry {
            label: "AGENTS.md".to_string(),
            content,
        });
    }

    if include_diff {
        let diff_raw = git::git_diff(root).unwrap_or_default();
        let diff = filter_diff(&diff_raw);
        if !diff.trim().is_empty() {
            used += diff.len();
            entries.push(ContextEntry {
                label: "git diff".to_string(),
                content: diff,
            });
        }
    }

    let mut prioritized = Vec::new();
    for contract in &summary.contracts {
        add_contract_files(contract, &mut prioritized);
    }

    for path in prioritized {
        if is_secret_path(&path) {
            omitted.push(format!("{} (secret)", path.display()));
            continue;
        }
        if let Ok(content) = read_file(&path) {
            if used + content.len() > budget_bytes {
                over_budget = true;
            }
            used += content.len();
            entries.push(ContextEntry {
                label: path.display().to_string(),
                content,
            });
        } else {
            omitted.push(format!("{} (unreadable)", path.display()));
        }
    }

    Ok(ContextPack {
        entries,
        omitted,
        over_budget,
    })
}

fn add_contract_files(contract: &ContractCrate, out: &mut Vec<PathBuf>) {
    let mut files = Vec::new();
    if let Some(lib) = contract
        .src_files
        .iter()
        .find(|p| p.file_name().map(|s| s == "lib.rs").unwrap_or(false))
    {
        files.push(lib.clone());
    }
    for file in &contract.test_files {
        files.push(file.clone());
    }
    for file in &contract.src_files {
        if !files.contains(file) {
            files.push(file.clone());
        }
    }
    out.extend(files);
}

fn filter_diff(diff: &str) -> String {
    let mut out = String::new();
    let mut include = true;
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 4 {
                let path = parts[2].trim_start_matches("a/");
                let path_buf = PathBuf::from(path);
                include = !is_secret_path(&path_buf);
                if !include {
                    continue;
                }
            }
        }
        if include {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}
