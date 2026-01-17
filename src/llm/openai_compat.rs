use anyhow::{Context, Result};
use bytes::Bytes;
use futures_util::StreamExt;
use serde_json::json;
use tokio::sync::mpsc;

use super::{LlmEvent, LlmUsage};

pub async fn stream_chat(
    base_url: String,
    api_key: Option<String>,
    model: String,
    system: String,
    user: String,
    max_tokens: u32,
    temperature: f32,
    tx: mpsc::Sender<LlmEvent>,
) -> Result<()> {
    let url = format!("{}/v1/chat/completions", base_url.trim_end_matches('/'));
    let client = reqwest::Client::new();
    let body = json!({
        "model": model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user}
        ],
        "stream": true,
        "max_tokens": max_tokens,
        "temperature": temperature
    });
    let mut req = client.post(&url).json(&body);
    if let Some(key) = api_key {
        req = req.bearer_auth(key);
    }

    let resp = req.send().await.with_context(|| "Failed to send request")?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        let _ = tx
            .send(LlmEvent::Error(format!("LLM error {}: {}", status, text)))
            .await;
        return Ok(());
    }

    let mut stream = resp.bytes_stream();
    let mut buffer = String::new();
    let mut tokens_out = 0u64;

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.unwrap_or_else(|_| Bytes::new());
        buffer.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(pos) = buffer.find('\n') {
            let line = buffer[..pos].trim().to_string();
            buffer = buffer[pos + 1..].to_string();
            if !line.starts_with("data:") {
                continue;
            }
            let data = line.trim_start_matches("data:").trim();
            if data == "[DONE]" {
                break;
            }
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(data) {
                if let Some(delta) = value
                    .get("choices")
                    .and_then(|c| c.get(0))
                    .and_then(|c| c.get("delta"))
                    .and_then(|d| d.get("content"))
                    .and_then(|c| c.as_str())
                {
                    tokens_out += estimate_tokens(delta) as u64;
                    let _ = tx.send(LlmEvent::Delta(delta.to_string())).await;
                }
            }
        }
    }

    let tokens_in = estimate_tokens(&format!("{}{}", system, user)) as u64;
    let usage = LlmUsage {
        tokens_in,
        tokens_out,
    };
    let _ = tx.send(LlmEvent::Done(usage)).await;
    Ok(())
}

fn estimate_tokens(text: &str) -> usize {
    (text.len() / 4).max(1)
}
