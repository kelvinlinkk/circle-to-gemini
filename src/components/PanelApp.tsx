import React, { memo, useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { safeOpenExternalUrl } from "../utils/safeUrl";
import {
  Camera,
  Check,
  ChevronDown,
  Copy,
  ExternalLink,
  Globe,
  History,
  ImagePlus,
  Pin,
  PinOff,
  Plus,
  RefreshCw,
  Search,
  Send,
  Settings,
  Sparkles,
  Square,
  Trash2,
  X,
  Zap,
} from "lucide-react";
import type {
  AgyModelInfo,
  AppendScreenshotEvent,
  AppSettings,
  CaptureActionEvent,
  ChatMessage,
  Conversation,
  GeminiChunkEvent,
  GeminiDoneEvent,
  GeminiErrorEvent,
  GroundingSource,
} from "../types";
import { MarkdownView } from "./MarkdownView";
import { SettingsModal } from "./SettingsModal";

const DEFAULT_SETTINGS: AppSettings = {
  apiKey: "",
  model: "gemini-2.5-flash",
  agyModel: "",
  hotkey: "Alt+G",
  webHotkey: "Alt+W",
  defaultMode: "agy",
  enableSearchGrounding: true,
  systemPrompt:
    "你是一個精準、直覺且高效的桌面 AI 助手。請預設使用繁體中文（台灣用語）回覆，保留專有名詞與程式碼為英文。回答數學公式時請使用標準 LaTeX 語法（行內用 $...$，獨立公式用 $$...$$）。回覆請結構清晰、切中要點。",
  alwaysOnTop: false,
};

const QUICK_API_MODELS = [
  { id: "gemini-2.5-flash", label: "Gemini 2.5 Flash", badge: "推" },
  { id: "gemini-2.5-pro", label: "Gemini 2.5 Pro", badge: "強" },
  { id: "gemini-2.0-flash", label: "Gemini 2.0 Flash", badge: "快" },
];

function makeId() {
  return `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
}

function defaultPromptForAction(
  action: CaptureActionEvent["action"],
  userPrompt: string
): string {
  if (userPrompt.trim().length > 0) return userPrompt.trim();
  switch (action) {
    case "translate":
      return "請將圖片中的內容精準翻譯成流暢的繁體中文（台灣用語），保留專有名詞與程式碼原樣。";
    case "explain":
      return "請逐步解析圖片中的數學公式、推導或程式碼：先給出核心直覺與用途，再用清晰步驟（數學公式請用 LaTeX）說明每個關鍵部分與潛在陷阱。";
    case "ocr":
      return "請辨識並擷取圖片中所有文字與公式。";
    default:
      return "請說明並重點解析我圈選的這個畫面內容。";
  }
}

interface MessageItemProps {
  msg: ChatMessage;
  isStreamingThis: boolean;
  statusHint: string | null;
  copied: boolean;
  onZoom: (img: string) => void;
  onCopy: (msg: ChatMessage) => void;
  onRetry?: () => void;
}

const MessageItem = memo<MessageItemProps>(
  ({ msg, isStreamingThis, statusHint, copied, onZoom, onCopy, onRetry }) => {
    if (msg.role === "user") {
      return (
        <div className="flex flex-col items-end">
          <div className="max-w-[92%] space-y-1.5">
            {msg.images.length > 0 && (
              <div className="flex flex-wrap justify-end gap-1.5">
                {msg.images.map((img, i) => (
                  <div
                    key={i}
                    onClick={() => onZoom(img)}
                    className="group relative rounded-xl overflow-hidden border border-white/12 bg-black/40 cursor-zoom-in hover:border-[#4285f4]/70 transition-all shadow-lg"
                  >
                    <img
                      src={img}
                      alt="capture"
                      loading="lazy"
                      className="max-h-36 max-w-[240px] object-contain"
                    />
                  </div>
                ))}
              </div>
            )}
            <div className="px-3.5 py-2 rounded-2xl rounded-tr-sm bg-[#2563eb]/22 border border-[#60a5fa]/30 text-[13px] text-slate-100 leading-relaxed select-text">
              {msg.text}
            </div>
          </div>
        </div>
      );
    }

    return (
      <div className="flex flex-col items-start w-full">
        <div className="w-full px-3.5 py-3 rounded-2xl rounded-tl-sm bg-white/[0.035] border border-white/[0.075]">
          {msg.text ? (
            <MarkdownView content={msg.text} />
          ) : (
            <div className="flex items-center gap-2 text-xs text-[#8ab4f8] py-0.5">
              <Sparkles className="w-3.5 h-3.5 animate-pulse shrink-0" />
              <span>{statusHint || "正在思考與解析..."}</span>
            </div>
          )}

          {isStreamingThis && msg.text && (
            <span className="inline-block w-1.5 h-3.5 ml-0.5 align-middle rounded-sm bg-[#5ec4e8] animate-pulse" />
          )}

          {msg.sources && msg.sources.length > 0 && (
            <div className="mt-3 pt-2 border-t border-white/[0.07]">
              <div className="text-[10.5px] text-slate-400 mb-1.5 flex items-center gap-1">
                <Search className="w-3 h-3 text-emerald-400" />
                <span>搜尋參考來源</span>
              </div>
              <div className="flex flex-wrap gap-1.5">
                {msg.sources.map((src, idx) => (
                  <button
                    key={idx}
                    onClick={() => safeOpenExternalUrl(src.uri)}
                    className="flex items-center gap-1 px-2 py-0.5 rounded-full bg-white/[0.04] border border-white/10 hover:border-[#4285f4]/60 text-[10.5px] text-sky-300 max-w-[200px] truncate cursor-pointer transition-colors"
                  >
                    <span className="truncate">{src.title}</span>
                    <ExternalLink className="w-2.5 h-2.5 shrink-0" />
                  </button>
                ))}
              </div>
            </div>
          )}
        </div>

        {msg.text && !isStreamingThis && (
          <div className="flex items-center gap-3 pl-1.5 pt-1 text-[11px] text-slate-500">
            <button
              onClick={() => onCopy(msg)}
              className="flex items-center gap-1 hover:text-slate-200 transition-colors cursor-pointer"
            >
              {copied ? (
                <>
                  <Check className="w-3 h-3 text-emerald-400" />
                  <span className="text-emerald-400">已複製</span>
                </>
              ) : (
                <>
                  <Copy className="w-3 h-3" />
                  <span>複製</span>
                </>
              )}
            </button>
            {onRetry && (
              <button
                onClick={onRetry}
                className="flex items-center gap-1 hover:text-slate-200 transition-colors cursor-pointer"
              >
                <RefreshCw className="w-3 h-3" />
                <span>重試</span>
              </button>
            )}
          </div>
        )}
      </div>
    );
  }
);
MessageItem.displayName = "MessageItem";

export default function PanelApp() {
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [conversations, setConversations] = useState<Conversation[]>([]);
  const [activeConvId, setActiveConvId] = useState<string | null>(null);
  const [composerText, setComposerText] = useState("");
  const [pendingImages, setPendingImages] = useState<string[]>([]);
  const [streamingMsgId, setStreamingMsgId] = useState<string | null>(null);
  const [streamStatusHint, setStreamStatusHint] = useState<string | null>(null);
  const [showSettings, setShowSettings] = useState(false);
  const [showHistory, setShowHistory] = useState(false);
  const [confirmClearAll, setConfirmClearAll] = useState(false);
  const [showModelMenu, setShowModelMenu] = useState(false);
  const [cliModels, setCliModels] = useState<AgyModelInfo[]>([]);
  const [lightboxImg, setLightboxImg] = useState<string | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [copiedMsgId, setCopiedMsgId] = useState<string | null>(null);

  const activeStreamRef = useRef<{
    streamId: string;
    convId: string;
    msgId: string;
  } | null>(null);
  const pendingChunkRef = useRef<{
    delta: string;
    sources: GroundingSource[];
    agyConvId: string | null;
    statusHint: string | null | undefined;
    rafId: number | null;
  }>({
    delta: "",
    sources: [],
    agyConvId: null,
    statusHint: undefined,
    rafId: null,
  });

  const settingsRef = useRef<AppSettings>(DEFAULT_SETTINGS);
  const settingsLoadedRef = useRef(false);
  const convsRef = useRef<Conversation[]>([]);
  const activeConvIdRef = useRef<string | null>(null);
  const scrollContainerRef = useRef<HTMLDivElement | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const toastTimerRef = useRef<number | null>(null);

  settingsRef.current = settings;
  convsRef.current = conversations;
  activeConvIdRef.current = activeConvId;

  const streaming = streamingMsgId !== null;

  const showToast = useCallback((msg: string) => {
    setToast(msg);
    if (toastTimerRef.current) window.clearTimeout(toastTimerRef.current);
    toastTimerRef.current = window.setTimeout(() => setToast(null), 2600);
  }, []);

  const persistConversations = useCallback((next: Conversation[]) => {
    setConversations(next);
    convsRef.current = next;
    invoke("save_conversations", { conversations: next }).catch(() => {});
  }, []);

  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(116, Math.max(36, el.scrollHeight))}px`;
  }, [composerText]);

  useEffect(() => {
    invoke<AppSettings>("get_settings").then((s) => {
      const normalized: AppSettings = {
        ...DEFAULT_SETTINGS,
        ...s,
        agyModel: s.agyModel ?? "",
        defaultMode:
          s.defaultMode === "api" && !s.apiKey?.trim()
            ? "agy"
            : s.defaultMode || "agy",
      };
      setSettings(normalized);
      settingsRef.current = normalized;
      settingsLoadedRef.current = true;
    });
    invoke<AgyModelInfo[]>("list_agy_models_cmd")
      .then((list) => {
        if (list.length > 0) setCliModels(list);
      })
      .catch(() => {});
    invoke<Conversation[]>("get_conversations").then((list) => {
      setConversations(list);
      convsRef.current = list;
      if (list.length > 0) {
        setActiveConvId(list[0].id);
      }
    });
  }, []);

  const activeConv = conversations.find((c) => c.id === activeConvId) ?? null;
  const activeEngine: "agy" | "api" =
    settings.defaultMode === "api" ? "api" : "agy";

  const scrollToBottom = useCallback((force = false) => {
    const el = scrollContainerRef.current;
    if (!el) return;
    const nearBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 140;
    if (force || nearBottom) {
      el.scrollTop = el.scrollHeight;
    }
  }, []);

  useEffect(() => {
    scrollToBottom(true);
  }, [activeConv?.messages.length, scrollToBottom]);

  const flushBufferedChunk = useCallback(() => {
    const buf = pendingChunkRef.current;
    buf.rafId = null;
    const cur = activeStreamRef.current;
    if (!cur) return;

    const delta = buf.delta;
    const sources = buf.sources;
    const agyConvId = buf.agyConvId;
    const statusHint = buf.statusHint;
    buf.delta = "";
    buf.sources = [];
    buf.agyConvId = null;
    buf.statusHint = undefined;

    if (statusHint !== undefined) {
      setStreamStatusHint(statusHint);
    }
    if (!delta && sources.length === 0 && !agyConvId) return;

    setConversations((prev) => {
      const next = prev.map((c) => {
        if (c.id !== cur.convId) return c;
        return {
          ...c,
          agyConversationId: agyConvId ?? c.agyConversationId,
          messages: c.messages.map((m) =>
            m.id === cur.msgId
              ? {
                  ...m,
                  text: m.text + delta,
                  sources: sources.length > 0 ? sources : m.sources,
                }
              : m
          ),
        };
      });
      convsRef.current = next;
      return next;
    });
    requestAnimationFrame(() => scrollToBottom(false));
  }, [scrollToBottom]);

  const sendTurn = useCallback(
    async (text: string, images: string[], forceNewConv = false) => {
      const trimmed = text.trim();
      if (!trimmed && images.length === 0) return;

      const s = settingsRef.current;
      const useApi = s.defaultMode === "api" && Boolean(s.apiKey?.trim());
      const now = Date.now();
      const userMsg: ChatMessage = {
        id: makeId(),
        role: "user",
        text: trimmed || "請解析這張截圖",
        images,
        sources: [],
        timestamp: now,
      };
      const assistantMsgId = makeId();
      const assistantMsg: ChatMessage = {
        id: assistantMsgId,
        role: "model",
        text: "",
        images: [],
        sources: [],
        timestamp: now + 1,
      };

      let targetConvId = forceNewConv ? null : activeConvIdRef.current;
      let nextConvs = [...convsRef.current];

      if (!targetConvId || !nextConvs.some((c) => c.id === targetConvId)) {
        const newConv: Conversation = {
          id: makeId(),
          title: (trimmed || "圈選截圖解析").slice(0, 28),
          updatedAt: now,
          agyConversationId: null,
          messages: [userMsg, assistantMsg],
        };
        targetConvId = newConv.id;
        nextConvs = [newConv, ...nextConvs];
      } else {
        nextConvs = nextConvs.map((c) =>
          c.id === targetConvId
            ? {
                ...c,
                updatedAt: now,
                messages: [...c.messages, userMsg, assistantMsg],
              }
            : c
        );
      }

      setActiveConvId(targetConvId);
      persistConversations(nextConvs);

      const targetConv = nextConvs.find((c) => c.id === targetConvId)!;
      const streamId = makeId();
      activeStreamRef.current = {
        streamId,
        convId: targetConvId,
        msgId: assistantMsgId,
      };
      setStreamingMsgId(assistantMsgId);
      setStreamStatusHint(useApi ? "Gemini API 思考中..." : "正在送往本機 CLI...");

      try {
        if (useApi) {
          const turnInputs = targetConv.messages
            .filter((m) => m.id !== assistantMsgId)
            .map((m) => ({
              role: m.role,
              text: m.text,
              images: m.images,
            }));

          await invoke("stream_gemini_chat", {
            req: {
              streamId,
              apiKey: s.apiKey,
              model: s.model,
              systemPrompt: s.systemPrompt,
              enableSearchGrounding: s.enableSearchGrounding,
              messages: turnInputs,
            },
          });
        } else {
          await invoke("stream_agy_chat", {
            req: {
              streamId,
              model: s.agyModel || "",
              prompt: userMsg.text,
              images: userMsg.images,
              agyConversationId: targetConv.agyConversationId ?? null,
            },
          });
        }
      } catch (err) {
        setStreamingMsgId(null);
        setStreamStatusHint(null);
        showToast(`發送失敗: ${err}`);
      }
    },
    [persistConversations, showToast]
  );

  // Listen to backend capture & streaming events
  useEffect(() => {
    const unlisteners: Promise<() => void>[] = [];

    unlisteners.push(
      listen<CaptureActionEvent>("new-capture-action", async (evt) => {
        const { imageDataUrl, action, prompt } = evt.payload;
        if (action === "ocr") {
          showToast("正在辨識圖片文字並複製到剪貼簿...");
          try {
            const extracted = await invoke<string>("run_ocr_and_copy", {
              imageDataUrl,
            });
            const now = Date.now();
            const conv: Conversation = {
              id: makeId(),
              title: "OCR 文字辨識",
              updatedAt: now,
              agyConversationId: null,
              messages: [
                {
                  id: makeId(),
                  role: "user",
                  text: "📋 OCR 辨識擷取文字",
                  images: [imageDataUrl],
                  sources: [],
                  timestamp: now,
                },
                {
                  id: makeId(),
                  role: "model",
                  text: extracted || "（未偵測到文字）",
                  images: [],
                  sources: [],
                  timestamp: now + 1,
                },
              ],
            };
            const next = [conv, ...convsRef.current];
            setActiveConvId(conv.id);
            persistConversations(next);
            showToast("✓ OCR 完成，已自動複製文字到剪貼簿");
          } catch (err) {
            showToast(`OCR 失敗：${err}`);
          }
          return;
        }

        const resolvedPrompt = defaultPromptForAction(action, prompt);
        sendTurn(resolvedPrompt, [imageDataUrl], true);
      })
    );

    unlisteners.push(
      listen<AppendScreenshotEvent>("append-screenshot", (evt) => {
        setPendingImages((prev) => [...prev, evt.payload.imageDataUrl]);
        showToast("已追加截圖至輸入列，可直接輸入問題或再追加");
      })
    );

    unlisteners.push(
      listen<{
        imageDataUrl: string;
        prompt: string;
        responseText: string;
        agyConversationId?: string | null;
        title: string;
      }>("import-overlay-turn", (evt) => {
        const { imageDataUrl, prompt, responseText, agyConversationId, title } =
          evt.payload;
        const now = Date.now();
        const conv: Conversation = {
          id: makeId(),
          title: title || "浮層結果追問",
          updatedAt: now,
          agyConversationId: agyConversationId ?? null,
          messages: [
            {
              id: makeId(),
              role: "user",
              text: prompt || "解析圈選區域",
              images: imageDataUrl ? [imageDataUrl] : [],
              sources: [],
              timestamp: now,
            },
            {
              id: makeId(),
              role: "model",
              text: responseText || "（無回覆內容）",
              images: [],
              sources: [],
              timestamp: now + 1,
            },
          ],
        };
        const next = [conv, ...convsRef.current];
        setActiveConvId(conv.id);
        persistConversations(next);
        showToast("已將浮層結果轉入對話，可直接繼續追問");
      })
    );

    unlisteners.push(
      listen<GeminiChunkEvent>("gemini-chunk", (evt) => {
        const cur = activeStreamRef.current;
        if (!cur || cur.streamId !== evt.payload.streamId) return;
        const buf = pendingChunkRef.current;
        buf.delta += evt.payload.delta;
        if (evt.payload.sources.length > 0) {
          buf.sources = evt.payload.sources;
        }
        if (evt.payload.agyConversationId) {
          buf.agyConvId = evt.payload.agyConversationId;
        }
        if (evt.payload.statusHint !== undefined) {
          buf.statusHint = evt.payload.statusHint ?? null;
        }
        if (buf.rafId === null) {
          buf.rafId = requestAnimationFrame(flushBufferedChunk);
        }
      })
    );

    unlisteners.push(
      listen<GeminiDoneEvent>("gemini-done", (evt) => {
        const cur = activeStreamRef.current;
        if (!cur || cur.streamId !== evt.payload.streamId) return;
        if (pendingChunkRef.current.rafId !== null) {
          cancelAnimationFrame(pendingChunkRef.current.rafId);
          flushBufferedChunk();
        }
        activeStreamRef.current = null;
        setStreamingMsgId(null);
        setStreamStatusHint(null);
        const next = convsRef.current.map((c) => {
          if (c.id !== cur.convId) return c;
          return {
            ...c,
            agyConversationId:
              evt.payload.agyConversationId ?? c.agyConversationId,
            messages: c.messages.map((m) =>
              m.id === cur.msgId && !m.text && evt.payload.fullText
                ? { ...m, text: evt.payload.fullText }
                : m
            ),
          };
        });
        persistConversations(next);
      })
    );

    unlisteners.push(
      listen<GeminiErrorEvent>("gemini-error", (evt) => {
        const cur = activeStreamRef.current;
        if (!cur || cur.streamId !== evt.payload.streamId) return;
        activeStreamRef.current = null;
        setStreamingMsgId(null);
        setStreamStatusHint(null);
        const next = convsRef.current.map((c) => {
          if (c.id !== cur.convId) return c;
          return {
            ...c,
            messages: c.messages.map((m) =>
              m.id === cur.msgId
                ? { ...m, text: `> ⚠️ **發生錯誤**\n>\n> ${evt.payload.error}` }
                : m
            ),
          };
        });
        persistConversations(next);
      })
    );

    return () => {
      unlisteners.forEach((p) => p.then((fn) => fn()));
    };
  }, [flushBufferedChunk, persistConversations, sendTurn, showToast]);

  const handleSaveSettings = async (updated: AppSettings) => {
    await invoke("save_settings", { settings: updated });
    setSettings(updated);
    settingsRef.current = updated;
    settingsLoadedRef.current = true;
    showToast("✓ 設定已儲存");
  };

  const handleQuickSelectModel = async (modelId: string) => {
    setShowModelMenu(false);
    if (!settingsLoadedRef.current) return;
    const base = settingsRef.current;
    const updated: AppSettings =
      activeEngine === "agy"
        ? { ...base, agyModel: modelId }
        : { ...base, model: modelId };
    await handleSaveSettings(updated);
  };

  const handleSwitchMode = async (mode: "agy" | "api" | "web") => {
    if (settingsLoadedRef.current) {
      const next: AppSettings = { ...settingsRef.current, defaultMode: mode };
      await handleSaveSettings(next);
    }
    if (mode === "web") {
      handleOpenGeminiBrowser();
    } else {
      showToast(
        mode === "agy"
          ? "已切換為本機 CLI 引擎"
          : "已切換為 Gemini API 模式"
      );
    }
  };

  const handleToggleAlwaysOnTop = async () => {
    if (!settingsLoadedRef.current) return;
    const base = settingsRef.current;
    const next = { ...base, alwaysOnTop: !base.alwaysOnTop };
    await handleSaveSettings(next);
  };

  const handleToggleGrounding = async () => {
    if (!settingsLoadedRef.current) return;
    const base = settingsRef.current;
    const next = {
      ...base,
      enableSearchGrounding: !base.enableSearchGrounding,
    };
    await handleSaveSettings(next);
  };

  const handleOpenGeminiBrowser = async (img?: string) => {
    try {
      await invoke("open_gemini_web", {
        imageDataUrl: img ?? pendingImages[0] ?? null,
        prompt: composerText.trim() || null,
      });
      showToast("已開啟 Chrome Gemini 小視窗");
    } catch (err) {
      showToast(`開啟 Gemini 小視窗失敗: ${err}`);
    }
  };

  const handleComposerSend = () => {
    if (streaming) {
      if (pendingChunkRef.current.rafId !== null) {
        cancelAnimationFrame(pendingChunkRef.current.rafId);
        flushBufferedChunk();
      }
      activeStreamRef.current = null;
      invoke("cancel_gemini_stream");
      setStreamingMsgId(null);
      setStreamStatusHint(null);
      return;
    }
    const txt = composerText;
    const imgs = [...pendingImages];
    setComposerText("");
    setPendingImages([]);
    sendTurn(txt, imgs, false);
  };

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (lightboxImg) {
          setLightboxImg(null);
        } else if (showModelMenu) {
          setShowModelMenu(false);
        } else if (showHistory) {
          setShowHistory(false);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [lightboxImg, showModelMenu, showHistory]);

  const handlePasteInComposer = (
    e: React.ClipboardEvent<HTMLTextAreaElement>
  ) => {
    const items = e.clipboardData?.items;
    if (!items) return;
    for (const item of Array.from(items)) {
      if (item.type.startsWith("image/")) {
        e.preventDefault();
        const file = item.getAsFile();
        if (!file) continue;
        const reader = new FileReader();
        reader.onload = () => {
          if (typeof reader.result === "string") {
            setPendingImages((prev) => [...prev, reader.result as string]);
            showToast("已從剪貼簿貼入圖片");
          }
        };
        reader.readAsDataURL(file);
      }
    }
  };

  const handleDeleteConversation = (id: string, e: React.MouseEvent) => {
    e.stopPropagation();
    const next = conversations.filter((c) => c.id !== id);
    persistConversations(next);
    if (activeConvId === id) {
      setActiveConvId(next[0]?.id ?? null);
    }
  };

  const handleClearAllConversations = () => {
    if (!confirmClearAll) {
      setConfirmClearAll(true);
      setTimeout(() => setConfirmClearAll(false), 2500);
      return;
    }
    persistConversations([]);
    setActiveConvId(null);
    setConfirmClearAll(false);
    setShowHistory(false);
    showToast("✓ 已清空歷史對話");
  };

  const handleCopyMessage = useCallback(async (msg: ChatMessage) => {
    await invoke("copy_text", { text: msg.text });
    setCopiedMsgId(msg.id);
    setTimeout(() => setCopiedMsgId(null), 1500);
  }, []);

  // Cleanly strips trailing failed/last turn before re-sending so Retry NEVER duplicates user bubbles!
  const handleRetryLast = useCallback(() => {
    if (!activeConv || streaming) return;
    const msgs = activeConv.messages;
    let lastUserIdx = -1;
    for (let i = msgs.length - 1; i >= 0; i--) {
      if (msgs[i].role === "user") {
        lastUserIdx = i;
        break;
      }
    }
    if (lastUserIdx < 0) return;

    const retryUser = msgs[lastUserIdx];
    const trimmedMsgs = msgs.slice(0, lastUserIdx);
    const updatedConvs = convsRef.current.map((c) =>
      c.id === activeConv.id ? { ...c, messages: trimmedMsgs } : c
    );
    persistConversations(updatedConvs);
    sendTurn(retryUser.text, retryUser.images, false);
  }, [activeConv, streaming, persistConversations, sendTurn]);

  const currentModelId =
    activeEngine === "agy" ? settings.agyModel || "CLI 預設模型" : settings.model;
  const quickModels =
    activeEngine === "agy"
      ? [
          { id: "", label: "使用本機 CLI 預設模型", badge: "預設" },
          ...cliModels.map((m) => ({ id: m.id, label: m.label, badge: "CLI" })),
        ]
      : QUICK_API_MODELS;

  return (
    <div
      onClick={() => showModelMenu && setShowModelMenu(false)}
      className="w-screen h-screen flex flex-col rounded-2xl overflow-hidden c2g-panel-shell"
    >
      {/* Custom Draggable Titlebar */}
      <div
        data-tauri-drag-region
        className="flex items-center justify-between px-3 py-2.5 bg-white/[0.02] border-b border-white/[0.07] shrink-0"
      >
        <div data-tauri-drag-region className="flex items-center gap-2">
          <div className="w-6 h-6 rounded-lg c2g-glow-border p-[1.5px] shrink-0">
            <div className="w-full h-full rounded-[6px] bg-[#0c0e14] flex items-center justify-center">
              <Sparkles className="w-3.5 h-3.5 text-[#8ab4f8]" />
            </div>
          </div>
          <span
            data-tauri-drag-region
            className="text-[12.5px] font-semibold tracking-tight text-slate-100"
          >
            Circle to Gemini
          </span>
        </div>

        {/* Synchronized 3-Way Segmented Switcher */}
        <div className="flex items-center bg-black/40 border border-white/[0.08] rounded-full p-0.5 text-[11px]">
          <button
            onClick={() => handleSwitchMode("agy")}
            title="使用本機已安裝並授權之 AI CLI 引擎"
            className={`flex items-center gap-1 px-2.5 py-0.5 rounded-full transition-all cursor-pointer ${
              settings.defaultMode === "agy"
                ? "bg-[#4285f4]/25 text-[#a8c7fa] font-medium shadow-sm"
                : "text-slate-400 hover:text-slate-200"
            }`}
          >
            <Sparkles className="w-3 h-3" />
            <span>CLI</span>
          </button>
          <button
            onClick={() => handleSwitchMode("api")}
            title="使用自備 Gemini API Key 直接呼叫"
            className={`flex items-center gap-1 px-2 py-0.5 rounded-full transition-all cursor-pointer ${
              settings.defaultMode === "api"
                ? "bg-emerald-500/22 text-emerald-200 font-medium shadow-sm"
                : "text-slate-400 hover:text-slate-200"
            }`}
          >
            <Zap className="w-3 h-3" />
            <span>API</span>
          </button>
          <button
            onClick={() => handleSwitchMode("web")}
            title="預設送往 Chrome 獨立 Gemini 小視窗（點擊同時開啟小視窗）"
            className={`flex items-center gap-1 px-2 py-0.5 rounded-full transition-all cursor-pointer ${
              settings.defaultMode === "web"
                ? "bg-purple-500/25 text-purple-200 font-medium shadow-sm"
                : "text-slate-400 hover:text-purple-200 hover:bg-purple-500/15"
            }`}
          >
            <Globe className="w-3 h-3" />
            <span>小視窗</span>
          </button>
        </div>

        {/* Window Controls */}
        <div className="flex items-center gap-0.5">
          <button
            onClick={() => setShowHistory((s) => !s)}
            title="對話歷史紀錄"
            className={`p-1.5 rounded-lg transition-colors cursor-pointer ${
              showHistory
                ? "bg-[#4285f4]/20 text-[#8ab4f8]"
                : "text-slate-400 hover:text-white hover:bg-white/[0.07]"
            }`}
          >
            <History className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={() => {
              setActiveConvId(null);
              setPendingImages([]);
              setComposerText("");
            }}
            title="開啟新對話"
            className="p-1.5 rounded-lg text-slate-400 hover:text-white hover:bg-white/[0.07] transition-colors cursor-pointer"
          >
            <Plus className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={handleToggleAlwaysOnTop}
            title={settings.alwaysOnTop ? "取消固定最上層" : "固定在最上層"}
            className={`p-1.5 rounded-lg transition-colors cursor-pointer ${
              settings.alwaysOnTop
                ? "text-[#8ab4f8] hover:bg-white/[0.07]"
                : "text-slate-500 hover:text-slate-200 hover:bg-white/[0.07]"
            }`}
          >
            {settings.alwaysOnTop ? (
              <Pin className="w-3.5 h-3.5" />
            ) : (
              <PinOff className="w-3.5 h-3.5" />
            )}
          </button>
          <button
            onClick={() => setShowSettings(true)}
            title="設定"
            className="p-1.5 rounded-lg text-slate-400 hover:text-white hover:bg-white/[0.07] transition-colors cursor-pointer"
          >
            <Settings className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={() => getCurrentWebviewWindow().hide()}
            title="縮小至系統匣"
            className="p-1.5 rounded-lg text-slate-400 hover:text-rose-300 hover:bg-rose-500/20 transition-colors cursor-pointer"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      </div>

      {/* Quick Action Toolbar with Instant Model Switcher */}
      <div className="relative flex items-center justify-between gap-2 px-3 py-2 bg-white/[0.015] border-b border-white/[0.06] shrink-0 text-[11px]">
        <button
          onClick={() => invoke("trigger_capture", { mode: "new" })}
          className="flex items-center gap-1.5 px-3 py-1.5 rounded-xl c2g-aurora-btn text-white font-medium cursor-pointer transition-all"
        >
          <Camera className="w-3.5 h-3.5" />
          <span>圈選畫面</span>
          <kbd className="ml-0.5 px-1.5 py-0.2 rounded bg-black/30 text-[10px] font-mono">
            {settings.hotkey}
          </kbd>
        </button>

        <div className="flex items-center gap-1.5">
          {activeEngine === "api" && (
            <button
              onClick={handleToggleGrounding}
              title="切換 Google Search 連網搜尋"
              className={`flex items-center gap-1 px-2 py-1 rounded-lg border transition-colors cursor-pointer ${
                settings.enableSearchGrounding
                  ? "bg-emerald-500/15 border-emerald-500/35 text-emerald-300"
                  : "bg-white/[0.03] border-white/[0.08] text-slate-500 hover:text-slate-300"
              }`}
            >
              <Search className="w-3 h-3" />
              <span>連網</span>
            </button>
          )}

          {/* Quick Model Popover Trigger */}
          <div className="relative" onClick={(e) => e.stopPropagation()}>
            <button
              onClick={() => setShowModelMenu((s) => !s)}
              className="flex items-center gap-1 px-2.5 py-1 rounded-lg bg-white/[0.04] hover:bg-white/[0.08] border border-white/[0.09] text-slate-200 font-mono text-[10.5px] max-w-[180px] cursor-pointer transition-colors"
            >
              <span className="truncate">{currentModelId}</span>
              <ChevronDown className="w-3 h-3 text-slate-400 shrink-0" />
            </button>

            {showModelMenu && (
              <div className="absolute right-0 mt-1.5 w-56 rounded-xl c2g-glass-card c2g-pop-in p-1.5 z-40 space-y-0.5">
                <div className="px-2 py-1 text-[10px] font-semibold uppercase tracking-wider text-slate-400">
                  {activeEngine === "agy" ? "主對話本機 CLI 模型" : "主對話 API 模型"}
                </div>
                {quickModels.map((m) => (
                  <button
                    key={m.id || "__default"}
                    onClick={() => handleQuickSelectModel(m.id)}
                    className={`w-full flex items-center justify-between px-2.5 py-1.5 rounded-lg text-left text-[11.5px] cursor-pointer transition-colors ${
                      (activeEngine === "agy" ? settings.agyModel : settings.model) === m.id
                        ? "bg-[#4285f4]/20 text-[#a8c7fa] font-medium"
                        : "text-slate-300 hover:bg-white/[0.06]"
                    }`}
                  >
                    <span className="truncate">{m.label}</span>
                    <span className="text-[10px] px-1.5 py-0.2 rounded bg-white/[0.07] text-slate-300 shrink-0 ml-2">
                      {m.badge}
                    </span>
                  </button>
                ))}
                <div className="pt-1 mt-1 border-t border-white/[0.07]">
                  <button
                    onClick={() => {
                      setShowModelMenu(false);
                      setShowSettings(true);
                    }}
                    className="w-full px-2.5 py-1.5 rounded-lg text-left text-[11px] text-slate-400 hover:text-white hover:bg-white/[0.06] cursor-pointer"
                  >
                    更多模型與設定...
                  </button>
                </div>
              </div>
            )}
          </div>
        </div>
      </div>

      {/* Main Content Area */}
      <div className="relative flex-1 flex overflow-hidden">
        {showHistory && (
          <div className="w-56 shrink-0 border-r border-white/[0.07] bg-[#0a0c12]/95 flex flex-col overflow-hidden">
            <div className="px-3 py-2.5 text-[11px] font-semibold text-slate-400 border-b border-white/[0.06] flex items-center justify-between">
              <span>近期對話 ({conversations.length})</span>
              <div className="flex items-center gap-1.5">
                {conversations.length > 0 && (
                  <button
                    onClick={handleClearAllConversations}
                    className={`text-[10.5px] px-1.5 py-0.5 rounded cursor-pointer transition-colors ${
                      confirmClearAll
                        ? "bg-rose-500/25 text-rose-300 font-medium"
                        : "text-slate-500 hover:text-rose-300"
                    }`}
                  >
                    {confirmClearAll ? "確定清空？" : "清空"}
                  </button>
                )}
                <button
                  onClick={() => setShowHistory(false)}
                  className="text-slate-500 hover:text-slate-200 cursor-pointer"
                >
                  <X className="w-3.5 h-3.5" />
                </button>
              </div>
            </div>
            <div className="flex-1 overflow-y-auto p-1.5 space-y-1">
              {conversations.length === 0 ? (
                <div className="text-[11px] text-slate-500 text-center py-8">
                  尚無歷史紀錄
                </div>
              ) : (
                conversations.map((c) => (
                  <div
                    key={c.id}
                    onClick={() => {
                      setActiveConvId(c.id);
                      setShowHistory(false);
                    }}
                    className={`group flex items-center justify-between gap-1 px-2.5 py-2 rounded-xl text-xs cursor-pointer transition-colors ${
                      c.id === activeConvId
                        ? "bg-[#4285f4]/20 text-[#a8c7fa] border border-[#4285f4]/35"
                        : "text-slate-300 hover:bg-white/[0.05]"
                    }`}
                  >
                    <span className="truncate">{c.title}</span>
                    <button
                      onClick={(e) => handleDeleteConversation(c.id, e)}
                      className="opacity-0 group-hover:opacity-100 p-1 text-slate-400 hover:text-rose-400 cursor-pointer"
                    >
                      <Trash2 className="w-3 h-3" />
                    </button>
                  </div>
                ))
              )}
            </div>
          </div>
        )}

        {/* Chat Stream */}
        <div
          ref={scrollContainerRef}
          className="flex-1 overflow-y-auto px-3.5 py-3.5 space-y-4"
        >
          {!activeConv || activeConv.messages.length === 0 ? (
            <div className="h-full flex flex-col items-center justify-center text-center px-3 space-y-5">
              <div className="w-14 h-14 rounded-2xl c2g-glow-border p-[2px] shadow-2xl shadow-[#4285f4]/20">
                <div className="w-full h-full rounded-[14px] bg-[#0c0e14] flex items-center justify-center">
                  <Sparkles className="w-7 h-7 text-[#8ab4f8]" />
                </div>
              </div>

              <div className="space-y-1.5">
                <h1 className="text-[15.5px] font-semibold text-slate-100 tracking-tight">
                  圈選任意畫面，即刻翻譯、擷字與解析
                </h1>
                <p className="text-xs text-slate-400 leading-relaxed max-w-[310px]">
                  隨時按{" "}
                  <kbd className="px-1.5 py-0.5 rounded-md bg-white/[0.07] border border-white/12 text-[#8ab4f8] font-mono text-[11px]">
                    {settings.hotkey}
                  </kbd>{" "}
                  喚出智慧浮層：原地 AR 翻譯、剪取選字、LaTeX 公式複製、以圖搜圖與 AI 對話。
                </p>
              </div>

              <div className="w-full max-w-[325px] space-y-2.5">
                <button
                  onClick={() => invoke("trigger_capture", { mode: "new" })}
                  className="w-full flex items-center justify-center gap-2 py-2.5 px-4 rounded-xl c2g-aurora-btn text-white text-xs font-medium cursor-pointer"
                >
                  <Camera className="w-4 h-4" />
                  <span>開始圈選畫面</span>
                </button>

                <div className="grid grid-cols-2 gap-2">
                  <button
                    onClick={() => handleOpenGeminiBrowser()}
                    title={
                      settings.webHotkey
                        ? `直接開啟獨立小視窗（全域快捷鍵 ${settings.webHotkey}）`
                        : "開啟獨立小視窗"
                    }
                    className="flex items-center justify-center gap-1.5 py-2 px-3 rounded-xl bg-white/[0.04] hover:bg-white/[0.08] border border-white/[0.08] text-purple-200 text-xs transition-colors cursor-pointer"
                  >
                    <Globe className="w-3.5 h-3.5 text-purple-400" />
                    <span>Gemini 小視窗</span>
                    {settings.webHotkey && (
                      <kbd className="px-1 py-0.2 rounded bg-black/30 text-[9.5px] font-mono text-purple-300">
                        {settings.webHotkey}
                      </kbd>
                    )}
                  </button>
                  <button
                    onClick={() => setShowSettings(true)}
                    className="flex items-center justify-center gap-1.5 py-2 px-3 rounded-xl bg-white/[0.04] hover:bg-white/[0.08] border border-white/[0.08] text-slate-200 text-xs transition-colors cursor-pointer"
                  >
                    <Settings className="w-3.5 h-3.5 text-[#8ab4f8]" />
                    <span>模型與快捷鍵</span>
                  </button>
                </div>

                {/* Compact Feature & Shortcut Cheat-Sheet */}
                <div className="grid grid-cols-2 gap-1.5 pt-2 text-[10.5px] text-slate-400 text-left">
                  <div className="px-2.5 py-1.5 rounded-lg bg-white/[0.025] border border-white/[0.05]">
                    <span className="text-slate-200 font-medium">原地翻譯</span> · 採樣底色覆蓋
                  </div>
                  <div className="px-2.5 py-1.5 rounded-lg bg-white/[0.025] border border-white/[0.05]">
                    <span className="text-slate-200 font-medium">逐字選取</span> · 拖曳反白複製
                  </div>
                  <div className="px-2.5 py-1.5 rounded-lg bg-white/[0.025] border border-white/[0.05]">
                    <span className="text-slate-200 font-medium">Σ 公式</span> · 複製純 LaTeX
                  </div>
                  <div className="px-2.5 py-1.5 rounded-lg bg-white/[0.025] border border-white/[0.05]">
                    <span className="text-slate-200 font-medium">視覺搜尋</span> · 網頁以圖搜圖
                  </div>
                </div>
              </div>
            </div>
          ) : (
            activeConv.messages.map((msg, idx) => (
              <MessageItem
                key={msg.id}
                msg={msg}
                isStreamingThis={streamingMsgId === msg.id}
                statusHint={streamingMsgId === msg.id ? streamStatusHint : null}
                copied={copiedMsgId === msg.id}
                onZoom={setLightboxImg}
                onCopy={handleCopyMessage}
                onRetry={
                  msg.role === "model" && idx === activeConv.messages.length - 1
                    ? handleRetryLast
                    : undefined
                }
              />
            ))
          )}
        </div>
      </div>

      {/* Multi-turn Composer with Auto-Grow & Append Screenshot */}
      <div className="p-2.5 bg-white/[0.02] border-t border-white/[0.07] shrink-0 space-y-2">
        {pendingImages.length > 0 && (
          <div className="flex items-center gap-2 overflow-x-auto pb-1">
            {pendingImages.map((img, idx) => (
              <div key={idx} className="relative shrink-0 group">
                <img
                  src={img}
                  alt={`staged-${idx}`}
                  onClick={() => setLightboxImg(img)}
                  className="h-14 w-auto rounded-lg border border-[#4285f4]/50 object-cover cursor-zoom-in"
                />
                <button
                  onClick={() =>
                    setPendingImages((prev) => prev.filter((_, i) => i !== idx))
                  }
                  className="absolute -top-1.5 -right-1.5 w-4 h-4 rounded-full bg-rose-500 text-white flex items-center justify-center shadow cursor-pointer"
                >
                  <X className="w-2.5 h-2.5" />
                </button>
              </div>
            ))}
          </div>
        )}

        <div className="flex items-end gap-1.5">
          <button
            onClick={() => invoke("trigger_capture", { mode: "append" })}
            title="追加圈選另一張截圖到此對話中一起比較／提問"
            className="p-2 rounded-xl bg-white/[0.05] hover:bg-[#4285f4]/20 border border-white/[0.08] text-[#8ab4f8] transition-colors cursor-pointer shrink-0"
          >
            <ImagePlus className="w-4 h-4" />
          </button>

          <textarea
            ref={textareaRef}
            rows={1}
            value={composerText}
            onChange={(e) => setComposerText(e.target.value)}
            onPaste={handlePasteInComposer}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                handleComposerSend();
              }
            }}
            placeholder="輸入問題、貼上圖片 (Ctrl+V)，或點左側追加圈選..."
            className="flex-1 bg-white/[0.04] border border-white/10 rounded-xl px-3 py-2 text-xs text-slate-100 placeholder-slate-500 focus:outline-none focus:border-[#4285f4]/75 focus:bg-white/[0.06] resize-none leading-relaxed transition-colors"
          />

          <button
            onClick={handleComposerSend}
            disabled={!streaming && !composerText.trim() && pendingImages.length === 0}
            className={`p-2 rounded-xl text-white transition-all cursor-pointer shrink-0 disabled:opacity-35 ${
              streaming
                ? "bg-rose-500 hover:bg-rose-400"
                : "c2g-aurora-btn"
            }`}
          >
            {streaming ? <Square className="w-4 h-4" /> : <Send className="w-4 h-4" />}
          </button>
        </div>
        <div className="flex items-center justify-between px-1 text-[10px] text-slate-500">
          <span>Enter 送出 · Shift+Enter 換行 · Ctrl+V 貼圖</span>
          {pendingImages.length > 0 && (
            <span className="text-[#8ab4f8]">已夾帶 {pendingImages.length} 張截圖</span>
          )}
        </div>
      </div>

      {/* Image Lightbox Preview */}
      {lightboxImg && (
        <div
          onClick={() => setLightboxImg(null)}
          className="fixed inset-0 z-50 bg-black/85 backdrop-blur-md flex flex-col items-center justify-center p-4 gap-3"
        >
          <img
            src={lightboxImg}
            alt="zoomed"
            onClick={(e) => e.stopPropagation()}
            className="max-w-full max-h-[78vh] rounded-xl border border-white/15 shadow-2xl object-contain"
          />
          <div
            onClick={(e) => e.stopPropagation()}
            className="flex items-center gap-2"
          >
            <button
              onClick={async () => {
                await invoke("copy_image", { imageDataUrl: lightboxImg });
                showToast("✓ 已複製無損原圖到剪貼簿");
              }}
              className="flex items-center gap-1.5 px-3 py-1.5 rounded-xl bg-white/10 hover:bg-white/15 text-xs text-slate-100 cursor-pointer"
            >
              <Copy className="w-3.5 h-3.5" />
              <span>複製原圖</span>
            </button>
            <button
              onClick={() => {
                invoke("open_google_search", { imageDataUrl: lightboxImg, query: null });
                setLightboxImg(null);
              }}
              className="flex items-center gap-1.5 px-3 py-1.5 rounded-xl bg-white/10 hover:bg-white/15 text-xs text-slate-100 cursor-pointer"
            >
              <Search className="w-3.5 h-3.5 text-[#8ab4f8]" />
              <span>以圖搜圖</span>
            </button>
            <button
              onClick={() => {
                handleOpenGeminiBrowser(lightboxImg);
                setLightboxImg(null);
              }}
              className="flex items-center gap-1.5 px-3 py-1.5 rounded-xl c2g-aurora-btn text-xs text-white cursor-pointer"
            >
              <Globe className="w-3.5 h-3.5" />
              <span>Gemini 小視窗</span>
            </button>
            <button
              onClick={() => setLightboxImg(null)}
              className="px-3 py-1.5 rounded-xl bg-white/[0.06] hover:bg-white/[0.12] text-xs text-slate-300 cursor-pointer"
            >
              關閉
            </button>
          </div>
        </div>
      )}

      {/* Settings Modal */}
      {showSettings && (
        <SettingsModal
          settings={settings}
          onSave={handleSaveSettings}
          onClose={() => setShowSettings(false)}
        />
      )}

      {/* Toast Notification */}
      {toast && (
        <div className="fixed bottom-16 left-1/2 -translate-x-1/2 z-50 px-3.5 py-1.5 rounded-full c2g-glass-card c2g-pop-in text-[#a8c7fa] text-[11.5px] whitespace-nowrap pointer-events-none">
          {toast}
        </div>
      )}
    </div>
  );
}
