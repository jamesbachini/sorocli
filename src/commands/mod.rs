#[derive(Debug, Clone)]
pub enum SlashCommand {
    Help,
    Init,
    New(Option<String>),
    Model(ModelArgs),
    Status,
    Undo,
    Diff,
    Apply,
    Yolo(bool),
    Deploy(String),
    Network(Option<String>),
    Quit,
    Security,
    Test,
    Build,
}

#[derive(Debug, Clone, Default)]
pub struct ModelArgs {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub key: Option<String>,
    pub base_url: Option<String>,
}

pub fn parse_command(input: &str) -> Option<SlashCommand> {
    if !input.trim_start().starts_with('/') {
        return None;
    }
    let parts: Vec<&str> = input.trim().split_whitespace().collect();
    let cmd = parts.get(0)?.trim_start_matches('/');
    match cmd {
        "help" => Some(SlashCommand::Help),
        "init" => Some(SlashCommand::Init),
        "new" => Some(SlashCommand::New(parts.get(1).map(|s| s.to_string()))),
        "model" => Some(SlashCommand::Model(parse_model_args(&parts[1..]))),
        "status" => Some(SlashCommand::Status),
        "undo" => Some(SlashCommand::Undo),
        "diff" => Some(SlashCommand::Diff),
        "apply" => Some(SlashCommand::Apply),
        "yolo" => {
            let on = parts.get(1).map(|s| s.eq_ignore_ascii_case("on")).unwrap_or(false);
            Some(SlashCommand::Yolo(on))
        }
        "deploy" => parts.get(1).map(|net| SlashCommand::Deploy(net.to_string())),
        "network" => Some(SlashCommand::Network(parts.get(1).map(|s| s.to_string()))),
        "quit" => Some(SlashCommand::Quit),
        "security" => Some(SlashCommand::Security),
        "test" => Some(SlashCommand::Test),
        "build" => Some(SlashCommand::Build),
        _ => None,
    }
}

fn parse_model_args(parts: &[&str]) -> ModelArgs {
    let mut args = ModelArgs::default();
    for part in parts {
        if let Some((k, v)) = part.split_once('=') {
            match k {
                "provider" => args.provider = Some(v.to_string()),
                "model" => args.model = Some(v.to_string()),
                "key" => args.key = Some(v.to_string()),
                "base_url" => args.base_url = Some(v.to_string()),
                _ => {}
            }
        }
    }
    args
}
