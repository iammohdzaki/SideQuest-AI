pub mod gemini;

use std::fmt;
use std::pin::Pin;

use futures_util::Stream;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

/// Supported image attachment passed alongside a user prompt.
#[derive(Clone, Serialize, Deserialize)]
pub struct ImageAttachment {
    pub mime_type: String,
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl fmt::Debug for ImageAttachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageAttachment")
            .field("mime_type", &self.mime_type)
            .field("byte_len", &self.bytes.len())
            .field("width", &self.width)
            .field("height", &self.height)
            .finish()
    }
}

/// Role in a chat conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    User,
    Model,
}

/// A single message in the conversation history.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    pub text: String,
    pub image: Option<ImageAttachment>,
}

/// Source link returned by web search grounding or wiki lookup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroundingSource {
    pub title: String,
    pub uri: String,
}

/// Request sent to an AI provider.
#[derive(Clone)]
pub struct ChatRequest {
    pub api_key: Zeroizing<String>,
    pub model: String,
    pub system_instruction: String,
    pub history: Vec<ChatMessage>,
    pub temperature: Option<f32>,
    pub max_output_tokens: Option<u32>,
    pub use_web_search: bool,
}

impl fmt::Debug for ChatRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatRequest")
            .field("api_key", &"[REDACTED]")
            .field("model", &self.model)
            .field("history_len", &self.history.len())
            .field("temperature", &self.temperature)
            .field("max_output_tokens", &self.max_output_tokens)
            .finish()
    }
}

/// Events emitted while streaming a response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamDelta {
    Text(String),
    Sources(Vec<GroundingSource>),
    Done,
}

/// Typed error categories for clean UI error messaging.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum AiError {
    #[error("Missing API key. Add your Gemini API key in Settings.")]
    MissingApiKey,
    #[error("Invalid or unauthorized Gemini API key.")]
    InvalidApiKey,
    #[error("Gemini quota exceeded: {0}")]
    QuotaExceeded(String),
    #[error("Rate limited by Gemini. Wait a moment and retry.")]
    RateLimited,
    #[error("Response blocked by model safety filters.")]
    SafetyBlocked,
    #[error("Network error: {0}")]
    Network(String),
    #[error("Provider returned HTTP {status}: {message}")]
    Api { status: u16, message: String },
    #[error("Failed to parse provider response: {0}")]
    Parse(String),
    #[error("Request cancelled.")]
    Cancelled,
}

pub type DeltaStream = Pin<Box<dyn Stream<Item = Result<StreamDelta, AiError>> + Send>>;

/// Provider-agnostic interface so additional LLM backends can be added cleanly.
pub trait AiProvider: Send + Sync {
    fn stream_chat(&self, req: ChatRequest, cancel: CancellationToken) -> DeltaStream;

    fn validate_key(
        &self,
        api_key: Zeroizing<String>,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<(), AiError>> + Send + '_>>;

    fn list_models(
        &self,
        api_key: Zeroizing<String>,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Vec<String>, AiError>> + Send + '_>>;
}
