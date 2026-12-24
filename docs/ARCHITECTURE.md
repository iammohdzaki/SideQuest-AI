# SideQuest Architecture

SideQuest is a modular Cargo workspace designed for minimal memory/CPU overhead while gaming, zero DLL injection, and clean separation between platform logic and UI.

```mermaid
flowchart LR
    Tray["System Tray (tray-icon)"] --> Loop["eframe / winit Main Loop"]
    HK["Global Hotkey (global-hotkey)"] --> Loop
    Loop --> UI["egui HUD (Chat / History / Settings)"]
    UI --> Core["companion-core (Config, Prompts, ChatStore)"]
    Core --> Plat["companion-platform (Win32 HWND, Keyring, Mutex)"]
    Core --> Cap["companion-capture (Windows Graphics Capture)"]
    Core --> Wiki["companion-wiki (MediaWiki / Fandom / Wiki.gg)"]
    Core --> AI["companion-ai (AiProvider + Gemini SSE)"]
```

## Crate Responsibilities

| Crate | Purpose | Key Dependencies |
| :--- | :--- | :--- |
| `companion-ai` | Provider-agnostic `AiProvider` trait, Gemini SSE chunk parser, `list_models`, `google_search` grounding metadata | `reqwest` (`rustls`), `tokio`, `serde_json`, `zeroize` |
| `companion-capture` | On-demand single-frame window/monitor capture, bilinear downscaling (`<= 1280px`), JPEG & thumbnail encoding | `windows-capture`, `image` |
| `companion-platform` | Windows Credential Manager (`keyring 3.x`), `SingleInstanceGuard`, Win32 foreground game detection & focus restore, `WS_EX_TOOLWINDOW` styles | `windows`, `keyring`, `zeroize` |
| `companion-wiki` | Live MediaWiki search & plain-text extract retrieval across Fandom, Wiki.gg, and custom game wikis | `reqwest` (`rustls`, `query`), `serde` |
| `companion-core` | TOML settings (`settings.toml`), JSON chat persistence (`chats.json`), HUD & Hints-First prompt builder | `directories`, `toml`, `serde_json` |
| `apps/overlay` | `eframe 0.38` transparent always-on-top HUD, `egui-phosphor` icons, `egui_commonmark` Markdown viewer, embedded `.ico` | `eframe`, `egui_commonmark`, `egui-phosphor`, `tray-icon`, `global-hotkey` |

## Overlay Window & Focus Model

1. **Tool Window Styles:** SideQuest configures `WS_EX_TOOLWINDOW | WS_EX_TOPMOST` (and clears `WS_EX_APPWINDOW`) so it stays hidden from Alt-Tab and the taskbar.
2. **Focus Capture & Restore:** Right before showing, SideQuest reads `GetForegroundWindow()` to detect the active game title/executable and stores its `HWND`. Dismissing with `Esc` hides the overlay and restores focus back to that `HWND` (`SW_RESTORE` if minimized + `SetForegroundWindow`).
3. **No-Steal Peek Mode:** When enabled (`WS_EX_NOACTIVATE`), SideQuest opens via `SW_SHOWNOACTIVATE` so stubborn Borderless games with aggressive focus-loss minimization stay open while you click buttons and read guides.
4. **Zero-Idle Overhead:** When hidden to the tray, `egui` stops rendering frames; hotkey and tray callbacks wake the loop via `ctx.request_repaint()`.
