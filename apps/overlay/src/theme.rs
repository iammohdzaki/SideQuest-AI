use eframe::egui::{self, Color32, CornerRadius, Stroke};

pub const ACCENT_CYAN: Color32 = Color32::from_rgb(56, 189, 248);
pub const ACCENT_INDIGO: Color32 = Color32::from_rgb(99, 102, 241);
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(241, 245, 249);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(148, 163, 184);
pub const SUCCESS_GREEN: Color32 = Color32::from_rgb(52, 211, 153);
pub const WARN_AMBER: Color32 = Color32::from_rgb(251, 191, 36);
pub const ERROR_ROSE: Color32 = Color32::from_rgb(251, 113, 133);

pub fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    ctx.set_fonts(fonts);
}

pub fn apply_hud_visuals(ctx: &egui::Context) {
    configure_fonts(ctx);

    let mut visuals = egui::Visuals::dark();
    // Keep popups, ComboBox dropdowns, and tooltips crisp and opaque dark slate.
    // The root window stays transparent via `clear_color()` + `CentralPanel::frame(NONE)`.
    visuals.window_fill = Color32::from_rgba_unmultiplied(15, 20, 30, 248);
    visuals.window_stroke = Stroke::new(
        1.0,
        Color32::from_rgba_unmultiplied(
            ACCENT_INDIGO.r(),
            ACCENT_INDIGO.g(),
            ACCENT_INDIGO.b(),
            140,
        ),
    );
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.panel_fill = Color32::from_rgba_unmultiplied(15, 20, 30, 245);
    visuals.extreme_bg_color = Color32::from_rgba_unmultiplied(10, 14, 22, 240);
    visuals.faint_bg_color = Color32::from_rgba_unmultiplied(30, 41, 59, 210);

    visuals.widgets.noninteractive.bg_fill = Color32::from_rgba_unmultiplied(20, 26, 38, 220);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = Color32::from_rgba_unmultiplied(30, 41, 59, 200);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = Color32::from_rgba_unmultiplied(51, 65, 85, 225);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, ACCENT_CYAN);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = Color32::from_rgba_unmultiplied(56, 189, 248, 60);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(56, 189, 248, 85);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT_CYAN);

    ctx.set_visuals(visuals);
}

pub fn hud_card_frame(opacity: f32) -> egui::Frame {
    let alpha = (opacity.clamp(0.65, 0.98) * 255.0).round() as u8;
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(13, 16, 23, alpha))
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(
                ACCENT_INDIGO.r(),
                ACCENT_INDIGO.g(),
                ACCENT_INDIGO.b(),
                95,
            ),
        ))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(12))
}

/// Generates a 64x64 4x-supersampled RGBA emblem icon for the system tray and window.
pub fn generate_app_icon_rgba() -> (Vec<u8>, u32, u32) {
    let size = 64u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let half = size as f32 * 0.5;
    let inv = 1.0 / size as f32;

    for y in 0..size {
        for x in 0..size {
            let mut acc = [0.0f32; 4];
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = (x as f32 + (sx as f32 + 0.5) * 0.25 - half) * (2.0 * inv);
                    let py = (y as f32 + (sy as f32 + 0.5) * 0.25 - half) * (2.0 * inv);
                    let sample = sample_emblem(px, py);
                    acc[0] += sample[0] * sample[3];
                    acc[1] += sample[1] * sample[3];
                    acc[2] += sample[2] * sample[3];
                    acc[3] += sample[3];
                }
            }
            let a = (acc[3] / 16.0).clamp(0.0, 1.0);
            let idx = ((y * size + x) * 4) as usize;
            if a > 0.001 {
                rgba[idx] = ((acc[0] / acc[3]) * 255.0).round().clamp(0.0, 255.0) as u8;
                rgba[idx + 1] = ((acc[1] / acc[3]) * 255.0).round().clamp(0.0, 255.0) as u8;
                rgba[idx + 2] = ((acc[2] / acc[3]) * 255.0).round().clamp(0.0, 255.0) as u8;
                rgba[idx + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    (rgba, size, size)
}

fn sample_emblem(nx: f32, ny: f32) -> [f32; 4] {
    let squircle = (nx.abs().powi(4) + ny.abs().powi(4)).powf(0.25);
    if squircle > 0.90 {
        return [0.0, 0.0, 0.0, 0.0];
    }

    let grad = ((ny + 0.9) * 0.55).clamp(0.0, 1.0);
    let mut r = 0.06 + 0.04 * (1.0 - grad);
    let mut g = 0.08 + 0.05 * (1.0 - grad);
    let mut b = 0.16 + 0.10 * grad;

    if squircle > 0.78 {
        let rim = ((nx - ny) * 0.5 + 0.5).clamp(0.0, 1.0);
        r = 0.22 * rim + 0.39 * (1.0 - rim);
        g = 0.74 * rim + 0.40 * (1.0 - rim);
        b = 0.97;
        return [r, g, b, 1.0];
    }

    let dist = (nx * nx + ny * ny).sqrt();
    let glow = (1.0 - (dist / 0.72)).clamp(0.0, 1.0).powi(2) * 0.28;
    r += 0.22 * glow;
    g += 0.74 * glow;
    b += 0.97 * glow;

    let ax = nx.abs();
    let ay = ny.abs();
    let star_outer = (ax.powf(0.62) + ay.powf(0.62)) <= 0.56f32.powf(0.62);
    let center_gem = (ax + ay) <= 0.17;
    if star_outer {
        if center_gem {
            return [0.95, 0.98, 1.0, 1.0];
        }
        let bevel = if nx + ny < 0.0 { 1.0 } else { 0.78 };
        return [0.22 * bevel, 0.78 * bevel, 0.98 * bevel, 1.0];
    }

    [r, g, b, 1.0]
}
