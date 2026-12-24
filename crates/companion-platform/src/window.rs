use std::path::Path;

/// Snapshot of the foreground game/application window captured right before showing the overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameWindowTarget {
    pub hwnd: usize,
    pub title: String,
    pub process_name: Option<String>,
    pub friendly_game_name: Option<String>,
}

/// Derives a human-readable game title from a window title and/or executable name.
pub fn infer_game_name(title: &str, process_name: Option<&str>) -> Option<String> {
    let trimmed_title = title.trim();
    if !trimmed_title.is_empty() && !is_system_shell_title(trimmed_title) {
        return Some(trimmed_title.to_string());
    }

    let exe = process_name?.trim();
    if exe.is_empty() {
        return None;
    }

    let stem = Path::new(exe)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(exe);
    if is_ignored_process(stem) {
        return None;
    }

    Some(humanize_exe_stem(stem))
}

fn is_system_shell_title(title: &str) -> bool {
    matches!(
        title.to_ascii_lowercase().as_str(),
        "program manager" | "task switching" | "windows input experience" | "sidequest"
    )
}

fn is_ignored_process(stem: &str) -> bool {
    matches!(
        stem.to_ascii_lowercase().as_str(),
        "explorer" | "searchhost" | "shellexperiencehost" | "applicationframehost" | "sidequest"
    )
}

fn humanize_exe_stem(stem: &str) -> String {
    let replaced = stem.replace(['_', '-'], " ");
    let mut out = String::with_capacity(replaced.len() + 4);
    let mut prev_was_lower = false;

    for ch in replaced.chars() {
        if ch.is_uppercase() && prev_was_lower {
            out.push(' ');
        }
        out.push(ch);
        prev_was_lower = ch.is_lowercase();
    }

    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Captures metadata and handle for the currently focused OS window.
pub fn capture_foreground_target(exclude_hwnd: Option<usize>) -> Option<GameWindowTarget> {
    #[cfg(windows)]
    {
        win32::capture_foreground_target(exclude_hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = exclude_hwnd;
        None
    }
}

/// Restores OS keyboard/mouse focus back to the saved game window.
pub fn restore_focus(target: &GameWindowTarget) {
    #[cfg(windows)]
    {
        win32::restore_focus(target.hwnd);
    }
    #[cfg(not(windows))]
    {
        let _ = target;
    }
}

/// Applies native Win32 overlay styles (`WS_EX_TOOLWINDOW | WS_EX_TOPMOST`, optional `WS_EX_NOACTIVATE`).
pub fn apply_overlay_styles(hwnd: usize, no_activate: bool) {
    #[cfg(windows)]
    {
        win32::apply_overlay_styles(hwnd, no_activate);
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, no_activate);
    }
}

/// Shows and raises the overlay window cleanly without `SendInput` Alt hacks.
pub fn show_overlay_window(hwnd: usize, activate: bool) {
    #[cfg(windows)]
    {
        win32::show_overlay_window(hwnd, activate);
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, activate);
    }
}

/// Forces an HWND to become foreground and focused without attaching to another thread's queue.
pub fn focus_hwnd(hwnd: usize) {
    #[cfg(windows)]
    {
        win32::focus_window_clean(hwnd);
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
    }
}

/// Raises an HWND to the top of the topmost Z-order band without activating it.
pub fn raise_topmost(hwnd: usize) {
    #[cfg(windows)]
    {
        win32::raise_topmost(hwnd);
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
    }
}

/// Shows or hides a native window without destroying it.
pub fn set_window_visible(hwnd: usize, visible: bool) {
    #[cfg(windows)]
    {
        win32::set_window_visible(hwnd, visible);
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, visible);
    }
}

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;
    use std::path::Path;

    use windows::Win32::Foundation::{CloseHandle, HWND, MAX_PATH};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetForegroundWindow, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, HWND_TOPMOST, IsIconic, IsWindow, SW_HIDE, SW_RESTORE, SW_SHOW,
        SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_EX_APPWINDOW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };
    use windows::core::PWSTR;

    use super::{GameWindowTarget, infer_game_name};

    pub(super) fn capture_foreground_target(
        exclude_hwnd: Option<usize>,
    ) -> Option<GameWindowTarget> {
        // SAFETY: Win32 window inspection calls operate on the OS-provided foreground HWND.
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_invalid() {
                return None;
            }
            let hwnd_val = hwnd.0 as usize;
            if exclude_hwnd == Some(hwnd_val) {
                return None;
            }

            let title = read_window_title(hwnd);
            let process_name = read_process_name(hwnd);
            let friendly_game_name = infer_game_name(&title, process_name.as_deref());

            Some(GameWindowTarget {
                hwnd: hwnd_val,
                title,
                process_name,
                friendly_game_name,
            })
        }
    }

    pub(super) fn restore_focus(hwnd_val: usize) {
        if hwnd_val == 0 {
            return;
        }
        // SAFETY: Checks window validity before restoring/focusing without attaching to game threads.
        unsafe {
            let hwnd = HWND(hwnd_val as *mut c_void);
            if !IsWindow(Some(hwnd)).as_bool() {
                return;
            }
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }

    pub(super) fn apply_overlay_styles(hwnd_val: usize, no_activate: bool) {
        if hwnd_val == 0 {
            return;
        }
        // SAFETY: Validated HWND updated with tool-window and topmost extended styles.
        unsafe {
            let hwnd = HWND(hwnd_val as *mut c_void);
            if !IsWindow(Some(hwnd)).as_bool() {
                return;
            }
            let current = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let mut updated = (current & !(WS_EX_APPWINDOW.0 as isize))
                | (WS_EX_TOOLWINDOW.0 as isize)
                | (WS_EX_TOPMOST.0 as isize);

            if no_activate {
                updated |= WS_EX_NOACTIVATE.0 as isize;
            } else {
                updated &= !(WS_EX_NOACTIVATE.0 as isize);
            }

            if updated != current {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, updated);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }

    pub(super) fn show_overlay_window(hwnd_val: usize, activate: bool) {
        if hwnd_val == 0 {
            return;
        }
        // SAFETY: Shows and raises the overlay without synthesizing keyboard input.
        unsafe {
            let hwnd = HWND(hwnd_val as *mut c_void);
            if !IsWindow(Some(hwnd)).as_bool() {
                return;
            }
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            if activate {
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }

    pub(super) fn focus_window_clean(hwnd_val: usize) {
        if hwnd_val == 0 {
            return;
        }
        // SAFETY: Raises topmost and focuses the overlay cleanly without AttachThreadInput on game threads.
        unsafe {
            let hwnd = HWND(hwnd_val as *mut c_void);
            if !IsWindow(Some(hwnd)).as_bool() {
                return;
            }
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let _ = SetForegroundWindow(hwnd);
        }
    }

    pub(super) fn raise_topmost(hwnd_val: usize) {
        if hwnd_val == 0 {
            return;
        }
        // SAFETY: Moves window to topmost band without activating it.
        unsafe {
            let hwnd = HWND(hwnd_val as *mut c_void);
            if IsWindow(Some(hwnd)).as_bool() {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    pub(super) fn set_window_visible(hwnd_val: usize, visible: bool) {
        if hwnd_val == 0 {
            return;
        }
        // SAFETY: Validated HWND passed to ShowWindow.
        unsafe {
            let hwnd = HWND(hwnd_val as *mut c_void);
            if IsWindow(Some(hwnd)).as_bool() {
                let _ = ShowWindow(hwnd, if visible { SW_SHOW } else { SW_HIDE });
            }
        }
    }

    unsafe fn read_window_title(hwnd: HWND) -> String {
        unsafe {
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; (len as usize) + 1];
            let written = GetWindowTextW(hwnd, &mut buf);
            if written <= 0 {
                return String::new();
            }
            String::from_utf16_lossy(&buf[..written as usize])
        }
    }

    unsafe fn read_process_name(hwnd: HWND) -> Option<String> {
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 {
                return None;
            }
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = vec![0u16; MAX_PATH as usize];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut size,
            )
            .is_ok();
            let _ = CloseHandle(handle);

            if !ok || size == 0 {
                return None;
            }
            let full_path = String::from_utf16_lossy(&buf[..size as usize]);
            Path::new(&full_path)
                .file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_game_name_from_title_or_process() {
        assert_eq!(
            infer_game_name("ELDEN RING", Some("eldenring.exe")).as_deref(),
            Some("ELDEN RING")
        );
        assert_eq!(
            infer_game_name("Program Manager", Some("Cyberpunk2077.exe")).as_deref(),
            Some("Cyberpunk2077")
        );
        assert_eq!(
            infer_game_name("", Some("hollow_knight.exe")).as_deref(),
            Some("hollow knight")
        );
        assert_eq!(infer_game_name("", Some("explorer.exe")), None);
    }
}
