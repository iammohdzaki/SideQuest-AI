use std::pin::Pin;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures_util::{StreamExt, stream};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::{AiError, AiProvider, ChatRequest, DeltaStream, GroundingSource, Role, StreamDelta};

const GEMINI_API_BASE: &str = "https://generativelanguage.googleapis.com/v1beta";

#[derive(Clone)]
pub struct GeminiProvider {
    client: Client,
    base_url: String,
}

impl Default for GeminiProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl GeminiProvider {
    pub fn new() -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(90))
            .build()
            .expect("failed to build reqwest client");

        Self {
            client,
            base_url: GEMINI_API_BASE.to_string(),
        }
    }

    /// Creates a provider pointing to a custom base URL (useful for local tests).
    pub fn with_base_url(base_url: impl Into<String>) -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(90))
            .build()
            .expect("failed to build reqwest client");

        Self {
            client,
            base_url: base_url.into().trim_end_matches('/').to_string(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GenerateContentRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    system_instruction: Option<ContentPayload>,
    contents: Vec<ContentPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<ToolDeclaration>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    generation_config: Option<GenerationConfig>,
}

#[derive(Serialize)]
struct ToolDeclaration {
    google_search: serde_json::Value,
}

#[derive(Serialize)]
struct ContentPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<String>,
    parts: Vec<PartPayload>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum PartPayload {
    Text(String),
    InlineData {
        #[serde(rename = "mimeType")]
        mime_type: String,
        data: String,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GenerationConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_output_tokens: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SseResponse {
    candidates: Option<Vec<Candidate>>,
    error: Option<GeminiErrorBody>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    content: Option<ResponseContent>,
    finish_reason: Option<String>,
    grounding_metadata: Option<GroundingMetadata>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroundingMetadata {
    grounding_chunks: Option<Vec<GroundingChunk>>,
}

#[derive(Deserialize)]
struct GroundingChunk {
    web: Option<GroundingWeb>,
}

#[derive(Deserialize)]
struct GroundingWeb {
    uri: Option<String>,
    title: Option<String>,
}

#[derive(Deserialize)]
struct ResponseContent {
    parts: Option<Vec<ResponsePart>>,
}

#[derive(Deserialize)]
struct ResponsePart {
    text: Option<String>,
}

#[derive(Deserialize)]
struct GeminiErrorEnvelope {
    error: Option<GeminiErrorBody>,
}

#[derive(Deserialize)]
struct GeminiErrorBody {
    code: Option<u16>,
    message: Option<String>,
    status: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListModelsResponse {
    models: Option<Vec<ModelInfo>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModelInfo {
    name: String,
    supported_generation_methods: Option<Vec<String>>,
}

fn build_request_body(req: &ChatRequest) -> GenerateContentRequest {
    let system_instruction = if req.system_instruction.trim().is_empty() {
        None
    } else {
        Some(ContentPayload {
            role: None,
            parts: vec![PartPayload::Text(req.system_instruction.clone())],
        })
    };

    let contents = req
        .history
        .iter()
        .map(|msg| {
            let mut parts = Vec::new();
            if let Some(img) = &msg.image {
                parts.push(PartPayload::InlineData {
                    mime_type: img.mime_type.clone(),
                    data: BASE64.encode(&img.bytes),
                });
            }
            if !msg.text.is_empty() || parts.is_empty() {
                parts.push(PartPayload::Text(msg.text.clone()));
            }
            ContentPayload {
                role: Some(match msg.role {
                    Role::User => "user".to_string(),
                    Role::Model => "model".to_string(),
                }),
                parts,
            }
        })
        .collect();

    let generation_config = if req.temperature.is_some() || req.max_output_tokens.is_some() {
        Some(GenerationConfig {
            temperature: req.temperature,
            max_output_tokens: req.max_output_tokens,
        })
    } else {
        None
    };

    let tools = if req.use_web_search {
        Some(vec![ToolDeclaration {
            google_search: serde_json::json!({}),
        }])
    } else {
        None
    };

    GenerateContentRequest {
        system_instruction,
        contents,
        tools,
        generation_config,
    }
}

fn map_http_error(status: u16, body: &str) -> AiError {
    let parsed_msg = serde_json::from_str::<GeminiErrorEnvelope>(body)
        .ok()
        .and_then(|e| e.error)
        .map(|err| {
            let code = err.code.unwrap_or(status);
            let msg = err.message.unwrap_or_else(|| body.to_string());
            (code, msg, err.status.unwrap_or_default())
        });

    let (code, message, status_str) =
        parsed_msg.unwrap_or((status, body.to_string(), String::new()));

    if code == 400 && message.to_ascii_lowercase().contains("api key")
        || code == 401
        || code == 403 && status_str == "PERMISSION_DENIED"
    {
        return AiError::InvalidApiKey;
    }
    if code == 429 || status_str == "RESOURCE_EXHAUSTED" {
        if message.to_ascii_lowercase().contains("quota") {
            return AiError::QuotaExceeded(message);
        }
        return AiError::RateLimited;
    }

    AiError::Api {
        status: code,
        message,
    }
}

/// Stateful SSE line-buffer parser safe across arbitrary TCP/UTF-8 chunk splits.
#[derive(Default)]
pub struct SseBuffer {
    raw: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct ParsedSseFrame {
    pub texts: Vec<String>,
    pub sources: Vec<GroundingSource>,
}

impl SseBuffer {
    pub fn push_bytes(&mut self, bytes: &[u8]) -> Result<ParsedSseFrame, AiError> {
        self.raw.extend_from_slice(bytes);
        let mut parsed_out = ParsedSseFrame::default();

        while let Some((frame_end, sep_len)) = find_sse_delimiter(&self.raw) {
            let frame_bytes: Vec<u8> = self.raw.drain(..frame_end + sep_len).collect();
            let frame_str = String::from_utf8_lossy(&frame_bytes[..frame_end]);
            let mut data_lines = Vec::new();

            for line in frame_str.lines() {
                let line = line.trim_end_matches('\r');
                if let Some(payload) = line.strip_prefix("data:") {
                    data_lines.push(payload.trim_start());
                }
            }

            if data_lines.is_empty() {
                continue;
            }

            let joined = data_lines.join("\n");
            let trimmed = joined.trim();
            if trimmed.is_empty() || trimmed == "[DONE]" {
                continue;
            }

            let parsed: SseResponse = serde_json::from_str(trimmed)
                .map_err(|e| AiError::Parse(format!("{e}: {trimmed}")))?;

            if let Some(err) = parsed.error {
                let code = err.code.unwrap_or(500);
                let msg = err
                    .message
                    .unwrap_or_else(|| "Unknown Gemini stream error".into());
                return Err(map_http_error(code, &msg));
            }

            if let Some(candidates) = parsed.candidates {
                for candidate in candidates {
                    if let Some(reason) = candidate.finish_reason.as_deref()
                        && matches!(reason, "SAFETY" | "RECITATION" | "PROHIBITED_CONTENT")
                    {
                        return Err(AiError::SafetyBlocked);
                    }
                    if let Some(meta) = candidate.grounding_metadata
                        && let Some(chunks) = meta.grounding_chunks
                    {
                        for chunk in chunks {
                            if let Some(web) = chunk.web
                                && let Some(uri) = web.uri
                            {
                                let title = web.title.unwrap_or_else(|| uri.clone());
                                parsed_out.sources.push(GroundingSource { title, uri });
                            }
                        }
                    }
                    if let Some(content) = candidate.content
                        && let Some(parts) = content.parts
                    {
                        for part in parts {
                            if let Some(t) = part.text
                                && !t.is_empty()
                            {
                                parsed_out.texts.push(t);
                            }
                        }
                    }
                }
            }
        }

        Ok(parsed_out)
    }
}

fn find_sse_delimiter(buf: &[u8]) -> Option<(usize, usize)> {
    for i in 0..buf.len() {
        if i + 1 < buf.len() && buf[i] == b'\n' && buf[i + 1] == b'\n' {
            return Some((i, 2));
        }
        if i + 3 < buf.len()
            && buf[i] == b'\r'
            && buf[i + 1] == b'\n'
            && buf[i + 2] == b'\r'
            && buf[i + 3] == b'\n'
        {
            return Some((i, 4));
        }
    }
    None
}

impl AiProvider for GeminiProvider {
    fn stream_chat(&self, req: ChatRequest, cancel: CancellationToken) -> DeltaStream {
        if req.api_key.trim().is_empty() {
            return Box::pin(stream::once(async { Err(AiError::MissingApiKey) }));
        }

        let client = self.client.clone();
        let url = format!(
            "{}/models/{}:streamGenerateContent?alt=sse",
            self.base_url, req.model
        );
        let body = build_request_body(&req);
        let api_key = req.api_key;

        let (tx, rx) = mpsc::channel::<Result<StreamDelta, AiError>>(64);

        tokio::spawn(async move {
            let response = tokio::select! {
                _ = cancel.cancelled() => {
                    let _ = tx.send(Err(AiError::Cancelled)).await;
                    return;
                }
                res = client
                    .post(&url)
                    .header("x-goog-api-key", api_key.as_str())
                    .json(&body)
                    .send() => res,
            };

            let resp = match response {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(Err(AiError::Network(e.to_string()))).await;
                    return;
                }
            };

            let status = resp.status();
            if !status.is_success() {
                let err_body = resp.text().await.unwrap_or_default();
                let _ = tx
                    .send(Err(map_http_error(status.as_u16(), &err_body)))
                    .await;
                return;
            }

            let mut byte_stream = resp.bytes_stream();
            let mut sse = SseBuffer::default();

            loop {
                let next_chunk = tokio::select! {
                    _ = cancel.cancelled() => {
                        let _ = tx.send(Err(AiError::Cancelled)).await;
                        return;
                    }
                    chunk = byte_stream.next() => chunk,
                };

                match next_chunk {
                    Some(Ok(bytes)) => match sse.push_bytes(&bytes) {
                        Ok(frame) => {
                            for text in frame.texts {
                                if tx.send(Ok(StreamDelta::Text(text))).await.is_err() {
                                    return;
                                }
                            }
                            if !frame.sources.is_empty()
                                && tx
                                    .send(Ok(StreamDelta::Sources(frame.sources)))
                                    .await
                                    .is_err()
                            {
                                return;
                            }
                        }
                        Err(err) => {
                            let _ = tx.send(Err(err)).await;
                            return;
                        }
                    },
                    Some(Err(e)) => {
                        let _ = tx.send(Err(AiError::Network(e.to_string()))).await;
                        return;
                    }
                    None => {
                        let _ = tx.send(Ok(StreamDelta::Done)).await;
                        return;
                    }
                }
            }
        });

        Box::pin(stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|item| (item, rx))
        }))
    }

    fn validate_key(
        &self,
        api_key: Zeroizing<String>,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<(), AiError>> + Send + '_>> {
        Box::pin(async move {
            let _ = self.list_models(api_key).await?;
            Ok(())
        })
    }

    fn list_models(
        &self,
        api_key: Zeroizing<String>,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Vec<String>, AiError>> + Send + '_>> {
        Box::pin(async move {
            if api_key.trim().is_empty() {
                return Err(AiError::MissingApiKey);
            }

            let url = format!("{}/models?pageSize=100", self.base_url);
            let resp = self
                .client
                .get(&url)
                .header("x-goog-api-key", api_key.as_str())
                .send()
                .await
                .map_err(|e| AiError::Network(e.to_string()))?;

            if !resp.status().is_success() {
                let status = resp.status().as_u16();
                let body = resp.text().await.unwrap_or_default();
                return Err(map_http_error(status, &body));
            }

            let body = resp
                .json::<ListModelsResponse>()
                .await
                .map_err(|e| AiError::Parse(e.to_string()))?;

            let models = body
                .models
                .unwrap_or_default()
                .into_iter()
                .filter(|m| {
                    m.supported_generation_methods
                        .as_deref()
                        .is_some_and(|methods| methods.iter().any(|x| x == "generateContent"))
                })
                .map(|m| {
                    m.name
                        .strip_prefix("models/")
                        .unwrap_or(&m.name)
                        .to_string()
                })
                .filter(|id| id.starts_with("gemini-"))
                .collect();

            Ok(models)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fragmented_sse_and_utf8_chunks() {
        let mut buf = SseBuffer::default();
        let part1 = b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Hello ";
        let part2 = "world! 🎮\"}]}}]}\n\n".as_bytes();

        assert!(buf.push_bytes(part1).unwrap().texts.is_empty());
        let out = buf.push_bytes(part2).unwrap();
        assert_eq!(out.texts, vec!["Hello world! 🎮".to_string()]);
    }

    #[test]
    fn handles_crlf_sse_delimiters_and_multiple_frames() {
        let mut buf = SseBuffer::default();
        let payload = concat!(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"One\"}]}}]}\r\n\r\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Two\"}]}}]}\r\n\r\n"
        );
        let out = buf.push_bytes(payload.as_bytes()).unwrap();
        assert_eq!(out.texts, vec!["One", "Two"]);
    }

    #[test]
    fn parses_grounding_sources() {
        let mut buf = SseBuffer::default();
        let payload = "data: {\"candidates\":[{\"groundingMetadata\":{\"groundingChunks\":[{\"web\":{\"uri\":\"https://eldenring.fandom.com/wiki/Malenia\",\"title\":\"Malenia | Elden Ring Wiki\"}}]}}]}\n\n";
        let out = buf.push_bytes(payload.as_bytes()).unwrap();
        assert_eq!(out.sources.len(), 1);
        assert_eq!(out.sources[0].title, "Malenia | Elden Ring Wiki");
    }

    #[test]
    fn maps_invalid_key_and_quota_errors() {
        let invalid = map_http_error(
            400,
            r#"{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT"}}"#,
        );
        assert_eq!(invalid, AiError::InvalidApiKey);

        let quota = map_http_error(
            429,
            r#"{"error":{"code":429,"message":"You exceeded your current quota.","status":"RESOURCE_EXHAUSTED"}}"#,
        );
        assert!(matches!(quota, AiError::QuotaExceeded(_)));
    }

    #[test]
    fn chat_request_debug_redacts_api_key() {
        let req = ChatRequest {
            api_key: Zeroizing::new("AIzaSuperSecretKey123".into()),
            model: "gemini-3.5-flash-lite".into(),
            system_instruction: "Be concise".into(),
            history: vec![],
            temperature: None,
            max_output_tokens: None,
            use_web_search: true,
        };
        let dbg = format!("{req:?}");
        assert!(!dbg.contains("AIzaSuperSecretKey123"));
        assert!(dbg.contains("[REDACTED]"));
    }
}
