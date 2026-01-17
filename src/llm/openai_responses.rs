use anyhow::{Context, Result};
use bytes::Bytes;
use futures_util::StreamExt;
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;

use super::{LlmEvent, LlmUsage};

pub async fn stream_responses(
    base_url: String,
    api_key: Option<String>,
    model: String,
    system: String,
    user: String,
    max_tokens: u32,
    temperature: f32,
    tx: mpsc::Sender<LlmEvent>,
) -> Result<()> {
    let url = format!("{}/v1/responses", base_url.trim_end_matches('/'));
    let client = reqwest::Client::new();
    let mut body = build_body(&model, &system, &user, max_tokens, temperature, true);
    let mut resp = send_request(&client, &url, api_key.as_deref(), &body).await?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if status == reqwest::StatusCode::BAD_REQUEST && is_temperature_unsupported(&text) {
            body = build_body(&model, &system, &user, max_tokens, temperature, false);
            resp = send_request(&client, &url, api_key.as_deref(), &body).await?;
        } else {
            let _ = tx
                .send(LlmEvent::Error(format!("LLM error {}: {}", status, text)))
                .await;
            return Ok(());
        }
    }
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
                let event_type = value.get("type").and_then(|t| t.as_str());
                if event_type == Some("response.output_text.delta") {
                    if let Some(delta) = value.get("delta").and_then(|d| d.as_str()) {
                        tokens_out += estimate_tokens(delta) as u64;
                        let _ = tx.send(LlmEvent::Delta(delta.to_string())).await;
                    }
                } else if event_type == Some("error") {
                    let message = value
                        .get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("Unknown error");
                    let _ = tx
                        .send(LlmEvent::Error(format!("LLM error: {}", message)))
                        .await;
                    return Ok(());
                } else if matches!(event_type, Some("response.completed") | Some("response.done")) {
                    let tokens_in = estimate_tokens(&format!("{}{}", system, user)) as u64;
                    let usage = LlmUsage {
                        tokens_in,
                        tokens_out,
                    };
                    let _ = tx.send(LlmEvent::Done(usage)).await;
                    return Ok(());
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

fn build_body(
    model: &str,
    system: &str,
    user: &str,
    max_tokens: u32,
    temperature: f32,
    include_temperature: bool,
) -> Value {
    let mut body = Map::new();
    body.insert("model".to_string(), json!(model));
    body.insert("instructions".to_string(), json!(system));
    body.insert("input".to_string(), json!(user));
    body.insert("stream".to_string(), json!(true));
    body.insert("max_output_tokens".to_string(), json!(max_tokens));
    if include_temperature {
        body.insert("temperature".to_string(), json!(temperature));
    }
    Value::Object(body)
}

async fn send_request(
    client: &reqwest::Client,
    url: &str,
    api_key: Option<&str>,
    body: &Value,
) -> Result<reqwest::Response> {
    let mut req = client.post(url).json(body);
    if let Some(key) = api_key {
        req = req.bearer_auth(key);
    }
    req.send().await.with_context(|| "Failed to send request")
}

fn is_temperature_unsupported(text: &str) -> bool {
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        if value
            .get("error")
            .and_then(|e| e.get("param"))
            .and_then(|p| p.as_str())
            == Some("temperature")
        {
            return true;
        }
        if let Some(message) = value
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
        {
            let msg = message.to_lowercase();
            if msg.contains("temperature") && msg.contains("unsupported") {
                return true;
            }
        }
    }
    let msg = text.to_lowercase();
    msg.contains("temperature") && msg.contains("unsupported")
}

fn estimate_tokens(text: &str) -> usize {
    (text.len() / 4).max(1)
}
