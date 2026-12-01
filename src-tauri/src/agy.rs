use crate::capture::strip_data_url_prefix;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::OnceCell;

static CACHED_FAST_CLI_MODEL: OnceCell<Option<String>> = OnceCell::const_new();

/// Dynamically discovers the fastest lightweight model from the user's own local CLI at runtime.
pub async fn resolve_fast_cli_model(fallback: &str) -> String {
    let cached = CACHED_FAST_CLI_MODEL
        .get_or_init(|| async {
            let Ok(models) = list_agy_models().await else {
                return None;
            };
            let preferred = models.iter().find(|m| {
                let id = m.id.to_lowercase();
                let lbl = m.label.to_lowercase();
                !lbl.contains("leaving")
                    && !lbl.contains("deprecated")
                    && (id.ends_with("-low") || id.contains("flash") || id.contains("mini"))
            });
            preferred
                .or_else(|| models.first())
                .map(|m| m.id.clone())
        })
        .await;

    cached
        .clone()
        .unwrap_or_else(|| fallback.trim().to_string())
}

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgyModelInfo {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ChunkEvent {
    stream_id: String,
    delta: String,
    sources: Vec<crate::config::GroundingSource>,
    agy_conversation_id: Option<String>,
    status_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DoneEvent {
    stream_id: String,
    full_text: String,
    sources: Vec<crate::config::GroundingSource>,
    agy_conversation_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ErrorEvent {
    stream_id: String,
    error: String,
}

pub fn clean_latex_output(input: &str) -> String {
    let mut s = input.trim();
    if let Some(rest) = s.strip_prefix("```latex") {
        s = rest.trim();
    } else if let Some(rest) = s.strip_prefix("```tex") {
        s = rest.trim();
    } else if let Some(rest) = s.strip_prefix("```math") {
        s = rest.trim();
    } else if let Some(rest) = s.strip_prefix("```") {
        s = rest.trim();
    }
    if let Some(rest) = s.strip_suffix("```") {
        s = rest.trim();
    }
    if s.starts_with("$$") && s.ends_with("$$") && s.len() > 4 {
        s = s[2..s.len() - 2].trim();
    } else if s.starts_with('$') && s.ends_with('$') && s.len() > 2 {
        s = s[1..s.len() - 1].trim();
    } else if s.starts_with("\\[") && s.ends_with("\\]") && s.len() > 4 {
        s = s[2..s.len() - 2].trim();
    }
    s.to_string()
}

pub fn validate_cli_model(model: &str) -> bool {
    let t = model.trim();
    !t.is_empty()
        && !t.starts_with('-')
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub fn validate_conv_id(id: &str) -> bool {
    let t = id.trim();
    !t.is_empty()
        && !t.starts_with('-')
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// Removes stale cached screenshots older than 24h on startup and caps directory at 30 files.
pub fn prune_old_captures(app: &AppHandle) {
    let Ok(app_data) = app.path().app_data_dir() else {
        return;
    };
    let dir = app_data.join("captures");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    let max_age = std::time::Duration::from_secs(24 * 3600);
    let mut kept: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        let Ok(modified) = meta.modified() else { continue };
        if now.duration_since(modified).unwrap_or_default() > max_age {
            let _ = std::fs::remove_file(&p);
        } else {
            kept.push((modified, p));
        }
    }
    if kept.len() > 30 {
        kept.sort_by_key(|(t, _)| *t);
        for (_, old) in kept.iter().take(kept.len() - 30) {
            let _ = std::fs::remove_file(old);
        }
    }
}

pub fn resolve_agy_exe() -> String {
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let candidate = PathBuf::from(local_app_data)
            .join("agy")
            .join("bin")
            .join("agy.exe");
        if candidate.exists() {
            return candidate.to_string_lossy().to_string();
        }
    }
    "agy".to_string()
}

pub fn save_capture_png(app: &AppHandle, image_data_url: &str) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("無法取得設定目錄: {e}"))?
        .join("captures");
    std::fs::create_dir_all(&dir).map_err(|e| format!("無法建立截圖目錄: {e}"))?;

    // Best-effort cleanup: keep at most 80 most recent captures
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                let m = e.metadata().ok()?.modified().ok()?;
                Some((m, p))
            })
            .collect();
        if files.len() > 80 {
            files.sort_by_key(|(t, _)| *t);
            for (_, old) in files.iter().take(files.len() - 60) {
                let _ = std::fs::remove_file(old);
            }
        }
    }

    let pure_b64 = strip_data_url_prefix(image_data_url);
    let bytes = BASE64
        .decode(pure_b64)
        .map_err(|e| format!("圖片 Base64 解碼失敗: {e}"))?;

    // Downscale oversized crops (> 1280px) to fast JPEG Q88 for 2x faster vision upload & tokenizing
    let file_path = if let Ok(dyn_img) = image::load_from_memory(&bytes) {
        let w = dyn_img.width();
        let h = dyn_img.height();
        if w > 1280 || h > 1280 {
            let resized = dyn_img.resize(1280, 1280, image::imageops::FilterType::Triangle);
            let rgb = resized.to_rgb8();
            let mut jpeg = Vec::new();
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 88);
            if enc.encode_image(&rgb).is_ok() {
                let p = dir.join(format!("cap_{}.jpg", uuid::Uuid::new_v4()));
                std::fs::write(&p, jpeg).map_err(|e| format!("寫入截圖檔案失敗: {e}"))?;
                return Ok(p);
            }
        }
        dir.join(format!("cap_{}.png", uuid::Uuid::new_v4()))
    } else {
        dir.join(format!("cap_{}.png", uuid::Uuid::new_v4()))
    };
    std::fs::write(&file_path, bytes).map_err(|e| format!("寫入截圖檔案失敗: {e}"))?;
    Ok(file_path)
}

pub async fn list_agy_models() -> Result<Vec<AgyModelInfo>, String> {
    let exe = resolve_agy_exe();
    let mut cmd = Command::new(&exe);
    cmd.arg("models")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd
        .output()
        .await
        .map_err(|e| format!("執行本機 CLI 失敗（請確認已安裝並登入本機 CLI 工具）: {e}"))?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("agy models 回傳錯誤: {err}"));
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut models = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(2, '\t');
        if let Some(id) = parts.next() {
            let id = id.trim();
            if id.is_empty() || id.contains(' ') {
                continue;
            }
            let label = parts.next().map(|s| s.trim()).unwrap_or(id);
            models.push(AgyModelInfo {
                id: id.to_string(),
                label: label.to_string(),
            });
        }
    }
    Ok(models)
}

pub async fn run_agy_stream(
    app: AppHandle,
    stream_id: String,
    model: String,
    prompt: String,
    images: Vec<String>,
    agy_conversation_id: Option<String>,
    cancel_flag: Arc<AtomicBool>,
) {
    run_agy_stream_with_prefix(
        app,
        "gemini",
        false,
        stream_id,
        model,
        prompt,
        images,
        agy_conversation_id,
        cancel_flag,
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
pub async fn run_agy_stream_with_prefix(
    app: AppHandle,
    event_prefix: &str,
    auto_copy_on_done: bool,
    stream_id: String,
    model: String,
    prompt: String,
    images: Vec<String>,
    agy_conversation_id: Option<String>,
    cancel_flag: Arc<AtomicBool>,
) {
    let evt_chunk = format!("{event_prefix}-chunk");
    let evt_done = format!("{event_prefix}-done");
    let evt_error = format!("{event_prefix}-error");

    let mut image_refs = Vec::new();
    for img in &images {
        match save_capture_png(&app, img) {
            Ok(p) => image_refs.push(format!("@{}", p.to_string_lossy())),
            Err(e) => {
                let _ = app.emit(
                    &evt_error,
                    ErrorEvent {
                        stream_id,
                        error: e,
                    },
                );
                return;
            }
        }
    }

    let full_prompt = if image_refs.is_empty() {
        prompt
    } else {
        format!(
            "{}\n\n請使用 read_file 檢視以下圈選截圖後，以繁體中文（台灣用語）簡潔準確地回答（數學公式使用標準 LaTeX $...$ / $$...$$）：\n{}",
            prompt,
            image_refs.join("\n")
        )
    };

    let exe = resolve_agy_exe();
    let mut cmd = Command::new(&exe);
    if validate_cli_model(&model) {
        cmd.arg("--model").arg(model.trim());
    }
    if let Some(ref conv_id) = agy_conversation_id {
        if validate_conv_id(conv_id) {
            cmd.arg("--conversation").arg(conv_id.trim());
        }
    }
    cmd.arg("--output-format")
        .arg("stream-json")
        .arg("--disable-slash-commands")
        .arg("--dangerously-skip-permissions")
        .arg("-p")
        .arg(&full_prompt)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = app.emit(
                &evt_error,
                ErrorEvent {
                    stream_id,
                    error: format!("無法啟動 agy ({exe}): {e}"),
                },
            );
            return;
        }
    };

    let stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            let _ = app.emit(
                &evt_error,
                ErrorEvent {
                    stream_id,
                    error: "無法讀取 agy 輸出串流".to_string(),
                },
            );
            return;
        }
    };

    let stderr_handle = child.stderr.take().map(|stderr| {
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr).lines();
            let mut acc = String::new();
            while let Ok(Some(line)) = reader.next_line().await {
                if !acc.is_empty() {
                    acc.push('\n');
                }
                acc.push_str(&line);
            }
            acc
        })
    });

    let mut lines = BufReader::new(stdout).lines();
    let mut full_text = String::new();
    let mut detected_conv_id = agy_conversation_id;
    let mut result_fallback_text: Option<String> = None;

    while let Ok(Some(line)) = lines.next_line().await {
        if cancel_flag.load(Ordering::Relaxed) {
            let _ = child.kill().await;
            break;
        }

        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }

        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        if let Some(cid) = val.get("conversation_id").and_then(|v| v.as_str()) {
            if !cid.is_empty() {
                detected_conv_id = Some(cid.to_string());
            }
        }

        let evt_type = val.get("event").and_then(|v| v.as_str()).unwrap_or("");
        match evt_type {
            "init" => {
                let _ = app.emit(
                    &evt_chunk,
                    ChunkEvent {
                        stream_id: stream_id.clone(),
                        delta: String::new(),
                        sources: Vec::new(),
                        agy_conversation_id: detected_conv_id.clone(),
                        status_hint: Some("AGY 已啟動，正在讀取畫面...".to_string()),
                    },
                );
            }
            "step_update" => {
                if let Some(su) = val.get("step_update") {
                    if let Some(cid) = su.get("conversation_id").and_then(|v| v.as_str()) {
                        if !cid.is_empty() {
                            detected_conv_id = Some(cid.to_string());
                        }
                    }
                    let step_type = su.get("step_type").and_then(|v| v.as_str()).unwrap_or("");
                    if step_type == "tool" {
                        let tool_name = su.get("tool_name").and_then(|v| v.as_str()).unwrap_or("");
                        let hint = match tool_name {
                            "read_file" | "view_file" => "AGY 正在檢視圈選截圖...",
                            "search_web" => "AGY 正在連網搜尋...",
                            _ => "AGY 正在處理中...",
                        };
                        let _ = app.emit(
                            &evt_chunk,
                            ChunkEvent {
                                stream_id: stream_id.clone(),
                                delta: String::new(),
                                sources: Vec::new(),
                                agy_conversation_id: detected_conv_id.clone(),
                                status_hint: Some(hint.to_string()),
                            },
                        );
                    } else if step_type == "agent_response" {
                        if let Some(delta) = su.get("text_delta").and_then(|v| v.as_str()) {
                            if !delta.is_empty() {
                                full_text.push_str(delta);
                                let _ = app.emit(
                                    &evt_chunk,
                                    ChunkEvent {
                                        stream_id: stream_id.clone(),
                                        delta: delta.to_string(),
                                        sources: Vec::new(),
                                        agy_conversation_id: detected_conv_id.clone(),
                                        status_hint: None,
                                    },
                                );
                            }
                        }
                    }
                }
            }
            "result" => {
                if let Some(res) = val.get("result") {
                    if let Some(cid) = res.get("conversation_id").and_then(|v| v.as_str()) {
                        if !cid.is_empty() {
                            detected_conv_id = Some(cid.to_string());
                        }
                    }
                    if let Some(resp_text) = res.get("response").and_then(|v| v.as_str()) {
                        result_fallback_text = Some(resp_text.to_string());
                    }
                }
            }
            "error" => {
                let err_msg = val
                    .get("error")
                    .and_then(|v| v.as_str())
                    .or_else(|| val.pointer("/error/message").and_then(|v| v.as_str()))
                    .unwrap_or("AGY 執行發生未知錯誤")
                    .to_string();
                let _ = app.emit(
                    &evt_error,
                    ErrorEvent {
                        stream_id,
                        error: err_msg,
                    },
                );
                return;
            }
            _ => {}
        }
    }

    let status = child.wait().await;
    let stderr_text = if let Some(h) = stderr_handle {
        h.await.unwrap_or_default()
    } else {
        String::new()
    };

    if full_text.trim().is_empty() {
        if let Some(fb) = result_fallback_text {
            full_text = fb;
        }
    }

    if full_text.trim().is_empty() && !cancel_flag.load(Ordering::Relaxed) {
        let code_info = status
            .map(|s| format!("{s}"))
            .unwrap_or_else(|e| format!("{e}"));
        let msg = if stderr_text.trim().is_empty() {
            format!("AGY 未回傳內容 ({code_info})")
        } else {
            format!("AGY 錯誤: {}", stderr_text.trim())
        };
        let _ = app.emit(&evt_error, ErrorEvent { stream_id, error: msg });
        return;
    }

    if auto_copy_on_done && !full_text.trim().is_empty() {
        let cleaned = clean_latex_output(&full_text);
        let _ = crate::capture::copy_text_to_clipboard(&cleaned);
    }

    let _ = app.emit(
        &evt_done,
        DoneEvent {
            stream_id,
            full_text,
            sources: Vec::new(),
            agy_conversation_id: detected_conv_id,
        },
    );
}

pub async fn run_agy_json_prompt(
    app: &AppHandle,
    model: &str,
    image_data_url: &str,
    prompt_body: &str,
) -> Result<String, String> {
    let path = save_capture_png(app, image_data_url)?;
    let prompt = format!("{prompt_body}\n@{}", path.to_string_lossy());

    let exe = resolve_agy_exe();
    let mut cmd = Command::new(&exe);
    if validate_cli_model(model) {
        cmd.arg("--model").arg(model.trim());
    }
    cmd.arg("--output-format")
        .arg("json")
        .arg("--disable-slash-commands")
        .arg("--dangerously-skip-permissions")
        .arg("-p")
        .arg(&prompt)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd
        .output()
        .await
        .map_err(|e| format!("AGY 執行失敗: {e}"))?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("AGY 錯誤: {err}"));
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    for line in stdout.lines().rev() {
        if let Ok(val) = serde_json::from_str::<Value>(line.trim()) {
            if let Some(resp) = val
                .pointer("/result/response")
                .or_else(|| val.get("response"))
                .and_then(|v| v.as_str())
            {
                return Ok(resp.trim().to_string());
            }
        }
    }

    Ok(stdout.trim().to_string())
}

pub async fn ocr_via_agy(
    app: &AppHandle,
    model: &str,
    image_data_url: &str,
) -> Result<String, String> {
    run_agy_json_prompt(
        app,
        model,
        image_data_url,
        "請使用 read_file 檢視這張圖片，並精準辨識擷取圖中所有文字、程式碼或數學公式。規則：只輸出擷取出的純內容，不要加任何前言、結語或解釋。數學公式用 LaTeX，程式碼保持縮排。",
    )
    .await
}
