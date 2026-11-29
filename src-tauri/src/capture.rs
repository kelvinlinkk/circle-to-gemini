use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use image::{
    codecs::jpeg::JpegEncoder,
    codecs::png::{CompressionType, FilterType, PngEncoder},
    ImageEncoder, RgbImage, RgbaImage,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::ffi::c_void;
use std::mem::size_of;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowRectNorm {
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturePayload {
    pub preview_data_url: String,
    pub mon_width: u32,
    pub mon_height: u32,
    pub windows: Vec<WindowRectNorm>,
    pub mode: String, // "new" | "append"
}

pub struct CapturedScreen {
    pub rgba: RgbaImage,
    pub mon_x: i32,
    pub mon_y: i32,
    pub mon_w: u32,
    pub mon_h: u32,
    pub preview_data_url: String,
    pub windows: Vec<WindowRectNorm>,
}

#[cfg(target_os = "windows")]
pub fn capture_monitor_at_cursor() -> Result<CapturedScreen, String> {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    };
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, GetMonitorInfoW, MonitorFromPoint, ReleaseDC, SelectObject, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, MONITORINFO,
        MONITOR_DEFAULTTONEAREST, SRCCOPY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetCursorPos, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
        IsIconic, IsWindowVisible,
    };

    unsafe {
        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor).map_err(|e| format!("GetCursorPos 失敗: {e}"))?;

        let hmon = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return Err("GetMonitorInfoW 失敗".to_string());
        }

        let mon_rect = mi.rcMonitor;
        let mon_x = mon_rect.left;
        let mon_y = mon_rect.top;
        let mon_w = (mon_rect.right - mon_rect.left).max(1) as u32;
        let mon_h = (mon_rect.bottom - mon_rect.top).max(1) as u32;

        // Capture monitor bitmap via Win32 GDI BitBlt (physical pixels, 1:1 DPI crisp)
        let screen_dc = GetDC(HWND::default());
        if screen_dc.is_invalid() {
            return Err("無法取得螢幕 DC".to_string());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        let hbm = CreateCompatibleBitmap(screen_dc, mon_w as i32, mon_h as i32);
        let old_obj = SelectObject(mem_dc, hbm);

        let blt_res = BitBlt(
            mem_dc,
            0,
            0,
            mon_w as i32,
            mon_h as i32,
            screen_dc,
            mon_x,
            mon_y,
            SRCCOPY | CAPTUREBLT,
        );

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: mon_w as i32,
                biHeight: -(mon_h as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let pixel_count = (mon_w as usize) * (mon_h as usize);
        let mut bgra = vec![0u8; pixel_count * 4];
        let lines = GetDIBits(
            mem_dc,
            hbm,
            0,
            mon_h,
            Some(bgra.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );

        SelectObject(mem_dc, old_obj);
        let _ = DeleteObject(hbm);
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(HWND::default(), screen_dc);

        blt_res.map_err(|e| format!("BitBlt 截圖失敗: {e}"))?;
        if lines == 0 {
            return Err("GetDIBits 擷取像素失敗".to_string());
        }

        // Single-pass: convert BGRA -> RGBA in place AND build tight RGB buffer for fast JPEG
        // Avoids cloning the full 15MB+ RGBA buffer!
        let mut rgb = Vec::with_capacity(pixel_count * 3);
        for px in bgra.chunks_exact_mut(4) {
            let b = px[0];
            let g = px[1];
            let r = px[2];
            px[0] = r;
            px[2] = b;
            px[3] = 255;
            rgb.push(r);
            rgb.push(g);
            rgb.push(b);
        }

        let rgba = RgbaImage::from_raw(mon_w, mon_h, bgra)
            .ok_or_else(|| "建立 RgbaImage 失敗".to_string())?;
        let rgb_img = RgbImage::from_raw(mon_w, mon_h, rgb)
            .ok_or_else(|| "建立 RgbImage 失敗".to_string())?;

        // Enumerate visible windows in Z-order on this monitor for auto-snap
        struct EnumCtx {
            mon_rect: RECT,
            mon_w: f64,
            mon_h: f64,
            results: Vec<WindowRectNorm>,
        }

        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam.0 as *mut EnumCtx);
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return BOOL(1);
            }

            // Skip cloaked UWP / virtual desktop windows
            let mut cloaked: u32 = 0;
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut c_void,
                size_of::<u32>() as u32,
            );
            if cloaked != 0 {
                return BOOL(1);
            }

            let title_len = GetWindowTextLengthW(hwnd);
            if title_len <= 0 {
                return BOOL(1);
            }
            let mut buf = vec![0u16; (title_len + 1) as usize];
            let read = GetWindowTextW(hwnd, &mut buf);
            if read <= 0 {
                return BOOL(1);
            }
            let title = String::from_utf16_lossy(&buf[..read as usize]);
            if title == "Program Manager"
                || title == "Circle to Gemini Overlay"
                || title == "Circle to Gemini"
                || title == "Default IME"
                || title == "MSCTFIME UI"
                || title == "Windows Input Experience"
            {
                return BOOL(1);
            }

            let mut rect = RECT::default();
            let got_dwm = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut rect as *mut RECT as *mut c_void,
                size_of::<RECT>() as u32,
            )
            .is_ok();
            if !got_dwm && GetWindowRect(hwnd, &mut rect).is_err() {
                return BOOL(1);
            }

            let x1 = rect.left.max(ctx.mon_rect.left);
            let y1 = rect.top.max(ctx.mon_rect.top);
            let x2 = rect.right.min(ctx.mon_rect.right);
            let y2 = rect.bottom.min(ctx.mon_rect.bottom);
            let w = x2 - x1;
            let h = y2 - y1;

            if w >= 60 && h >= 60 {
                ctx.results.push(WindowRectNorm {
                    title,
                    x: (x1 - ctx.mon_rect.left) as f64 / ctx.mon_w,
                    y: (y1 - ctx.mon_rect.top) as f64 / ctx.mon_h,
                    w: w as f64 / ctx.mon_w,
                    h: h as f64 / ctx.mon_h,
                });
            }

            BOOL(1)
        }

        let mut ctx = EnumCtx {
            mon_rect,
            mon_w: mon_w as f64,
            mon_h: mon_h as f64,
            results: Vec::with_capacity(24),
        };
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut EnumCtx as isize));

        // Fast JPEG quality 88 preview encoding (~10ms) for instant overlay display
        let mut jpeg_bytes = Vec::with_capacity(pixel_count / 6);
        let mut enc = JpegEncoder::new_with_quality(&mut jpeg_bytes, 88);
        enc.encode_image(&rgb_img)
            .map_err(|e| format!("編碼預覽圖失敗: {e}"))?;

        let preview_data_url = format!("data:image/jpeg;base64,{}", BASE64.encode(&jpeg_bytes));

        Ok(CapturedScreen {
            rgba,
            mon_x,
            mon_y,
            mon_w,
            mon_h,
            preview_data_url,
            windows: ctx.results,
        })
    }
}

pub fn crop_normalized_to_png(
    raw: &RgbaImage,
    rx: f64,
    ry: f64,
    rw: f64,
    rh: f64,
) -> Result<(Vec<u8>, RgbaImage), String> {
    let img_w = raw.width() as f64;
    let img_h = raw.height() as f64;

    let x = (rx.clamp(0.0, 1.0) * img_w).round() as u32;
    let y = (ry.clamp(0.0, 1.0) * img_h).round() as u32;
    let mut w = (rw.clamp(0.0, 1.0) * img_w).round() as u32;
    let mut h = (rh.clamp(0.0, 1.0) * img_h).round() as u32;

    if x >= raw.width() || y >= raw.height() {
        return Err("選取區域超出螢幕範圍".to_string());
    }
    w = w.max(4).min(raw.width() - x);
    h = h.max(4).min(raw.height() - y);

    let cropped = image::imageops::crop_imm(raw, x, y, w, h).to_image();

    // Fast lossless PNG compression (3x faster than default while keeping 100% crisp text/formulas)
    let mut png_bytes = Vec::with_capacity((w as usize * h as usize) / 2);
    let encoder = PngEncoder::new_with_quality(
        &mut png_bytes,
        CompressionType::Fast,
        FilterType::Sub,
    );
    encoder
        .write_image(
            cropped.as_raw(),
            cropped.width(),
            cropped.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| format!("PNG 編碼失敗: {e}"))?;

    Ok((png_bytes, cropped))
}

pub fn copy_rgba_to_clipboard(img: &RgbaImage) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| format!("開啟剪貼簿失敗: {e}"))?;
    clipboard
        .set_image(arboard::ImageData {
            width: img.width() as usize,
            height: img.height() as usize,
            bytes: Cow::Borrowed(img.as_raw()),
        })
        .map_err(|e| format!("複製圖片到剪貼簿失敗: {e}"))
}

pub fn copy_png_base64_to_clipboard(base64_or_data_url: &str) -> Result<(), String> {
    let pure_b64 = strip_data_url_prefix(base64_or_data_url);
    let png_bytes = BASE64
        .decode(pure_b64)
        .map_err(|e| format!("Base64 解碼失敗: {e}"))?;
    let dyn_img = image::load_from_memory(&png_bytes).map_err(|e| format!("圖片解碼失敗: {e}"))?;
    copy_rgba_to_clipboard(&dyn_img.to_rgba8())
}

pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| format!("開啟剪貼簿失敗: {e}"))?;
    clipboard
        .set_text(text.to_string())
        .map_err(|e| format!("複製文字到剪貼簿失敗: {e}"))
}

pub fn strip_data_url_prefix(input: &str) -> &str {
    if let Some(idx) = input.find("base64,") {
        &input[idx + 7..]
    } else {
        input
    }
}
