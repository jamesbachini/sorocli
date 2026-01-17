use anyhow::Result;
use crossterm::event::{Event, EventStream, KeyCode, KeyEvent, KeyModifiers};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::execute;
use futures_util::StreamExt;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use ratatui::Terminal;
use tokio::sync::mpsc;
use tokio::time::{interval, Duration};
use std::path::PathBuf;

use crate::commands::{parse_command, SlashCommand};
use crate::flows::{edit_flow, new_flow, security};
use crate::git;
use crate::repo::detect_contracts;
use crate::state::config::{save_config, Config, ProviderKind};
use crate::state::usage::{save_usage, UsageStats, UsageStore};
use crate::state::{PendingApproval, SessionState};
use crate::tools::{ToolEvent, ToolKind};

pub mod events;
use events::AppEvent;

#[derive(Debug, Clone)]
struct ChatMessage {
    role: String,
    content: String,
}

struct App<'a> {
    session: &'a mut SessionState,
    config: &'a mut Config,
    usage_store: UsageStore,
    usage_session: UsageStats,
    input: String,
    messages: Vec<ChatMessage>,
    tool_log: Vec<String>,
    current_assistant: Option<usize>,
    app_tx: mpsc::Sender<AppEvent>,
    request_start: Option<std::time::Instant>,
    input_mode: InputMode,
    cursor_visible: bool,
    cursor_last_toggle: std::time::Instant,
}

#[derive(Debug, Clone)]
struct ModelOption {
    label: String,
    provider: Option<ProviderKind>,
    model: Option<String>,
    base_url: Option<String>,
    kind: ModelOptionKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelOptionKind {
    Preset,
    AddCustom,
}

#[derive(Debug, Clone)]
struct ModelDraft {
    provider: Option<ProviderKind>,
    model: Option<String>,
    key: Option<String>,
    base_url: Option<String>,
}

impl Default for ModelDraft {
    fn default() -> Self {
        Self {
            provider: None,
            model: None,
            key: None,
            base_url: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelAddStep {
    Provider,
    Model,
    Key,
    BaseUrl,
}

#[derive(Debug, Clone)]
enum InputMode {
    Normal,
    ModelMenu { items: Vec<ModelOption>, selected: usize },
    ModelAdd { step: ModelAddStep, draft: ModelDraft },
}

pub async fn run(session: &mut SessionState, cfg: &mut Config, usage: UsageStore) -> Result<()> {
    enable_raw_mode()?;
    let mut stdout = std::io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let (tx, mut rx) = mpsc::channel::<AppEvent>(256);

    let mut app = App {
        session,
        config: cfg,
        usage_store: usage,
        usage_session: UsageStats::default(),
        input: String::new(),
        messages: Vec::new(),
        tool_log: Vec::new(),
        current_assistant: None,
        app_tx: tx.clone(),
        request_start: None,
        input_mode: InputMode::Normal,
        cursor_visible: true,
        cursor_last_toggle: std::time::Instant::now(),
    };

    app.refresh_repo_summary();
    app.push_status("Welcome to sorocli. Try /help or /model to get started.".to_string());

    let mut reader = EventStream::new();
    let mut tick = interval(Duration::from_millis(200));

    loop {
        terminal.draw(|f| draw_ui(f, &app))?;

        tokio::select! {
            Some(ev) = reader.next() => {
                if let Ok(Event::Key(key)) = ev {
                    if handle_key_event(&mut app, key).await? {
                        break;
                    }
                }
            }
            Some(app_event) = rx.recv() => {
                handle_app_event(&mut app, app_event).await?;
            }
            _ = tick.tick() => {
                app.tick_cursor();
            }
        }
    }

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    Ok(())
}

async fn handle_key_event(app: &mut App<'_>, key: KeyEvent) -> Result<bool> {
    if handle_input_mode_key(app, key).await? {
        return Ok(false);
    }
    let mut input_changed = false;
    match (key.code, key.modifiers) {
        (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
            return Ok(true);
        }
        (KeyCode::Char(ch), _) => {
            app.input.push(ch);
            input_changed = true;
        }
        (KeyCode::Backspace, _) => {
            app.input.pop();
            input_changed = true;
        }
        (KeyCode::Enter, _) => {
            let input = app.input.trim().to_string();
            app.input.clear();
            input_changed = true;
            if input.is_empty() {
                return Ok(false);
            }
            if let Some(cmd) = parse_command(&input) {
                if handle_command(app, cmd).await? {
                    return Ok(true);
                }
            } else {
                handle_prompt(app, input).await?;
            }
        }
        _ => {}
    }
    if input_changed {
        app.reset_cursor_blink();
    }
    Ok(false)
}

async fn handle_command(app: &mut App<'_>, cmd: SlashCommand) -> Result<bool> {
    match cmd {
        SlashCommand::Help => {
            app.push_status(help_text());
        }
        SlashCommand::Init => {
            ensure_agents(app.session.repo_path.clone())?;
            let prompt_hash = git::hash_prompt("/init");
            let _ = git::commit_all(
                &app.session.repo_path,
                "sorocli: init agents",
                &app.session.provider_label,
                &prompt_hash,
            )?;
            app.push_status("AGENTS.md ensured.".to_string());
        }
        SlashCommand::New(name) => {
            app.session.pending_new = true;
            app.session.new_contract_name = name;
            let label = app
                .session
                .new_contract_name
                .clone()
                .unwrap_or_else(|| "contract".to_string());
            app.push_status(format!(
                "New contract flow armed for '{}'. Describe requirements in your next message.",
                label
            ));
        }
        SlashCommand::Model(args) => {
            if args.provider.is_none() && args.model.is_none() && args.key.is_none() && args.base_url.is_none() {
                let items = model_menu_items();
                app.input_mode = InputMode::ModelMenu { items, selected: 0 };
                app.input.clear();
            } else {
                if let Some(provider) = args.provider {
                    app.config.provider = match provider.as_str() {
                        "openai" => ProviderKind::OpenAI,
                        "anthropic" => ProviderKind::Anthropic,
                        "openai-compat" => ProviderKind::OpenAICompat,
                        "ollama" => ProviderKind::Ollama,
                        _ => app.config.provider.clone(),
                    };
                }
                if let Some(model) = args.model {
                    app.config.model = Some(model);
                }
                if let Some(key) = args.key {
                    match app.config.provider {
                        ProviderKind::Anthropic => app.config.anthropic_key = Some(key),
                        _ => app.config.openai_key = Some(key),
                    }
                }
                if let Some(base) = args.base_url {
                    match app.config.provider {
                        ProviderKind::Ollama => app.config.ollama_base_url = Some(base),
                        _ => app.config.openai_base_url = Some(base),
                    }
                }
                save_config(app.config)?;
                app.session.provider_label = format!("{:?}:{}", app.config.provider, app.config.model.clone().unwrap_or_default());
                app.push_status("Model configuration updated.".to_string());
            }
        }
        SlashCommand::Status => {
            app.push_status(app.status_text());
        }
        SlashCommand::Undo => {
            git::undo_last(&app.session.repo_path)?;
            app.push_status("Reverted last commit.".to_string());
        }
        SlashCommand::Diff => {
            let diff = git::git_diff(&app.session.repo_path).unwrap_or_default();
            app.push_status(if diff.is_empty() { "No changes.".to_string() } else { diff });
        }
        SlashCommand::Apply => {
            apply_pending(app).await?;
        }
        SlashCommand::Yolo(on) => {
            app.session.yolo = on;
            app.config.yolo = Some(on);
            save_config(app.config)?;
            app.push_status(format!("yolo {}", if on { "on" } else { "off" }));
        }
        SlashCommand::Deploy(net) => {
            request_deploy(app, net).await?;
        }
        SlashCommand::Network(net) => {
            if let Some(n) = net {
                app.session.network = n.clone();
                app.config.network = Some(n.clone());
                save_config(app.config)?;
                app.push_status(format!("Network set to {}", n));
            } else {
                app.push_status(format!("Current network: {}", app.session.network));
            }
        }
        SlashCommand::Quit => {
            return Ok(true);
        }
        SlashCommand::Security => {
            run_security(app).await?;
        }
        SlashCommand::Test => {
            run_tool_command_checked(
                app,
                vec!["cargo".to_string(), "test".to_string()],
                ToolKind::CargoTest,
                "cargo test",
            )
            .await?;
        }
        SlashCommand::Build => {
            run_tool_command_checked(
                app,
                vec![
                    "stellar".to_string(),
                    "contract".to_string(),
                    "build".to_string(),
                ],
                ToolKind::StellarBuild,
                "stellar contract build",
            )
            .await?;
        }
    }
    Ok(false)
}

async fn handle_prompt(app: &mut App<'_>, prompt: String) -> Result<()> {
    app.messages.push(ChatMessage {
        role: "user".to_string(),
        content: prompt.clone(),
    });
    app.messages.push(ChatMessage {
        role: "assistant".to_string(),
        content: String::new(),
    });
    app.current_assistant = Some(app.messages.len() - 1);

    app.usage_session.requests += 1;
    app.usage_store.lifetime.requests += 1;
    save_usage(&app.usage_store)?;
    app.request_start = Some(std::time::Instant::now());

    let repo = app.session.repo_path.clone();
    let cfg = app.config.clone();
    let tx = app.app_tx.clone();
    let yolo = app.session.yolo;
    let provider_label = app.session.provider_label.clone();
    let pending_new = app.session.pending_new;
    let contract_name = if pending_new {
        app.session.pending_new = false;
        app.session
            .new_contract_name
            .take()
            .unwrap_or_else(|| "contract".to_string())
    } else {
        String::new()
    };

    tokio::spawn(async move {
        let pending = if pending_new {
            new_flow::run_new_flow(&repo, &contract_name, prompt, &cfg, tx.clone(), yolo, &provider_label).await
        } else {
            edit_flow::run_edit_flow(&repo, prompt, &cfg, tx.clone(), yolo, &provider_label).await
        };
        match pending {
            Ok(Some(approval)) => {
                let _ = tx.send(AppEvent::ApprovalRequested(approval)).await;
            }
            Ok(None) => {
                let _ = tx.send(AppEvent::FlowDone("Flow complete".to_string())).await;
            }
            Err(err) => {
                let _ = tx.send(AppEvent::Error(err.to_string())).await;
                let _ = tx.send(AppEvent::FlowDone("Flow finished with errors.".to_string())).await;
            }
        }
    });

    Ok(())
}

async fn handle_app_event(app: &mut App<'_>, event: AppEvent) -> Result<()> {
    match event {
        AppEvent::Llm(llm_event) => {
            match llm_event {
                crate::llm::LlmEvent::Delta(delta) => {
                    if let Some(idx) = app.current_assistant {
                        app.messages[idx].content.push_str(&delta);
                    }
                }
                crate::llm::LlmEvent::Done(usage) => {
                    if let Some(start) = app.request_start.take() {
                        let elapsed = start.elapsed().as_millis() as u64;
                        app.usage_session.total_time_ms += elapsed;
                        app.usage_store.lifetime.total_time_ms += elapsed;
                    }
                    app.usage_session.tokens_in += usage.tokens_in;
                    app.usage_session.tokens_out += usage.tokens_out;
                    app.usage_store.lifetime.tokens_in += usage.tokens_in;
                    app.usage_store.lifetime.tokens_out += usage.tokens_out;
                    save_usage(&app.usage_store)?;
                    app.current_assistant = None;
                }
                crate::llm::LlmEvent::Error(msg) => {
                    if let Some(start) = app.request_start.take() {
                        let elapsed = start.elapsed().as_millis() as u64;
                        app.usage_session.total_time_ms += elapsed;
                        app.usage_store.lifetime.total_time_ms += elapsed;
                    }
                    app.push_status(format!("LLM error: {}", msg));
                }
            }
        }
        AppEvent::Tool(event) => match event {
            ToolEvent::Output { line, is_err } => {
                let prefix = if is_err { "stderr" } else { "stdout" };
                app.tool_log.push(format!("{}: {}", prefix, line));
                if app.tool_log.len() > 6 {
                    app.tool_log.remove(0);
                }
            }
            ToolEvent::Done { result } => {
                app.session.last_tool_result = Some(result);
                app.usage_session.tool_runs += 1;
                app.usage_store.lifetime.tool_runs += 1;
                save_usage(&app.usage_store)?;
            }
        },
        AppEvent::Status(msg) => app.push_status(msg),
        AppEvent::Error(msg) => app.push_status(format!("Error: {}", msg)),
        AppEvent::ApprovalRequested(approval) => {
            app.session.pending_approval = Some(approval.clone());
            app.push_status(format!("Approval required: {} (use /apply)", approval.description));
        }
        AppEvent::FlowDone(msg) => {
            app.refresh_repo_summary();
            app.push_status(msg);
        }
    }
    Ok(())
}

fn draw_ui(f: &mut ratatui::Frame, app: &App<'_>) {
    let layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints(
            [
                Constraint::Length(5),
                Constraint::Min(3),
                Constraint::Length(3),
                Constraint::Length(1),
            ]
            .as_ref(),
        )
        .split(f.area());

    let header = Paragraph::new(header_text(app, f.area().width))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::DarkGray)),
        )
        .style(Style::default().fg(Color::Gray))
        .alignment(ratatui::layout::Alignment::Left);
    f.render_widget(header, layout[0]);

    let chat_lines = if let Some(menu) = build_menu_overlay(app) {
        let mut merged = menu;
        merged.push(Line::from(""));
        merged.extend(build_chat_lines(&app.messages, app));
        merged
    } else {
        build_chat_lines(&app.messages, app)
    };
    let chat = Paragraph::new(Text::from(chat_lines))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::DarkGray)),
        )
        .wrap(Wrap { trim: true });
    f.render_widget(chat, layout[1]);

    let input_style = Style::default().fg(Color::White).bg(Color::DarkGray);
    let cursor_span = if app.input_active() && app.cursor_visible {
        Span::styled("|", input_style)
    } else {
        Span::styled(" ", input_style)
    };
    let input_line = Line::from(vec![
        Span::styled("> ", input_style),
        Span::styled(app.input.as_str(), input_style),
        cursor_span,
    ]);
    let input = Paragraph::new(Text::from(input_line))
        .style(input_style)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(app.input_title())
                .border_style(Style::default().fg(Color::DarkGray))
                .style(Style::default().bg(Color::DarkGray)),
        );
    f.render_widget(input, layout[2]);

    let footer = Paragraph::new(footer_text(app))
        .style(Style::default().fg(Color::Gray))
        .alignment(ratatui::layout::Alignment::Left);
    f.render_widget(footer, layout[3]);
}

fn build_chat_lines(messages: &[ChatMessage], app: &App<'_>) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let assistant_name = assistant_label(app);
    for msg in messages {
        let (role_style, role_label) = match msg.role.as_str() {
            "user" => (Style::default().fg(Color::Cyan), "You"),
            "assistant" => (Style::default().fg(Color::Green), assistant_name),
            "system" => (Style::default().fg(Color::DarkGray), "*"),
            other => (Style::default().fg(Color::Yellow), other),
        };

        if msg.role == "system" {
            let mut any = false;
            for (idx, line) in msg.content.lines().enumerate() {
                any = true;
                let prefix = if idx == 0 { "* " } else { "  " };
                lines.push(Line::from(Span::styled(
                    format!("{}{}", prefix, line),
                    role_style,
                )));
            }
            if !any {
                lines.push(Line::from(Span::styled("*", role_style)));
            }
            lines.push(Line::from(""));
            continue;
        }

        lines.push(Line::from(Span::styled(role_label.to_string(), role_style)));
        if msg.content.is_empty() && msg.role == "assistant" && app.current_assistant.is_some() {
            lines.push(Line::from(Span::styled("...", Style::default().fg(Color::DarkGray))));
        } else {
            for line in msg.content.lines() {
                lines.push(Line::from(Span::raw(line.to_string())));
            }
        }
        lines.push(Line::from(""));
    }
    lines
}

fn header_text(app: &App<'_>, width: u16) -> Text<'static> {
    let model = app
        .config
        .model
        .clone()
        .unwrap_or_else(|| "unknown".to_string());
    let provider = match app.config.provider {
        ProviderKind::OpenAI => "OpenAI",
        ProviderKind::Anthropic => "Anthropic",
        ProviderKind::OpenAICompat => "OpenAI-Compat",
        ProviderKind::Ollama => "Ollama",
    };
    let approvals = if app.session.yolo { "auto" } else { "manual" };
    let mut status_bits = Vec::new();
    if app.current_assistant.is_some() {
        status_bits.push("thinking");
    }
    if app.session.pending_approval.is_some() {
        status_bits.push("approval needed");
    }
    let status = if status_bits.is_empty() {
        String::new()
    } else {
        format!(" | {}", status_bits.join(" | "))
    };

    let line1 = format!(">_ sorocli{}", status);
    let line2 = format!("model: {} ({})   approvals: {}", model, provider, approvals);
    let line3 = format!("directory: {}   net: {}", app.session.repo_path.display(), app.session.network);

    let max = width.saturating_sub(4) as usize;
    Text::from(vec![
        Line::from(truncate_line(&line1, max)),
        Line::from(truncate_line(&line2, max)),
        Line::from(truncate_line(&line3, max)),
    ])
}

fn assistant_label(app: &App<'_>) -> &'static str {
    match app.config.provider {
        ProviderKind::OpenAI => "Codex",
        ProviderKind::Anthropic => "Claude",
        ProviderKind::OpenAICompat => "Assistant",
        ProviderKind::Ollama => "Assistant",
    }
}

fn truncate_line(line: &str, max: usize) -> String {
    if line.len() <= max {
        return line.to_string();
    }
    if max <= 3 {
        return ".".repeat(max);
    }
    let mut trimmed = line.chars().take(max - 3).collect::<String>();
    trimmed.push_str("...");
    trimmed
}

fn footer_text(app: &App<'_>) -> Text<'static> {
    let hint = if app.session.pending_approval.is_some() {
        "Enter to send  |  /apply to approve  |  /model  |  /help"
    } else {
        "Enter to send  |  /model  |  /help  |  /quit"
    };
    Text::from(Line::from(hint))
}


fn model_menu_items() -> Vec<ModelOption> {
    vec![
        ModelOption {
            label: "OpenAI • gpt-5.2-codex".to_string(),
            provider: Some(ProviderKind::OpenAI),
            model: Some("gpt-5.2-codex".to_string()),
            base_url: None,
            kind: ModelOptionKind::Preset,
        },
        ModelOption {
            label: "OpenAI • gpt-5.1-codex-max".to_string(),
            provider: Some(ProviderKind::OpenAI),
            model: Some("gpt-5.1-codex-max".to_string()),
            base_url: None,
            kind: ModelOptionKind::Preset,
        },
        ModelOption {
            label: "OpenAI • gpt-5.1-codex-mini".to_string(),
            provider: Some(ProviderKind::OpenAI),
            model: Some("gpt-5.1-codex-mini".to_string()),
            base_url: None,
            kind: ModelOptionKind::Preset,
        },
        ModelOption {
            label: "Anthropic • claude-opus-4.1".to_string(),
            provider: Some(ProviderKind::Anthropic),
            model: Some("claude-opus-4-1-20250805".to_string()),
            base_url: None,
            kind: ModelOptionKind::Preset,
        },
        ModelOption {
            label: "Anthropic • claude-sonnet-4".to_string(),
            provider: Some(ProviderKind::Anthropic),
            model: Some("claude-sonnet-4-20250514".to_string()),
            base_url: None,
            kind: ModelOptionKind::Preset,
        },
        ModelOption {
            label: "OpenAI-Compat • custom".to_string(),
            provider: Some(ProviderKind::OpenAICompat),
            model: None,
            base_url: None,
            kind: ModelOptionKind::Preset,
        },
        ModelOption {
            label: "Ollama • llama3:8b".to_string(),
            provider: Some(ProviderKind::Ollama),
            model: Some("llama3:8b".to_string()),
            base_url: Some("http://localhost:11434".to_string()),
            kind: ModelOptionKind::Preset,
        },
        ModelOption {
            label: "Ollama • codellama:7b".to_string(),
            provider: Some(ProviderKind::Ollama),
            model: Some("codellama:7b".to_string()),
            base_url: Some("http://localhost:11434".to_string()),
            kind: ModelOptionKind::Preset,
        },
        ModelOption {
            label: "Add custom...".to_string(),
            provider: None,
            model: None,
            base_url: None,
            kind: ModelOptionKind::AddCustom,
        },
    ]
}

fn model_menu_lines(items: &[ModelOption], selected: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    lines.push(Line::from(Span::styled(
        "Model Picker (↑/↓, Enter, Esc)",
        Style::default().fg(Color::LightCyan),
    )));
    for (idx, item) in items.iter().enumerate() {
        let prefix = if idx == selected { "▶ " } else { "  " };
        let style = if idx == selected {
            Style::default().fg(Color::Black).bg(Color::Green)
        } else {
            Style::default().fg(Color::White)
        };
        lines.push(Line::from(Span::styled(format!("{}{}", prefix, item.label), style)));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Tip: press Enter to select, or Esc to cancel.",
        Style::default().fg(Color::Gray),
    )));
    lines
}

fn model_add_lines(step: ModelAddStep, draft: &ModelDraft) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    lines.push(Line::from(Span::styled(
        "Custom Model Setup",
        Style::default().fg(Color::LightCyan),
    )));
    lines.push(Line::from(format!(
        "Provider: {}",
        draft
            .provider
            .as_ref()
            .map(|p| format!("{:?}", p))
            .unwrap_or_else(|| "unset".to_string())
    )));
    lines.push(Line::from(format!(
        "Model: {}",
        draft.model.clone().unwrap_or_else(|| "unset".to_string())
    )));
    lines.push(Line::from(format!(
        "Base URL: {}",
        draft.base_url.clone().unwrap_or_else(|| "unset".to_string())
    )));
    let step_label = match step {
        ModelAddStep::Provider => "Enter provider",
        ModelAddStep::Model => "Enter model name",
        ModelAddStep::Key => "Enter API key",
        ModelAddStep::BaseUrl => "Enter base URL (optional)",
    };
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(step_label, Style::default().fg(Color::Yellow))));
    lines
}

fn build_menu_overlay(app: &App<'_>) -> Option<Vec<Line<'static>>> {
    match &app.input_mode {
        InputMode::ModelMenu { items, selected } => Some(model_menu_lines(items, *selected)),
        InputMode::ModelAdd { step, draft } => Some(model_add_lines(*step, draft)),
        _ => None,
    }
}

async fn handle_input_mode_key(app: &mut App<'_>, key: KeyEvent) -> Result<bool> {
    let mut apply_draft: Option<ModelDraft> = None;
    let mut status_msg: Option<String> = None;
    let mut menu_choice: Option<ModelOption> = None;
    let mut handled = false;
    let mut input_changed = false;

    match &mut app.input_mode {
        InputMode::Normal => {}
        InputMode::ModelMenu { items, selected } => {
            match key.code {
                KeyCode::Up => {
                    if *selected > 0 {
                        *selected -= 1;
                    }
                }
                KeyCode::Down => {
                    if *selected + 1 < items.len() {
                        *selected += 1;
                    }
                }
                KeyCode::Esc => {
                    app.input_mode = InputMode::Normal;
                }
                KeyCode::Enter => {
                    menu_choice = items.get(*selected).cloned();
                }
                _ => {}
            }
            handled = true;
        }
        InputMode::ModelAdd { step, draft } => {
            match key.code {
                KeyCode::Esc => {
                    app.input_mode = InputMode::Normal;
                    app.input.clear();
                    input_changed = true;
                }
                KeyCode::Enter => {
                    let value = app.input.trim().to_string();
                    app.input.clear();
                    input_changed = true;
                    match step {
                        ModelAddStep::Provider => {
                            if let Some(provider) = parse_provider(&value) {
                                draft.provider = Some(provider);
                                *step = ModelAddStep::Model;
                            } else {
                                status_msg = Some("Unknown provider. Use openai|anthropic|openai-compat|ollama.".to_string());
                            }
                        }
                        ModelAddStep::Model => {
                            if value.is_empty() {
                                status_msg = Some("Model name required.".to_string());
                            } else {
                                draft.model = Some(value);
                                if needs_key(draft.provider.as_ref()) {
                                    *step = ModelAddStep::Key;
                                } else if needs_base_url(draft.provider.as_ref()) {
                                    *step = ModelAddStep::BaseUrl;
                                } else {
                                    apply_draft = Some(draft.clone());
                                }
                            }
                        }
                        ModelAddStep::Key => {
                            if !value.is_empty() {
                                draft.key = Some(value);
                            }
                            if needs_base_url(draft.provider.as_ref()) {
                                *step = ModelAddStep::BaseUrl;
                            } else {
                                apply_draft = Some(draft.clone());
                            }
                        }
                        ModelAddStep::BaseUrl => {
                            if !value.is_empty() {
                                draft.base_url = Some(value);
                            }
                            apply_draft = Some(draft.clone());
                        }
                    }
                }
                KeyCode::Backspace => {
                    app.input.pop();
                    input_changed = true;
                }
                KeyCode::Char(ch) => {
                    app.input.push(ch);
                    input_changed = true;
                }
                _ => {}
            }
            handled = true;
        }
    }
    if let Some(choice) = menu_choice {
        handle_model_choice(app, choice).await?;
    }
    if let Some(msg) = status_msg {
        app.push_status(msg);
    }
    if let Some(draft) = apply_draft {
        apply_model_draft(app, draft)?;
    }
    if input_changed {
        app.reset_cursor_blink();
    }
    Ok(handled)
}

async fn handle_model_choice(app: &mut App<'_>, choice: ModelOption) -> Result<()> {
    match choice.kind {
        ModelOptionKind::AddCustom => {
            app.input_mode = InputMode::ModelAdd {
                step: ModelAddStep::Provider,
                draft: ModelDraft::default(),
            };
            app.reset_cursor_blink();
        }
        ModelOptionKind::Preset => {
            let mut draft = ModelDraft::default();
            draft.provider = choice.provider;
            draft.model = choice.model;
            draft.base_url = choice.base_url;
            if needs_key(draft.provider.as_ref()) && missing_key(app, draft.provider.as_ref()) {
                app.input_mode = InputMode::ModelAdd {
                    step: ModelAddStep::Key,
                    draft,
                };
                app.reset_cursor_blink();
            } else if needs_base_url(draft.provider.as_ref()) && draft.base_url.is_none() {
                app.input_mode = InputMode::ModelAdd {
                    step: ModelAddStep::BaseUrl,
                    draft,
                };
                app.reset_cursor_blink();
            } else {
                apply_model_draft(app, draft)?;
            }
        }
    }
    Ok(())
}

fn apply_model_draft(app: &mut App<'_>, draft: ModelDraft) -> Result<()> {
    let provider = match draft.provider {
        Some(p) => p,
        None => {
            app.push_status("Provider missing.".to_string());
            return Ok(());
        }
    };
    let model = match draft.model {
        Some(m) => m,
        None => {
            app.push_status("Model missing.".to_string());
            return Ok(());
        }
    };

    app.config.provider = provider.clone();
    app.config.model = Some(model);

    if let Some(key) = draft.key {
        match provider {
            ProviderKind::Anthropic => app.config.anthropic_key = Some(key),
            ProviderKind::OpenAI | ProviderKind::OpenAICompat => app.config.openai_key = Some(key),
            ProviderKind::Ollama => {}
        }
    }

    if let Some(base) = draft.base_url {
        match provider {
            ProviderKind::Ollama => app.config.ollama_base_url = Some(base),
            ProviderKind::OpenAICompat => app.config.openai_base_url = Some(base),
            _ => {}
        }
    } else if provider == ProviderKind::Ollama && app.config.ollama_base_url.is_none() {
        app.config.ollama_base_url = Some("http://localhost:11434".to_string());
    }

    save_config(app.config)?;
    app.session.provider_label =
        format!("{:?}:{}", app.config.provider, app.config.model.clone().unwrap_or_default());
    app.push_status("Model configuration updated.".to_string());
    app.input_mode = InputMode::Normal;
    Ok(())
}

fn parse_provider(value: &str) -> Option<ProviderKind> {
    match value.trim().to_lowercase().as_str() {
        "openai" => Some(ProviderKind::OpenAI),
        "anthropic" => Some(ProviderKind::Anthropic),
        "openai-compat" => Some(ProviderKind::OpenAICompat),
        "ollama" => Some(ProviderKind::Ollama),
        _ => None,
    }
}

fn needs_key(provider: Option<&ProviderKind>) -> bool {
    matches!(provider, Some(ProviderKind::OpenAI) | Some(ProviderKind::Anthropic) | Some(ProviderKind::OpenAICompat))
}

fn needs_base_url(provider: Option<&ProviderKind>) -> bool {
    matches!(provider, Some(ProviderKind::OpenAICompat) | Some(ProviderKind::Ollama))
}

fn missing_key(app: &App<'_>, provider: Option<&ProviderKind>) -> bool {
    match provider {
        Some(ProviderKind::Anthropic) => app.config.anthropic_key.is_none(),
        Some(ProviderKind::OpenAI) | Some(ProviderKind::OpenAICompat) => app.config.openai_key.is_none(),
        _ => false,
    }
}

impl<'a> App<'a> {
    fn input_active(&self) -> bool {
        matches!(self.input_mode, InputMode::Normal | InputMode::ModelAdd { .. })
    }

    fn reset_cursor_blink(&mut self) {
        self.cursor_visible = true;
        self.cursor_last_toggle = std::time::Instant::now();
    }

    fn tick_cursor(&mut self) {
        if !self.input_active() {
            self.cursor_visible = false;
            self.cursor_last_toggle = std::time::Instant::now();
            return;
        }
        let now = std::time::Instant::now();
        if now.duration_since(self.cursor_last_toggle) >= Duration::from_millis(600) {
            self.cursor_visible = !self.cursor_visible;
            self.cursor_last_toggle = now;
        }
    }

    fn push_status(&mut self, msg: String) {
        self.messages.push(ChatMessage {
            role: "system".to_string(),
            content: msg,
        });
    }

    fn status_text(&self) -> String {
        let last_tool = self.session.last_tool_result.as_ref().map(|r| {
            let kind = match r.kind {
                ToolKind::CargoTest => "cargo test",
                ToolKind::StellarBuild => "stellar build",
                ToolKind::StellarDeploy => "stellar deploy",
                ToolKind::GitApply => "git apply",
            };
            format!("Last tool: {} (exit {})", kind, r.status)
        }).unwrap_or_else(|| "Last tool: none".to_string());
        format!(
            "Session requests: {}\nTokens in/out: {}/{}\nSession time: {} ms\nLifetime requests: {}\nLifetime tokens in/out: {}/{}\nLifetime time: {} ms\nTool runs: {}\n{}",
            self.usage_session.requests,
            self.usage_session.tokens_in,
            self.usage_session.tokens_out,
            self.usage_session.total_time_ms,
            self.usage_store.lifetime.requests,
            self.usage_store.lifetime.tokens_in,
            self.usage_store.lifetime.tokens_out,
            self.usage_store.lifetime.total_time_ms,
            self.usage_store.lifetime.tool_runs,
            last_tool,
        )
    }


    fn refresh_repo_summary(&mut self) {
        if let Ok(summary) = detect_contracts(&self.session.repo_path) {
            self.session.repo_summary = Some(summary);
        }
    }

    fn input_title(&self) -> String {
        match &self.input_mode {
            InputMode::Normal => "Message".to_string(),
            InputMode::ModelMenu { .. } => "Model Menu".to_string(),
            InputMode::ModelAdd { step, .. } => match step {
                ModelAddStep::Provider => "Model > Provider (openai|anthropic|openai-compat|ollama)".to_string(),
                ModelAddStep::Model => "Model > Name".to_string(),
                ModelAddStep::Key => "Model > API Key (leave blank to keep existing)".to_string(),
                ModelAddStep::BaseUrl => "Model > Base URL (optional)".to_string(),
            },
        }
    }
}

fn help_text() -> String {
    [
        "Commands:",
        "/help                     Show this help menu",
        "/init                     Create AGENTS.md if missing",
        "/new [name]                Start new contract flow (next message = requirements)",
        "/model                    Open model picker",
        "/model provider=<..> model=<..> key=<..> base_url=<..>  Set model/provider/keys",
        "/test                     Run cargo test",
        "/build                    Run stellar contract build",
        "/status                   Show session and usage stats",
        "/undo                     Undo last apply (if available)",
        "/diff                     Show pending changes",
        "/apply                    Apply pending approval",
        "/yolo on|off               Toggle auto-approve for risky actions",
        "/deploy <net>              Deploy to network (testnet/mainnet)",
        "/network [net]             Show or set network",
        "/security                 Run security review",
        "/quit                     Exit the app",
    ]
    .join("\n")
}

fn ensure_agents(repo: PathBuf) -> Result<()> {
    let path = repo.join("AGENTS.md");
    if path.exists() {
        return Ok(());
    }
    let content = "# AGENTS\n\n- Use soroban-sdk 23.2.1\n- Keep storage/auth invariants explicit\n- No secrets in repo\n- Run: cargo test; stellar contract build; stellar contract deploy --network testnet\n";
    std::fs::write(path, content)?;
    Ok(())
}

async fn request_deploy(app: &mut App<'_>, net: String) -> Result<()> {
    let net_lower = net.to_lowercase();
    let wasm_path = find_wasm_path(app);
    if net_lower == "mainnet" && !app.session.yolo {
        app.session.pending_approval = Some(PendingApproval {
            description: "Deploy to mainnet".to_string(),
            command: vec![
                "stellar".to_string(),
                "contract".to_string(),
                "deploy".to_string(),
                "--network".to_string(),
                "mainnet".to_string(),
                "--wasm".to_string(),
                wasm_path.clone(),
            ],
            diff: None,
        });
        app.push_status("Mainnet deploy requires approval. Use /apply.".to_string());
        return Ok(());
    }

    let cmd = vec![
        "stellar".to_string(),
        "contract".to_string(),
        "deploy".to_string(),
        "--network".to_string(),
        net_lower,
        "--wasm".to_string(),
        wasm_path,
    ];
    run_tool_command(app, cmd, ToolKind::StellarDeploy).await?;
    Ok(())
}

async fn apply_pending(app: &mut App<'_>) -> Result<()> {
    if let Some(pending) = app.session.pending_approval.clone() {
        if let Some(diff) = pending.diff {
            let tmp = app.session.repo_path.join(".sorocli_pending.patch");
            std::fs::write(&tmp, diff)?;
            let cmd = vec!["git".to_string(), "apply".to_string(), tmp.display().to_string()];
            run_tool_command(app, cmd, ToolKind::GitApply).await?;
            let _ = std::fs::remove_file(&tmp);
            let prompt_hash = git::hash_prompt("/apply");
            let _ = git::commit_all(
                &app.session.repo_path,
                "sorocli: apply approval",
                &app.session.provider_label,
                &prompt_hash,
            )?;
        } else {
            run_tool_command(app, pending.command.clone(), ToolKind::StellarDeploy).await?;
        }
        app.session.pending_approval = None;
        app.push_status("Approval applied.".to_string());
    } else {
        app.push_status("No pending approvals.".to_string());
    }
    Ok(())
}

async fn run_tool_command(app: &mut App<'_>, cmd: Vec<String>, kind: ToolKind) -> Result<()> {
    let (tool_tx, mut tool_rx) = mpsc::channel::<ToolEvent>(64);
    let tx = app.app_tx.clone();
    tokio::spawn(async move {
        while let Some(event) = tool_rx.recv().await {
            let _ = tx.send(AppEvent::Tool(event)).await;
        }
    });
    crate::tools::run_command(&cmd, &app.session.repo_path, kind, tool_tx).await?;
    Ok(())
}

async fn run_tool_command_checked(
    app: &mut App<'_>,
    cmd: Vec<String>,
    kind: ToolKind,
    label: &str,
) -> Result<()> {
    let (tool_tx, mut tool_rx) = mpsc::channel::<ToolEvent>(64);
    let tx = app.app_tx.clone();
    tokio::spawn(async move {
        while let Some(event) = tool_rx.recv().await {
            let _ = tx.send(AppEvent::Tool(event)).await;
        }
    });
    let result = crate::tools::run_command(&cmd, &app.session.repo_path, kind, tool_tx).await?;
    if result.status != 0 {
        let _ = app
            .app_tx
            .send(AppEvent::Error(format!("{} failed", label)))
            .await;
    } else {
        let _ = app
            .app_tx
            .send(AppEvent::Status(format!("{} complete", label)))
            .await;
    }
    Ok(())
}

async fn run_security(app: &mut App<'_>) -> Result<()> {
    let summary = detect_contracts(&app.session.repo_path)?;
    let context = crate::repo::context::build_context(&app.session.repo_path, &summary, false, 300_000)?;
    let security_out = security::run_security_review(app.config, context, app.app_tx.clone()).await?;
    std::fs::write(app.session.repo_path.join("SECURITY_REVIEW.md"), security_out.review())?;
    if let Some(diff) = security_out.diff() {
        if app.session.yolo {
            let tmp = app.session.repo_path.join(".sorocli_security.patch");
            std::fs::write(&tmp, diff)?;
            let cmd = vec!["git".to_string(), "apply".to_string(), tmp.display().to_string()];
            run_tool_command(app, cmd, ToolKind::GitApply).await?;
            let _ = std::fs::remove_file(&tmp);
        } else {
            app.session.pending_approval = Some(PendingApproval {
                description: "Apply security fixes".to_string(),
                command: vec!["__apply_diff__".to_string()],
                diff: Some(diff),
            });
        }
    }
    let prompt_hash = git::hash_prompt("/security");
    let _ = git::commit_all(
        &app.session.repo_path,
        "sorocli: security review",
        &app.session.provider_label,
        &prompt_hash,
    )?;
    Ok(())
}

fn find_wasm_path(app: &mut App<'_>) -> String {
    let summary = app.session.repo_summary.clone().or_else(|| detect_contracts(&app.session.repo_path).ok());
    if let Some(summary) = summary {
        if let Some(contract) = summary.contracts.first() {
            let wasm_name = contract.name.replace('-', "_");
            let wasm = contract
                .path
                .join("target")
                .join("wasm32-unknown-unknown")
                .join("release")
                .join(format!("{}.wasm", wasm_name));
            return wasm.display().to_string();
        }
    }
    "target/wasm32-unknown-unknown/release/contract.wasm".to_string()
}
