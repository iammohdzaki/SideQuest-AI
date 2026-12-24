# Changelog

All notable changes to **SideQuest** are documented in this file.

## [0.1.0-beta] (`v0.1-beta`) - 2026-12-25

### Added
- Pure-Rust `eframe` / `egui` translucent always-on-top game companion overlay (`~23 MB` standalone binary).
- Global hotkeys (`Alt+G` toggle, `Alt+Shift+Q` capture & ask) with automatic fallback and 1-click presets.
- Windows Graphics Capture single-frame screenshot attachment with in-overlay thumbnail preview.
- Gemini BYOK integration with live SSE streaming, Windows Credential Manager storage, and automatic model discovery (`gemini-3.5-flash-lite` Free Tier default).
- Live **Fandom / Wiki.gg / official MediaWiki** grounding (`companion-wiki`) with clickable source pills and optional Paid Tier Google Search grounding.
- **Hints-First** progressive spoiler protection (*Another Hint* -> *Full Answer*) and **Translate** quick action.
- Persistent local chat history (`chats.json`) with **New Chat**, **Saved Chats** switcher, and per-session delete.
- Native Phosphor vector icons (`egui-phosphor`) and embedded multi-resolution Windows `.ico` emblem.
