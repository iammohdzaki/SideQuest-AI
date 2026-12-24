# Security Policy

## Security & Privacy Model

SideQuest is designed as a **local-first, zero-telemetry** Bring-Your-Own-Key (BYOK) desktop utility:

- **API Key Storage:** Your Gemini API key is stored in **Windows Credential Manager** via the OS native keyring (`keyring`), never in plaintext configuration files (`settings.toml`) or chat logs (`chats.json`).
- **Authentication Headers:** Gemini requests pass your API key in the `x-goog-api-key` HTTP header rather than URL query parameters, preventing accidental leakage into logs.
- **No Game Injection:** SideQuest renders as an external Win32 tool window (`WS_EX_TOOLWINDOW | WS_EX_TOPMOST`) and captures frames on demand via **Windows Graphics Capture**. It never injects DLLs or reads/modifies game memory.
- **On-Demand Capture:** Screenshots are captured only when you explicitly trigger the capture hotkey or click the camera button, previewed in the UI before sending, and never uploaded automatically.

## Reporting a Vulnerability

If you discover a security issue (such as credential leakage, unsafe Win32 memory handling, or dependency vulnerabilities), please open a private security advisory on GitHub or contact the maintainers before disclosing publicly.
