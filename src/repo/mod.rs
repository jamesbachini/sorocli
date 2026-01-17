use anyhow::{Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContractCrate {
    pub name: String,
    pub path: PathBuf,
    pub src_files: Vec<PathBuf>,
    pub test_files: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoSummary {
    pub root: PathBuf,
    pub contracts: Vec<ContractCrate>,
}

pub mod context;

pub fn detect_contracts(root: &Path) -> Result<RepoSummary> {
    let mut contracts = Vec::new();
    let mut cargo_tomls = Vec::new();

    for entry in WalkDir::new(root).into_iter().filter_map(|e| e.ok()) {
        let path = entry.path();
        if path.file_name().map(|s| s == "Cargo.toml").unwrap_or(false) {
            cargo_tomls.push(path.to_path_buf());
        }
    }

    for cargo in cargo_tomls {
        let content = fs::read_to_string(&cargo).unwrap_or_default();
        if !is_soroban_crate(&content, &cargo) {
            continue;
        }
        let crate_dir = cargo.parent().unwrap_or(root);
        let name = extract_crate_name(&content).unwrap_or_else(|| {
            crate_dir
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "contract".to_string())
        });
        let (src_files, test_files) = collect_rs_files(crate_dir);
        contracts.push(ContractCrate {
            name,
            path: crate_dir.to_path_buf(),
            src_files,
            test_files,
        });
    }

    Ok(RepoSummary {
        root: root.to_path_buf(),
        contracts,
    })
}

fn extract_crate_name(toml_data: &str) -> Option<String> {
    let value: toml::Value = toml::from_str(toml_data).ok()?;
    value
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(|n| n.as_str())
        .map(|s| s.to_string())
}

fn is_soroban_crate(toml_data: &str, cargo_path: &Path) -> bool {
    if toml_data.contains("soroban-sdk") && toml_data.contains("23.2.1") {
        return true;
    }
    let src_dir = cargo_path.parent().unwrap_or_else(|| Path::new(".")).join("src");
    if src_dir.exists() {
        for entry in WalkDir::new(src_dir).into_iter().filter_map(|e| e.ok()) {
            if entry.path().extension().map(|e| e == "rs").unwrap_or(false) {
                if let Ok(content) = fs::read_to_string(entry.path()) {
                    if content.contains("soroban_sdk::") {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn collect_rs_files(crate_dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut src_files = Vec::new();
    let mut test_files = Vec::new();

    let src_dir = crate_dir.join("src");
    if src_dir.exists() {
        for entry in WalkDir::new(src_dir).into_iter().filter_map(|e| e.ok()) {
            if entry.path().extension().map(|e| e == "rs").unwrap_or(false) {
                src_files.push(entry.path().to_path_buf());
            }
        }
    }

    let tests_dir = crate_dir.join("tests");
    if tests_dir.exists() {
        for entry in WalkDir::new(tests_dir).into_iter().filter_map(|e| e.ok()) {
            if entry.path().extension().map(|e| e == "rs").unwrap_or(false) {
                test_files.push(entry.path().to_path_buf());
            }
        }
    }

    (src_files, test_files)
}

pub fn is_secret_path(path: &Path) -> bool {
    let path_str = path.to_string_lossy().to_lowercase();
    if path_str.contains("/.git/") {
        return true;
    }
    let file_name = path.file_name().map(|s| s.to_string_lossy().to_lowercase());
    if let Some(name) = file_name {
        if name.starts_with(".env") {
            return true;
        }
        if name == "id_rsa" {
            return true;
        }
    }
    let secret_patterns = [r"secret", r"\.pem$", r"\.key$", r"\.p12$", r"keystore"];
    for pattern in secret_patterns.iter() {
        if Regex::new(pattern).map(|re| re.is_match(&path_str)).unwrap_or(false) {
            return true;
        }
    }
    false
}

pub fn read_file(path: &Path) -> Result<String> {
    let data = fs::read_to_string(path).with_context(|| format!("Failed to read {}", path.display()))?;
    Ok(data)
}
