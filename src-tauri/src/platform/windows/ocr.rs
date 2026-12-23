use crate::platform::traits::{
    CapturedFrame, OcrEngine as OcrEngineTrait, OcrOutput, swap_rb_channels_in_place,
};
use std::time::Instant;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::core::HSTRING;

/// Zero-dependency local Windows 10/11 OCR fast-path (`Windows.Media.Ocr`).
#[derive(Default)]
pub struct WindowsOcrEngine;

/// Balances `CoInitializeEx` on this thread and uninitializes only when this call succeeded
/// (`S_OK` or `S_FALSE`), never uninitializing another component's apartment on `RPC_E_CHANGED_MODE`.
struct ComApartmentGuard(bool);

impl Drop for ComApartmentGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: paired with a successful CoInitializeEx on this same thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// Scales `(width, height)` down to fit inside `max_dim` while preserving aspect ratio.
fn ocr_target_size(width: u32, height: u32, max_dim: u32) -> (u32, u32) {
    if max_dim == 0 || (width <= max_dim && height <= max_dim) {
        return (width, height);
    }
    let max_dim = u64::from(max_dim);
    let longest = u64::from(width.max(height)).max(1);
    let scale = |side: u32| ((u64::from(side) * max_dim + longest / 2) / longest).max(1) as u32;
    (scale(width), scale(height))
}

impl OcrEngineTrait for WindowsOcrEngine {
    fn extract_text(&self, frame: &CapturedFrame) -> Result<OcrOutput, String> {
        let started = Instant::now();
        if frame.width == 0 || frame.height == 0 || frame.rgba.is_empty() {
            return Err("empty image frame passed to OCR".to_string());
        }

        // Initialize COM MTA on worker thread if not already initialized. S_OK and S_FALSE both
        // require a matching CoUninitialize on this thread.
        let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let _com_guard = ComApartmentGuard(initialized);

        // Resize oversized frames before building the SoftwareBitmap so Windows OCR accepts them.
        let max_dim = OcrEngine::MaxImageDimension().unwrap_or(0);
        let (width, height) = ocr_target_size(frame.width, frame.height, max_dim);
        let mut bgra = if (width, height) != (frame.width, frame.height) {
            let view = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(
                frame.width,
                frame.height,
                frame.rgba.as_slice(),
            )
            .ok_or_else(|| "invalid RGBA frame buffer dimensions for OCR".to_string())?;
            image::imageops::resize(&view, width, height, image::imageops::FilterType::Triangle)
                .into_raw()
        } else {
            frame.rgba.clone()
        };
        // Convert RGBA input to BGRA8 expected by WinRT SoftwareBitmap.
        swap_rb_channels_in_place(&mut bgra);

        let ibuffer = CryptographicBuffer::CreateFromByteArray(&bgra)
            .map_err(|e| format!("CryptographicBuffer failed: {e}"))?;
        let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
            &ibuffer,
            BitmapPixelFormat::Bgra8,
            width as i32,
            height as i32,
            BitmapAlphaMode::Ignore,
        )
        .map_err(|e| format!("SoftwareBitmap creation failed: {e}"))?;

        let engine = OcrEngine::TryCreateFromUserProfileLanguages()
            .or_else(|_| {
                let lang = Language::CreateLanguage(&HSTRING::from("en-US"))?;
                OcrEngine::TryCreateFromLanguage(&lang)
            })
            .map_err(|e| format!("failed creating Windows OcrEngine: {e}"))?;

        let async_op = engine
            .RecognizeAsync(&bitmap)
            .map_err(|e| format!("RecognizeAsync start failed: {e}"))?;
        let ocr_result = async_op
            .join()
            .map_err(|e| format!("RecognizeAsync execution failed: {e}"))?;
        let lines = ocr_result
            .Lines()
            .map_err(|e| format!("failed reading OCR lines: {e}"))?;

        let mut collected = Vec::new();
        for line in &lines {
            if let Ok(text) = line.Text() {
                let s = text.to_string_lossy();
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    collected.push(trimmed.to_string());
                }
            }
        }

        let line_count = collected.len();
        Ok(OcrOutput {
            text: collected.join("\n"),
            elapsed_ms: started.elapsed().as_millis() as u64,
            line_count,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocr_target_size_limits_longest_side_and_keeps_aspect_ratio() {
        assert_eq!(ocr_target_size(1920, 1080, 2600), (1920, 1080));
        assert_eq!(ocr_target_size(1920, 1080, 0), (1920, 1080));
        assert_eq!(ocr_target_size(5200, 2600, 2600), (2600, 1300));
        assert_eq!(ocr_target_size(2600, 5200, 2600), (1300, 2600));
        assert_eq!(ocr_target_size(20000, 1, 2600), (2600, 1));
    }
}
