use zeroize::Zeroizing;

use crate::PlatformError;

const SERVICE_NAME: &str = "SideQuest.GameCompanion";
const GEMINI_USER: &str = "gemini-api-key";

/// Reads the Gemini API key from the OS credential vault, returning `None` if unset.
pub fn load_gemini_api_key() -> Result<Option<Zeroizing<String>>, PlatformError> {
    #[cfg(windows)]
    {
        let entry = ::keyring::Entry::new(SERVICE_NAME, GEMINI_USER)
            .map_err(|e| PlatformError::Keyring(e.to_string()))?;
        match entry.get_password() {
            Ok(secret) => {
                if secret.trim().is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(Zeroizing::new(secret)))
                }
            }
            Err(::keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(PlatformError::Keyring(e.to_string())),
        }
    }
    #[cfg(not(windows))]
    {
        Ok(None)
    }
}

/// Saves or updates the Gemini API key in the OS credential vault.
pub fn save_gemini_api_key(key: &str) -> Result<(), PlatformError> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return delete_gemini_api_key();
    }

    #[cfg(windows)]
    {
        let entry = ::keyring::Entry::new(SERVICE_NAME, GEMINI_USER)
            .map_err(|e| PlatformError::Keyring(e.to_string()))?;
        entry
            .set_password(trimmed)
            .map_err(|e| PlatformError::Keyring(e.to_string()))
    }
    #[cfg(not(windows))]
    {
        let _ = trimmed;
        Err(PlatformError::Keyring(
            "OS keyring is only enabled on Windows targets".into(),
        ))
    }
}

/// Removes the stored Gemini API key from the OS credential vault.
pub fn delete_gemini_api_key() -> Result<(), PlatformError> {
    #[cfg(windows)]
    {
        let entry = ::keyring::Entry::new(SERVICE_NAME, GEMINI_USER)
            .map_err(|e| PlatformError::Keyring(e.to_string()))?;
        match entry.delete_credential() {
            Ok(()) | Err(::keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(PlatformError::Keyring(e.to_string())),
        }
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}
