use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub api_key: String,
    pub model: String,
    #[serde(default = "default_agy_model")]
    pub agy_model: String,
    pub hotkey: String,
    pub default_mode: String, // "agy" | "api" | "web"
    pub enable_search_grounding: bool,
    pub system_prompt: String,
    pub always_on_top: bool,
}

fn default_agy_model() -> String {
    String::new()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            model: "gemini-2.5-flash".to_string(),
            agy_model: default_agy_model(),
            hotkey: "Alt+G".to_string(),
            default_mode: "agy".to_string(),
            enable_search_grounding: true,
            system_prompt: "你是一個精準、直覺且高效的桌面 AI 助手。請預設使用繁體中文（台灣用語）回覆，保留專有名詞與程式碼為英文。回答數學公式時請使用標準 LaTeX 語法（行內用 $...$，獨立公式用 $$...$$）。回覆請結構清晰、切中要點。".to_string(),
            always_on_top: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroundingSource {
    pub title: String,
    pub uri: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    pub role: String, // "user" | "model"
    pub text: String,
    #[serde(default)]
    pub images: Vec<String>, // data:image/png;base64,...
    #[serde(default)]
    pub sources: Vec<GroundingSource>,
    pub timestamp: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub updated_at: u64,
    #[serde(default)]
    pub agy_conversation_id: Option<String>,
    pub messages: Vec<ChatMessage>,
}

fn app_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("無法取得設定目錄: {e}"))?;
    fs::create_dir_all(&dir).map_err(|e| format!("無法建立設定目錄: {e}"))?;
    Ok(dir)
}

pub fn load_settings(app: &AppHandle) -> AppSettings {
    let Ok(dir) = app_dir(app) else {
        return AppSettings::default();
    };
    let path = dir.join("settings.json");
    match fs::read_to_string(path) {
        Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
        Err(_) => AppSettings::default(),
    }
}

pub fn save_settings_to_disk(app: &AppHandle, settings: &AppSettings) -> Result<(), String> {
    let dir = app_dir(app)?;
    let path = dir.join("settings.json");
    let json = serde_json::to_string_pretty(settings)
        .map_err(|e| format!("序列化設定失敗: {e}"))?;
    fs::write(path, json).map_err(|e| format!("寫入設定失敗: {e}"))
}

pub fn load_conversations(app: &AppHandle) -> Vec<Conversation> {
    let Ok(dir) = app_dir(app) else {
        return Vec::new();
    };
    let path = dir.join("conversations.json");
    match fs::read_to_string(path) {
        Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

pub fn save_conversations_to_disk(
    app: &AppHandle,
    conversations: &[Conversation],
) -> Result<(), String> {
    let dir = app_dir(app)?;
    let path = dir.join("conversations.json");
    // Keep at most 30 recent conversations to prevent unbounded disk growth
    let trimmed: Vec<&Conversation> = conversations.iter().take(30).collect();
    let json = serde_json::to_string(&trimmed)
        .map_err(|e| format!("序列化對話失敗: {e}"))?;
    fs::write(path, json).map_err(|e| format!("寫入對話失敗: {e}"))
}
