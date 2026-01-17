# sorocli

Rust TUI for building and editing Soroban smart contracts with streaming LLM output, repo-aware context, and `stellar-cli` integration.

## Install

One-liner (GitHub Releases):

```
curl -fsSL https://raw.githubusercontent.com/sorocli/sorocli/main/install.sh | sh
```

Binary installs to `~/.local/bin/sorocli`. The installer checks for `stellar` and tries to install it if missing.

## First run

1. Run `sorocli` in a repo.
2. Set your model:

```
/model provider=openai model=gpt-4o-mini key=sk-...
```

For Anthropic:

```
/model provider=anthropic model=claude-3-5-sonnet-20240620 key=...
```

For OpenAI-compatible or Ollama:

```
/model provider=openai-compat model=your-model base_url=https://your-endpoint key=...
/model provider=ollama model=llama3:8b base_url=http://localhost:11434
```

## Example flows

New workspace (guided):

```
/mode new my_contract
Build a simple escrow with refundable deposits.
```

Edit mode (quick tweaks):

```
/mode edit
Add a pause/unpause admin switch.
```

## Yolo mode

`--yolo` or `/yolo on` bypasses approvals. Mainnet deploys and security-fix patches are gated otherwise.

## Commands

```
/help
/init
/mode new|edit [name]
/model provider=<..> model=<..> key=<..> base_url=<..>
/status
/undo
/diff
/apply
/yolo on|off
/deploy testnet|mainnet|futurenet
/network [net]
/security
/quit
```
