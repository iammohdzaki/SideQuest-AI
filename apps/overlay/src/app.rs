use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

use companion_ai::gemini::GeminiProvider;
use companion_ai::{
    AiError, AiProvider, ChatMessage, ChatRequest, GroundingSource, ImageAttachment, Role,
    StreamDelta,
};
use companion_capture::{CapturedFrame, capture_single_frame};
use companion_core::chat_store::{
    ChatHistoryStore, ChatSession, StoredMessage, derive_session_title, format_relative_age,
    unix_now_secs,
};
use companion_core::config::{AVAILABLE_GEMINI_MODELS, AppConfig, ResponseStyle};
use companion_core::prompt::{HintDepth, PromptContext, build_system_instruction};
use companion_platform::keyring::{
    delete_gemini_api_key, load_gemini_api_key, save_gemini_api_key,
};
use companion_platform::window::{
    GameWindowTarget, apply_overlay_styles, capture_foreground_target, restore_focus,
    show_overlay_window,
};
use companion_wiki::WikiClient;
use eframe::egui::{
    self, Align, ColorImage, CornerRadius, Key, Layout, OpenUrl, RichText, ScrollArea, Sense,
    Stroke, TextureHandle, TextureOptions, ViewportCommand,
};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use egui_phosphor::regular as icon;
use futures_util::StreamExt;
use global_hotkey::GlobalHotKeyManager;
use global_hotkey::hotkey::HotKey;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::hotkeys::parse_hotkey;
use crate::theme::{
    ACCENT_CYAN, ERROR_ROSE, SUCCESS_GREEN, TEXT_MUTED, TEXT_PRIMARY, WARN_AMBER,
    apply_hud_visuals, hud_card_frame,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ToggleOverlay,
    CaptureAndAsk,
    OpenSettings,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoMode {
    None,
    Chat,
    History,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverlayMode {
    Chat,
    History,
    Settings,
}

pub enum AppEvent {
    HotkeyPressed(u32),
    TrayAction(TrayAction),
    Captured(Result<CapturedFrame, String>),
    StreamChunk(u64, StreamDelta),
    StreamSources(u64, Vec<GroundingSource>),
    StreamFailed(u64, AiError),
    KeyValidated(Result<Vec<String>, String>),
}

#[derive(Clone)]
struct UiMessage {
    role: Role,
    text: String,
    has_image: bool,
    hint_depth: HintDepth,
    sources: Vec<GroundingSource>,
}

pub struct SideQuestApp {
    runtime: Arc<Runtime>,
    provider: GeminiProvider,
    wiki: WikiClient,
    config: AppConfig,
    api_key: Option<Zeroizing<String>>,

    mode: OverlayMode,
    visible: bool,
    overlay_hwnd: Option<usize>,
    last_game_target: Option<GameWindowTarget>,
    focus_prompt_next_frame: bool,

    // Hotkeys & tray
    hotkey_manager: Option<GlobalHotKeyManager>,
    toggle_hotkey: Option<HotKey>,
    capture_hotkey: Option<HotKey>,
    hotkey_error: Option<String>,
    _tray_icon: Option<tray_icon::TrayIcon>,
    event_rx: Receiver<AppEvent>,
    event_tx: Sender<AppEvent>,

    // Chat state
    chat_store: ChatHistoryStore,
    current_session_id: String,
    current_session_title: String,
    demo_mode: bool,
    prompt_input: String,
    messages: Vec<UiMessage>,
    markdown_cache: CommonMarkCache,
    pending_attachment: Option<PendingAttachment>,
    is_capturing: bool,
    active_request_id: u64,
    is_streaming: bool,
    stream_cancel: Option<CancellationToken>,
    last_error: Option<String>,

    // Settings editor state
    available_models: Vec<String>,
    key_input: Zeroizing<String>,
    show_key_plain: bool,
    key_status: Option<(bool, String)>,
    is_validating_key: bool,
    draft_toggle_hotkey: String,
    draft_capture_hotkey: String,
}

struct PendingAttachment {
    attachment: ImageAttachment,
    preview_texture: TextureHandle,
}

impl SideQuestApp {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        runtime: Arc<Runtime>,
        config: AppConfig,
        api_key: Option<Zeroizing<String>>,
        hotkey_manager: Option<GlobalHotKeyManager>,
        toggle_hotkey: Option<HotKey>,
        capture_hotkey: Option<HotKey>,
        hotkey_error: Option<String>,
        tray_icon: Option<tray_icon::TrayIcon>,
        event_tx: Sender<AppEvent>,
        event_rx: Receiver<AppEvent>,
        demo: DemoMode,
    ) -> Self {
        apply_hud_visuals(&cc.egui_ctx);

        let is_demo = demo != DemoMode::None;
        let has_key = api_key.is_some() || is_demo;
        let initial_mode = match demo {
            DemoMode::Chat => OverlayMode::Chat,
            DemoMode::History => OverlayMode::History,
            DemoMode::Settings => OverlayMode::Settings,
            DemoMode::None => {
                if has_key {
                    OverlayMode::Chat
                } else {
                    OverlayMode::Settings
                }
            }
        };

        let mut chat_store = if is_demo {
            demo_chat_store()
        } else {
            ChatHistoryStore::load_or_default()
        };

        let (current_session_id, current_session_title, initial_messages, demo_game) = if is_demo {
            let first = chat_store.sessions[0].clone();
            let msgs = stored_to_ui(&first.messages);
            (first.id, first.title, msgs, first.game_name)
        } else if let Some(latest) = chat_store.sessions.first().cloned() {
            let msgs = stored_to_ui(&latest.messages);
            (latest.id, latest.title, msgs, latest.game_name)
        } else {
            let fresh = ChatSession::new(None);
            (fresh.id, fresh.title, Vec::new(), None)
        };

        let last_game_target = demo_game.map(|name| GameWindowTarget {
            hwnd: 0,
            title: name.clone(),
            process_name: None,
            friendly_game_name: Some(name),
        });

        let key_input = if is_demo {
            Zeroizing::new("demo-preview-key-stored-in-keyring".into())
        } else {
            api_key
                .clone()
                .unwrap_or_else(|| Zeroizing::new(String::new()))
        };

        let draft_toggle_hotkey = config.toggle_hotkey.clone();
        let draft_capture_hotkey = config.capture_hotkey.clone();
        let available_models: Vec<String> = AVAILABLE_GEMINI_MODELS
            .iter()
            .map(|s| (*s).to_string())
            .collect();

        if is_demo {
            let _ = &mut chat_store;
        }

        let app = Self {
            runtime,
            provider: GeminiProvider::new(),
            wiki: WikiClient::new(),
            config,
            api_key,
            mode: initial_mode,
            visible: true,
            overlay_hwnd: None,
            last_game_target,
            focus_prompt_next_frame: !is_demo && has_key,
            hotkey_manager,
            toggle_hotkey,
            capture_hotkey,
            hotkey_error,
            _tray_icon: tray_icon,
            event_rx,
            event_tx,
            chat_store,
            current_session_id,
            current_session_title,
            demo_mode: is_demo,
            prompt_input: String::new(),
            messages: initial_messages,
            markdown_cache: CommonMarkCache::default(),
            pending_attachment: None,
            is_capturing: false,
            active_request_id: 0,
            is_streaming: false,
            stream_cancel: None,
            last_error: None,
            available_models,
            key_input,
            show_key_plain: false,
            key_status: if is_demo {
                Some((true, "Verified · 3 Gemini models available".into()))
            } else if has_key {
                Some((true, "Loaded from Windows Credential Manager".into()))
            } else {
                None
            },
            is_validating_key: false,
            draft_toggle_hotkey,
            draft_capture_hotkey,
        };

        if !is_demo && let Some(key) = app.api_key.clone() {
            let provider = app.provider.clone();
            let tx = app.event_tx.clone();
            let egui_ctx = cc.egui_ctx.clone();
            app.runtime.spawn(async move {
                let res = provider.list_models(key).await.map_err(|e| e.to_string());
                let _ = tx.send(AppEvent::KeyValidated(res));
                egui_ctx.request_repaint();
            });
        }

        app
    }

    fn persist_active_session(&mut self) {
        if self.demo_mode || self.messages.is_empty() {
            return;
        }
        let stored: Vec<StoredMessage> = self
            .messages
            .iter()
            .filter(|m| m.role == Role::User || !m.text.is_empty())
            .map(|m| StoredMessage {
                role: m.role,
                text: m.text.clone(),
                has_image: m.has_image,
                hint_depth: m.hint_depth,
                sources: m.sources.clone(),
            })
            .collect();

        if stored.is_empty() {
            return;
        }

        if self.current_session_title == "New Chat" || self.current_session_title.trim().is_empty()
        {
            self.current_session_title = derive_session_title(&stored);
        }

        let game_name = self
            .last_game_target
            .as_ref()
            .and_then(|t| t.friendly_game_name.clone());

        self.chat_store.upsert_session(ChatSession {
            id: self.current_session_id.clone(),
            title: self.current_session_title.clone(),
            game_name,
            updated_at_unix: unix_now_secs(),
            messages: stored,
        });
        let _ = self.chat_store.save();
    }

    fn start_new_chat(&mut self) {
        self.cancel_stream();
        self.persist_active_session();
        let game_name = self
            .last_game_target
            .as_ref()
            .and_then(|t| t.friendly_game_name.clone());
        let fresh = ChatSession::new(game_name);
        self.current_session_id = fresh.id;
        self.current_session_title = fresh.title;
        self.messages.clear();
        self.pending_attachment = None;
        self.last_error = None;
        self.mode = OverlayMode::Chat;
        self.focus_prompt_next_frame = true;
    }

    fn load_chat_session(&mut self, id: &str) {
        self.cancel_stream();
        self.persist_active_session();
        if let Some(session) = self
            .chat_store
            .sessions
            .iter()
            .find(|s| s.id == id)
            .cloned()
        {
            self.current_session_id = session.id;
            self.current_session_title = session.title;
            self.messages = stored_to_ui(&session.messages);
            self.pending_attachment = None;
            self.last_error = None;
            self.mode = OverlayMode::Chat;
            self.focus_prompt_next_frame = true;
        }
    }

    fn delete_chat_session(&mut self, id: &str) {
        let deleting_current = self.current_session_id == id;
        self.chat_store.delete_session(id);
        if !self.demo_mode {
            let _ = self.chat_store.save();
        }
        if deleting_current {
            let fresh = ChatSession::new(None);
            self.current_session_id = fresh.id;
            self.current_session_title = fresh.title;
            self.messages.clear();
            self.last_error = None;
        }
    }

    fn capture_overlay_hwnd(&mut self, frame: &eframe::Frame) {
        if self.overlay_hwnd.is_some() {
            return;
        }
        if let Ok(handle) = frame.window_handle()
            && let RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            let hwnd = win32.hwnd.get() as usize;
            self.overlay_hwnd = Some(hwnd);
            apply_overlay_styles(hwnd, self.config.no_activate_overlay);
        }
    }

    fn show_overlay(&mut self, ctx: &egui::Context, capture_screen: bool) {
        if !self.visible {
            if let Some(target) = capture_foreground_target(self.overlay_hwnd) {
                self.last_game_target = Some(target);
            }
            self.visible = true;
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        }

        if let Some(hwnd) = self.overlay_hwnd {
            apply_overlay_styles(hwnd, self.config.no_activate_overlay);
            show_overlay_window(hwnd, !self.config.no_activate_overlay);
        }
        if !self.config.no_activate_overlay {
            self.focus_prompt_next_frame = true;
        }

        if capture_screen {
            self.mode = OverlayMode::Chat;
            self.trigger_screen_capture(ctx);
        }
    }

    fn hide_overlay(&mut self, ctx: &egui::Context) {
        if !self.visible {
            return;
        }
        self.visible = false;
        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        if let Some(target) = &self.last_game_target {
            restore_focus(target);
        }
    }

    fn toggle_overlay(&mut self, ctx: &egui::Context) {
        if self.visible {
            self.hide_overlay(ctx);
        } else {
            self.show_overlay(ctx, false);
        }
    }

    fn trigger_screen_capture(&mut self, ctx: &egui::Context) {
        if self.is_capturing {
            return;
        }
        self.is_capturing = true;
        self.last_error = None;

        let target_hwnd = self.last_game_target.as_ref().map(|t| t.hwnd);
        let max_edge = self.config.max_capture_edge;
        let tx = self.event_tx.clone();
        let egui_ctx = ctx.clone();

        std::thread::spawn(move || {
            let res = capture_single_frame(target_hwnd, max_edge).map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::Captured(res));
            egui_ctx.request_repaint();
        });
    }

    fn send_query(
        &mut self,
        ctx: &egui::Context,
        text: String,
        hint_depth: HintDepth,
        translate_mode: bool,
    ) {
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() && !translate_mode {
            return;
        }

        let Some(api_key) = self.api_key.clone() else {
            self.last_error = Some("Add your Gemini API key in Settings first.".into());
            self.mode = OverlayMode::Settings;
            return;
        };

        if let Some(cancel) = self.stream_cancel.take() {
            cancel.cancel();
        }

        let attachment = self
            .pending_attachment
            .take()
            .map(|pending| pending.attachment);

        let display_text = if translate_mode && trimmed.is_empty() {
            "Translate all visible text in this screenshot into English.".to_string()
        } else {
            trimmed.clone()
        };

        self.messages.push(UiMessage {
            role: Role::User,
            text: display_text.clone(),
            has_image: attachment.is_some(),
            hint_depth,
            sources: Vec::new(),
        });

        self.messages.push(UiMessage {
            role: Role::Model,
            text: String::new(),
            has_image: false,
            hint_depth,
            sources: Vec::new(),
        });

        self.last_error = None;
        self.active_request_id += 1;
        let req_id = self.active_request_id;
        self.is_streaming = true;

        let cancel = CancellationToken::new();
        self.stream_cancel = Some(cancel.clone());

        let game_name = self
            .last_game_target
            .as_ref()
            .and_then(|t| t.friendly_game_name.clone());

        // Build history (attach the screenshot to the newly added user message).
        let mut history: Vec<ChatMessage> = self
            .messages
            .iter()
            .take(self.messages.len().saturating_sub(1))
            .map(|m| ChatMessage {
                role: m.role,
                text: m.text.clone(),
                image: None,
            })
            .collect();

        if let Some(last_user) = history.last_mut() {
            last_user.image = attachment;
        }

        let model = self.config.model.clone();
        let response_style = self.config.response_style;
        let wiki_enabled = self.config.wiki_grounding && !translate_mode;
        let web_search_enabled = self.config.web_search_grounding && !translate_mode;
        let custom_wiki = if self.config.custom_wiki_url.trim().is_empty() {
            None
        } else {
            Some(self.config.custom_wiki_url.clone())
        };

        let provider = self.provider.clone();
        let wiki = self.wiki.clone();
        let tx = self.event_tx.clone();
        let egui_ctx = ctx.clone();

        self.runtime.spawn(async move {
            let wiki_snippets = if wiki_enabled {
                let snippets = wiki
                    .search_game_wiki(
                        game_name.as_deref(),
                        custom_wiki.as_deref(),
                        &display_text,
                        2,
                    )
                    .await;
                if !snippets.is_empty() {
                    let wiki_sources: Vec<GroundingSource> = snippets
                        .iter()
                        .map(|s| GroundingSource {
                            title: format!("{} ({})", s.title, s.source_label),
                            uri: s.url.clone(),
                        })
                        .collect();
                    let _ = tx.send(AppEvent::StreamSources(req_id, wiki_sources));
                    egui_ctx.request_repaint();
                }
                snippets
            } else {
                Vec::new()
            };

            if cancel.is_cancelled() {
                return;
            }

            let system_instruction = build_system_instruction(&PromptContext {
                game_name: game_name.as_deref(),
                response_style,
                hint_depth,
                translate_mode,
                wiki_snippets: &wiki_snippets,
            });

            let req = ChatRequest {
                api_key,
                model,
                system_instruction,
                history,
                temperature: None,
                max_output_tokens: None,
                use_web_search: web_search_enabled,
            };

            let mut stream = provider.stream_chat(req, cancel);
            while let Some(item) = stream.next().await {
                match item {
                    Ok(delta) => {
                        let done = matches!(delta, StreamDelta::Done);
                        let _ = tx.send(AppEvent::StreamChunk(req_id, delta));
                        egui_ctx.request_repaint();
                        if done {
                            break;
                        }
                    }
                    Err(err) => {
                        let _ = tx.send(AppEvent::StreamFailed(req_id, err));
                        egui_ctx.request_repaint();
                        break;
                    }
                }
            }
        });
    }

    fn cancel_stream(&mut self) {
        if let Some(cancel) = self.stream_cancel.take() {
            cancel.cancel();
        }
        self.is_streaming = false;
    }

    fn process_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.event_rx.try_recv() {
            match ev {
                AppEvent::HotkeyPressed(id) => {
                    if self.toggle_hotkey.is_some_and(|h| h.id() == id) {
                        self.toggle_overlay(ctx);
                    } else if self.capture_hotkey.is_some_and(|h| h.id() == id) {
                        self.show_overlay(ctx, true);
                    }
                }
                AppEvent::TrayAction(action) => match action {
                    TrayAction::ToggleOverlay => self.toggle_overlay(ctx),
                    TrayAction::CaptureAndAsk => self.show_overlay(ctx, true),
                    TrayAction::OpenSettings => {
                        self.mode = OverlayMode::Settings;
                        self.show_overlay(ctx, false);
                    }
                    TrayAction::Quit => {
                        self.persist_active_session();
                        let _ = self.config.save();
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                },
                AppEvent::Captured(res) => {
                    self.is_capturing = false;
                    match res {
                        Ok(frame) => {
                            let color_img = ColorImage::from_rgba_unmultiplied(
                                [frame.preview_width as usize, frame.preview_height as usize],
                                &frame.rgba_preview,
                            );
                            let tex = ctx.load_texture(
                                "captured_preview",
                                color_img,
                                TextureOptions::LINEAR,
                            );
                            self.pending_attachment = Some(PendingAttachment {
                                attachment: ImageAttachment {
                                    mime_type: frame.mime_type,
                                    bytes: frame.encoded_bytes,
                                    width: frame.width,
                                    height: frame.height,
                                },
                                preview_texture: tex,
                            });
                        }
                        Err(err) => {
                            self.last_error = Some(format!("Capture failed: {err}"));
                        }
                    }
                }
                AppEvent::StreamChunk(req_id, delta) => {
                    if req_id != self.active_request_id {
                        continue;
                    }
                    match delta {
                        StreamDelta::Text(chunk) => {
                            if let Some(last) = self.messages.last_mut()
                                && last.role == Role::Model
                            {
                                last.text.push_str(&chunk);
                            }
                        }
                        StreamDelta::Sources(sources) => {
                            if let Some(last) = self.messages.last_mut()
                                && last.role == Role::Model
                            {
                                append_unique_sources(&mut last.sources, sources);
                            }
                        }
                        StreamDelta::Done => {
                            self.is_streaming = false;
                            self.stream_cancel = None;
                            self.persist_active_session();
                        }
                    }
                }
                AppEvent::StreamSources(req_id, sources) => {
                    if req_id != self.active_request_id {
                        continue;
                    }
                    if let Some(last) = self.messages.last_mut()
                        && last.role == Role::Model
                    {
                        append_unique_sources(&mut last.sources, sources);
                    }
                }
                AppEvent::StreamFailed(req_id, err) => {
                    if req_id != self.active_request_id {
                        continue;
                    }
                    self.is_streaming = false;
                    self.stream_cancel = None;
                    if !matches!(err, AiError::Cancelled) {
                        self.last_error = Some(err.to_string());
                        if let Some(last) = self.messages.last_mut()
                            && last.role == Role::Model
                            && last.text.is_empty()
                        {
                            self.messages.pop();
                        }
                    }
                    self.persist_active_session();
                }
                AppEvent::KeyValidated(res) => {
                    self.is_validating_key = false;
                    self.key_status = Some(match res {
                        Ok(models) => {
                            let count = models.len();
                            if !models.is_empty() {
                                if !models.iter().any(|m| m == &self.config.model)
                                    && let Some(preferred) = models
                                        .iter()
                                        .find(|m| m.contains("flash-lite"))
                                        .or_else(|| models.iter().find(|m| m.contains("flash")))
                                        .or_else(|| models.first())
                                {
                                    self.config.model = preferred.clone();
                                    let _ = self.config.save();
                                }
                                self.available_models = models;
                            }
                            (true, format!("Verified · {count} Gemini models available"))
                        }
                        Err(e) => (false, e),
                    });
                }
            }
        }
    }

    fn apply_hotkeys(&mut self) {
        let Some(manager) = &self.hotkey_manager else {
            self.hotkey_error = Some("Global hotkey manager unavailable".into());
            return;
        };

        if self
            .draft_toggle_hotkey
            .trim()
            .eq_ignore_ascii_case(self.draft_capture_hotkey.trim())
        {
            self.hotkey_error = Some("Toggle and Capture hotkeys must be different.".into());
            return;
        }

        let new_toggle = match parse_hotkey(&self.draft_toggle_hotkey) {
            Ok(hk) => hk,
            Err(e) => {
                self.hotkey_error = Some(format!("Toggle hotkey invalid: {e}"));
                return;
            }
        };
        let new_capture = match parse_hotkey(&self.draft_capture_hotkey) {
            Ok(hk) => hk,
            Err(e) => {
                self.hotkey_error = Some(format!("Capture hotkey invalid: {e}"));
                return;
            }
        };

        let old_toggle = self.toggle_hotkey.take();
        let old_capture = self.capture_hotkey.take();
        if let Some(old) = old_toggle {
            let _ = manager.unregister(old);
        }
        if let Some(old) = old_capture {
            let _ = manager.unregister(old);
        }

        if let Err(e) = manager.register(new_toggle) {
            if let Some(old) = old_toggle {
                let _ = manager.register(old);
                self.toggle_hotkey = Some(old);
            }
            if let Some(old) = old_capture {
                let _ = manager.register(old);
                self.capture_hotkey = Some(old);
            }
            self.hotkey_error = Some(format!(
                "{} is already used by another app ({e}). Try another shortcut.",
                self.draft_toggle_hotkey
            ));
            return;
        }
        if let Err(e) = manager.register(new_capture) {
            let _ = manager.unregister(new_toggle);
            if let Some(old) = old_toggle {
                let _ = manager.register(old);
                self.toggle_hotkey = Some(old);
            }
            if let Some(old) = old_capture {
                let _ = manager.register(old);
                self.capture_hotkey = Some(old);
            }
            self.hotkey_error = Some(format!(
                "{} is already used by another app ({e}). Try e.g. Alt+Shift+Q or Ctrl+Alt+S.",
                self.draft_capture_hotkey
            ));
            return;
        }

        self.toggle_hotkey = Some(new_toggle);
        self.capture_hotkey = Some(new_capture);
        self.config.toggle_hotkey = self.draft_toggle_hotkey.clone();
        self.config.capture_hotkey = self.draft_capture_hotkey.clone();
        self.hotkey_error = None;
        let _ = self.config.save();
    }

    fn draw_header(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                let brand_resp = ui.add(
                    egui::Label::new(
                        RichText::new(format!("{} SideQuest", icon::COMPASS))
                            .strong()
                            .color(ACCENT_CYAN)
                            .size(13.5),
                    )
                    .sense(Sense::drag()),
                );
                if brand_resp.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }

                let game_label = self
                    .last_game_target
                    .as_ref()
                    .and_then(|t| t.friendly_game_name.as_deref())
                    .unwrap_or("Desktop");

                let pill_resp = egui::Frame::new()
                    .fill(egui::Color32::from_rgba_unmultiplied(99, 102, 241, 45))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(6, 2))
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(truncate_label(game_label, 22))
                                    .size(11.5)
                                    .color(TEXT_PRIMARY),
                            )
                            .sense(Sense::drag()),
                        )
                    });
                if pill_resp.inner.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .small_button(icon::X)
                        .on_hover_text("Hide to tray (Esc)")
                        .clicked()
                    {
                        self.hide_overlay(ctx);
                    }

                    let settings_active = self.mode == OverlayMode::Settings;
                    if ui
                        .selectable_label(settings_active, icon::GEAR)
                        .on_hover_text("Settings & API Key")
                        .clicked()
                    {
                        self.mode = if settings_active {
                            OverlayMode::Chat
                        } else {
                            OverlayMode::Settings
                        };
                    }

                    let history_active = self.mode == OverlayMode::History;
                    if ui
                        .selectable_label(history_active, icon::CLOCK_COUNTER_CLOCKWISE)
                        .on_hover_text("Saved chats")
                        .clicked()
                    {
                        self.persist_active_session();
                        self.mode = if history_active {
                            OverlayMode::Chat
                        } else {
                            OverlayMode::History
                        };
                    }

                    if ui
                        .small_button(icon::PLUS)
                        .on_hover_text("New chat")
                        .clicked()
                    {
                        self.start_new_chat();
                    }

                    let cam_label = if self.is_capturing {
                        icon::HOURGLASS
                    } else {
                        icon::CAMERA
                    };
                    if ui
                        .add_enabled(!self.is_capturing, egui::Button::new(cam_label).small())
                        .on_hover_text(format!(
                            "Capture game frame ({})",
                            self.config.capture_hotkey
                        ))
                        .clicked()
                    {
                        self.mode = OverlayMode::Chat;
                        self.trigger_screen_capture(ctx);
                    }

                    // Drag handle strictly in the empty gap so it never overlaps any button.
                    let gap_w = ui.available_width().max(0.0);
                    if gap_w > 4.0 {
                        let gap_resp = ui.allocate_response(egui::vec2(gap_w, 22.0), Sense::drag());
                        if gap_resp.drag_started() {
                            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        }
                    }
                });
            });

            ui.add_space(4.0);

            ui.horizontal(|ui| {
                let hints_text = if self.config.hints_first {
                    format!("{} Hints", icon::SHIELD_CHECK)
                } else {
                    format!("{} Direct", icon::LIGHTNING)
                };
                if ui
                    .selectable_label(self.config.hints_first, hints_text)
                    .on_hover_text("Hints-First mode avoids full puzzle spoilers")
                    .clicked()
                {
                    self.config.hints_first = !self.config.hints_first;
                    let _ = self.config.save();
                }

                let wiki_label = format!("{} Wiki", icon::BOOK_OPEN);
                if ui
                    .selectable_label(self.config.wiki_grounding, wiki_label)
                    .on_hover_text("Free live lookup on Fandom / Wiki.gg / official game wikis")
                    .clicked()
                {
                    self.config.wiki_grounding = !self.config.wiki_grounding;
                    let _ = self.config.save();
                }

                let web_label = format!("{} Web", icon::GLOBE);
                if ui
                    .selectable_label(self.config.web_search_grounding, web_label)
                    .on_hover_text(
                        "Gemini Google Search grounding (requires Paid Tier billing on Gemini 3+)",
                    )
                    .clicked()
                {
                    self.config.web_search_grounding = !self.config.web_search_grounding;
                    let _ = self.config.save();
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(truncate_label(&self.config.model, 22))
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                });
            });
        });
    }

    fn draw_chat_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.api_key.is_none() && !self.demo_mode {
            egui::Frame::new()
                .fill(egui::Color32::from_rgba_unmultiplied(251, 191, 36, 28))
                .stroke(Stroke::new(1.0, WARN_AMBER))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Gemini API key not configured.")
                                .color(WARN_AMBER)
                                .size(12.5),
                        );
                        if ui.small_button("Open Settings").clicked() {
                            self.mode = OverlayMode::Settings;
                        }
                    });
                });
            ui.add_space(6.0);
        }

        // Attachment thumbnail preview
        let mut remove_attachment = false;
        if let Some(pending) = &self.pending_attachment {
            egui::Frame::new()
                .fill(egui::Color32::from_rgba_unmultiplied(30, 41, 59, 175))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let size = pending.preview_texture.resolution_vec2();
                        let scaled = fit_within(size, egui::vec2(88.0, 50.0));
                        ui.image((pending.preview_texture.id(), scaled));
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("Screenshot attached")
                                    .strong()
                                    .size(12.0)
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{}×{} · {} KB",
                                    pending.attachment.width,
                                    pending.attachment.height,
                                    pending.attachment.bytes.len() / 1024
                                ))
                                .size(11.0)
                                .color(TEXT_MUTED),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .small_button(icon::X)
                                .on_hover_text("Remove screenshot")
                                .clicked()
                            {
                                remove_attachment = true;
                            }
                        });
                    });
                });
            ui.add_space(6.0);
        }
        if remove_attachment {
            self.pending_attachment = None;
        }

        // Pin the bottom composer (errors + quick chips + prompt + footer) first so it NEVER clips.
        let mut trigger_send = false;
        let mut quick_chip_action: Option<(String, HintDepth, bool)> = None;
        let mut open_settings_from_composer = false;

        egui::Panel::bottom("chat_composer")
            .frame(egui::Frame::NONE)
            .show_separator_line(false)
            .show(ui, |ui| {
                let mut clear_error = false;
                if let Some(err) = &self.last_error {
                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(egui::Color32::from_rgba_unmultiplied(251, 113, 133, 24))
                        .stroke(Stroke::new(
                            1.0,
                            egui::Color32::from_rgba_unmultiplied(251, 113, 133, 90),
                        ))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(err).color(ERROR_ROSE).size(11.5));
                            ui.horizontal_wrapped(|ui| {
                                if (err.contains("404") || err.contains("model"))
                                    && ui.small_button("Switch Model in Settings").clicked()
                                {
                                    open_settings_from_composer = true;
                                }
                                if (err.contains("quota") || err.contains("Quota"))
                                    && self.config.web_search_grounding
                                    && ui.small_button("Disable Paid Web Search").clicked()
                                {
                                    self.config.web_search_grounding = false;
                                    let _ = self.config.save();
                                    clear_error = true;
                                }
                            });
                        });
                }
                if clear_error {
                    self.last_error = None;
                }

                ui.add_space(6.0);

                if !self.is_streaming {
                    ui.push_id("quick_chips", |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .small_button("Explain Screen")
                                .on_hover_text("Attach current game frame and explain what to do")
                                .clicked()
                            {
                                if self.pending_attachment.is_none() {
                                    self.trigger_screen_capture(ctx);
                                }
                                self.prompt_input =
                                    "What am I looking at and what should I do next?".into();
                                self.focus_prompt_next_frame = true;
                            }
                            if ui
                                .small_button("Translate")
                                .on_hover_text("Translate visible text from screenshot")
                                .clicked()
                            {
                                if self.pending_attachment.is_some() {
                                    quick_chip_action =
                                        Some((String::new(), HintDepth::Direct, true));
                                } else {
                                    self.trigger_screen_capture(ctx);
                                    self.prompt_input =
                                        "Translate all visible text into English.".into();
                                    self.focus_prompt_next_frame = true;
                                }
                            }
                            if ui.small_button("Best Tip").clicked() {
                                let depth = if self.config.hints_first {
                                    HintDepth::FirstHint
                                } else {
                                    HintDepth::Direct
                                };
                                quick_chip_action = Some((
                                    "Give me one practical tip for this stage of the game.".into(),
                                    depth,
                                    false,
                                ));
                            }
                        });
                    });
                    ui.add_space(4.0);
                }

                ui.horizontal(|ui| {
                    let input_w = (ui.available_width() - 78.0).max(160.0);
                    let edit = egui::TextEdit::multiline(&mut self.prompt_input)
                        .id_salt("chat_prompt_input")
                        .hint_text("Ask about items, bosses, puzzles, or this screen...")
                        .desired_rows(2)
                        .desired_width(input_w)
                        .return_key(None);

                    let resp = ui.add(edit);
                    if self.focus_prompt_next_frame {
                        resp.request_focus();
                        self.focus_prompt_next_frame = false;
                    }

                    if resp.has_focus()
                        && ctx.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift)
                    {
                        trigger_send = true;
                    }

                    if self.is_streaming {
                        if ui
                            .add_sized(
                                [68.0, 42.0],
                                egui::Button::new(format!("{} Stop", icon::STOP)),
                            )
                            .clicked()
                        {
                            self.cancel_stream();
                        }
                    } else if ui
                        .add_sized(
                            [68.0, 42.0],
                            egui::Button::new(
                                RichText::new(format!("{} Send", icon::PAPER_PLANE_RIGHT))
                                    .strong()
                                    .color(ACCENT_CYAN),
                            ),
                        )
                        .clicked()
                    {
                        trigger_send = true;
                    }
                });

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Esc: Return to Game")
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new("Enter: Send · Shift+Enter: Line")
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    });
                });
            });

        if open_settings_from_composer {
            self.mode = OverlayMode::Settings;
        }
        if let Some((q, depth, translate)) = quick_chip_action {
            self.send_query(ctx, q, depth, translate);
        }
        if trigger_send && !self.is_streaming {
            let text = std::mem::take(&mut self.prompt_input);
            let depth = if self.config.hints_first {
                HintDepth::FirstHint
            } else {
                HintDepth::Direct
            };
            self.send_query(ctx, text, depth, false);
        }

        // Scrollable conversation history fills the remaining middle space cleanly.
        let available_h = ui.available_height().max(80.0);
        let mut follow_up_action: Option<(String, HintDepth)> = None;

        ScrollArea::vertical()
            .max_height(available_h)
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.messages.is_empty() {
                    ui.add_space(18.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("Ask anything about your game")
                                .size(14.5)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!(
                                "{} to toggle · {} to capture · Esc to return to game",
                                self.config.toggle_hotkey, self.config.capture_hotkey
                            ))
                            .size(11.5)
                            .color(TEXT_MUTED),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Use Borderless Windowed game display so Windows does not minimize the game.")
                                .size(10.5)
                                .color(TEXT_MUTED),
                        );
                    });
                }

                let msg_count = self.messages.len();
                for (idx, msg) in self.messages.iter().enumerate() {
                    let is_last = idx + 1 == msg_count;
                    match msg.role {
                        Role::User => {
                            egui::Frame::new()
                                .fill(egui::Color32::from_rgba_unmultiplied(56, 189, 248, 28))
                                .stroke(Stroke::new(
                                    1.0,
                                    egui::Color32::from_rgba_unmultiplied(56, 189, 248, 70),
                                ))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(egui::Margin::same(8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    if msg.has_image {
                                        ui.label(
                                            RichText::new(format!("{} With screenshot", icon::IMAGE))
                                                .size(10.5)
                                                .color(ACCENT_CYAN),
                                        );
                                    }
                                    ui.label(RichText::new(&msg.text).color(TEXT_PRIMARY).size(13.0));
                                });
                        }
                        Role::Model => {
                            egui::Frame::new()
                                .fill(egui::Color32::from_rgba_unmultiplied(24, 31, 46, 195))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(egui::Margin::same(8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    if msg.text.is_empty() && self.is_streaming && is_last {
                                        ui.horizontal(|ui| {
                                            ui.spinner();
                                            ui.label(
                                                RichText::new("Thinking...")
                                                    .color(TEXT_MUTED)
                                                    .size(12.5),
                                            );
                                        });
                                    } else {
                                        CommonMarkViewer::new().show(
                                            ui,
                                            &mut self.markdown_cache,
                                            &msg.text,
                                        );
                                    }

                                    if !(self.is_streaming && is_last) && !msg.text.is_empty() {
                                        if !msg.sources.is_empty() {
                                            ui.add_space(6.0);
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label(
                                                    RichText::new(format!("{} Sources:", icon::LINK))
                                                        .size(11.0)
                                                        .color(TEXT_MUTED),
                                                );
                                                for src in msg.sources.iter().take(4) {
                                                    if ui
                                                        .small_button(truncate_label(&src.title, 26))
                                                        .on_hover_text(&src.uri)
                                                        .clicked()
                                                    {
                                                        ctx.open_url(OpenUrl::new_tab(&src.uri));
                                                    }
                                                }
                                            });
                                        }
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            if ui
                                                .small_button(format!("{} Copy", icon::COPY))
                                                .clicked()
                                            {
                                                ctx.copy_text(msg.text.clone());
                                            }
                                            if is_last && self.config.hints_first {
                                                if msg.hint_depth == HintDepth::FirstHint
                                                    && ui
                                                        .small_button(format!(
                                                            "{} Another Hint",
                                                            icon::LIGHTBULB
                                                        ))
                                                        .clicked()
                                                {
                                                    follow_up_action = Some((
                                                        "Give me one more stronger hint for the previous question without giving away the entire solution yet.".into(),
                                                        HintDepth::AnotherHint,
                                                    ));
                                                }
                                                if matches!(
                                                    msg.hint_depth,
                                                    HintDepth::FirstHint | HintDepth::AnotherHint
                                                ) && ui
                                                    .small_button(format!(
                                                        "{} Full Answer",
                                                        icon::EYE
                                                    ))
                                                    .clicked()
                                                {
                                                    follow_up_action = Some((
                                                        "Okay, give me the complete direct answer now.".into(),
                                                        HintDepth::FullAnswer,
                                                    ));
                                                }
                                            }
                                        });
                                    }
                                });
                        }
                    }
                    ui.add_space(6.0);
                }
            });

        if let Some((q, depth)) = follow_up_action {
            self.send_query(ctx, q, depth, false);
        }
    }

    fn draw_settings_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ScrollArea::vertical()
            .max_height((ui.available_height() - 12.0).max(200.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Gemini BYOK & Overlay Settings")
                            .strong()
                            .size(14.0)
                            .color(TEXT_PRIMARY),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    });
                });
                ui.add_space(8.0);

                // API Key section
                ui.label(RichText::new("Gemini API Key (Windows Credential Manager)").size(12.0).color(TEXT_MUTED));
                ui.horizontal(|ui| {
                    let edit = egui::TextEdit::singleline(&mut *self.key_input)
                        .password(!self.show_key_plain)
                        .hint_text("AIza...")
                        .desired_width((ui.available_width() - 60.0).max(160.0));
                    ui.add(edit);
                    let eye = if self.show_key_plain { "Hide" } else { "Show" };
                    if ui.small_button(eye).clicked() {
                        self.show_key_plain = !self.show_key_plain;
                    }
                });

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Save Key").clicked() {
                        match save_gemini_api_key(&self.key_input) {
                            Ok(()) => {
                                let trimmed = self.key_input.trim().to_string();
                                self.api_key = if trimmed.is_empty() {
                                    None
                                } else {
                                    Some(Zeroizing::new(trimmed))
                                };
                                self.key_status =
                                    Some((true, "Saved securely to Windows Credential Manager".into()));
                            }
                            Err(e) => {
                                self.key_status = Some((false, e.to_string()));
                            }
                        }
                    }

                    if ui
                        .add_enabled(
                            !self.is_validating_key && !self.key_input.trim().is_empty(),
                            egui::Button::new(if self.is_validating_key {
                                "Testing..."
                            } else {
                                "Test Key"
                            }),
                        )
                        .clicked()
                    {
                        self.is_validating_key = true;
                        let key = Zeroizing::new(self.key_input.trim().to_string());
                        let provider = self.provider.clone();
                        let tx = self.event_tx.clone();
                        let egui_ctx = ctx.clone();
                        self.runtime.spawn(async move {
                            let res = provider
                                .list_models(key)
                                .await
                                .map_err(|e| e.to_string());
                            let _ = tx.send(AppEvent::KeyValidated(res));
                            egui_ctx.request_repaint();
                        });
                    }

                    if ui.button("Clear Key").clicked() {
                        match delete_gemini_api_key() {
                            Ok(()) => {
                                self.api_key = None;
                                self.key_input = Zeroizing::new(String::new());
                                self.key_status = Some((true, "Removed from Credential Manager".into()));
                            }
                            Err(e) => self.key_status = Some((false, e.to_string())),
                        }
                    }
                });

                if let Some((ok, msg)) = &self.key_status {
                    ui.label(
                        RichText::new(msg)
                            .size(11.5)
                            .color(if *ok { SUCCESS_GREEN } else { ERROR_ROSE }),
                    );
                }

                ui.separator();

                // Model & Behavior
                ui.horizontal(|ui| {
                    ui.label("Gemini Model:");
                    egui::ComboBox::from_id_salt("model_select")
                        .selected_text(&self.config.model)
                        .show_ui(ui, |ui| {
                            for m in &self.available_models {
                                if ui
                                    .selectable_value(&mut self.config.model, m.clone(), m)
                                    .changed()
                                {
                                    let _ = self.config.save();
                                }
                            }
                        });
                    if ui
                        .add_enabled(!self.is_validating_key && self.api_key.is_some(), egui::Button::new(icon::ARROWS_CLOCKWISE).small())
                        .on_hover_text("Refresh models from your Gemini API key")
                        .clicked()
                        && let Some(key) = self.api_key.clone()
                    {
                        self.is_validating_key = true;
                        let provider = self.provider.clone();
                        let tx = self.event_tx.clone();
                        let egui_ctx = ctx.clone();
                        self.runtime.spawn(async move {
                            let res = provider.list_models(key).await.map_err(|e| e.to_string());
                            let _ = tx.send(AppEvent::KeyValidated(res));
                            egui_ctx.request_repaint();
                        });
                    }
                });

                ui.horizontal(|ui| {
                    ui.label("Response Style:");
                    if ui
                        .selectable_value(
                            &mut self.config.response_style,
                            ResponseStyle::ConciseHud,
                            "Concise HUD",
                        )
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                    if ui
                        .selectable_value(
                            &mut self.config.response_style,
                            ResponseStyle::DetailedGuide,
                            "Detailed Guide",
                        )
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                });

                if ui
                    .checkbox(&mut self.config.hints_first, "Enable Hints-First spoiler protection")
                    .changed()
                {
                    let _ = self.config.save();
                }

                if ui
                    .checkbox(
                        &mut self.config.wiki_grounding,
                        "Enable live Fandom / Wiki.gg lookup",
                    )
                    .changed()
                {
                    let _ = self.config.save();
                }

                if ui
                    .checkbox(
                        &mut self.config.web_search_grounding,
                        "Enable Gemini Google Search grounding (Paid Tier)",
                    )
                    .changed()
                {
                    let _ = self.config.save();
                }

                if ui
                    .checkbox(
                        &mut self.config.no_activate_overlay,
                        "No-Steal Peek Mode (prevents stubborn Borderless games from minimizing; mouse-only)",
                    )
                    .changed()
                {
                    if let Some(hwnd) = self.overlay_hwnd {
                        apply_overlay_styles(hwnd, self.config.no_activate_overlay);
                    }
                    let _ = self.config.save();
                }

                ui.horizontal(|ui| {
                    ui.label("Custom Wiki URL:");
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.config.custom_wiki_url)
                            .hint_text("Optional, e.g. bg3.wiki or eldenring.fandom.com"),
                    );
                    if resp.lost_focus() {
                        let _ = self.config.save();
                    }
                });

                ui.separator();

                // Appearance & Capture
                if ui
                    .add(
                        egui::Slider::new(&mut self.config.overlay_opacity, 0.65..=0.98)
                            .text("Overlay Opacity"),
                    )
                    .changed()
                {
                    let _ = self.config.save();
                }

                ui.horizontal(|ui| {
                    ui.label("Max Screenshot Width:");
                    for edge in [720u32, 1024, 1280, 1920] {
                        if ui
                            .selectable_value(&mut self.config.max_capture_edge, edge, format!("{edge}px"))
                            .changed()
                        {
                            let _ = self.config.save();
                        }
                    }
                });

                ui.separator();

                // Hotkeys
                ui.label(RichText::new("Global Hotkeys").size(12.0).color(TEXT_MUTED));
                ui.horizontal(|ui| {
                    ui.label("Toggle Overlay:");
                    ui.text_edit_singleline(&mut self.draft_toggle_hotkey);
                });
                ui.horizontal(|ui| {
                    ui.label("Capture & Ask:");
                    ui.text_edit_singleline(&mut self.draft_capture_hotkey);
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Presets:").size(11.0).color(TEXT_MUTED));
                    for preset in ["Alt+Shift+Q", "Ctrl+Alt+S", "Alt+F9"] {
                        if ui.small_button(preset).clicked() {
                            self.draft_capture_hotkey = preset.to_string();
                            self.apply_hotkeys();
                        }
                    }
                });
                if ui.button("Apply Hotkeys").clicked() {
                    self.apply_hotkeys();
                }
                if let Some(err) = &self.hotkey_error {
                    ui.label(RichText::new(err).color(ERROR_ROSE).size(11.5));
                }

                ui.add_space(10.0);
                if ui
                    .button(RichText::new(format!("{} Back to Chat", icon::ARROW_LEFT)).color(ACCENT_CYAN))
                    .clicked()
                {
                    self.mode = OverlayMode::Chat;
                    self.focus_prompt_next_frame = true;
                }
            });
    }
}

impl eframe::App for SideQuestApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Rgba::TRANSPARENT.to_array()
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.capture_overlay_hwnd(frame);
        self.process_events(ctx);

        if self.visible && ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.mode == OverlayMode::Settings && self.api_key.is_some() {
                self.mode = OverlayMode::Chat;
            } else {
                self.hide_overlay(ctx);
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if !self.visible {
            return;
        }

        let ctx = ui.ctx().clone();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                hud_card_frame(self.config.overlay_opacity).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_height(ui.available_height());
                    self.draw_header(ui, &ctx);
                    ui.add_space(4.0);
                    ui.separator();
                    ui.add_space(6.0);

                    match self.mode {
                        OverlayMode::Chat => self.draw_chat_view(ui, &ctx),
                        OverlayMode::History => self.draw_history_view(ui),
                        OverlayMode::Settings => self.draw_settings_view(ui, &ctx),
                    }
                });
            });
    }
}

impl SideQuestApp {
    fn draw_history_view(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Saved Chats")
                    .strong()
                    .size(14.0)
                    .color(TEXT_PRIMARY),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button(RichText::new(format!("{} New Chat", icon::PLUS)).color(ACCENT_CYAN))
                    .clicked()
                {
                    self.start_new_chat();
                }
                if ui.button(format!("{} Back", icon::ARROW_LEFT)).clicked() {
                    self.mode = OverlayMode::Chat;
                }
            });
        });
        ui.add_space(6.0);

        if self.chat_store.sessions.is_empty() {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("No saved chats yet")
                        .size(13.5)
                        .color(TEXT_MUTED),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Your conversations are saved automatically as you ask questions.",
                    )
                    .size(11.5)
                    .color(TEXT_MUTED),
                );
            });
            return;
        }

        let mut open_id: Option<String> = None;
        let mut delete_id: Option<String> = None;
        let sessions = self.chat_store.sessions.clone();

        ScrollArea::vertical()
            .max_height((ui.available_height() - 8.0).max(160.0))
            .show(ui, |ui| {
                for session in &sessions {
                    let is_current = session.id == self.current_session_id;
                    let fill = if is_current {
                        egui::Color32::from_rgba_unmultiplied(56, 189, 248, 32)
                    } else {
                        egui::Color32::from_rgba_unmultiplied(24, 31, 46, 200)
                    };
                    let stroke = if is_current {
                        Stroke::new(1.0, ACCENT_CYAN)
                    } else {
                        Stroke::new(
                            1.0,
                            egui::Color32::from_rgba_unmultiplied(148, 163, 184, 45),
                        )
                    };

                    egui::Frame::new()
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    if ui
                                        .add(
                                            egui::Label::new(
                                                RichText::new(truncate_label(&session.title, 42))
                                                    .strong()
                                                    .size(12.5)
                                                    .color(TEXT_PRIMARY),
                                            )
                                            .sense(Sense::click()),
                                        )
                                        .clicked()
                                    {
                                        open_id = Some(session.id.clone());
                                    }

                                    let mut meta = format!(
                                        "{} msgs · {}",
                                        session.messages.len(),
                                        format_relative_age(session.updated_at_unix)
                                    );
                                    if let Some(game) = &session.game_name {
                                        meta = format!("{game} · {meta}");
                                    }
                                    ui.label(RichText::new(meta).size(11.0).color(TEXT_MUTED));
                                });

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .small_button(icon::TRASH)
                                        .on_hover_text("Delete chat")
                                        .clicked()
                                    {
                                        delete_id = Some(session.id.clone());
                                    }
                                    if ui.small_button("Open").clicked() {
                                        open_id = Some(session.id.clone());
                                    }
                                });
                            });
                        });
                    ui.add_space(6.0);
                }
            });

        if let Some(id) = delete_id {
            self.delete_chat_session(&id);
        }
        if let Some(id) = open_id {
            self.load_chat_session(&id);
        }
    }
}

fn stored_to_ui(stored: &[StoredMessage]) -> Vec<UiMessage> {
    stored
        .iter()
        .map(|m| UiMessage {
            role: m.role,
            text: m.text.clone(),
            has_image: m.has_image,
            hint_depth: m.hint_depth,
            sources: m.sources.clone(),
        })
        .collect()
}

fn demo_chat_store() -> ChatHistoryStore {
    let now = unix_now_secs();
    ChatHistoryStore {
        sessions: vec![
            ChatSession {
                id: "demo-1".into(),
                title: "How do I dodge Waterfowl Dance?".into(),
                game_name: Some("Elden Ring".into()),
                updated_at_unix: now.saturating_sub(120),
                messages: vec![
                    StoredMessage {
                        role: Role::User,
                        text: "How do I dodge Malenia's Waterfowl Dance at close range?".into(),
                        has_image: true,
                        hint_depth: HintDepth::FirstHint,
                        sources: vec![],
                    },
                    StoredMessage {
                        role: Role::Model,
                        text: "When she rises into the air:\n- **Flurry 1:** Unlock or sprint away, then **jump** right as she lunges.\n- **Flurry 2:** Roll **into and slightly left** through her dash.\n- **Flurry 3:** Walk forward and roll once behind her; wait 0.5s for the final burst.\n- *Bonus:* Throwing a **Freezing Pot** mid-windup interrupts it.".into(),
                        has_image: false,
                        hint_depth: HintDepth::FirstHint,
                        sources: vec![GroundingSource {
                            title: "Malenia, Blade of Miquella (Elden Ring Fandom)".into(),
                            uri: "https://eldenring.fandom.com/wiki/Malenia,_Blade_of_Miquella"
                                .into(),
                        }],
                    },
                ],
            },
            ChatSession {
                id: "demo-2".into(),
                title: "Best stratagem against Bile Titans?".into(),
                game_name: Some("HELLDIVERS 2".into()),
                updated_at_unix: now.saturating_sub(5400),
                messages: vec![StoredMessage {
                    role: Role::User,
                    text: "Best stratagem against Bile Titans?".into(),
                    has_image: false,
                    hint_depth: HintDepth::Direct,
                    sources: vec![],
                }],
            },
            ChatSession {
                id: "demo-3".into(),
                title: "Where to find Prismatic Shard?".into(),
                game_name: Some("Stardew Valley".into()),
                updated_at_unix: now.saturating_sub(86_400),
                messages: vec![StoredMessage {
                    role: Role::User,
                    text: "Where to find Prismatic Shard?".into(),
                    has_image: false,
                    hint_depth: HintDepth::Direct,
                    sources: vec![],
                }],
            },
        ],
    }
}

pub fn load_initial_api_key() -> Option<Zeroizing<String>> {
    load_gemini_api_key().ok().flatten()
}

fn append_unique_sources(target: &mut Vec<GroundingSource>, incoming: Vec<GroundingSource>) {
    for src in incoming {
        if !target.iter().any(|existing| existing.uri == src.uri) {
            target.push(src);
        }
    }
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

fn fit_within(src: egui::Vec2, bounds: egui::Vec2) -> egui::Vec2 {
    if src.x <= 0.0 || src.y <= 0.0 {
        return bounds;
    }
    let scale = (bounds.x / src.x).min(bounds.y / src.y).min(1.0);
    src * scale
}
