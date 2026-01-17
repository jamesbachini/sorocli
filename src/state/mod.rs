pub mod config;
pub mod usage;

use crate::repo::RepoSummary;
use crate::tools::ToolResult;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    New,
    Edit,
}

#[derive(Debug, Clone)]
pub struct PendingApproval {
    pub description: String,
    pub command: Vec<String>,
    pub diff: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SessionState {
    pub repo_path: PathBuf,
    pub mode: Mode,
    pub yolo: bool,
    pub network: String,
    pub provider_label: String,
    pub repo_summary: Option<RepoSummary>,
    pub pending_approval: Option<PendingApproval>,
    pub last_tool_result: Option<ToolResult>,
    pub new_contract_name: Option<String>,
}
