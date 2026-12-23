use crate::platform::traits::{
    CaptureRect, CapturedFrame, ScreenGrabber, swap_rb_channels_in_place,
};
use image::{ImageFormat, imageops};
use sha2::{Digest, Sha256};
use std::io::Cursor;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, GetMonitorInfoW,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};

/// Normalizes logical capture coordinates by monitor DPI scale factor relative to a base origin and clamps to desktop bounds.
pub fn resolve_physical_rect_with_origin(
    rect: Option<CaptureRect>,
    desktop: CaptureRect,
    origin_override: Option<(i32, i32)>,
    scale_factor: f64,
) -> CaptureRect {
    let Some(logical) = rect else {
        return desktop;
    };

    let physical = physical_selection_unclamped(logical, desktop, origin_override, scale_factor);
    let (phys_x, phys_y) = (physical.x, physical.y);
    let (phys_w, phys_h) = (physical.width as i32, physical.height as i32);

    let max_right = desktop.x.saturating_add(desktop.width as i32);
    let max_bottom = desktop.y.saturating_add(desktop.height as i32);

    let clamped_x = phys_x.clamp(desktop.x, max_right.saturating_sub(1));
    let clamped_y = phys_y.clamp(desktop.y, max_bottom.saturating_sub(1));
    let trimmed_w = phys_w.saturating_sub(clamped_x.saturating_sub(phys_x));
    let trimmed_h = phys_h.saturating_sub(clamped_y.saturating_sub(phys_y));
    let clamped_w = trimmed_w.min(max_right - clamped_x).max(1) as u32;
    let clamped_h = trimmed_h.min(max_bottom - clamped_y).max(1) as u32;

    CaptureRect {
        x: clamped_x,
        y: clamped_y,
        width: clamped_w,
        height: clamped_h,
    }
}

/// Computes physical selection bounds before clamping so callers can reject off-desktop selections.
fn physical_selection_unclamped(
    logical: CaptureRect,
    desktop: CaptureRect,
    origin_override: Option<(i32, i32)>,
    scale_factor: f64,
) -> CaptureRect {
    let scale = if scale_factor.is_finite() && scale_factor > 0.25 {
        scale_factor
    } else {
        1.0
    };
    let (base_x, base_y) = origin_override.unwrap_or((desktop.x, desktop.y));
    let phys_x = base_x.saturating_add((f64::from(logical.x) * scale).round() as i32);
    let phys_y = base_y.saturating_add((f64::from(logical.y) * scale).round() as i32);
    let phys_w = ((f64::from(logical.width) * scale).round() as i32).max(1) as u32;
    let phys_h = ((f64::from(logical.height) * scale).round() as i32).max(1) as u32;
    CaptureRect {
        x: phys_x,
        y: phys_y,
        width: phys_w,
        height: phys_h,
    }
}

fn rects_overlap(first: CaptureRect, second: CaptureRect) -> bool {
    let right_of = |r: CaptureRect| i64::from(r.x) + i64::from(r.width);
    let bottom_of = |r: CaptureRect| i64::from(r.y) + i64::from(r.height);
    let left = i64::from(first.x).max(i64::from(second.x));
    let top = i64::from(first.y).max(i64::from(second.y));
    let right = right_of(first).min(right_of(second));
    let bottom = bottom_of(first).min(bottom_of(second));
    right > left && bottom > top
}

/// Normalizes logical capture coordinates by monitor DPI scale factor and clamps to desktop bounds.
pub fn resolve_physical_rect(
    rect: Option<CaptureRect>,
    desktop: CaptureRect,
    scale_factor: f64,
) -> CaptureRect {
    resolve_physical_rect_with_origin(rect, desktop, None, scale_factor)
}

/// Area of a full-screen capture (no rect): the monitor under the mouse pointer, the same monitor
/// the region snip opens on, clipped to the desktop. Before, it was the whole virtual desktop, so
/// with two or three monitors the image was shrunk until its text could not be read.
pub fn full_screen_rect(monitor: Option<CaptureRect>, desktop: CaptureRect) -> CaptureRect {
    let Some(monitor) = monitor else {
        return desktop;
    };
    let right_of = |r: &CaptureRect| i64::from(r.x) + i64::from(r.width);
    let bottom_of = |r: &CaptureRect| i64::from(r.y) + i64::from(r.height);
    let left = i64::from(monitor.x.max(desktop.x));
    let top = i64::from(monitor.y.max(desktop.y));
    let right = right_of(&monitor).min(right_of(&desktop));
    let bottom = bottom_of(&monitor).min(bottom_of(&desktop));
    if right <= left || bottom <= top {
        return desktop;
    }
    CaptureRect {
        x: left as i32,
        y: top as i32,
        width: (right - left) as u32,
        height: (bottom - top) as u32,
    }
}

/// Scales a size down to fit inside a `max_dim` square and keeps the aspect ratio. Before, only
/// the width was limited, so a tall image (a portrait monitor) was not made smaller.
pub fn fit_within(width: u32, height: u32, max_dim: u32) -> (u32, u32) {
    let max_dim = u64::from(max_dim.max(1));
    let longest = u64::from(width.max(height));
    if longest <= max_dim {
        return (width, height);
    }
    let scale = |side: u32| ((u64::from(side) * max_dim + longest / 2) / longest).max(1) as u32;
    (scale(width), scale(height))
}

/// Computes a fast perceptual digest over a spatial byte sample to drop identical live-watch frames.
pub fn frame_fingerprint(rgba: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update((rgba.len() as u64).to_le_bytes());
    // 4093 is prime, so stepping by 4093 bytes is coprime to power-of-two and common display
    // widths. Successive samples rotate across pixel columns instead of re-sampling one fixed
    // column like a 64-byte chunk stride did.
    for byte in rgba.iter().step_by(4093) {
        hasher.update([*byte]);
    }
    // Also sample 64 evenly spaced small blocks so low-offset edits near byte 0 are covered.
    for slot in 0..64usize {
        let start = slot.saturating_mul(rgba.len()) / 64;
        if start < rgba.len() {
            let end = (start + 32).min(rgba.len());
            hasher.update((start as u64).to_le_bytes());
            hasher.update(&rgba[start..end]);
        }
    }
    hasher.finalize().into()
}

/// Compresses and caps oversized screenshots into compact JPEG bytes for multimodal LLM fallback.
pub fn encode_frame_jpeg(
    frame: &CapturedFrame,
    max_dim: u32,
    quality: u8,
) -> Result<Vec<u8>, String> {
    // Borrow the frame slice directly instead of cloning the full RGBA buffer.
    let view = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(
        frame.width,
        frame.height,
        frame.rgba.as_slice(),
    )
    .ok_or_else(|| "invalid RGBA frame buffer dimensions".to_string())?;

    let (width, height) = fit_within(frame.width, frame.height, max_dim);
    let rgb = if (width, height) != (frame.width, frame.height) {
        let resized = imageops::resize(&view, width, height, imageops::FilterType::Triangle);
        image::DynamicImage::ImageRgba8(resized).into_rgb8()
    } else {
        // Convert straight to packed RGB from the borrowed view without an intermediate RGBA copy.
        let mut rgb = image::RgbImage::new(width, height);
        for y in 0..height {
            for x in 0..width {
                let px = view.get_pixel(x, y);
                rgb.put_pixel(x, y, image::Rgb([px[0], px[1], px[2]]));
            }
        }
        rgb
    };

    let mut out = Cursor::new(Vec::new());
    let mut encoder =
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(50, 95));
    encoder
        .encode_image(&rgb)
        .map_err(|e| format!("failed encoding capture JPEG: {e}"))?;
    let _ = ImageFormat::Jpeg;
    Ok(out.into_inner())
}

#[derive(Default)]
pub struct WindowsScreenGrabber {
    pub scale_factor: f64,
    pub origin_override: Option<(i32, i32)>,
}

impl WindowsScreenGrabber {
    pub fn with_scale(scale_factor: f64) -> Self {
        Self {
            scale_factor,
            origin_override: None,
        }
    }

    pub fn with_scale_and_origin(scale_factor: f64, origin_override: Option<(i32, i32)>) -> Self {
        Self {
            scale_factor,
            origin_override,
        }
    }

    pub fn virtual_desktop_bounds() -> CaptureRect {
        unsafe {
            let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let w = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1) as u32;
            let h = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1) as u32;
            CaptureRect {
                x,
                y,
                width: w,
                height: h,
            }
        }
    }

    /// Physical bounds of the monitor under the mouse pointer (the nearest one when the pointer
    /// is off every monitor). None when the pointer position is not available.
    pub fn cursor_monitor_bounds() -> Option<CaptureRect> {
        unsafe {
            let mut cursor = POINT::default();
            GetCursorPos(&mut cursor).ok()?;
            let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            if monitor.is_invalid() {
                return None;
            }
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return None;
            }
            let r = info.rcMonitor;
            Some(CaptureRect {
                x: r.left,
                y: r.top,
                width: r.right.saturating_sub(r.left).max(1) as u32,
                height: r.bottom.saturating_sub(r.top).max(1) as u32,
            })
        }
    }
}

impl ScreenGrabber for WindowsScreenGrabber {
    fn capture_screen(&self, rect: Option<CaptureRect>) -> Result<CapturedFrame, String> {
        let desktop = Self::virtual_desktop_bounds();
        let target = if let Some(logical) = rect {
            let unclamped = physical_selection_unclamped(
                logical,
                desktop,
                self.origin_override,
                self.scale_factor,
            );
            if !rects_overlap(unclamped, desktop) {
                return Err("Capture region is outside the screen bounds.".into());
            }
            resolve_physical_rect_with_origin(
                Some(logical),
                desktop,
                self.origin_override,
                self.scale_factor,
            )
        } else {
            full_screen_rect(Self::cursor_monitor_bounds(), desktop)
        };
        let width = target.width as i32;
        let height = target.height as i32;

        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                return Err("GetDC(NULL) failed".to_string());
            }
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            if mem_dc.is_invalid() {
                let _ = ReleaseDC(None, screen_dc);
                return Err("CreateCompatibleDC failed".to_string());
            }
            let bitmap = CreateCompatibleBitmap(screen_dc, width, height);
            if bitmap.is_invalid() {
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                return Err("CreateCompatibleBitmap failed".to_string());
            }

            let old_obj = SelectObject(mem_dc, bitmap.into());
            let blt_res = BitBlt(
                mem_dc,
                0,
                0,
                width,
                height,
                Some(screen_dc),
                target.x,
                target.y,
                SRCCOPY | CAPTUREBLT,
            );

            let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
            let mut bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height, // Top-down scanlines
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let scanlines = GetDIBits(
                mem_dc,
                bitmap,
                0,
                target.height,
                Some(pixels.as_mut_ptr().cast()),
                &mut bi,
                DIB_RGB_COLORS,
            );

            let _ = SelectObject(mem_dc, old_obj);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);

            if blt_res.is_err() || scanlines == 0 {
                return Err("BitBlt/GetDIBits screen capture failed".to_string());
            }

            // Convert Win32 BGRA pixels to standard RGBA order with opaque alpha.
            swap_rb_channels_in_place(&mut pixels);
            for px in pixels.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }

            Ok(CapturedFrame {
                width: target.width,
                height: target.height,
                scale_factor: self.scale_factor,
                rgba: pixels,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_physical_rect_scales_hidpi_and_clamps_to_desktop() {
        let desktop = CaptureRect {
            x: 0,
            y: 0,
            width: 3840,
            height: 2160,
        };
        let logical = CaptureRect {
            x: 100,
            y: 200,
            width: 800,
            height: 600,
        };
        let scaled = resolve_physical_rect(Some(logical), desktop, 1.5);
        assert_eq!(
            scaled,
            CaptureRect {
                x: 150,
                y: 300,
                width: 1200,
                height: 900,
            }
        );

        let overflowing = CaptureRect {
            x: 3600,
            y: 2000,
            width: 900,
            height: 900,
        };
        let clamped = resolve_physical_rect(Some(overflowing), desktop, 1.0);
        assert_eq!(clamped.x, 3600);
        assert_eq!(clamped.width, 240);
        assert_eq!(clamped.height, 160);
    }

    #[test]
    fn resolve_physical_rect_with_monitor_origin_maps_secondary_display() {
        let desktop = CaptureRect {
            x: -1920,
            y: 0,
            width: 3840,
            height: 1080,
        };
        let logical = CaptureRect {
            x: 100,
            y: 50,
            width: 400,
            height: 300,
        };
        let mapped = resolve_physical_rect_with_origin(Some(logical), desktop, Some((0, 0)), 1.0);
        assert_eq!(
            mapped,
            CaptureRect {
                x: 100,
                y: 50,
                width: 400,
                height: 300,
            }
        );

        // Overhanging left/top selection trims cropped pixels rather than shifting the rectangle right/down.
        let clipped = resolve_physical_rect_with_origin(
            Some(CaptureRect {
                x: -150,
                y: -20,
                width: 250,
                height: 120,
            }),
            CaptureRect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            Some((0, 0)),
            1.0,
        );
        assert_eq!(
            clipped,
            CaptureRect {
                x: 0,
                y: 0,
                width: 100,
                height: 100,
            }
        );
    }

    fn rect(x: i32, y: i32, width: u32, height: u32) -> CaptureRect {
        CaptureRect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn full_screen_capture_takes_one_monitor_not_the_whole_desktop() {
        // Two 1920x1080 monitors, the second one left of the primary.
        let desktop = rect(-1920, 0, 3840, 1080);
        let left_monitor = rect(-1920, 0, 1920, 1080);
        assert_eq!(full_screen_rect(Some(left_monitor), desktop), left_monitor);
        // No pointer position: fall back to the whole desktop, as before.
        assert_eq!(full_screen_rect(None, desktop), desktop);
        // A monitor rect that is partly outside the desktop is clipped to it.
        assert_eq!(
            full_screen_rect(Some(rect(1000, -100, 1920, 1280)), rect(0, 0, 1920, 1080)),
            rect(1000, 0, 920, 1080)
        );
        // A monitor rect outside the desktop is not used.
        assert_eq!(
            full_screen_rect(Some(rect(5000, 0, 1920, 1080)), desktop),
            desktop
        );
    }

    #[test]
    fn size_cap_limits_both_sides_and_keeps_the_aspect_ratio() {
        assert_eq!(fit_within(3840, 1080, 1600), (1600, 450));
        // Portrait monitor: before, nothing was scaled because only the width was checked.
        assert_eq!(fit_within(1080, 1920, 1600), (900, 1600));
        // Two monitors on top of each other.
        assert_eq!(fit_within(1920, 2160, 1600), (1422, 1600));
        assert_eq!(fit_within(800, 600, 1600), (800, 600));
        assert_eq!(fit_within(20_000, 1, 1600), (1600, 1));
    }

    #[test]
    fn encoded_jpeg_fits_inside_the_size_cap() {
        use image::GenericImageView;
        let encoded_size = |width: u32, height: u32| {
            let frame = CapturedFrame {
                width,
                height,
                scale_factor: 1.0,
                rgba: vec![128; (width * height * 4) as usize],
            };
            let jpeg = encode_frame_jpeg(&frame, 120, 84).expect("encode");
            image::load_from_memory(&jpeg).expect("decode").dimensions()
        };
        assert_eq!(encoded_size(60, 240), (30, 120));
        assert_eq!(encoded_size(240, 60), (120, 30));
        assert_eq!(encoded_size(50, 40), (50, 40));
    }

    #[test]
    fn frame_fingerprint_changes_when_pixel_buffer_changes() {
        let a = vec![12u8; 4096];
        let mut b = a.clone();
        b[1024] = 99;
        assert_ne!(frame_fingerprint(&a), frame_fingerprint(&b));
    }

    #[test]
    fn frame_fingerprint_catches_column_bands_missed_by_old_fixed_stride() {
        // 1920x100 RGBA frame (row stride 7680 bytes, not a multiple of 64).
        let baseline = vec![0u8; 4 * 1920 * 100];
        let mut changed = baseline.clone();
        for (index, byte) in changed.iter_mut().enumerate() {
            // Old code hashed only chunks [256k, 256k + 64), so offsets with mod 256 in 64..128
            // were never read by it.
            if index % 256 >= 64 && index % 256 < 128 {
                *byte = 200;
            }
        }

        let mut old_hasher = Sha256::new();
        for chunk in baseline.chunks(64).step_by(4) {
            old_hasher.update(chunk);
        }
        let old_baseline: [u8; 32] = old_hasher.finalize().into();
        let mut new_old_hasher = Sha256::new();
        for chunk in changed.chunks(64).step_by(4) {
            new_old_hasher.update(chunk);
        }
        let old_changed: [u8; 32] = new_old_hasher.finalize().into();
        assert_eq!(
            old_baseline, old_changed,
            "fixture must evade the old stride"
        );

        assert_ne!(frame_fingerprint(&baseline), frame_fingerprint(&changed));
    }

    #[test]
    fn off_desktop_selection_is_detected_before_clamping() {
        let desktop = rect(0, 0, 1920, 1080);
        let outside = physical_selection_unclamped(rect(5000, 10, 400, 300), desktop, None, 1.0);
        assert!(!rects_overlap(outside, desktop));
        assert_eq!(
            resolve_physical_rect(Some(rect(5000, 10, 400, 300)), desktop, 1.0),
            rect(1919, 10, 1, 300)
        );

        let overlapping =
            physical_selection_unclamped(rect(-50, -40, 200, 100), desktop, None, 1.0);
        assert!(rects_overlap(overlapping, desktop));

        // capture_screen rejects off-desktop selections before creating any GDI handles.
        let err = WindowsScreenGrabber::default()
            .capture_screen(Some(rect(50_000, 50_000, 200, 200)))
            .expect_err("far off-desktop rect must be rejected");
        assert_eq!(err, "Capture region is outside the screen bounds.");
    }
}
