use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use companion_ai::{GroundingSource, Role};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::prompt::HintDepth;

const MAX_SAVED_SESSIONS: usize = 50;

#[derive(Debug, Error)]
pub enum ChatStoreError {
    #[error("Could not determine local data directory")]
    NoDataDir,
    #[error("Failed to read/write chat history: {0}")]
    Io(#[from] std::io::Error),
    #[error("Failed to parse/serialize chat history: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredMessage {
    pub role: Role,
    pub text: String,
    pub has_image: bool,
    pub hint_depth: HintDepth,
    #[serde(default)]
    pub sources: Vec<GroundingSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatSession {
    pub id: String,
    pub title: String,
    pub game_name: Option<String>,
    pub updated_at_unix: u64,
    pub messages: Vec<StoredMessage>,
}

impl ChatSession {
    pub fn new(game_name: Option<String>) -> Self {
        let now = unix_now_secs();
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        Self {
            id: format!("chat-{millis}"),
            title: "New Chat".to_string(),
            game_name,
            updated_at_unix: now,
            messages: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChatHistoryStore {
    pub sessions: Vec<ChatSession>,
}

impl ChatHistoryStore {
    pub fn store_path() -> Result<PathBuf, ChatStoreError> {
        let dirs =
            ProjectDirs::from("io", "SideQuest", "SideQuest").ok_or(ChatStoreError::NoDataDir)?;
        Ok(dirs.data_local_dir().join("chats.json"))
    }

    pub fn load_or_default() -> Self {
        Self::try_load().unwrap_or_default()
    }

    pub fn try_load() -> Result<Self, ChatStoreError> {
        let path = Self::store_path()?;
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        let mut store: Self = serde_json::from_str(&raw)?;
        store
            .sessions
            .sort_by_key(|a| std::cmp::Reverse(a.updated_at_unix));
        Ok(store)
    }

    pub fn save(&self) -> Result<(), ChatStoreError> {
        let path = Self::store_path()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let raw = serde_json::to_string_pretty(self)?;
        fs::write(path, raw)?;
        Ok(())
    }

    /// Inserts or updates a session, sets a readable title from the first user prompt,
    /// promotes it to the top, and caps total retained sessions.
    pub fn upsert_session(&mut self, mut session: ChatSession) {
        if session.messages.is_empty() {
            return;
        }
        if session.title == "New Chat" || session.title.trim().is_empty() {
            session.title = derive_session_title(&session.messages);
        }
        session.updated_at_unix = unix_now_secs();

        self.sessions.retain(|s| s.id != session.id);
        self.sessions.insert(0, session);
        if self.sessions.len() > MAX_SAVED_SESSIONS {
            self.sessions.truncate(MAX_SAVED_SESSIONS);
        }
    }

    pub fn delete_session(&mut self, id: &str) {
        self.sessions.retain(|s| s.id != id);
    }
}

pub fn derive_session_title(messages: &[StoredMessage]) -> String {
    let first_user = messages
        .iter()
        .find(|m| m.role == Role::User && !m.text.trim().is_empty())
        .map(|m| m.text.trim());

    match first_user {
        Some(text) => {
            let line = text.lines().next().unwrap_or(text).trim();
            let mut chars = line.chars();
            let head: String = chars.by_ref().take(48).collect();
            if chars.next().is_some() {
                format!("{head}…")
            } else {
                head
            }
        }
        None => "Game Session".to_string(),
    }
}

pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn format_relative_age(updated_at_unix: u64) -> String {
    let now = unix_now_secs();
    let diff = now.saturating_sub(updated_at_unix);
    if diff < 60 {
        "just now".to_string()
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86_400 {
        format!("{}h ago", diff / 3600)
    } else {
        format!("{}d ago", diff / 86_400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upserts_titles_and_caps_sessions() {
        let mut store = ChatHistoryStore::default();
        let mut s = ChatSession::new(Some("Elden Ring".into()));
        s.messages.push(StoredMessage {
            role: Role::User,
            text: "How do I reach the Haligtree secret area?".into(),
            has_image: false,
            hint_depth: HintDepth::FirstHint,
            sources: vec![],
        });
        store.upsert_session(s.clone());
        assert_eq!(store.sessions.len(), 1);
        assert_eq!(
            store.sessions[0].title,
            "How do I reach the Haligtree secret area?"
        );

        store.delete_session(&s.id);
        assert!(store.sessions.is_empty());
    }

    #[test]
    fn serializes_and_deserializes_store() {
        let mut store = ChatHistoryStore::default();
        let mut s = ChatSession::new(None);
        s.messages.push(StoredMessage {
            role: Role::User,
            text: "Hello".into(),
            has_image: true,
            hint_depth: HintDepth::Direct,
            sources: vec![GroundingSource {
                title: "Wiki".into(),
                uri: "https://example.com".into(),
            }],
        });
        store.upsert_session(s);
        let json = serde_json::to_string(&store).unwrap();
        let decoded: ChatHistoryStore = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.sessions.len(), 1);
        assert_eq!(decoded.sessions[0].messages[0].sources.len(), 1);
    }
}
