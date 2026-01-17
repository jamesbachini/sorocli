use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

use super::config::config_dir;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UsageStats {
    pub requests: u64,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub tool_runs: u64,
    pub total_time_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UsageStore {
    pub lifetime: UsageStats,
}

pub fn usage_path() -> Result<PathBuf> {
    Ok(config_dir()?.join("usage.json"))
}

pub fn load_usage() -> Result<UsageStore> {
    let path = usage_path()?;
    if !path.exists() {
        return Ok(UsageStore::default());
    }
    let data = fs::read_to_string(&path).with_context(|| format!("Failed to read {}", path.display()))?;
    let usage: UsageStore = serde_json::from_str(&data).with_context(|| "Failed to parse usage.json")?;
    Ok(usage)
}

pub fn save_usage(usage: &UsageStore) -> Result<()> {
    let dir = config_dir()?;
    fs::create_dir_all(&dir).with_context(|| format!("Failed to create {}", dir.display()))?;
    let path = dir.join("usage.json");
    let data = serde_json::to_string_pretty(usage).with_context(|| "Failed to serialize usage")?;
    fs::write(&path, data).with_context(|| format!("Failed to write {}", path.display()))?;
    Ok(())
}
