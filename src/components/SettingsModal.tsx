import React, { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  Check,
  ExternalLink,
  Eye,
  EyeOff,
  Keyboard,
  Loader2,
  RefreshCw,
  X,
} from "lucide-react";
import type { AgyModelInfo, AppSettings } from "../types";

interface SettingsModalProps {
  settings: AppSettings;
  onSave: (updated: AppSettings) => Promise<void>;
  onClose: () => void;
}

const PRESET_API_MODELS = [
  "gemini-2.5-flash",
  "gemini-2.5-pro",
  "gemini-2.0-flash",
];

const PRESET_CAPTURE_HOTKEYS = [
  "Alt+Space",
  "Alt+G",
  "Alt+S",
  "Alt+Shift+G",
  "Ctrl+Shift+Space",
];

const PRESET_WEB_HOTKEYS = [
  "Alt+W",
  "Alt+Q",
  "Alt+Shift+W",
  "Ctrl+Shift+G",
];

function formatRecordedHotkey(e: KeyboardEvent): string | null {
  const ignored = new Set(["Control", "Alt", "Shift", "Meta"]);
  if (ignored.has(e.key)) return null;

  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  if (e.metaKey) mods.push("Super");
  if (mods.length === 0) return null;

  let keyName = e.key;
  if (e.code === "Space" || e.key === " ") {
    keyName = "Space";
  } else if (e.code.startsWith("Key")) {
    keyName = e.code.slice(3).toUpperCase();
  } else if (e.code.startsWith("Digit")) {
    keyName = e.code.slice(5);
  } else if (keyName.length === 1) {
    keyName = keyName.toUpperCase();
  }

  return [...mods, keyName].join("+");
}

export const SettingsModal: React.FC<SettingsModalProps> = ({
  settings,
  onSave,
  onClose,
}) => {
  const [draft, setDraft] = useState<AppSettings>({ ...settings });
  const [autostart, setAutostart] = useState(false);
  const [recordingTarget, setRecordingTarget] = useState<"capture" | "web" | null>(null);
  const [showKey, setShowKey] = useState(false);
  const [saving, setSaving] = useState(false);
  const [fetchingAgy, setFetchingAgy] = useState(false);
  const [fetchingApi, setFetchingApi] = useState(false);
  const [agyModels, setAgyModels] = useState<AgyModelInfo[]>([]);
  const [apiModels, setApiModels] = useState<string[]>(PRESET_API_MODELS);
  const [statusMsg, setStatusMsg] = useState<{ type: "ok" | "err"; text: string } | null>(null);

  useEffect(() => {
    setDraft({ ...settings });
  }, [settings]);

  useEffect(() => {
    invoke<boolean>("get_autostart_enabled")
      .then(setAutostart)
      .catch(() => {});
    invoke<AgyModelInfo[]>("list_agy_models_cmd")
      .then((list) => {
        if (list.length > 0) setAgyModels(list);
      })
      .catch(() => {});
  }, []);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (recordingTarget) {
        e.preventDefault();
        e.stopPropagation();
        if (e.key === "Escape") {
          setRecordingTarget(null);
          return;
        }
        const combo = formatRecordedHotkey(e);
        if (combo) {
          setDraft((prev) =>
            recordingTarget === "capture"
              ? { ...prev, hotkey: combo }
              : { ...prev, webHotkey: combo }
          );
          setRecordingTarget(null);
        }
        return;
      }
      if (e.key === "Escape") {
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [recordingTarget, onClose]);

  const handleFetchAgyModels = async () => {
    setFetchingAgy(true);
    setStatusMsg(null);
    try {
      const models = await invoke<AgyModelInfo[]>("list_agy_models_cmd");
      if (models.length > 0) {
        setAgyModels(models);
        setStatusMsg({
          type: "ok",
          text: `本機 CLI 連線正常，共偵測到 ${models.length} 個可用模型`,
        });
      } else {
        setStatusMsg({ type: "err", text: "未能讀取到本機 CLI 模型清單" });
      }
    } catch (err) {
      setStatusMsg({ type: "err", text: String(err) });
    } finally {
      setFetchingAgy(false);
    }
  };

  const handleFetchApiModels = async () => {
    setFetchingApi(true);
    setStatusMsg(null);
    try {
      const models = await invoke<string[]>("list_gemini_models", {
        apiKey: draft.apiKey,
      });
      if (models.length > 0) {
        const merged = Array.from(new Set([...models, ...PRESET_API_MODELS]));
        setApiModels(merged);
        setStatusMsg({ type: "ok", text: `Gemini API 連線成功，共讀取 ${models.length} 個模型` });
      } else {
        setStatusMsg({ type: "err", text: "連線成功，但未找到支援 generateContent 的模型" });
      }
    } catch (err) {
      setStatusMsg({ type: "err", text: String(err) });
    } finally {
      setFetchingApi(false);
    }
  };

  const handleSave = async () => {
    const cleanCap = draft.hotkey.trim();
    const cleanWeb = draft.webHotkey.trim();
    if (!cleanCap) {
      setStatusMsg({ type: "err", text: "全域圈選快捷鍵不可空白" });
      return;
    }
    if (cleanWeb && cleanCap.toLowerCase() === cleanWeb.toLowerCase()) {
      setStatusMsg({ type: "err", text: "圈選快捷鍵與小視窗快捷鍵不可設為同一組按鍵" });
      return;
    }

    setSaving(true);
    setStatusMsg(null);
    try {
      await invoke("set_autostart_enabled", { enabled: autostart });
      await onSave({ ...draft, hotkey: cleanCap, webHotkey: cleanWeb });
      onClose();
    } catch (err) {
      setStatusMsg({ type: "err", text: String(err) });
    } finally {
      setSaving(false);
    }
  };

  return (
    <div
      onClick={onClose}
      className="fixed inset-0 z-50 bg-black/75 backdrop-blur-md flex items-center justify-center p-3"
    >
      <div
        onClick={(e) => e.stopPropagation()}
        className="w-full max-w-[445px] max-h-[92vh] flex flex-col rounded-2xl c2g-glass-card c2g-pop-in overflow-hidden"
      >
        {/* Header */}
        <div className="flex items-center justify-between px-4 py-3 border-b border-white/[0.08] bg-white/[0.02]">
          <h2 className="text-sm font-semibold text-slate-100">設定 — Circle to Gemini</h2>
          <button
            onClick={onClose}
            className="p-1 rounded-lg text-slate-400 hover:text-white hover:bg-white/[0.08] cursor-pointer"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        {/* Body */}
        <div className="flex-1 overflow-y-auto p-4 space-y-4 text-xs">
          {/* Default Engine */}
          <div className="space-y-1.5">
            <label className="text-slate-300 font-medium block">提問預設引擎</label>
            <div className="grid grid-cols-3 gap-1.5">
              <button
                type="button"
                onClick={() => setDraft({ ...draft, defaultMode: "agy" })}
                className={`p-2.5 rounded-xl border text-left cursor-pointer transition-all ${
                  draft.defaultMode === "agy"
                    ? "bg-[#4285f4]/18 border-[#60a5fa] text-sky-100"
                    : "bg-white/[0.02] border-white/[0.08] text-slate-400 hover:border-white/20"
                }`}
              >
                <div className="font-semibold">本機 CLI</div>
                <div className="text-[10px] text-slate-400 mt-0.5">串接本機已授權 CLI</div>
              </button>
              <button
                type="button"
                onClick={() => setDraft({ ...draft, defaultMode: "api" })}
                className={`p-2.5 rounded-xl border text-left cursor-pointer transition-all ${
                  draft.defaultMode === "api"
                    ? "bg-emerald-500/18 border-emerald-400 text-emerald-100"
                    : "bg-white/[0.02] border-white/[0.08] text-slate-400 hover:border-white/20"
                }`}
              >
                <div className="font-semibold">Gemini API</div>
                <div className="text-[10px] text-slate-400 mt-0.5">自備官方 API Key</div>
              </button>
              <button
                type="button"
                onClick={() => setDraft({ ...draft, defaultMode: "web" })}
                className={`p-2.5 rounded-xl border text-left cursor-pointer transition-all ${
                  draft.defaultMode === "web"
                    ? "bg-purple-500/18 border-purple-400 text-purple-100"
                    : "bg-white/[0.02] border-white/[0.08] text-slate-400 hover:border-white/20"
                }`}
              >
                <div className="font-semibold">網頁小視窗</div>
                <div className="text-[10px] text-slate-400 mt-0.5">瀏覽器獨立視窗</div>
              </button>
            </div>
          </div>

          {statusMsg && (
            <div
              className={`px-3 py-2 rounded-xl text-[11px] border ${
                statusMsg.type === "ok"
                  ? "bg-emerald-950/60 border-emerald-700/60 text-emerald-300"
                  : "bg-rose-950/60 border-rose-700/60 text-rose-300"
              }`}
            >
              {statusMsg.text}
            </div>
          )}

          {/* Global Capture Hotkey */}
          <div className="space-y-2 p-3 rounded-xl bg-white/[0.025] border border-white/[0.08]">
            <div className="flex items-center justify-between">
              <label className="text-slate-200 font-medium">全域圈選快捷鍵（再按一次收回浮層）</label>
              <button
                type="button"
                onClick={() =>
                  setRecordingTarget((cur) => (cur === "capture" ? null : "capture"))
                }
                className={`flex items-center gap-1 px-2.5 py-1 rounded-lg text-[11px] font-medium cursor-pointer transition-colors ${
                  recordingTarget === "capture"
                    ? "bg-amber-500/25 border border-amber-400/60 text-amber-200 animate-pulse"
                    : "bg-white/[0.07] hover:bg-white/[0.14] text-[#8ab4f8]"
                }`}
              >
                <Keyboard className="w-3.5 h-3.5" />
                <span>{recordingTarget === "capture" ? "請按下組合鍵..." : "錄製快捷鍵"}</span>
              </button>
            </div>
            <div className="flex flex-wrap gap-1.5">
              {PRESET_CAPTURE_HOTKEYS.map((hk) => (
                <button
                  key={hk}
                  type="button"
                  onClick={() => {
                    setRecordingTarget(null);
                    setDraft({ ...draft, hotkey: hk });
                  }}
                  className={`px-2.5 py-1 rounded-lg border text-[11px] font-mono cursor-pointer transition-colors ${
                    draft.hotkey === hk
                      ? "bg-[#4285f4]/25 border-[#60a5fa] text-sky-100"
                      : "bg-black/35 border-white/[0.08] text-slate-400 hover:text-slate-200"
                  }`}
                >
                  {hk}
                </button>
              ))}
            </div>
            <input
              type="text"
              value={draft.hotkey}
              onChange={(e) => setDraft({ ...draft, hotkey: e.target.value })}
              placeholder="例如 Alt+Space 或 Alt+G"
              className="w-full bg-black/40 border border-white/10 rounded-xl px-3 py-1.5 text-slate-100 font-mono text-xs focus:outline-none focus:border-[#60a5fa]"
            />
          </div>

          {/* Direct Mini-Window Global Hotkey */}
          <div className="space-y-2 p-3 rounded-xl bg-white/[0.025] border border-white/[0.08]">
            <div className="flex items-center justify-between">
              <label className="text-purple-200 font-medium">一鍵開啟小視窗快捷鍵</label>
              <div className="flex items-center gap-1.5">
                {draft.webHotkey && (
                  <button
                    type="button"
                    onClick={() => {
                      setRecordingTarget(null);
                      setDraft({ ...draft, webHotkey: "" });
                    }}
                    className="px-2 py-1 rounded-lg text-[11px] bg-white/[0.05] hover:bg-rose-500/20 text-slate-400 hover:text-rose-200 cursor-pointer transition-colors"
                  >
                    停用
                  </button>
                )}
                <button
                  type="button"
                  onClick={() =>
                    setRecordingTarget((cur) => (cur === "web" ? null : "web"))
                  }
                  className={`flex items-center gap-1 px-2.5 py-1 rounded-lg text-[11px] font-medium cursor-pointer transition-colors ${
                    recordingTarget === "web"
                      ? "bg-amber-500/25 border border-amber-400/60 text-amber-200 animate-pulse"
                      : "bg-purple-500/20 hover:bg-purple-500/30 text-purple-200"
                  }`}
                >
                  <Keyboard className="w-3.5 h-3.5" />
                  <span>{recordingTarget === "web" ? "請按下組合鍵..." : "錄製快捷鍵"}</span>
                </button>
              </div>
            </div>
            <div className="flex flex-wrap gap-1.5">
              {PRESET_WEB_HOTKEYS.map((hk) => (
                <button
                  key={hk}
                  type="button"
                  onClick={() => {
                    setRecordingTarget(null);
                    setDraft({ ...draft, webHotkey: hk });
                  }}
                  className={`px-2.5 py-1 rounded-lg border text-[11px] font-mono cursor-pointer transition-colors ${
                    draft.webHotkey === hk
                      ? "bg-purple-500/25 border-purple-400 text-purple-100"
                      : "bg-black/35 border-white/[0.08] text-slate-400 hover:text-slate-200"
                  }`}
                >
                  {hk}
                </button>
              ))}
            </div>
            <input
              type="text"
              value={draft.webHotkey}
              onChange={(e) => setDraft({ ...draft, webHotkey: e.target.value })}
              placeholder="例如 Alt+W（留空則停用此快捷鍵）"
              className="w-full bg-black/40 border border-white/10 rounded-xl px-3 py-1.5 text-slate-100 font-mono text-xs focus:outline-none focus:border-purple-400"
            />
          </div>

          {/* Local CLI Model Section */}
          <div className="space-y-1.5 p-3 rounded-xl bg-white/[0.025] border border-white/[0.08]">
            <div className="flex items-center justify-between">
              <label className="text-[#8ab4f8] font-medium">本機 CLI 模型（動態偵測）</label>
              <button
                type="button"
                disabled={fetchingAgy}
                onClick={handleFetchAgyModels}
                className="flex items-center gap-1 px-2 py-0.5 rounded-lg bg-white/[0.07] hover:bg-white/[0.14] text-sky-300 text-[11px] cursor-pointer disabled:opacity-50"
              >
                {fetchingAgy ? (
                  <Loader2 className="w-3 h-3 animate-spin" />
                ) : (
                  <RefreshCw className="w-3 h-3" />
                )}
                <span>偵測清單</span>
              </button>
            </div>
            <select
              value={
                draft.agyModel === "" || agyModels.some((m) => m.id === draft.agyModel)
                  ? draft.agyModel
                  : "__custom"
              }
              onChange={(e) => {
                if (e.target.value !== "__custom") {
                  setDraft({ ...draft, agyModel: e.target.value });
                }
              }}
              className="w-full bg-[#0d1018] border border-white/12 rounded-xl px-3 py-2 text-slate-100 focus:outline-none focus:border-[#60a5fa]"
            >
              <option value="">使用本機 CLI 預設模型</option>
              {agyModels.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.label}
                </option>
              ))}
              {draft.agyModel !== "" && !agyModels.some((m) => m.id === draft.agyModel) && (
                <option value="__custom">自訂：{draft.agyModel}</option>
              )}
            </select>
            <div className="text-[10.5px] text-slate-400 leading-relaxed">
              主對話面板採用此模型；浮層快捷功能會優先使用 Windows 本地 WinRT OCR 與輕量快速模型以降低延遲。
            </div>
          </div>

          {/* Gemini API Section */}
          <div className="space-y-2 p-3 rounded-xl bg-white/[0.02] border border-white/[0.07]">
            <div className="flex items-center justify-between">
              <label className="text-slate-300 font-medium">Gemini API Key（API 模式專用）</label>
              <button
                type="button"
                onClick={() => openUrl("https://aistudio.google.com/apikey")}
                className="flex items-center gap-1 text-sky-400 hover:text-sky-300 cursor-pointer text-[11px]"
              >
                <span>取得 Key</span>
                <ExternalLink className="w-3 h-3" />
              </button>
            </div>
            <div className="relative">
              <input
                type={showKey ? "text" : "password"}
                value={draft.apiKey}
                onChange={(e) => setDraft({ ...draft, apiKey: e.target.value })}
                placeholder="輸入你的 Gemini API Key"
                className="w-full bg-[#0d1018] border border-white/12 rounded-xl px-3 py-1.5 pr-9 text-slate-100 focus:outline-none focus:border-[#60a5fa] font-mono text-xs"
              />
              <button
                type="button"
                onClick={() => setShowKey((s) => !s)}
                className="absolute right-2.5 top-1/2 -translate-y-1/2 text-slate-400 hover:text-slate-200 cursor-pointer"
              >
                {showKey ? <EyeOff className="w-4 h-4" /> : <Eye className="w-4 h-4" />}
              </button>
            </div>
            <div className="flex items-center gap-2">
              <select
                value={apiModels.includes(draft.model) ? draft.model : "__custom"}
                onChange={(e) => {
                  if (e.target.value !== "__custom") {
                    setDraft({ ...draft, model: e.target.value });
                  }
                }}
                className="flex-1 bg-[#0d1018] border border-white/12 rounded-xl px-2.5 py-1.5 text-slate-100 text-[11.5px] focus:outline-none focus:border-[#60a5fa]"
              >
                {apiModels.map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </select>
              <button
                type="button"
                disabled={fetchingApi}
                onClick={handleFetchApiModels}
                className="flex items-center gap-1 px-2.5 py-1.5 rounded-xl bg-white/[0.07] hover:bg-white/[0.14] text-sky-300 text-[11px] cursor-pointer disabled:opacity-50 shrink-0"
              >
                {fetchingApi ? (
                  <Loader2 className="w-3 h-3 animate-spin" />
                ) : (
                  <RefreshCw className="w-3 h-3" />
                )}
                <span>測試 Key</span>
              </button>
            </div>
          </div>

          {/* Toggles */}
          <div className="space-y-2">
            <label className="flex items-center justify-between p-2.5 rounded-xl bg-white/[0.025] border border-white/[0.08] cursor-pointer">
              <div>
                <div className="text-slate-200 font-medium">開機自動啟動（靜默常駐系統匣）</div>
                <div className="text-[11px] text-slate-400">登入 Windows 時背景啟動，不跳出視窗干擾工作</div>
              </div>
              <input
                type="checkbox"
                checked={autostart}
                onChange={(e) => setAutostart(e.target.checked)}
                className="w-4 h-4 accent-[#4285f4]"
              />
            </label>

            <label className="flex items-center justify-between p-2.5 rounded-xl bg-white/[0.025] border border-white/[0.08] cursor-pointer">
              <div>
                <div className="text-slate-200 font-medium">API 模式啟用搜尋連網參考 (Search Grounding)</div>
                <div className="text-[11px] text-slate-400">呼叫 Gemini API 時附帶即時網頁搜尋來源</div>
              </div>
              <input
                type="checkbox"
                checked={draft.enableSearchGrounding}
                onChange={(e) =>
                  setDraft({ ...draft, enableSearchGrounding: e.target.checked })
                }
                className="w-4 h-4 accent-[#4285f4]"
              />
            </label>

            <label className="flex items-center justify-between p-2.5 rounded-xl bg-white/[0.025] border border-white/[0.08] cursor-pointer">
              <div>
                <div className="text-slate-200 font-medium">對話面板固定在最上層（預設關閉）</div>
                <div className="text-[11px] text-slate-400">關閉時不會擋住其他新開啟的視窗</div>
              </div>
              <input
                type="checkbox"
                checked={draft.alwaysOnTop}
                onChange={(e) => setDraft({ ...draft, alwaysOnTop: e.target.checked })}
                className="w-4 h-4 accent-[#4285f4]"
              />
            </label>
          </div>
        </div>

        {/* Footer */}
        <div className="flex items-center justify-end gap-2 px-4 py-3 border-t border-white/[0.08] bg-white/[0.02]">
          <button
            onClick={onClose}
            className="px-3.5 py-1.5 rounded-xl text-xs text-slate-300 hover:bg-white/[0.08] cursor-pointer"
          >
            取消
          </button>
          <button
            disabled={saving}
            onClick={handleSave}
            className="flex items-center gap-1.5 px-4 py-1.5 rounded-xl text-xs font-medium c2g-aurora-btn text-white cursor-pointer disabled:opacity-50"
          >
            {saving ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <Check className="w-3.5 h-3.5" />}
            <span>儲存設定</span>
          </button>
        </div>
      </div>
    </div>
  );
};
