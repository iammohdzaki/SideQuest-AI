pub mod keyring;
pub mod window;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("Keyring error: {0}")]
    Keyring(String),
    #[error("Window operation failed: {0}")]
    Window(String),
}

/// Keeps a process-wide named mutex alive so duplicate SideQuest instances don't conflict on hotkeys.
pub struct SingleInstanceGuard {
    #[cfg(windows)]
    handle: usize,
}

impl SingleInstanceGuard {
    /// Attempts to acquire the single-instance lock. Returns `None` if another instance is active.
    pub fn try_acquire() -> Option<Self> {
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
            use windows::Win32::System::Threading::CreateMutexW;
            use windows::core::w;

            // SAFETY: Named mutex creation with static wide string literal.
            unsafe {
                let Ok(handle) =
                    CreateMutexW(None, false, w!("Local\\SideQuest_GameCompanion_Lock"))
                else {
                    return Some(Self { handle: 0 });
                };
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = windows::Win32::Foundation::CloseHandle(handle);
                    return None;
                }
                Some(Self {
                    handle: handle.0 as usize,
                })
            }
        }
        #[cfg(not(windows))]
        {
            Some(Self {})
        }
    }
}

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if self.handle != 0 {
            use std::ffi::c_void;
            use windows::Win32::Foundation::{CloseHandle, HWND};
            // SAFETY: `self.handle` came from `CreateMutexW` and is closed once on drop.
            unsafe {
                let handle = windows::Win32::Foundation::HANDLE(self.handle as *mut c_void);
                let _ = HWND(std::ptr::null_mut());
                let _ = CloseHandle(handle);
            }
        }
    }
}
