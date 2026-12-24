use std::io::Cursor;

use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, RgbaImage};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CaptureError {
    #[error("No target window or monitor available for capture")]
    NoTarget,
    #[error("Capture failed: {0}")]
    Backend(String),
    #[error("Image encoding failed: {0}")]
    Encode(String),
}

/// Processed screenshot ready for UI thumbnail preview and AI upload.
#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub encoded_bytes: Vec<u8>,
    pub mime_type: String,
    pub width: u32,
    pub height: u32,
    pub rgba_preview: Vec<u8>,
    pub preview_width: u32,
    pub preview_height: u32,
}

/// Downscales an RGBA image so its longest edge is at most `max_edge`, then encodes to JPEG
/// (and creates a small RGBA thumbnail for lightweight UI display).
pub fn process_rgba_frame(
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    max_edge: u32,
) -> Result<CapturedFrame, CaptureError> {
    let raw = RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| CaptureError::Encode("RGBA buffer dimensions mismatch".into()))?;

    let img = DynamicImage::ImageRgba8(raw);
    let max_edge = max_edge.max(320);

    let resized = if width > max_edge || height > max_edge {
        img.resize(max_edge, max_edge, FilterType::Triangle)
    } else {
        img
    };

    let out_w = resized.width();
    let out_h = resized.height();

    // Encode as JPEG for compact, fast multimodal uploads.
    let rgb = resized.to_rgb8();
    let mut encoded_bytes = Vec::new();
    let mut cursor = Cursor::new(&mut encoded_bytes);
    DynamicImage::ImageRgb8(rgb)
        .write_to(&mut cursor, ImageFormat::Jpeg)
        .map_err(|e| CaptureError::Encode(e.to_string()))?;

    // Tiny preview thumbnail (max 192px) for the overlay context strip.
    let thumb = resized.resize(192, 108, FilterType::Triangle).to_rgba8();
    let preview_width = thumb.width();
    let preview_height = thumb.height();
    let rgba_preview = thumb.into_raw();

    Ok(CapturedFrame {
        encoded_bytes,
        mime_type: "image/jpeg".to_string(),
        width: out_w,
        height: out_h,
        rgba_preview,
        preview_width,
        preview_height,
    })
}

/// Captures a single frame from the target HWND (or primary monitor if `hwnd` is None/invalid).
pub fn capture_single_frame(
    target_hwnd: Option<usize>,
    max_edge: u32,
) -> Result<CapturedFrame, CaptureError> {
    #[cfg(windows)]
    {
        win_capture::capture_once(target_hwnd, max_edge)
    }
    #[cfg(not(windows))]
    {
        let _ = (target_hwnd, max_edge);
        Err(CaptureError::NoTarget)
    }
}

#[cfg(windows)]
mod win_capture {
    use std::ffi::c_void;
    use std::sync::mpsc;

    use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
    use windows_capture::frame::Frame;
    use windows_capture::graphics_capture_api::InternalCaptureControl;
    use windows_capture::monitor::Monitor;
    use windows_capture::settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
        MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
    };
    use windows_capture::window::Window;

    use super::{CaptureError, CapturedFrame, process_rgba_frame};

    struct RawCapture {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    }

    struct OneShotHandler {
        tx: Option<mpsc::Sender<Result<RawCapture, CaptureError>>>,
    }

    impl GraphicsCaptureApiHandler for OneShotHandler {
        type Flags = mpsc::Sender<Result<RawCapture, CaptureError>>;
        type Error = Box<dyn std::error::Error + Send + Sync>;

        fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
            Ok(Self {
                tx: Some(ctx.flags),
            })
        }

        fn on_frame_arrived(
            &mut self,
            frame: &mut Frame,
            capture_control: InternalCaptureControl,
        ) -> Result<(), Self::Error> {
            let width = frame.width();
            let height = frame.height();

            let result = match frame.buffer() {
                Ok(buf) => {
                    let mut scratch = Vec::new();
                    let bytes = buf.as_nopadding_buffer(&mut scratch);
                    Ok(RawCapture {
                        rgba: bytes.to_vec(),
                        width,
                        height,
                    })
                }
                Err(e) => Err(CaptureError::Backend(e.to_string())),
            };

            if let Some(tx) = self.tx.take() {
                let _ = tx.send(result);
            }
            capture_control.stop();
            Ok(())
        }

        fn on_closed(&mut self) -> Result<(), Self::Error> {
            if let Some(tx) = self.tx.take() {
                let _ = tx.send(Err(CaptureError::Backend(
                    "Capture closed before receiving a frame".into(),
                )));
            }
            Ok(())
        }
    }

    pub(super) fn capture_once(
        target_hwnd: Option<usize>,
        max_edge: u32,
    ) -> Result<CapturedFrame, CaptureError> {
        let (tx, rx) = mpsc::channel();

        if let Some(hwnd) = target_hwnd
            && hwnd != 0
        {
            let window = Window::from_raw_hwnd(hwnd as *mut c_void);
            if window.is_valid() {
                let settings = Settings::new(
                    window,
                    CursorCaptureSettings::WithoutCursor,
                    DrawBorderSettings::WithoutBorder,
                    SecondaryWindowSettings::Default,
                    MinimumUpdateIntervalSettings::Default,
                    DirtyRegionSettings::Default,
                    ColorFormat::Rgba8,
                    tx.clone(),
                );
                if OneShotHandler::start(settings).is_ok()
                    && let Ok(Ok(raw)) = rx.recv()
                {
                    return process_rgba_frame(raw.rgba, raw.width, raw.height, max_edge);
                }
            }
        }

        let monitor = Monitor::primary().map_err(|_| CaptureError::NoTarget)?;
        let (mtx, mrx) = mpsc::channel();
        let settings = Settings::new(
            monitor,
            CursorCaptureSettings::WithoutCursor,
            DrawBorderSettings::WithoutBorder,
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Default,
            DirtyRegionSettings::Default,
            ColorFormat::Rgba8,
            mtx,
        );
        OneShotHandler::start(settings).map_err(|e| CaptureError::Backend(e.to_string()))?;
        let raw = mrx
            .recv()
            .map_err(|e| CaptureError::Backend(e.to_string()))??;
        process_rgba_frame(raw.rgba, raw.width, raw.height, max_edge)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downscales_4k_frame_within_max_edge() {
        let w = 3840u32;
        let h = 2160u32;
        let rgba = vec![128u8; (w * h * 4) as usize];

        let frame = process_rgba_frame(rgba, w, h, 1280).expect("should process 4K frame");
        assert!(frame.width <= 1280);
        assert!(frame.height <= 1280);
        assert_eq!(frame.mime_type, "image/jpeg");
        assert!(!frame.encoded_bytes.is_empty());
        assert!(frame.preview_width <= 192);
        assert!(frame.preview_height <= 108);
    }
}
