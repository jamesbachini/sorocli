use crate::llm::LlmEvent;
use crate::state::PendingApproval;
use crate::tools::ToolEvent;

#[derive(Debug, Clone)]
pub enum AppEvent {
    Llm(LlmEvent),
    Tool(ToolEvent),
    Status(String),
    Error(String),
    ApprovalRequested(PendingApproval),
    FlowDone(String),
}
