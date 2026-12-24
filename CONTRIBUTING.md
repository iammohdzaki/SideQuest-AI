# Contributing to SideQuest

Thank you for helping improve **SideQuest**!

## Prerequisites (Windows 10/11)

- **Rust** (stable MSVC toolchain via [rustup](https://rustup.rs/))
- **Visual Studio Build Tools 2022** with the **Desktop development with C++** workload (`VCTools`)

## Local Development

```powershell
# Format check
cargo fmt --all -- --check

# Strict lints
cargo clippy --workspace --all-targets -- -D warnings

# Run all unit tests
cargo test --workspace

# Run the overlay in debug or demo mode
cargo run -p sidequest
cargo run -p sidequest -- --demo-chat
```

## Workspace Structure

- `crates/companion-ai` — Provider abstraction (`AiProvider`) and Gemini SSE streaming client
- `crates/companion-capture` — On-demand Windows Graphics Capture + image downscaling
- `crates/companion-platform` — Windows Credential Manager (`keyring`), single-instance guard, Win32 focus/style management
- `crates/companion-wiki` — Live MediaWiki / Fandom / Wiki.gg lookup and keyword extraction
- `crates/companion-core` — Configuration (`settings.toml`), prompt builder, and persistent chat store (`chats.json`)
- `apps/overlay` — `eframe` / `egui` overlay binary (`sidequest`)

## Pull Request Checklist

1. Run `cargo fmt --all` and ensure `cargo clippy --workspace --all-targets -- -D warnings` passes cleanly.
2. Add unit tests for new parsing, prompt, wiki, or persistence logic.
3. Never commit API keys, personal config files, or unverified binaries.
4. Keep changes focused and preserve existing behavior.
