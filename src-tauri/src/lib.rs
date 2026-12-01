mod agy;
mod autostart;
mod browser_app;
mod capture;
mod config;
mod context_analyzer;
mod gemini;
mod win_ocr;

use agy::{
    list_agy_models, ocr_via_agy, prune_old_captures, resolve_fast_cli_model, run_agy_json_prompt,
    run_agy_stream, run_agy_stream_with_prefix, AgyModelInfo,
};
use autostart::{is_autostart_enabled, set_autostart};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use browser_app::{open_gemini_browser_app, open_google_search_app, open_url_with_fallback};
use capture::{
    capture_monitor_at_cursor, copy_png_base64_to_clipboard, copy_rgba_to_clipboard,
    copy_text_to_clipboard, crop_normalized_to_png, CapturePayload, CapturedScreen,
};
use config::{
    load_conversations, load_settings, save_conversations_to_disk, save_settings_to_disk,
    AppSettings, Conversation,
};
use context_analyzer::{
    analyze_image_context, export_and_open_ics_file, SelectionContextResponse,
};
use gemini::{
    fetch_available_models, generate_ar_json_fast, ocr_extract, run_stream_chat,
    run_stream_chat_with_prefix, StreamChatRequest, TurnInput,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WindowEvent, Wry,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use win_ocr::{
    is_clean_translatable_prose, recognize_blocks_fast, translate_blocks_fast_http, OcrWordBox,
};

struct AppState {
    settings: Mutex<AppSettings>,
    latest_capture: Mutex<Option<CapturedScreen>>,
    pending_payload: Mutex<Option<CapturePayload>>,
    panel_was_visible: AtomicBool,
    active_cancel: Mutex<Option<Arc<AtomicBool>>>,
    overlay_cancel: Mutex<Option<Arc<AtomicBool>>>,
    tray_capture_item: Mutex<Option<MenuItem<Wry>>>,
    tray_web_item: Mutex<Option<MenuItem<Wry>>>,
    tray_autostart_item: Mutex<Option<CheckMenuItem<Wry>>>,
    tray_icon: Mutex<Option<TrayIcon<Wry>>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommitSelectionRequest {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    action: String, // "ask" | "web_gemini" | "google_search" | "copy_image" | "save_image" | "append"
    prompt: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CropRectRequest {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OverlayInlineRequest {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    action: String, // "translate" | "latex" | "explain" | "ocr" | "ask"
    prompt: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OverlayInlineStarted {
    stream_id: String,
    image_data_url: String,
    prompt: String,
    model_label: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct EscalateToPanelRequest {
    image_data_url: String,
    prompt: String,
    response_text: String,
    agy_conversation_id: Option<String>,
    title: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CaptureActionEvent {
    image_data_url: String,
    action: String,
    prompt: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppendScreenshotEvent {
    image_data_url: String,
}

fn lock_or_recover<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn log_line(msg: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("circle-to-gemini.log");
    let truncate = std::fs::metadata(&path)
        .map(|m| m.len() > 256 * 1024)
        .unwrap_or(false);
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).write(true);
    if truncate {
        opts.truncate(true);
    } else {
        opts.append(true);
    }
    if let Ok(mut f) = opts.open(path) {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let _ = writeln!(f, "[{ts}] {msg}");
    }
}

/// Ensures strictly ONE instance of Circle to Gemini runs at a time.
/// If another instance is already running in the tray, signals it to open the panel and exits cleanly.
#[cfg(target_os = "windows")]
fn ensure_single_instance(launched_at_boot: bool) -> Option<isize> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, SetEvent};

    unsafe {
        let mutex_name: Vec<u16> = "Local\\CircleToGemini_SingleInstance_v1\0"
            .encode_utf16()
            .collect();
        let event_name: Vec<u16> = "Local\\CircleToGemini_ShowPanel_v1\0"
            .encode_utf16()
            .collect();

        let Ok(mutex_handle) = CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) else {
            return None;
        };
        let already_running = GetLastError() == ERROR_ALREADY_EXISTS;

        let Ok(event_handle) = CreateEventW(None, false, false, PCWSTR(event_name.as_ptr())) else {
            return None;
        };

        if already_running {
            log_line("single_instance: existing instance found, signaling wakeup and exiting");
            if !launched_at_boot {
                let _ = SetEvent(event_handle);
            }
            std::process::exit(0);
        }

        // Keep mutex handle open for the process lifetime so OS releases it automatically on exit
        let _ = mutex_handle;
        Some(event_handle.0 as isize)
    }
}

#[cfg(not(target_os = "windows"))]
fn ensure_single_instance(_launched_at_boot: bool) -> Option<isize> {
    None
}

fn hide_overlay_safely(app: &AppHandle) {
    if let Some(overlay) = app.get_webview_window("overlay") {
        // Ensure hidden overlay NEVER intercepts mouse clicks or sits TOPMOST over other apps
        let _ = overlay.set_ignore_cursor_events(true);
        let _ = overlay.set_always_on_top(false);
        let _ = overlay.hide();
    }
}

fn show_and_focus_panel(app: &AppHandle) {
    if let Some(panel) = app.get_webview_window("panel") {
        let _ = panel.unminimize();
        let _ = panel.show();
        let _ = panel.set_focus();
    }
}

fn cancel_capture_inner(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Some(flag) = lock_or_recover(&state.overlay_cancel).take() {
        flag.store(true, Ordering::Relaxed);
    }
    hide_overlay_safely(app);
    *lock_or_recover(&state.latest_capture) = None;
    *lock_or_recover(&state.pending_payload) = None;

    if state.panel_was_visible.load(Ordering::Relaxed) {
        show_and_focus_panel(app);
    }
}

fn dock_panel_right(app: &AppHandle) {
    if let Some(panel) = app.get_webview_window("panel") {
        if let Ok(Some(mon)) = panel.primary_monitor() {
            let scale = mon.scale_factor();
            let mon_w = mon.size().width as f64 / scale;
            let mon_h = mon.size().height as f64 / scale;
            let w = 460.0;
            let h = (mon_h - 90.0).clamp(580.0, 820.0);
            let x = (mon_w - w - 20.0).max(20.0);
            let y = ((mon_h - h) / 2.0).max(20.0);
            let _ = panel.set_size(tauri::LogicalSize::new(w, h));
            let _ = panel.set_position(tauri::LogicalPosition::new(x, y));
        }
    }
}

fn sync_tray_hotkey_labels(app: &AppHandle, capture_hk: &str, web_hk: &str) {
    let state = app.state::<AppState>();
    let item_guard = lock_or_recover(&state.tray_capture_item);
    if let Some(ref item) = *item_guard {
        let _ = item.set_text(format!("✦ 圈選畫面 ({capture_hk})"));
    }
    drop(item_guard);

    let web_guard = lock_or_recover(&state.tray_web_item);
    if let Some(ref item) = *web_guard {
        if web_hk.trim().is_empty() {
            let _ = item.set_text("開啟網頁小視窗");
        } else {
            let _ = item.set_text(format!("開啟網頁小視窗 ({web_hk})"));
        }
    }
    drop(web_guard);

    let tray_guard = lock_or_recover(&state.tray_icon);
    if let Some(ref tray) = *tray_guard {
        let tip = if web_hk.trim().is_empty() {
            format!("Circle to Gemini — 圈選 {capture_hk}")
        } else {
            format!("Circle to Gemini — 圈選 {capture_hk} · 小視窗 {web_hk}")
        };
        let _ = tray.set_tooltip(Some(tip));
    }
}

fn start_capture_flow(app: &AppHandle, mode: String) -> Result<(), String> {
    log_line(&format!("start_capture_flow mode={mode}"));
    let r = start_capture_flow_inner(app, mode);
    if let Err(ref e) = r {
        log_line(&format!("capture ERROR: {e}"));
    } else {
        log_line("capture OK, overlay shown");
    }
    r
}

fn start_capture_flow_inner(app: &AppHandle, mode: String) -> Result<(), String> {
    let state = app.state::<AppState>();

    // Cancel any leftover overlay stream before a fresh capture
    if let Some(flag) = lock_or_recover(&state.overlay_cancel).take() {
        flag.store(true, Ordering::Relaxed);
    }

    let overlay_visible = app
        .get_webview_window("overlay")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    let panel_visible = app
        .get_webview_window("panel")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    state.panel_was_visible.store(panel_visible, Ordering::Relaxed);

    hide_overlay_safely(app);
    if panel_visible {
        if let Some(panel) = app.get_webview_window("panel") {
            let _ = panel.hide();
        }
    }
    if overlay_visible || panel_visible {
        std::thread::sleep(std::time::Duration::from_millis(105));
    }

    let captured = capture_monitor_at_cursor()?;

    let payload = CapturePayload {
        preview_data_url: captured.preview_data_url.clone(),
        mon_width: captured.mon_w,
        mon_height: captured.mon_h,
        windows: captured.windows.clone(),
        mode,
    };

    let mon_x = captured.mon_x;
    let mon_y = captured.mon_y;
    let mon_w = captured.mon_w;
    let mon_h = captured.mon_h;

    {
        let mut latest = lock_or_recover(&state.latest_capture);
        *latest = Some(captured);
    }
    {
        let mut pending = lock_or_recover(&state.pending_payload);
        *pending = Some(payload.clone());
    }

    if let Some(overlay) = app.get_webview_window("overlay") {
        let _ = overlay.set_ignore_cursor_events(false);
        let _ = overlay.set_position(PhysicalPosition::new(mon_x, mon_y));
        let _ = overlay.set_size(PhysicalSize::new(mon_w, mon_h));
        let _ = overlay.emit("capture-ready", payload);
        let _ = overlay.show();
        let _ = overlay.set_always_on_top(true);
        let _ = overlay.set_focus();
    }

    Ok(())
}

#[tauri::command]
fn trigger_capture(app: AppHandle, mode: Option<String>) -> Result<(), String> {
    let m = mode.unwrap_or_else(|| "new".to_string());
    let app_clone = app.clone();
    std::thread::spawn(move || {
        let _ = start_capture_flow(&app_clone, m);
    });
    Ok(())
}

#[tauri::command]
fn get_pending_capture(state: State<'_, AppState>) -> Option<CapturePayload> {
    lock_or_recover(&state.pending_payload).take()
}

#[tauri::command]
fn cancel_capture(app: AppHandle) {
    cancel_capture_inner(&app);
}

#[tauri::command]
fn cancel_overlay_inline(state: State<'_, AppState>) {
    if let Some(flag) = lock_or_recover(&state.overlay_cancel).take() {
        flag.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
async fn analyze_selection_context(
    state: State<'_, AppState>,
    req: CropRectRequest,
) -> Result<SelectionContextResponse, String> {
    let cropped_rgba = {
        let guard = lock_or_recover(&state.latest_capture);
        let captured = guard
            .as_ref()
            .ok_or_else(|| "找不到截圖資料".to_string())?;
        let (_, rgba) = crop_normalized_to_png(&captured.rgba, req.x, req.y, req.w, req.h)?;
        rgba
    };

    tokio::task::spawn_blocking(move || analyze_image_context(&cropped_rgba))
        .await
        .map_err(|e| format!("情境分析執行失敗: {e}"))
}

#[tauri::command]
fn export_and_open_ics(app: AppHandle, payload: String) -> Result<String, String> {
    export_and_open_ics_file(&app, &payload)
}

#[tauri::command]
fn open_safe_url(app: AppHandle, url: String, side_window: Option<bool>) -> Result<(), String> {
    open_url_with_fallback(&app, &url, side_window.unwrap_or(false))
}

/// Non-destructively copies the cropped lossless RGBA image to the clipboard WITHOUT closing the overlay.
#[tauri::command]
fn copy_selection_image(state: State<'_, AppState>, req: CropRectRequest) -> Result<(), String> {
    let cropped_rgba = {
        let guard = lock_or_recover(&state.latest_capture);
        let captured = guard
            .as_ref()
            .ok_or_else(|| "找不到截圖資料，請重新圈選".to_string())?;
        let (_, rgba) = crop_normalized_to_png(&captured.rgba, req.x, req.y, req.w, req.h)?;
        rgba
    };
    copy_rgba_to_clipboard(&cropped_rgba)
}

/// Non-destructively saves the cropped lossless PNG to `Pictures\CircleToGemini` AND copies it to clipboard.
#[tauri::command]
fn save_selection_image(
    app: AppHandle,
    state: State<'_, AppState>,
    req: CropRectRequest,
) -> Result<String, String> {
    let (png_bytes, cropped_rgba) = {
        let guard = lock_or_recover(&state.latest_capture);
        let captured = guard
            .as_ref()
            .ok_or_else(|| "找不到截圖資料，請重新圈選".to_string())?;
        crop_normalized_to_png(&captured.rgba, req.x, req.y, req.w, req.h)?
    };
    let _ = copy_rgba_to_clipboard(&cropped_rgba);

    let dir = app
        .path()
        .picture_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("CircleToGemini");
    std::fs::create_dir_all(&dir).map_err(|e| format!("無法建立圖片資料夾: {e}"))?;

    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let file_name = format!("capture_{ts}.png");
    let file_path = dir.join(&file_name);
    std::fs::write(&file_path, &png_bytes).map_err(|e| format!("儲存圖片失敗: {e}"))?;
    Ok(file_name)
}

/// Selects an optimal lightweight model label for quick overlay tasks
/// (keeping the user's manually chosen model for the main chat panel).
fn resolve_inline_task_label(action: &str, use_api: bool, user_fallback: &str) -> (String, String) {
    if use_api {
        match action {
            "ocr" | "translate" | "latex" | "explain" => (
                "gemini-2.5-flash".to_string(),
                "⚡ 2.5 Flash".to_string(),
            ),
            _ => (user_fallback.to_string(), user_fallback.to_string()),
        }
    } else {
        match action {
            "ocr" | "translate" | "latex" | "explain" => (
                String::new(),
                "⚡ 本機 CLI 輕量模式".to_string(),
            ),
            _ => (user_fallback.to_string(), user_fallback.to_string()),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OverlayArRequest {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    mode: String,        // "translate" | "ocr"
    target_lang: String, // "繁體中文（台灣用語）" | "English" | "日本語"
    #[serde(default)]
    use_ai: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArTextBlock {
    #[serde(rename = "box_2d", alias = "box2d")]
    box_2d: [f64; 4], // [ymin, xmin, ymax, xmax] in 0..1000
    #[serde(default)]
    original: String,
    #[serde(default, alias = "t")]
    translated: String,
    #[serde(default = "default_align")]
    align: String,
}

fn default_align() -> String {
    "left".to_string()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OverlayArResponse {
    blocks: Vec<ArTextBlock>,
    words: Vec<OcrWordBox>,
    full_text: String,
    model_label: String,
    image_data_url: String,
    auto_copied: bool,
}

fn parse_ar_blocks(raw: &str) -> Vec<ArTextBlock> {
    let cleaned = raw.trim();
    let stripped = cleaned
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();

    let json_slice = if let (Some(s), Some(e)) = (stripped.find('['), stripped.rfind(']')) {
        if e >= s {
            &stripped[s..=e]
        } else {
            stripped
        }
    } else {
        stripped
    };

    let Ok(mut blocks) = serde_json::from_str::<Vec<ArTextBlock>>(json_slice) else {
        return Vec::new();
    };

    for b in &mut blocks {
        for v in &mut b.box_2d {
            *v = v.clamp(0.0, 1000.0);
        }
        if b.box_2d[2] < b.box_2d[0] {
            b.box_2d.swap(0, 2);
        }
        if b.box_2d[3] < b.box_2d[1] {
            b.box_2d.swap(1, 3);
        }
    }
    blocks.retain(|b| {
        (b.box_2d[2] - b.box_2d[0]) >= 6.0
            && (b.box_2d[3] - b.box_2d[1]) >= 8.0
            && (!b.translated.trim().is_empty() || !b.original.trim().is_empty())
    });
    blocks
}

#[tauri::command]
async fn run_overlay_ar_blocks(
    app: AppHandle,
    state: State<'_, AppState>,
    req: OverlayArRequest,
) -> Result<OverlayArResponse, String> {
    let t0 = std::time::Instant::now();
    let (png_bytes, cropped_rgba) = {
        let guard = lock_or_recover(&state.latest_capture);
        let captured = guard
            .as_ref()
            .ok_or_else(|| "找不到截圖資料，請重新圈選".to_string())?;
        crop_normalized_to_png(&captured.rgba, req.x, req.y, req.w, req.h)?
    };

    let data_url = format!("data:image/png;base64,{}", BASE64.encode(&png_bytes));
    let settings = lock_or_recover(&state.settings).clone();
    let use_api_explicit =
        settings.default_mode == "api" && !settings.api_key.trim().is_empty();

    let ar_vision_prompt = if req.mode == "ocr" {
        "偵測圖中所有可見文字區塊（同段合併、不重疊）。只輸出緊湊 JSON 陣列：[{\"box_2d\":[ymin,xmin,ymax,xmax],\"original\":\"原文\"}]"
            .to_string()
    } else {
        format!(
            "偵測圖中所有非「{}」的外語文字區塊（如日文、英文、韓文標題與留言；同段合併為一塊，多行用\\n分隔；忽略純數字、時間、讚數、按鈕與原本已是{}的字；不重疊框），自然翻譯成「{}」。為了極速輸出，只輸出緊湊 JSON 陣列且不需重複原文：[{{\"box_2d\":[ymin,xmin,ymax,xmax],\"t\":\"譯文\"}}]",
            req.target_lang, req.target_lang, req.target_lang
        )
    };

    // Priority 1: Only call Gemini REST API when user explicitly selected API mode (silently falls through on 402/429!)
    if use_api_explicit && (req.mode == "translate" || req.use_ai) {
        if let Ok(raw) = generate_ar_json_fast(
            &settings.api_key,
            "gemini-2.5-flash",
            &cropped_rgba,
            &ar_vision_prompt,
        )
        .await
        {
            let blocks = parse_ar_blocks(&raw);
            if !blocks.is_empty() {
                let full_text = blocks
                    .iter()
                    .map(|b| {
                        if req.mode == "ocr" {
                            b.original.trim()
                        } else {
                            b.translated.trim()
                        }
                    })
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                let auto_copied = req.mode == "ocr"
                    && !full_text.is_empty()
                    && copy_text_to_clipboard(&full_text).is_ok();
                let secs = (t0.elapsed().as_millis() as f64) / 1000.0;
                return Ok(OverlayArResponse {
                    blocks,
                    words: Vec::new(),
                    full_text,
                    model_label: format!("⚡ 2.5 Flash ({secs:.1}s)"),
                    image_data_url: data_url,
                    auto_copied,
                });
            }
        }
    }

    // Priority 2: Local Windows WinRT OCR with exact word-level boxes (~40ms)
    if !req.use_ai {
        let prefer_cjk = req.mode == "ocr" || req.target_lang.contains("English");
        let ocr_img = cropped_rgba.clone();
        let local_out =
            tokio::task::spawn_blocking(move || recognize_blocks_fast(&ocr_img, prefer_cjk))
                .await
                .ok()
                .and_then(|r| r.ok());

        let (local_blocks, local_words) = match local_out {
            Some(o) => (o.blocks, o.words),
            None => (Vec::new(), Vec::new()),
        };

        if req.mode == "ocr" && !local_blocks.is_empty() {
            let blocks: Vec<ArTextBlock> = local_blocks
                .into_iter()
                .map(|b| ArTextBlock {
                    box_2d: b.box_2d,
                    translated: b.text.clone(),
                    original: b.text,
                    align: "left".to_string(),
                })
                .collect();
            let full_text = blocks
                .iter()
                .map(|b| b.original.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let ms = t0.elapsed().as_millis();
            return Ok(OverlayArResponse {
                blocks,
                words: local_words,
                full_text,
                model_label: format!("⚡ {ms}ms"),
                image_data_url: data_url,
                auto_copied: false,
            });
        }

        if req.mode == "translate"
            && !prefer_cjk
            && is_clean_translatable_prose(&local_blocks)
        {
            let texts: Vec<String> = local_blocks.iter().map(|b| b.text.clone()).collect();
            if let Ok(translated_vec) =
                translate_blocks_fast_http(&texts, &req.target_lang).await
            {
                if translated_vec.len() == local_blocks.len() {
                    let blocks: Vec<ArTextBlock> = local_blocks
                        .into_iter()
                        .zip(translated_vec.into_iter())
                        .filter(|(orig, tr)| {
                            let o = orig.text.trim();
                            let t = tr.trim();
                            !t.is_empty() && o.to_lowercase() != t.to_lowercase()
                        })
                        .map(|(orig, tr)| ArTextBlock {
                            box_2d: orig.box_2d,
                            original: orig.text,
                            translated: tr,
                            align: "left".to_string(),
                        })
                        .collect();
                    if !blocks.is_empty() {
                        let full_text = blocks
                            .iter()
                            .map(|b| b.translated.as_str())
                            .collect::<Vec<_>>()
                            .join("\n");
                        let secs = (t0.elapsed().as_millis() as f64) / 1000.0;
                        return Ok(OverlayArResponse {
                            blocks,
                            words: Vec::new(),
                            full_text,
                            model_label: format!("⚡ 極速翻譯 ({secs:.1}s)"),
                            image_data_url: data_url,
                            auto_copied: false,
                        });
                    }
                }
            }
        }
    }

    // Priority 3: Local authorized CLI vision fallback
    let agy_prompt = format!("請使用 read_file 檢視這張圖片，{}", ar_vision_prompt);
    let fast_cli_model = resolve_fast_cli_model(&settings.agy_model).await;
    let raw_response =
        run_agy_json_prompt(&app, &fast_cli_model, &data_url, &agy_prompt).await?;

    let mut blocks = parse_ar_blocks(&raw_response);
    if req.mode == "translate" {
        blocks.retain(|b| {
            let o = b.original.trim();
            let t = b.translated.trim();
            !t.is_empty() && (o.is_empty() || o.to_lowercase() != t.to_lowercase())
        });
    }

    let full_text = if blocks.is_empty() {
        raw_response.trim().to_string()
    } else {
        blocks
            .iter()
            .map(|b| {
                if req.mode == "ocr" {
                    b.original.trim()
                } else {
                    b.translated.trim()
                }
            })
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };

    let auto_copied =
        req.mode == "ocr" && !full_text.is_empty() && copy_text_to_clipboard(&full_text).is_ok();
    let secs = (t0.elapsed().as_millis() as f64) / 1000.0;

    Ok(OverlayArResponse {
        blocks,
        words: Vec::new(),
        full_text,
        model_label: format!("✦ AI 視覺 ({secs:.1}s)"),
        image_data_url: data_url,
        auto_copied,
    })
}

#[tauri::command]
fn run_overlay_inline(
    app: AppHandle,
    state: State<'_, AppState>,
    req: OverlayInlineRequest,
) -> Result<OverlayInlineStarted, String> {
    let (png_bytes, _) = {
        let guard = lock_or_recover(&state.latest_capture);
        let captured = guard
            .as_ref()
            .ok_or_else(|| "找不到截圖資料，請重新圈選".to_string())?;
        crop_normalized_to_png(&captured.rgba, req.x, req.y, req.w, req.h)?
    };

    let data_url = format!("data:image/png;base64,{}", BASE64.encode(&png_bytes));
    let stream_id = uuid::Uuid::new_v4().to_string();

    let prompt = match req.prompt.as_deref().map(str::trim) {
        Some(p) if !p.is_empty() => p.to_string(),
        _ => match req.action.as_str() {
            "translate" => "請將圖片中的文字精準翻譯成流暢自然的繁體中文（台灣用語），保留專有名詞與程式碼原樣，直接輸出譯文即可。".to_string(),
            "latex" | "explain" => "請精準辨識圖片中的所有數學公式並轉為標準 LaTeX / KaTeX 語法。嚴格規則：只輸出純 LaTeX 公式原始碼，不要加任何解釋、文字說明、``` 程式碼框或外層 $ / $$ 符號；若有多行聯立或推導公式請使用 \\begin{aligned} ... \\end{aligned}。".to_string(),
            "ocr" => "請精準辨識並擷取圖片中所有文字、程式碼或數學公式。規則：只輸出擷取出的純內容，不要加任何前言、結語或解釋。數學公式用 LaTeX，程式碼保持縮排。".to_string(),
            _ => "請精簡說明我圈選的這個畫面內容重點。".to_string(),
        },
    };

    let auto_copy = req.action == "ocr" || req.action == "latex" || req.action == "explain";

    let settings = lock_or_recover(&state.settings).clone();
    let use_api = settings.default_mode == "api" && !settings.api_key.trim().is_empty();
    let fallback = if use_api {
        settings.model.as_str()
    } else {
        settings.agy_model.as_str()
    };
    let (routed_model, model_label) =
        resolve_inline_task_label(&req.action, use_api, fallback);

    let cancel_flag = Arc::new(AtomicBool::new(false));
    {
        let mut active = lock_or_recover(&state.overlay_cancel);
        if let Some(prev) = active.take() {
            prev.store(true, Ordering::Relaxed);
        }
        *active = Some(cancel_flag.clone());
    }

    let app_clone = app.clone();
    let sid_clone = stream_id.clone();
    let prompt_clone = prompt.clone();
    let img_clone = data_url.clone();
    let user_cli_fallback = settings.agy_model.clone();

    tauri::async_runtime::spawn(async move {
        if use_api {
            let api_req = StreamChatRequest {
                stream_id: sid_clone,
                api_key: settings.api_key,
                model: routed_model,
                system_prompt: settings.system_prompt,
                enable_search_grounding: settings.enable_search_grounding,
                messages: vec![TurnInput {
                    role: "user".to_string(),
                    text: prompt_clone,
                    images: vec![img_clone],
                }],
            };
            run_stream_chat_with_prefix(app_clone, "overlay", auto_copy, api_req, cancel_flag).await;
        } else {
            let cli_model = if routed_model.is_empty() {
                resolve_fast_cli_model(&user_cli_fallback).await
            } else {
                routed_model
            };
            run_agy_stream_with_prefix(
                app_clone,
                "overlay",
                auto_copy,
                sid_clone,
                cli_model,
                prompt_clone,
                vec![img_clone],
                None,
                cancel_flag,
            )
            .await;
        }
    });

    Ok(OverlayInlineStarted {
        stream_id,
        image_data_url: data_url,
        prompt,
        model_label,
    })
}

#[tauri::command]
fn escalate_overlay_to_panel(
    app: AppHandle,
    state: State<'_, AppState>,
    req: EscalateToPanelRequest,
) -> Result<(), String> {
    if let Some(flag) = lock_or_recover(&state.overlay_cancel).take() {
        flag.store(true, Ordering::Relaxed);
    }
    hide_overlay_safely(&app);
    *lock_or_recover(&state.latest_capture) = None;
    *lock_or_recover(&state.pending_payload) = None;

    show_and_focus_panel(&app);
    let _ = app.emit("import-overlay-turn", req);
    Ok(())
}

#[tauri::command]
fn commit_selection(
    app: AppHandle,
    state: State<'_, AppState>,
    req: CommitSelectionRequest,
) -> Result<(), String> {
    let (png_bytes, cropped_rgba) = {
        let mut guard = lock_or_recover(&state.latest_capture);
        let captured = guard
            .as_ref()
            .ok_or_else(|| "找不到截圖資料，請重新圈選".to_string())?;
        let res = crop_normalized_to_png(&captured.rgba, req.x, req.y, req.w, req.h)?;
        *guard = None;
        res
    };
    *lock_or_recover(&state.pending_payload) = None;

    if let Some(flag) = lock_or_recover(&state.overlay_cancel).take() {
        flag.store(true, Ordering::Relaxed);
    }

    hide_overlay_safely(&app);

    let data_url = format!("data:image/png;base64,{}", BASE64.encode(&png_bytes));

    match req.action.as_str() {
        "copy_image" => {
            copy_rgba_to_clipboard(&cropped_rgba)?;
            if state.panel_was_visible.load(Ordering::Relaxed) {
                show_and_focus_panel(&app);
            }
        }
        "save_image" => {
            copy_rgba_to_clipboard(&cropped_rgba)?;
            let dir = app
                .path()
                .picture_dir()
                .unwrap_or_else(|_| std::env::temp_dir())
                .join("CircleToGemini");
            let _ = std::fs::create_dir_all(&dir);
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let file_path = dir.join(format!("capture_{ts}.png"));
            std::fs::write(&file_path, &png_bytes)
                .map_err(|e| format!("儲存圖片失敗: {e}"))?;
        }
        "google_search" => {
            open_google_search_app(&app, Some(data_url), req.prompt)?;
        }
        "web_gemini" => {
            open_gemini_browser_app(Some(data_url), req.prompt)?;
        }
        "append" => {
            show_and_focus_panel(&app);
            let _ = app.emit(
                "append-screenshot",
                AppendScreenshotEvent {
                    image_data_url: data_url,
                },
            );
        }
        _ => {
            let default_mode = lock_or_recover(&state.settings).default_mode.clone();
            if default_mode == "web" && req.action == "ask" {
                open_gemini_browser_app(Some(data_url), req.prompt)?;
            } else {
                show_and_focus_panel(&app);
                let _ = app.emit(
                    "new-capture-action",
                    CaptureActionEvent {
                        image_data_url: data_url,
                        action: req.action,
                        prompt: req.prompt.unwrap_or_default(),
                    },
                );
            }
        }
    }

    Ok(())
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> AppSettings {
    lock_or_recover(&state.settings).clone()
}

fn register_capture_shortcut(app: &AppHandle, hotkey: &str) -> Result<(), String> {
    let gs = app.global_shortcut();
    let app_handle = app.clone();
    gs.on_shortcut(hotkey, move |_app, _shortcut, event| {
        log_line(&format!("hotkey[capture] event state={:?}", event.state));
        if event.state == ShortcutState::Pressed {
            let handle = app_handle.clone();
            let overlay_open = handle
                .get_webview_window("overlay")
                .and_then(|w| w.is_visible().ok())
                .unwrap_or(false);
            if overlay_open {
                cancel_capture_inner(&handle);
            } else {
                std::thread::spawn(move || {
                    let _ = start_capture_flow(&handle, "new".to_string());
                });
            }
        }
    })
    .map_err(|e| format!("註冊圈選快捷鍵 '{hotkey}' 失敗（可能與其他程式衝突）: {e}"))
}

fn register_web_shortcut(app: &AppHandle, web_hotkey: &str) -> Result<(), String> {
    let gs = app.global_shortcut();
    gs.on_shortcut(web_hotkey, move |_app, _shortcut, event| {
        log_line(&format!("hotkey[web] event state={:?}", event.state));
        if event.state == ShortcutState::Pressed {
            let _ = open_gemini_browser_app(None, None);
        }
    })
    .map_err(|e| format!("註冊小視窗快捷鍵 '{web_hotkey}' 失敗（可能與其他程式衝突）: {e}"))
}

fn sync_global_hotkeys(app: &AppHandle, capture_hk: &str, web_hk: &str) -> Result<(), String> {
    let cap = capture_hk.trim();
    let web = web_hk.trim();
    if cap.is_empty() {
        return Err("圈選快捷鍵不可為空".to_string());
    }
    if !web.is_empty() && cap.eq_ignore_ascii_case(web) {
        return Err("圈選快捷鍵與小視窗快捷鍵不可相同".to_string());
    }

    let gs = app.global_shortcut();
    let _ = gs.unregister_all();

    if let Err(err) = register_capture_shortcut(app, cap) {
        // Restore previous saved shortcuts if applying new capture shortcut fails
        return Err(err);
    }

    if !web.is_empty() {
        if let Err(err) = register_web_shortcut(app, web) {
            return Err(err);
        }
    }

    Ok(())
}

#[tauri::command]
fn save_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<(), String> {
    let prev_settings = lock_or_recover(&state.settings).clone();
    let clean_cap = settings.hotkey.trim().to_string();
    let clean_web = settings.web_hotkey.trim().to_string();

    if let Err(e) = sync_global_hotkeys(&app, &clean_cap, &clean_web) {
        // Roll back runtime hotkeys to previous working configuration
        let _ = sync_global_hotkeys(&app, &prev_settings.hotkey, &prev_settings.web_hotkey);
        return Err(e);
    }
    sync_tray_hotkey_labels(&app, &clean_cap, &clean_web);

    if let Some(panel) = app.get_webview_window("panel") {
        let _ = panel.set_always_on_top(settings.always_on_top);
    }

    let mut sanitized = settings;
    sanitized.hotkey = clean_cap;
    sanitized.web_hotkey = clean_web;

    save_settings_to_disk(&app, &sanitized)?;
    *lock_or_recover(&state.settings) = sanitized;
    Ok(())
}

#[tauri::command]
fn get_autostart_enabled() -> bool {
    is_autostart_enabled()
}

#[tauri::command]
fn set_autostart_enabled(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    set_autostart(enabled)?;
    if let Some(ref item) = *lock_or_recover(&state.tray_autostart_item) {
        let _ = item.set_checked(enabled);
    }
    Ok(())
}

#[tauri::command]
fn get_conversations(app: AppHandle) -> Vec<Conversation> {
    load_conversations(&app)
}

#[tauri::command]
fn save_conversations(app: AppHandle, conversations: Vec<Conversation>) -> Result<(), String> {
    std::thread::spawn(move || {
        let _ = save_conversations_to_disk(&app, &conversations);
    });
    Ok(())
}

#[tauri::command]
fn stream_gemini_chat(
    app: AppHandle,
    state: State<'_, AppState>,
    req: StreamChatRequest,
) -> Result<(), String> {
    let cancel_flag = Arc::new(AtomicBool::new(false));
    {
        let mut active = lock_or_recover(&state.active_cancel);
        if let Some(prev) = active.take() {
            prev.store(true, Ordering::Relaxed);
        }
        *active = Some(cancel_flag.clone());
    }

    tauri::async_runtime::spawn(async move {
        run_stream_chat(app, req, cancel_flag).await;
    });

    Ok(())
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StreamAgyRequest {
    stream_id: String,
    model: String,
    prompt: String,
    #[serde(default)]
    images: Vec<String>,
    agy_conversation_id: Option<String>,
}

#[tauri::command]
fn stream_agy_chat(
    app: AppHandle,
    state: State<'_, AppState>,
    req: StreamAgyRequest,
) -> Result<(), String> {
    let cancel_flag = Arc::new(AtomicBool::new(false));
    {
        let mut active = lock_or_recover(&state.active_cancel);
        if let Some(prev) = active.take() {
            prev.store(true, Ordering::Relaxed);
        }
        *active = Some(cancel_flag.clone());
    }

    tauri::async_runtime::spawn(async move {
        run_agy_stream(
            app,
            req.stream_id,
            req.model,
            req.prompt,
            req.images,
            req.agy_conversation_id,
            cancel_flag,
        )
        .await;
    });

    Ok(())
}

#[tauri::command]
async fn list_agy_models_cmd() -> Result<Vec<AgyModelInfo>, String> {
    list_agy_models().await
}

#[tauri::command]
fn cancel_gemini_stream(state: State<'_, AppState>) {
    if let Some(flag) = lock_or_recover(&state.active_cancel).take() {
        flag.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
async fn run_ocr_and_copy(
    app: AppHandle,
    state: State<'_, AppState>,
    image_data_url: String,
) -> Result<String, String> {
    let (default_mode, api_key, agy_model) = {
        let s = lock_or_recover(&state.settings);
        (s.default_mode.clone(), s.api_key.clone(), s.agy_model.clone())
    };
    let text = if default_mode == "api" && !api_key.trim().is_empty() {
        ocr_extract(&api_key, "gemini-2.5-flash", &image_data_url).await?
    } else {
        let fast_model = resolve_fast_cli_model(&agy_model).await;
        ocr_via_agy(&app, &fast_model, &image_data_url).await?
    };
    if !text.is_empty() {
        let _ = copy_text_to_clipboard(&text);
    }
    Ok(text)
}

#[tauri::command]
async fn list_gemini_models(api_key: String) -> Result<Vec<String>, String> {
    fetch_available_models(&api_key).await
}

#[tauri::command]
fn open_gemini_web(
    image_data_url: Option<String>,
    prompt: Option<String>,
) -> Result<(), String> {
    open_gemini_browser_app(image_data_url, prompt)
}

#[tauri::command]
fn open_google_search(
    app: AppHandle,
    image_data_url: Option<String>,
    query: Option<String>,
) -> Result<(), String> {
    open_google_search_app(&app, image_data_url, query)
}

#[tauri::command]
fn copy_text(text: String) -> Result<(), String> {
    copy_text_to_clipboard(&text)
}

#[tauri::command]
fn copy_image(image_data_url: String) -> Result<(), String> {
    copy_png_base64_to_clipboard(&image_data_url)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let launched_at_boot = std::env::args().any(|a| a == "--autostart");
    let wakeup_event_raw = ensure_single_instance(launched_at_boot);

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(move |app| {
            let handle = app.handle().clone();
            let initial_settings = load_settings(&handle);
            let initial_hotkey = if initial_settings.hotkey.trim().is_empty() {
                "Alt+G".to_string()
            } else {
                initial_settings.hotkey.trim().to_string()
            };
            let initial_web_hotkey = initial_settings.web_hotkey.trim().to_string();
            let initial_aot = initial_settings.always_on_top;

            // Listen for single-instance wakeup signal from Start Menu / desktop shortcut clicks
            #[cfg(target_os = "windows")]
            if let Some(raw_ev) = wakeup_event_raw {
                let wakeup_handle = handle.clone();
                std::thread::spawn(move || {
                    use std::ffi::c_void;
                    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
                    use windows::Win32::System::Threading::{WaitForSingleObject, INFINITE};
                    let ev = HANDLE(raw_ev as *mut c_void);
                    loop {
                        let res = unsafe { WaitForSingleObject(ev, INFINITE) };
                        if res == WAIT_OBJECT_0 {
                            show_and_focus_panel(&wakeup_handle);
                        } else {
                            break;
                        }
                    }
                });
            }

            let mut active_hotkey = initial_hotkey.clone();
            let reg_cap = register_capture_shortcut(&handle, &initial_hotkey);
            let reg_web = if !initial_web_hotkey.is_empty() {
                register_web_shortcut(&handle, &initial_web_hotkey)
            } else {
                Ok(())
            };
            log_line(&format!(
                "startup: autostart_arg={launched_at_boot} capture='{initial_hotkey}' -> {reg_cap:?}, web='{initial_web_hotkey}' -> {reg_web:?}"
            ));

            // If Windows boot race momentarily blocked user's configured shortcut, retry cleanly before falling back
            let mut need_delayed_retry = reg_cap.is_err() || reg_web.is_err();
            if reg_cap.is_err() && initial_hotkey != "Alt+G" && !launched_at_boot {
                if register_capture_shortcut(&handle, "Alt+G").is_ok() {
                    active_hotkey = "Alt+G".to_string();
                    need_delayed_retry = false;
                }
            }

            // Build System Tray synchronized with user's configured hotkeys & autostart
            let item_capture = MenuItem::with_id(
                app,
                "capture",
                format!("✦ 圈選畫面 ({active_hotkey})"),
                true,
                None::<&str>,
            )?;
            let item_panel =
                MenuItem::with_id(app, "panel", "開啟原生對話面板", true, None::<&str>)?;
            let web_label = if initial_web_hotkey.is_empty() || reg_web.is_err() {
                "開啟網頁小視窗".to_string()
            } else {
                format!("開啟網頁小視窗 ({initial_web_hotkey})")
            };
            let item_web = MenuItem::with_id(app, "web", web_label, true, None::<&str>)?;
            let item_autostart = CheckMenuItem::with_id(
                app,
                "autostart",
                "開機自動啟動（常駐系統匣）",
                true,
                is_autostart_enabled(),
                None::<&str>,
            )?;
            let item_quit = MenuItem::with_id(app, "quit", "結束程式", true, None::<&str>)?;
            let menu = Menu::with_items(
                app,
                &[
                    &item_capture,
                    &item_panel,
                    &item_web,
                    &item_autostart,
                    &item_quit,
                ],
            )?;

            let autostart_item_clone = item_autostart.clone();
            let tooltip_init = if initial_web_hotkey.is_empty() {
                format!("Circle to Gemini — 圈選 {active_hotkey}")
            } else {
                format!("Circle to Gemini — 圈選 {active_hotkey} · 小視窗 {initial_web_hotkey}")
            };
            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip(tooltip_init)
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "capture" => {
                        let h = app.clone();
                        std::thread::spawn(move || {
                            let _ = start_capture_flow(&h, "new".to_string());
                        });
                    }
                    "panel" => show_and_focus_panel(app),
                    "web" => {
                        let _ = open_gemini_browser_app(None, None);
                    }
                    "autostart" => {
                        let next = !is_autostart_enabled();
                        if set_autostart(next).is_ok() {
                            let _ = autostart_item_clone.set_checked(next);
                        }
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_and_focus_panel(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let tray_icon = tray_builder.build(app)?;

            app.manage(AppState {
                settings: Mutex::new(initial_settings),
                latest_capture: Mutex::new(None),
                pending_payload: Mutex::new(None),
                panel_was_visible: AtomicBool::new(false),
                active_cancel: Mutex::new(None),
                overlay_cancel: Mutex::new(None),
                tray_capture_item: Mutex::new(Some(item_capture)),
                tray_web_item: Mutex::new(Some(item_web)),
                tray_autostart_item: Mutex::new(Some(item_autostart)),
                tray_icon: Mutex::new(Some(tray_icon)),
            });

            if need_delayed_retry {
                let retry_handle = handle.clone();
                std::thread::spawn(move || {
                    for delay_ms in [600u64, 1500, 3000] {
                        std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                        let (cap_hk, web_hk) = {
                            let st = retry_handle.state::<AppState>();
                            let s = lock_or_recover(&st.settings);
                            (s.hotkey.trim().to_string(), s.web_hotkey.trim().to_string())
                        };
                        let gs = retry_handle.global_shortcut();
                        let _ = gs.unregister_all();
                        let cap_ok = register_capture_shortcut(&retry_handle, &cap_hk).is_ok();
                        let web_ok = web_hk.is_empty()
                            || register_web_shortcut(&retry_handle, &web_hk).is_ok();
                        log_line(&format!(
                            "startup delayed hotkey retry ({delay_ms}ms): cap_ok={cap_ok}, web_ok={web_ok}"
                        ));
                        if cap_ok && web_ok {
                            sync_tray_hotkey_labels(&retry_handle, &cap_hk, &web_hk);
                            return;
                        }
                    }
                    // Final pass: ensure capture hotkey works even if user's custom combo remains genuinely claimed by OS/another app
                    let (cap_hk, web_hk) = {
                        let st = retry_handle.state::<AppState>();
                        let s = lock_or_recover(&st.settings);
                        (s.hotkey.trim().to_string(), s.web_hotkey.trim().to_string())
                    };
                    let gs = retry_handle.global_shortcut();
                    let _ = gs.unregister_all();
                    let active_cap = if register_capture_shortcut(&retry_handle, &cap_hk).is_ok() {
                        cap_hk
                    } else if cap_hk != "Alt+G"
                        && register_capture_shortcut(&retry_handle, "Alt+G").is_ok()
                    {
                        "Alt+G".to_string()
                    } else {
                        cap_hk
                    };
                    let active_web = if !web_hk.is_empty()
                        && register_web_shortcut(&retry_handle, &web_hk).is_ok()
                    {
                        web_hk
                    } else {
                        String::new()
                    };
                    sync_tray_hotkey_labels(&retry_handle, &active_cap, &active_web);
                });
            }

            // Always start overlay safely hidden + click-through so it NEVER blocks other windows
            hide_overlay_safely(&handle);
            dock_panel_right(&handle);
            prune_old_captures(&handle);

            if let Some(panel) = app.get_webview_window("panel") {
                let _ = panel.set_always_on_top(initial_aot);
                let panel_clone = panel.clone();
                panel.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = panel_clone.hide();
                    }
                });
                if !launched_at_boot {
                    let _ = panel.show();
                }
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            trigger_capture,
            get_pending_capture,
            cancel_capture,
            cancel_overlay_inline,
            analyze_selection_context,
            export_and_open_ics,
            open_safe_url,
            copy_selection_image,
            save_selection_image,
            run_overlay_inline,
            run_overlay_ar_blocks,
            escalate_overlay_to_panel,
            commit_selection,
            get_settings,
            save_settings,
            get_autostart_enabled,
            set_autostart_enabled,
            get_conversations,
            save_conversations,
            stream_gemini_chat,
            stream_agy_chat,
            list_agy_models_cmd,
            cancel_gemini_stream,
            run_ocr_and_copy,
            list_gemini_models,
            open_gemini_web,
            open_google_search,
            copy_text,
            copy_image,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Circle to Gemini");
}
