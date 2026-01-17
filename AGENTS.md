# Repository Guidelines

## Project Structure & Module Organization
- `src/main.rs` is the binary entry point.
- Core modules live under `src/`: `commands/`, `flows/`, `tui/`, `llm/`, `state/`, `repo/`, and `tools/`.
- Release install script: `install.sh`.
- Cargo metadata: `Cargo.toml` and `Cargo.lock`.
- Build output is written to `target/` (do not commit).

## Build, Test, and Development Commands
- `cargo build` — compile the CLI in debug mode.
- `cargo run -- <args>` — run the TUI locally (use repo root as cwd).
- `cargo test` — run unit/integration tests (none are present yet).
- `./install.sh` — install the release binary to `~/.local/bin/sorocli`.

## Coding Style & Naming Conventions
- Rust 2021 edition; keep indentation at 4 spaces.
- Modules and files use `snake_case` (e.g., `state/config.rs`).
- Types use `CamelCase`, functions and variables use `snake_case`.
- Prefer small, focused modules; keep TUI, LLM, and repo logic separated.

## Testing Guidelines
- Use Rust’s built-in test framework (`#[test]`).
- Add unit tests near code with `#[cfg(test)] mod tests { ... }`.
- Add integration tests under `tests/` when behavior spans modules.
- Name tests by behavior, e.g., `loads_default_config_when_missing`.

## Commit & Pull Request Guidelines
- Git history has only an initial commit; no enforced convention yet.
- Use concise, imperative messages (e.g., “Add config loading”).
- PRs should include: a short summary, test commands run, and any user-facing changes. For TUI changes, include a brief before/after note.

## Security & Configuration Tips
- User configuration is stored in `~/.config/sorocli/config.toml` on Linux (macOS: `~/Library/Application Support/sorocli/config.toml`).
- API keys live in that config; never commit secrets.
- The config file is written with restrictive permissions (0600 on Unix).
