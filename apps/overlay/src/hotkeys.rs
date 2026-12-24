use global_hotkey::hotkey::{Code, HotKey, Modifiers};

/// Parses a human-readable hotkey string such as `"Alt+G"` or `"Ctrl+Shift+G"`.
pub fn parse_hotkey(spec: &str) -> Result<HotKey, String> {
    let mut modifiers = Modifiers::empty();
    let mut key_code: Option<Code> = None;

    for token in spec
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        match token.to_ascii_lowercase().as_str() {
            "alt" | "option" => modifiers |= Modifiers::ALT,
            "ctrl" | "control" => modifiers |= Modifiers::CONTROL,
            "shift" => modifiers |= Modifiers::SHIFT,
            "super" | "win" | "meta" | "cmd" => modifiers |= Modifiers::META,
            other => {
                if key_code.is_some() {
                    return Err(format!("Multiple key codes specified in '{spec}'"));
                }
                key_code = Some(parse_key_code(other)?);
            }
        }
    }

    let code = key_code.ok_or_else(|| format!("Missing key code in '{spec}'"))?;
    let mods = if modifiers.is_empty() {
        None
    } else {
        Some(modifiers)
    };
    Ok(HotKey::new(mods, code))
}

fn parse_key_code(token: &str) -> Result<Code, String> {
    match token {
        "a" => Ok(Code::KeyA),
        "b" => Ok(Code::KeyB),
        "c" => Ok(Code::KeyC),
        "d" => Ok(Code::KeyD),
        "e" => Ok(Code::KeyE),
        "f" => Ok(Code::KeyF),
        "g" => Ok(Code::KeyG),
        "h" => Ok(Code::KeyH),
        "i" => Ok(Code::KeyI),
        "j" => Ok(Code::KeyJ),
        "k" => Ok(Code::KeyK),
        "l" => Ok(Code::KeyL),
        "m" => Ok(Code::KeyM),
        "n" => Ok(Code::KeyN),
        "o" => Ok(Code::KeyO),
        "p" => Ok(Code::KeyP),
        "q" => Ok(Code::KeyQ),
        "r" => Ok(Code::KeyR),
        "s" => Ok(Code::KeyS),
        "t" => Ok(Code::KeyT),
        "u" => Ok(Code::KeyU),
        "v" => Ok(Code::KeyV),
        "w" => Ok(Code::KeyW),
        "x" => Ok(Code::KeyX),
        "y" => Ok(Code::KeyY),
        "z" => Ok(Code::KeyZ),
        "0" | "digit0" => Ok(Code::Digit0),
        "1" | "digit1" => Ok(Code::Digit1),
        "2" | "digit2" => Ok(Code::Digit2),
        "3" | "digit3" => Ok(Code::Digit3),
        "4" | "digit4" => Ok(Code::Digit4),
        "5" | "digit5" => Ok(Code::Digit5),
        "6" | "digit6" => Ok(Code::Digit6),
        "7" | "digit7" => Ok(Code::Digit7),
        "8" | "digit8" => Ok(Code::Digit8),
        "9" | "digit9" => Ok(Code::Digit9),
        "space" => Ok(Code::Space),
        "tab" => Ok(Code::Tab),
        "f1" => Ok(Code::F1),
        "f2" => Ok(Code::F2),
        "f3" => Ok(Code::F3),
        "f4" => Ok(Code::F4),
        "f5" => Ok(Code::F5),
        "f6" => Ok(Code::F6),
        "f7" => Ok(Code::F7),
        "f8" => Ok(Code::F8),
        "f9" => Ok(Code::F9),
        "f10" => Ok(Code::F10),
        "f11" => Ok(Code::F11),
        "f12" => Ok(Code::F12),
        "`" | "backquote" | "tilde" => Ok(Code::Backquote),
        _ => Err(format!("Unsupported key '{token}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_hotkeys() {
        assert!(parse_hotkey("Alt+G").is_ok());
        assert!(parse_hotkey("Alt+Shift+G").is_ok());
        assert!(parse_hotkey("Ctrl+Space").is_ok());
        assert!(parse_hotkey("Alt+").is_err());
    }
}
