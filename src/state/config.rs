use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderKind {
    OpenAI,
    Anthropic,
    OpenAICompat,
    Ollama,
}

impl Default for ProviderKind {
    fn default() -> Self {
        ProviderKind::OpenAI
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub provider: ProviderKind,
    pub model: Option<String>,
    pub openai_key: Option<String>,
    pub anthropic_key: Option<String>,
    pub openai_base_url: Option<String>,
    pub ollama_base_url: Option<String>,
    pub yolo: Option<bool>,
    pub network: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            provider: ProviderKind::OpenAI,
            model: Some("gpt-5.2-codex".to_string()),
            openai_key: None,
            anthropic_key: None,
            openai_base_url: None,
            ollama_base_url: Some("http://localhost:11434".to_string()),
            yolo: Some(false),
            network: Some("testnet".to_string()),
        }
    }
}

pub fn config_dir() -> Result<PathBuf> {
    let home = std::env::var("HOME").context("HOME not set")?;
    let mut path = PathBuf::from(home);
    if cfg!(target_os = "macos") {
        path.push("Library");
        path.push("Application Support");
        path.push("sorocli");
    } else {
        if let Some(cfg_dir) = directories::BaseDirs::new().map(|d| d.config_dir().to_path_buf()) {
            path = cfg_dir;
        } else {
            path.push(".config");
        }
        path.push("sorocli");
    }
    Ok(path)
}

pub fn config_path() -> Result<PathBuf> {
    Ok(config_dir()?.join("config.toml"))
}

pub fn load_config() -> Result<Config> {
    let path = config_path()?;
    if !path.exists() {
        return Ok(Config::default());
    }
    let data = fs::read_to_string(&path).with_context(|| format!("Failed to read {}", path.display()))?;
    let cfg: Config = toml::from_str(&data).with_context(|| "Failed to parse config.toml")?;
    Ok(cfg)
}

pub fn save_config(cfg: &Config) -> Result<()> {
    let dir = config_dir()?;
    fs::create_dir_all(&dir).with_context(|| format!("Failed to create {}", dir.display()))?;
    let path = dir.join("config.toml");
    let data = toml::to_string_pretty(cfg).with_context(|| "Failed to serialize config")?;
    fs::write(&path, data).with_context(|| format!("Failed to write {}", path.display()))?;
    set_file_permissions_0600(&path);
    Ok(())
}

fn set_file_permissions_0600(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(metadata) = fs::metadata(path) {
            let mut perms = metadata.permissions();
            perms.set_mode(0o600);
            let _ = fs::set_permissions(path, perms);
        }
    }
}
