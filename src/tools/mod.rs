use anyhow::{Context, Result};
use std::path::Path;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::sync::Mutex;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum ToolKind {
    CargoTest,
    StellarBuild,
    StellarDeploy,
    GitApply,
}

#[derive(Debug, Clone)]
pub struct ToolResult {
    pub kind: ToolKind,
    pub status: i32,
    pub output: String,
}

#[derive(Debug, Clone)]
pub enum ToolEvent {
    Output { line: String, is_err: bool },
    Done { result: ToolResult },
}

pub async fn run_command(
    cmd: &[String],
    cwd: &Path,
    kind: ToolKind,
    tx: mpsc::Sender<ToolEvent>,
) -> Result<ToolResult> {
    let mut command = Command::new(&cmd[0]);
    if cmd.len() > 1 {
        command.args(&cmd[1..]);
    }
    command.current_dir(cwd);
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::piped());

    let mut child = command.spawn().with_context(|| format!("Failed to run {}", cmd.join(" ")))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let output = Arc::new(Mutex::new(String::new()));

    if let Some(out) = stdout {
        let mut reader = BufReader::new(out).lines();
        let tx_clone = tx.clone();
        let output_clone = output.clone();
        tokio::spawn(async move {
            while let Ok(Some(line)) = reader.next_line().await {
                let _ = tx_clone
                    .send(ToolEvent::Output {
                        line: line.clone(),
                        is_err: false,
                    })
                    .await;
                let mut out_buf = output_clone.lock().await;
                out_buf.push_str(&line);
                out_buf.push('\n');
            }
        });
    }

    if let Some(err) = stderr {
        let mut reader = BufReader::new(err).lines();
        let tx_clone = tx.clone();
        let output_clone = output.clone();
        tokio::spawn(async move {
            while let Ok(Some(line)) = reader.next_line().await {
                let _ = tx_clone
                    .send(ToolEvent::Output {
                        line: line.clone(),
                        is_err: true,
                    })
                    .await;
                let mut out_buf = output_clone.lock().await;
                out_buf.push_str(&line);
                out_buf.push('\n');
            }
        });
    }

    let status = child.wait().await?.code().unwrap_or(-1);
    let result = ToolResult {
        kind: kind.clone(),
        status,
        output: output.lock().await.clone(),
    };
    let _ = tx.send(ToolEvent::Done { result: result.clone() }).await;
    Ok(result)
}
