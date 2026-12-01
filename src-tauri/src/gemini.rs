use crate::capture::strip_data_url_prefix;
use crate::config::GroundingSource;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnInput {
    pub role: String, // "user" | "model"
    pub text: String,
    #[serde(default)]
    pub images: Vec<String>, // data:image/png;base64,...
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamChatRequest {
    pub stream_id: String,
    pub api_key: String,
    pub model: String,
    pub system_prompt: String,
    pub enable_search_grounding: bool,
    pub messages: Vec<TurnInput>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ChunkEvent {
    stream_id: String,
    delta: String,
    sources: Vec<GroundingSource>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DoneEvent {
    stream_id: String,
    full_text: String,
    sources: Vec<GroundingSource>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ErrorEvent {
    stream_id: String,
    error: String,
}

fn build_contents(messages: &[TurnInput]) -> Vec<Value> {
    messages
        .iter()
        .map(|msg| {
            let mut parts: Vec<Value> = Vec::new();
            for img in &msg.images {
                let mime = if img.starts_with("data:image/jpeg") {
                    "image/jpeg"
                } else if img.starts_with("data:image/webp") {
                    "image/webp"
                } else {
                    "image/png"
                };
                parts.push(json!({
                    "inline_data": {
                        "mime_type": mime,
                        "data": strip_data_url_prefix(img)
                    }
                }));
            }
            if !msg.text.trim().is_empty() || parts.is_empty() {
                parts.push(json!({ "text": msg.text }));
            }
            json!({
                "role": if msg.role == "model" { "model" } else { "user" },
                "parts": parts
            })
        })
        .collect()
}

fn extract_sources(val: &Value) -> Vec<GroundingSource> {
    let mut out = Vec::new();
    if let Some(chunks) = val
        .pointer("/candidates/0/groundingMetadata/groundingChunks")
        .and_then(|v| v.as_array())
    {
        for chunk in chunks {
            if let Some(web) = chunk.get("web") {
                let title = web
                    .get("title")
                    .and_then(|t| t.as_str())
                    .unwrap_or("來源")
                    .to_string();
                let uri = web
                    .get("uri")
                    .and_then(|u| u.as_str())
                    .unwrap_or("")
                    .to_string();
                if !uri.is_empty() {
                    out.push(GroundingSource { title, uri });
                }
            }
        }
    }
    out
}

pub async fn run_stream_chat(
    app: AppHandle,
    req: StreamChatRequest,
    cancel_flag: Arc<AtomicBool>,
) {
    run_stream_chat_with_prefix(app, "gemini", false, req, cancel_flag).await;
}

fn validate_model_name(raw: &str) -> Result<&str, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err("模型名稱格式無效".to_string());
    }
    Ok(trimmed)
}

pub async fn run_stream_chat_with_prefix(
    app: AppHandle,
    event_prefix: &str,
    auto_copy_on_done: bool,
    req: StreamChatRequest,
    cancel_flag: Arc<AtomicBool>,
) {
    let evt_chunk = format!("{event_prefix}-chunk");
    let evt_done = format!("{event_prefix}-done");
    let evt_error = format!("{event_prefix}-error");

    let api_key = req.api_key.trim();
    if api_key.is_empty() {
        let _ = app.emit(
            &evt_error,
            ErrorEvent {
                stream_id: req.stream_id,
                error: "尚未設定 Gemini API Key，請點右上角齒輪填入（或切換至本機 CLI 模式）。"
                    .to_string(),
            },
        );
        return;
    }

    let model = match validate_model_name(&req.model) {
        Ok(m) => m,
        Err(e) => {
            let _ = app.emit(
                &evt_error,
                ErrorEvent {
                    stream_id: req.stream_id,
                    error: e,
                },
            );
            return;
        }
    };
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:streamGenerateContent?alt=sse",
        model
    );

    let mut body = json!({
        "contents": build_contents(&req.messages)
    });

    if !req.system_prompt.trim().is_empty() {
        body["system_instruction"] = json!({
            "parts": [{ "text": req.system_prompt }]
        });
    }

    if req.enable_search_grounding {
        body["tools"] = json!([{ "google_search": {} }]);
    }

    let client = reqwest::Client::new();
    let resp = match client
        .post(&url)
        .header("x-goog-api-key", api_key)
        .json(&body)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let _ = app.emit(
                &evt_error,
                ErrorEvent {
                    stream_id: req.stream_id,
                    error: format!("連線 Gemini API 失敗: {e}"),
                },
            );
            return;
        }
    };

    if !resp.status().is_success() {
        let status = resp.status();
        let err_body = resp.text().await.unwrap_or_default();
        let parsed_msg = serde_json::from_str::<Value>(&err_body)
            .ok()
            .and_then(|v| {
                v.pointer("/error/message")
                    .and_then(|m| m.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or(err_body);
        let _ = app.emit(
            &evt_error,
            ErrorEvent {
                stream_id: req.stream_id,
                error: format!("Gemini API 錯誤 ({status}): {parsed_msg}"),
            },
        );
        return;
    }

    let mut stream = resp.bytes_stream();
    let mut line_buf = String::new();
    let mut full_text = String::new();
    let mut all_sources: Vec<GroundingSource> = Vec::new();

    while let Some(chunk_res) = stream.next().await {
        if cancel_flag.load(Ordering::Relaxed) {
            break;
        }

        let bytes = match chunk_res {
            Ok(b) => b,
            Err(e) => {
                let _ = app.emit(
                    &evt_error,
                    ErrorEvent {
                        stream_id: req.stream_id,
                        error: format!("串流中斷: {e}"),
                    },
                );
                return;
            }
        };

        let text_chunk = String::from_utf8_lossy(&bytes);
        line_buf.push_str(&text_chunk);

        while let Some(newline_pos) = line_buf.find('\n') {
            let line = line_buf[..newline_pos].trim().to_string();
            line_buf.drain(..=newline_pos);

            if let Some(json_str) = line.strip_prefix("data:") {
                let json_str = json_str.trim();
                if json_str.is_empty() || json_str == "[DONE]" {
                    continue;
                }
                if let Ok(val) = serde_json::from_str::<Value>(json_str) {
                    let mut delta = String::new();
                    if let Some(parts) = val
                        .pointer("/candidates/0/content/parts")
                        .and_then(|p| p.as_array())
                    {
                        for p in parts {
                            if let Some(t) = p.get("text").and_then(|x| x.as_str()) {
                                delta.push_str(t);
                            }
                        }
                    }

                    let new_sources = extract_sources(&val);
                    for s in new_sources {
                        if !all_sources.iter().any(|existing| existing.uri == s.uri) {
                            all_sources.push(s);
                        }
                    }

                    if !delta.is_empty() || !all_sources.is_empty() {
                        full_text.push_str(&delta);
                        let _ = app.emit(
                            &evt_chunk,
                            ChunkEvent {
                                stream_id: req.stream_id.clone(),
                                delta,
                                sources: all_sources.clone(),
                            },
                        );
                    }
                }
            }
        }
    }

    if auto_copy_on_done && !full_text.trim().is_empty() {
        let cleaned = crate::agy::clean_latex_output(&full_text);
        let _ = crate::capture::copy_text_to_clipboard(&cleaned);
    }

    let _ = app.emit(
        &evt_done,
        DoneEvent {
            stream_id: req.stream_id,
            full_text,
            sources: all_sources,
        },
    );
}

/// Ultra-fast Gemini 2.5 Flash Vision JSON call (~1.2–2.0s):
/// - Disables thinking (`thinkingBudget: 0`) to eliminate 3–5s reasoning delay
/// - Enforces strict JSON output (`responseMimeType: "application/json"`)
/// - Downscales large screenshots to max 1024px JPEG Q85 for minimal vision token latency
pub async fn generate_ar_json_fast(
    api_key: &str,
    model: &str,
    image_rgba: &image::RgbaImage,
    prompt_text: &str,
) -> Result<String, String> {
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};

    let api_key = api_key.trim();
    if api_key.is_empty() {
        return Err("請先設定 Gemini API Key".to_string());
    }

    // Resize to max 1024px & encode fast JPEG Q85 (~50–90KB)
    let dyn_img = image::DynamicImage::ImageRgba8(image_rgba.clone());
    let rgb = if dyn_img.width() > 1024 || dyn_img.height() > 1024 {
        dyn_img
            .resize(1024, 1024, image::imageops::FilterType::Triangle)
            .to_rgb8()
    } else {
        dyn_img.to_rgb8()
    };
    let mut jpeg_bytes = Vec::with_capacity(64 * 1024);
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg_bytes, 85);
    enc.encode_image(&rgb)
        .map_err(|e| format!("編碼圖片失敗: {e}"))?;
    let b64 = BASE64.encode(&jpeg_bytes);

    let model = validate_model_name(model)?;
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
        model
    );

    let body = json!({
        "contents": [{
            "role": "user",
            "parts": [
                {
                    "inline_data": {
                        "mime_type": "image/jpeg",
                        "data": b64
                    }
                },
                { "text": prompt_text }
            ]
        }],
        "generationConfig": {
            "temperature": 0.1,
            "responseMimeType": "application/json",
            "thinkingConfig": {
                "thinkingBudget": 0
            }
        }
    });

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| format!("建立 HTTP 用戶端失敗: {e}"))?;

    let resp = client
        .post(&url)
        .header("x-goog-api-key", api_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("連線 Gemini API 失敗: {e}"))?;

    if !resp.status().is_success() {
        let err_text = resp.text().await.unwrap_or_default();
        return Err(format!("Gemini API 錯誤: {err_text}"));
    }

    let val: Value = resp
        .json()
        .await
        .map_err(|e| format!("解析回應失敗: {e}"))?;

    let mut out = String::new();
    if let Some(parts) = val
        .pointer("/candidates/0/content/parts")
        .and_then(|p| p.as_array())
    {
        for p in parts {
            if let Some(t) = p.get("text").and_then(|x| x.as_str()) {
                out.push_str(t);
            }
        }
    }
    Ok(out.trim().to_string())
}

pub async fn generate_with_image(
    api_key: &str,
    model: &str,
    image_data_url: &str,
    prompt_text: &str,
) -> Result<String, String> {
    let api_key = api_key.trim();
    if api_key.is_empty() {
        return Err("請先設定 Gemini API Key".to_string());
    }

    let model = validate_model_name(model)?;
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
        model
    );

    let body = json!({
        "contents": [{
            "role": "user",
            "parts": [
                {
                    "inline_data": {
                        "mime_type": "image/png",
                        "data": strip_data_url_prefix(image_data_url)
                    }
                },
                {
                    "text": prompt_text
                }
            ]
        }]
    });

    let client = reqwest::Client::new();
    let resp = client
        .post(&url)
        .header("x-goog-api-key", api_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("連線 Gemini API 失敗: {e}"))?;

    if !resp.status().is_success() {
        let err_text = resp.text().await.unwrap_or_default();
        return Err(format!("Gemini API 錯誤: {err_text}"));
    }

    let val: Value = resp
        .json()
        .await
        .map_err(|e| format!("解析回應失敗: {e}"))?;

    let mut out = String::new();
    if let Some(parts) = val
        .pointer("/candidates/0/content/parts")
        .and_then(|p| p.as_array())
    {
        for p in parts {
            if let Some(t) = p.get("text").and_then(|x| x.as_str()) {
                out.push_str(t);
            }
        }
    }

    Ok(out.trim().to_string())
}

pub async fn ocr_extract(
    api_key: &str,
    model: &str,
    image_data_url: &str,
) -> Result<String, String> {
    generate_with_image(
        api_key,
        model,
        image_data_url,
        "請精準辨識並擷取圖片中所有文字、程式碼或數學公式。規則：只輸出擷取出的純內容，不要加任何解釋或前綴。數學公式請以 LaTeX 表示，程式碼請保持正確縮排。",
    )
    .await
}

pub async fn fetch_available_models(api_key: &str) -> Result<Vec<String>, String> {
    let api_key = api_key.trim();
    if api_key.is_empty() {
        return Err("請先輸入 API Key".to_string());
    }
    let url = "https://generativelanguage.googleapis.com/v1beta/models";
    let client = reqwest::Client::new();
    let resp = client
        .get(url)
        .header("x-goog-api-key", api_key)
        .send()
        .await
        .map_err(|e| format!("讀取模型清單失敗: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("驗證失敗 ({status}): {body}"));
    }

    let val: Value = resp.json().await.map_err(|e| format!("解析失敗: {e}"))?;
    let mut models = Vec::new();
    if let Some(arr) = val.get("models").and_then(|m| m.as_array()) {
        for item in arr {
            let name = item.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let supports_gen = item
                .get("supportedGenerationMethods")
                .and_then(|m| m.as_array())
                .map(|methods| {
                    methods
                        .iter()
                        .any(|x| x.as_str() == Some("generateContent"))
                })
                .unwrap_or(false);

            if supports_gen && name.contains("gemini") {
                let clean = name.strip_prefix("models/").unwrap_or(name).to_string();
                models.push(clean);
            }
        }
    }
    models.sort();
    models.reverse();
    Ok(models)
}
