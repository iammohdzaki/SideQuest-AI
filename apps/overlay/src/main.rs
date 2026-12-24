#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod hotkeys;
mod theme;

use std::sync::{Arc, mpsc};

use companion_core::config::AppConfig;
use companion_platform::SingleInstanceGuard;
use eframe::egui;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tokio::runtime::Builder as RuntimeBuilder;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon as TrayIconImage, TrayIconBuilder};

use crate::app::{AppEvent, DemoMode, SideQuestApp, TrayAction, load_initial_api_key};
use crate::hotkeys::parse_hotkey;
use crate::theme::generate_app_icon_rgba;

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "sidequest=info".into()),
        )
        .init();

    let demo_mode = std::env::args()
        .find_map(|arg| match arg.as_str() {
            "--demo" | "--demo-chat" => Some(DemoMode::Chat),
            "--demo-history" => Some(DemoMode::History),
            "--demo-settings" => Some(DemoMode::Settings),
            _ => None,
        })
        .unwrap_or(DemoMode::None);

    let _instance_guard = if demo_mode == DemoMode::None {
        match SingleInstanceGuard::try_acquire() {
            Some(guard) => Some(guard),
            None => {
                tracing::warn!("SideQuest is already running.");
                return Ok(());
            }
        }
    } else {
        None
    };

    let config = if demo_mode == DemoMode::None {
        AppConfig::load_or_default()
    } else {
        AppConfig::default()
    };
    let api_key = if demo_mode == DemoMode::None {
        load_initial_api_key()
    } else {
        None
    };

    let runtime = Arc::new(
        RuntimeBuilder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("failed to create tokio runtime"),
    );

    let (icon_rgba, icon_w, icon_h) = generate_app_icon_rgba();
    let window_icon = Arc::new(egui::IconData {
        rgba: icon_rgba.clone(),
        width: icon_w,
        height: icon_h,
    });

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("SideQuest")
        .with_inner_size(config.window_size)
        .with_min_inner_size([360.0, 340.0])
        .with_transparent(true)
        .with_decorations(false)
        .with_has_shadow(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_icon(window_icon);

    if let Some(pos) = config.window_pos {
        viewport = viewport.with_position(pos);
    }

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "SideQuest",
        native_options,
        Box::new(move |cc| {
            let (event_tx, event_rx) = mpsc::channel::<AppEvent>();

            // Global hotkeys
            let mut config = config;
            let hotkey_manager = if demo_mode == DemoMode::None {
                GlobalHotKeyManager::new().ok()
            } else {
                None
            };
            let mut hotkey_error = None;
            let mut toggle_hk = None;
            let mut capture_hk = None;

            if demo_mode == DemoMode::None {
                if let Some(mgr) = &hotkey_manager {
                    match parse_hotkey(&config.toggle_hotkey) {
                        Ok(hk) => {
                            if let Err(e) = mgr.register(hk) {
                                hotkey_error = Some(format!(
                                    "{} is already used by another app ({e}). Change it below.",
                                    config.toggle_hotkey
                                ));
                            } else {
                                toggle_hk = Some(hk);
                            }
                        }
                        Err(e) => hotkey_error = Some(e),
                    }

                    // Register capture hotkey, falling back automatically if another app owns it.
                    let mut candidates = vec![config.capture_hotkey.clone()];
                    for fallback in ["Alt+Shift+Q", "Ctrl+Alt+S", "Alt+F9"] {
                        if !candidates.iter().any(|c| c.eq_ignore_ascii_case(fallback)) {
                            candidates.push(fallback.to_string());
                        }
                    }

                    let mut last_err = None;
                    for candidate in candidates {
                        if toggle_hk.is_some()
                            && candidate.eq_ignore_ascii_case(&config.toggle_hotkey)
                        {
                            continue;
                        }
                        match parse_hotkey(&candidate) {
                            Ok(hk) => match mgr.register(hk) {
                                Ok(()) => {
                                    if candidate != config.capture_hotkey {
                                        config.capture_hotkey = candidate.clone();
                                        let _ = config.save();
                                    }
                                    capture_hk = Some(hk);
                                    last_err = None;
                                    break;
                                }
                                Err(e) => {
                                    last_err = Some(format!(
                                        "{candidate} is already used by another app ({e})."
                                    ));
                                }
                            },
                            Err(e) => last_err = Some(e),
                        }
                    }
                    if capture_hk.is_none() {
                        hotkey_error = last_err;
                    }
                } else {
                    hotkey_error = Some("Could not initialize global hotkey listener".into());
                }
            }

            let hk_tx = event_tx.clone();
            let hk_ctx = cc.egui_ctx.clone();
            GlobalHotKeyEvent::set_event_handler(Some(move |ev: GlobalHotKeyEvent| {
                if ev.state == HotKeyState::Pressed {
                    let _ = hk_tx.send(AppEvent::HotkeyPressed(ev.id));
                    hk_ctx.request_repaint();
                }
            }));

            // System tray
            let show_item = MenuItem::new(
                format!("Show / Hide ({})", config.toggle_hotkey),
                true,
                None,
            );
            let capture_item = MenuItem::new(
                format!("Capture & Ask ({})", config.capture_hotkey),
                true,
                None,
            );
            let settings_item = MenuItem::new("Settings", true, None);
            let quit_item = MenuItem::new("Quit SideQuest", true, None);

            let show_id = show_item.id().clone();
            let capture_id = capture_item.id().clone();
            let settings_id = settings_item.id().clone();
            let quit_id = quit_item.id().clone();

            let tray_menu = Menu::new();
            let _ = tray_menu.append(&show_item);
            let _ = tray_menu.append(&capture_item);
            let _ = tray_menu.append(&settings_item);
            let _ = tray_menu.append(&PredefinedMenuItem::separator());
            let _ = tray_menu.append(&quit_item);

            let menu_tx = event_tx.clone();
            let menu_ctx = cc.egui_ctx.clone();
            MenuEvent::set_event_handler(Some(Arc::new(move |ev: MenuEvent| {
                let action = if ev.id == show_id {
                    Some(TrayAction::ToggleOverlay)
                } else if ev.id == capture_id {
                    Some(TrayAction::CaptureAndAsk)
                } else if ev.id == settings_id {
                    Some(TrayAction::OpenSettings)
                } else if ev.id == quit_id {
                    Some(TrayAction::Quit)
                } else {
                    None
                };
                if let Some(act) = action {
                    let _ = menu_tx.send(AppEvent::TrayAction(act));
                    menu_ctx.request_repaint();
                }
            })));

            let tray_icon = TrayIconImage::from_rgba(icon_rgba, icon_w, icon_h)
                .ok()
                .and_then(|icon| {
                    TrayIconBuilder::new()
                        .with_menu(Box::new(tray_menu))
                        .with_tooltip(format!(
                            "SideQuest v{} — Game Companion",
                            env!("CARGO_PKG_VERSION")
                        ))
                        .with_icon(icon)
                        .build()
                        .ok()
                });

            Ok(Box::new(SideQuestApp::new(
                cc,
                runtime,
                config,
                api_key,
                hotkey_manager,
                toggle_hk,
                capture_hk,
                hotkey_error,
                tray_icon,
                event_tx,
                event_rx,
                demo_mode,
            )))
        }),
    )
}
