# SideQuest

[![CI](https://github.com/iammohdzaki/SideQuest-AI/actions/workflows/ci.yml/badge.svg)](https://github.com/iammohdzaki/SideQuest-AI/actions/workflows/ci.yml)
[![Release](https://img.shields.io/badge/release-v0.1--beta-38bdf8)](https://github.com/iammohdzaki/SideQuest-AI/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**A lean, pure-Rust AI game companion overlay for Windows.**

Summon a translucent HUD over your game with a global hotkey, ask anything about bosses, quests, items, or mechanics, optionally attach a single on-demand screenshot, ground answers in live Fandom / Wiki.gg / official game wikis, and dismiss right back into the game with `Esc`.

- **Pure Rust & Lightweight:** Single native `eframe`/`egui` binary (`~23 MB`) with zero Electron, zero WebView2 child processes, and near-zero idle overhead in the system tray.
- **Zero Game Injection:** Uses an external Win32 tool window (`WS_EX_TOOLWINDOW | WS_EX_TOPMOST`) and **Windows Graphics Capture**—never injects DLLs or touches game memory.
- **BYOK Gemini AI:** Bring your own Google Gemini API key, stored in **Windows Credential Manager** (`keyring`), with automatic model discovery (`gemini-3.5-flash-lite` Free Tier default).
- **Live Wiki Grounding:** Queries **Fandom**, **Wiki.gg**, and official MediaWiki sites live for 35+ popular games (plus custom wiki URLs) and surfaces clickable source links.
- **Hints-First Spoiler Protection:** Gives a gentle nudge first with **Another Hint** and **Full Answer** follow-up buttons.
- **Persistent Chat History:** Conversations are saved locally (`chats.json`) so you can create new chats or jump back into older game sessions anytime.

---

## Screenshots

| In-Game Chat & Wiki Sources | Saved Chat History | Settings & BYOK Keyring |
| :---: | :---: | :---: |
| ![SideQuest Chat Overlay](docs/screenshots/chat.png) | ![SideQuest Saved Chats](docs/screenshots/history.png) | ![SideQuest Settings](docs/screenshots/settings.png) |

---

## Quick Start

### 1. Download or Build
- **Prebuilt Release:** Download `SideQuest-win64.zip` from [GitHub Releases](https://github.com/iammohdzaki/SideQuest-AI/releases), extract it, and run `sidequest.exe`.
- **Build from Source:** See [Building from Source](#building-from-source) below.

### 2. Add Your Gemini API Key (Free Tier Supported)
1. SideQuest opens to **Settings** on first launch.
2. Create a free API key in [Google AI Studio](https://aistudio.google.com/).
3. Paste your key, click **Save Key** (saved to Windows Credential Manager), and click **Test Key**.
4. **Free Tier Tip:** Keep **`gemini-3.5-flash-lite`** selected and leave **Web (Google Search grounding)** **OFF**—Google Search grounding requires Paid Tier billing on Gemini 3+ models, whereas SideQuest's built-in **Wiki** grounding is 100% free.

### 3. Display Mode & Hotkeys
> **Important:** Set your game's display mode to **Borderless Windowed** or **Windowed**. Exclusive Fullscreen games are minimized by Windows whenever any external window activates. If a stubborn Borderless game minimizes when losing focus, enable **No-Steal Peek Mode** in Settings.

| Shortcut | Action |
| :--- | :--- |
| `Alt + G` | Show or hide the overlay (saves & restores game focus) |
| `Alt + Shift + Q` | Capture a screenshot of the active game window and open the overlay |
| `Esc` | Hide the overlay to the system tray and return to your game |
| `Enter` / `Shift + Enter` | Send message / insert new line |

*(Hotkeys are customizable in Settings and automatically fall back if another app owns a shortcut.)*

---

## Building from Source

### Prerequisites (Windows 10/11)
- [Rust](https://rustup.rs/) (stable MSVC toolchain)
- Visual Studio Build Tools 2022 (**Desktop development with C++** workload)

```powershell
# Clone and run
git clone https://github.com/iammohdzaki/SideQuest-AI.git
cd SideQuest-AI
cargo run --release -p sidequest
```

Preview the UI offline with sample data (does not read your API key or modify saved chats):
```powershell
cargo run -p sidequest -- --demo-chat
```

### Verification Commands
```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

---

## Documentation & Project Health
- [Architecture Overview](docs/ARCHITECTURE.md)
- [Contributing Guide](CONTRIBUTING.md)
- [Security Policy](SECURITY.md)
- [Changelog](CHANGELOG.md)
- [CI Workflow](.github/workflows/ci.yml) & [Release Workflow](.github/workflows/release.yml)

## License

Licensed under the [MIT License](LICENSE).
