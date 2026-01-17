use anyhow::{anyhow, Result};
use tokio::sync::mpsc;

use crate::repo::context::ContextPack;
use crate::state::config::{Config, ProviderKind};

mod openai_compat;
mod openai_responses;
mod anthropic;

#[derive(Debug, Clone)]
pub struct LlmUsage {
    pub tokens_in: u64,
    pub tokens_out: u64,
}

#[derive(Debug, Clone)]
pub enum LlmEvent {
    Delta(String),
    Done(LlmUsage),
    Error(String),
}

#[derive(Debug, Clone)]
pub struct LlmRequest {
    pub system: String,
    pub user: String,
    pub context: ContextPack,
    pub max_tokens: u32,
    pub temperature: f32,
}

pub async fn stream_chat(cfg: &Config, req: LlmRequest, tx: mpsc::Sender<LlmEvent>) -> Result<()> {
    let (system, user) = build_prompt(req.system, req.user, req.context);
    let model = cfg.model.clone().unwrap_or_else(|| "gpt-4o-mini".to_string());

    match cfg.provider {
        ProviderKind::OpenAI => {
            let base = cfg
                .openai_base_url
                .clone()
                .unwrap_or_else(|| "https://api.openai.com".to_string());
            let key = cfg
                .openai_key
                .clone()
                .ok_or_else(|| anyhow!("OpenAI key not set. Use /model to configure."))?;
            openai_responses::stream_responses(
                base,
                Some(key),
                model,
                system,
                user,
                req.max_tokens,
                req.temperature,
                tx,
            )
            .await
        }
        ProviderKind::OpenAICompat => {
            let base = cfg
                .openai_base_url
                .clone()
                .ok_or_else(|| anyhow!("base_url not set for OpenAI-compatible provider"))?;
            let key = cfg.openai_key.clone();
            openai_compat::stream_chat(base, key, model, system, user, req.max_tokens, req.temperature, tx).await
        }
        ProviderKind::Ollama => {
            let base = cfg
                .ollama_base_url
                .clone()
                .unwrap_or_else(|| "http://localhost:11434".to_string());
            openai_compat::stream_chat(base, None, model, system, user, req.max_tokens, req.temperature, tx).await
        }
        ProviderKind::Anthropic => {
            let key = cfg
                .anthropic_key
                .clone()
                .ok_or_else(|| anyhow!("Anthropic key not set. Use /model to configure."))?;
            anthropic::stream_chat(key, model, system, user, req.max_tokens, req.temperature, tx).await
        }
    }
}

fn build_prompt(system: String, user: String, context: ContextPack) -> (String, String) {
    let mut ctx = String::new();
    for entry in context.entries {
        ctx.push_str("## ");
        ctx.push_str(&entry.label);
        ctx.push('\n');
        ctx.push_str(&entry.content);
        ctx.push_str("\n\n");
    }
    if !context.omitted.is_empty() {
        ctx.push_str("## Omitted\n");
        for omit in context.omitted {
            ctx.push_str("- ");
            ctx.push_str(&omit);
            ctx.push('\n');
        }
    }
    if context.over_budget {
        ctx.push_str("\n[context budget exceeded; contract files included in full]\n");
    }
    let user_with_ctx = if ctx.is_empty() {
        user
    } else {
        format!("{}\n\nContext:\n{}", user, ctx)
    };
    (system, user_with_ctx)
}
