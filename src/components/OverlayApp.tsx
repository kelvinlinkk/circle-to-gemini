import React, { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  AppWindow,
  ArrowLeft,
  ArrowUp,
  ArrowUpRight,
  Calculator,
  CalendarPlus,
  Check,
  ChevronDown,
  Code2,
  Copy,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  Globe,
  Languages,
  Lasso,
  Loader2,
  Mail,
  MapPin,
  RotateCcw,
  ScanText,
  Search,
  ShoppingBag,
  Sigma,
  Sparkles,
  Square,
  Table2,
  X,
} from "lucide-react";
import type {
  CapturePayload,
  GeminiChunkEvent,
  GeminiDoneEvent,
  GeminiErrorEvent,
  SelectionContextResponse,
  SmartSuggestion,
  WindowRectNorm,
} from "../types";
import { MarkdownView } from "./MarkdownView";
import { snapStrokeToObject } from "../utils/objectSnap";
import { safeOpenExternalUrl } from "../utils/safeUrl";

type SelectTool = "circle" | "rect" | "window";
type ResizeHandle = "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w" | "move";

interface RectPx {
  x: number;
  y: number;
  w: number;
  h: number;
}

interface Point {
  x: number;
  y: number;
}

interface SparkleParticle {
  x: number;
  y: number;
  vx: number;
  vy: number;
  life: number;
  size: number;
  color: string;
}

interface ArTextBlock {
  box_2d: [number, number, number, number]; // [ymin, xmin, ymax, xmax] 0..1000
  original: string;
  translated: string;
  align: string;
}

interface RenderedArBlock extends ArTextBlock {
  bgCss: string;
  fgCss: string;
  isDarkBg: boolean;
  isHeading: boolean;
  fontSizePx: number;
}

interface OcrWordBox {
  box_2d: [number, number, number, number];
  text: string;
  lineIdx: number;
  isCjk: boolean;
}

interface OverlayArResponse {
  blocks: ArTextBlock[];
  words: OcrWordBox[];
  fullText: string;
  modelLabel: string;
  imageDataUrl: string;
  autoCopied: boolean;
}

interface InlineExplainResult {
  streamId: string;
  imageDataUrl: string;
  prompt: string;
  modelLabel: string;
  text: string;
  statusHint: string | null;
  streaming: boolean;
  error: string | null;
  agyConversationId: string | null;
}

interface OverlayInlineStarted {
  streamId: string;
  imageDataUrl: string;
  prompt: string;
  modelLabel: string;
}

const TARGET_LANGS = [
  { id: "繁體中文（台灣用語）", shortLabel: "繁體中文" },
  { id: "English", shortLabel: "English" },
  { id: "日本語", shortLabel: "日本語" },
] as const;

function renderSuggestionIcon(icon: string, className = "w-3.5 h-3.5 shrink-0") {
  switch (icon) {
    case "shopping":
      return <ShoppingBag className={className} />;
    case "calendar":
    case "ics":
      return <CalendarPlus className={className} />;
    case "map":
      return <MapPin className={className} />;
    case "formula":
      return <Sigma className={className} />;
    case "code":
      return <Code2 className={className} />;
    case "link":
      return <ExternalLink className={className} />;
    case "mail":
      return <Mail className={className} />;
    case "translate":
      return <Languages className={className} />;
    case "convert":
      return <Calculator className={className} />;
    case "table":
      return <Table2 className={className} />;
    case "ocr":
      return <ScanText className={className} />;
    case "copy":
      return <Copy className={className} />;
    case "search":
      return <Search className={className} />;
    default:
      return <Sparkles className={className} />;
  }
}

function getAccentBadgeClass(accent: string, isPrimary: boolean): string {
  if (!isPrimary) {
    return "bg-white/[0.045] hover:bg-white/[0.11] border-white/[0.08] text-slate-200";
  }
  switch (accent) {
    case "amber":
      return "bg-amber-500/18 hover:bg-amber-500/28 border-amber-400/45 text-amber-100";
    case "emerald":
      return "bg-emerald-500/18 hover:bg-emerald-500/28 border-emerald-400/45 text-emerald-100";
    case "purple":
      return "bg-purple-500/20 hover:bg-purple-500/30 border-purple-400/45 text-purple-100";
    case "rose":
      return "bg-rose-500/20 hover:bg-rose-500/30 border-rose-400/45 text-rose-100";
    default:
      return "bg-[#4285f4]/22 hover:bg-[#4285f4]/32 border-[#60a5fa]/48 text-sky-100";
  }
}

function getCategoryChipClass(categoryId: string): string {
  switch (categoryId) {
    case "product":
      return "bg-amber-500/18 border-amber-400/35 text-amber-200";
    case "schedule":
      return "bg-sky-500/18 border-sky-400/35 text-sky-200";
    case "location":
    case "unit":
      return "bg-emerald-500/18 border-emerald-400/35 text-emerald-200";
    case "formula":
    case "paper":
      return "bg-purple-500/18 border-purple-400/35 text-purple-200";
    case "error":
      return "bg-rose-500/20 border-rose-400/40 text-rose-200";
    default:
      return "bg-white/[0.08] border-white/15 text-slate-300";
  }
}

const SPARKLE_COLORS = ["#4285f4", "#ea4335", "#fbbc05", "#34a853", "#a8c7fa"];

function findNearestWordIdx(words: OcrWordBox[], relX: number, relY: number): number | null {
  if (words.length === 0) return null;
  let bestIdx = 0;
  let bestScore = Infinity;
  for (let i = 0; i < words.length; i++) {
    const [ymin, xmin, ymax, xmax] = words[i].box_2d;
    if (relX >= xmin - 6 && relX <= xmax + 6 && relY >= ymin - 8 && relY <= ymax + 8) {
      return i;
    }
    const cx = (xmin + xmax) / 2;
    const cy = (ymin + ymax) / 2;
    const dy = (relY - cy) * 2.6;
    const dx = relX - cx;
    const score = dx * dx + dy * dy;
    if (score < bestScore) {
      bestScore = score;
      bestIdx = i;
    }
  }
  return bestIdx;
}

function joinWordRange(words: OcrWordBox[], startIdx: number, endIdx: number): string {
  const lo = Math.max(0, Math.min(startIdx, endIdx));
  const hi = Math.min(words.length - 1, Math.max(startIdx, endIdx));
  if (lo > hi) return "";
  let out = "";
  for (let i = lo; i <= hi; i++) {
    const cur = words[i];
    if (i > lo) {
      const prev = words[i - 1];
      if (cur.lineIdx !== prev.lineIdx) {
        out += "\n";
      } else if (!(prev.isCjk && cur.isCjk)) {
        out += " ";
      }
    }
    out += cur.text;
  }
  return out.trim();
}

function stripLatexFences(input: string): string {
  let s = input.trim();
  s = s.replace(/^```(?:latex|tex|math)?\s*/i, "").replace(/\s*```$/, "").trim();
  if (s.startsWith("$$") && s.endsWith("$$") && s.length > 4) {
    s = s.slice(2, -2).trim();
  } else if (s.startsWith("$") && s.endsWith("$") && s.length > 2) {
    s = s.slice(1, -1).trim();
  } else if (s.startsWith("\\[") && s.endsWith("\\]") && s.length > 4) {
    s = s.slice(2, -2).trim();
  }
  return s;
}

function sampleBlockColors(
  sourceCanvas: HTMLCanvasElement | null,
  selection: RectPx,
  box2d: [number, number, number, number]
): { bgCss: string; fgCss: string; isDarkBg: boolean } {
  if (!sourceCanvas || sourceCanvas.width === 0 || sourceCanvas.height === 0) {
    return { bgCss: "#111318", fgCss: "#f3f4f6", isDarkBg: true };
  }
  const ctx = sourceCanvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) return { bgCss: "#111318", fgCss: "#f3f4f6", isDarkBg: true };

  const scaleX = sourceCanvas.width / Math.max(1, window.innerWidth);
  const scaleY = sourceCanvas.height / Math.max(1, window.innerHeight);

  const [ymin, xmin, ymax, xmax] = box2d;
  const bx1 = Math.floor((selection.x + (xmin / 1000) * selection.w) * scaleX);
  const by1 = Math.floor((selection.y + (ymin / 1000) * selection.h) * scaleY);
  const bx2 = Math.ceil((selection.x + (xmax / 1000) * selection.w) * scaleX);
  const by2 = Math.ceil((selection.y + (ymax / 1000) * selection.h) * scaleY);

  const pad = 4;
  const sx = Math.max(0, bx1 - pad);
  const sy = Math.max(0, by1 - pad);
  const sw = Math.max(2, Math.min(sourceCanvas.width - sx, bx2 - bx1 + pad * 2));
  const sh = Math.max(2, Math.min(sourceCanvas.height - sy, by2 - by1 + pad * 2));

  try {
    const data = ctx.getImageData(sx, sy, sw, sh).data;
    const rs: number[] = [];
    const gs: number[] = [];
    const bs: number[] = [];

    const samplePx = (px: number, py: number) => {
      const idx = (py * sw + px) * 4;
      rs.push(data[idx]);
      gs.push(data[idx + 1]);
      bs.push(data[idx + 2]);
    };

    const stepX = Math.max(1, Math.floor(sw / 18));
    const stepY = Math.max(1, Math.floor(sh / 12));
    for (let x = 0; x < sw; x += stepX) {
      samplePx(x, 0);
      samplePx(x, sh - 1);
    }
    for (let y = 0; y < sh; y += stepY) {
      samplePx(0, y);
      samplePx(sw - 1, y);
    }

    if (rs.length === 0) return { bgCss: "#111318", fgCss: "#f3f4f6", isDarkBg: true };
    rs.sort((a, b) => a - b);
    gs.sort((a, b) => a - b);
    bs.sort((a, b) => a - b);
    const mid = Math.floor(rs.length / 2);
    const r = rs[mid];
    const g = gs[mid];
    const b = bs[mid];

    const lum = 0.299 * r + 0.587 * g + 0.114 * b;
    const isDarkBg = lum < 138;
    const fgCss = isDarkBg ? "#f3f6fc" : "#111827";
    return { bgCss: `rgb(${r}, ${g}, ${b})`, fgCss, isDarkBg };
  } catch {
    return { bgCss: "#111318", fgCss: "#f3f4f6", isDarkBg: true };
  }
}

function estimateTypography(
  text: string,
  boxW: number,
  boxH: number,
  maxAvailH: number
): { fontSizePx: number; isHeading: boolean } {
  const clean = text.trim();
  if (!clean) return { fontSizePx: 13, isHeading: false };

  const explicitLines = clean.split("\n").filter((l) => l.trim().length > 0);
  const lineCount = Math.max(1, explicitLines.length);
  const longestLineWeight = explicitLines.reduce((maxW, line) => {
    let w = 0;
    for (const ch of line) w += ch.charCodeAt(0) > 255 ? 1.05 : 0.58;
    return Math.max(maxW, w);
  }, 1);

  const effectiveH = Math.min(boxH * 1.18, maxAvailH);
  const byHeight = effectiveH / lineCount / 1.38;
  const byWidth =
    lineCount === 1
      ? (boxW * 0.96) / Math.max(1, longestLineWeight)
      : Math.sqrt((boxW * effectiveH * 0.72) / Math.max(1, longestLineWeight * lineCount * 1.18));

  const ideal = Math.min(byHeight, Math.max(11.5, byWidth));
  const clamped = Math.round(Math.max(11, Math.min(19.5, ideal)) * 2) / 2;
  const isHeading = lineCount === 1 && clamped >= 15.5 && clean.length <= 42;
  return { fontSizePx: clamped, isHeading };
}

export default function OverlayApp() {
  const [payload, setPayload] = useState<CapturePayload | null>(null);
  const [canvasVersion, setCanvasVersion] = useState(0);
  const [pulseKey, setPulseKey] = useState(0);
  const [tool, setTool] = useState<SelectTool>("circle");
  const [hoveredWin, setHoveredWin] = useState<WindowRectNorm | null>(null);
  const [selection, setSelection] = useState<RectPx | null>(null);
  const [liveDragRect, setLiveDragRect] = useState<RectPx | null>(null);
  const [isDrawing, setIsDrawing] = useState(false);
  const [customPrompt, setCustomPrompt] = useState("");
  const [committing, setCommitting] = useState(false);

  // Unified AR Translate / Word-level OCR / LaTeX Formula states
  const [targetLang, setTargetLang] = useState<string>(TARGET_LANGS[0].id);
  const [showLangMenu, setShowLangMenu] = useState(false);
  const [arMode, setArMode] = useState<"idle" | "translate" | "ocr">("idle");
  const [arLoading, setArLoading] = useState(false);
  const [arBlocks, setArBlocks] = useState<RenderedArBlock[]>([]);
  const [ocrWords, setOcrWords] = useState<OcrWordBox[]>([]);
  const [selAnchorIdx, setSelAnchorIdx] = useState<number | null>(null);
  const [selFocusIdx, setSelFocusIdx] = useState<number | null>(null);
  const [isDraggingWords, setIsDraggingWords] = useState(false);
  const [arFullText, setArFullText] = useState("");
  const [arModelLabel, setArModelLabel] = useState("");
  const [arError, setArError] = useState<string | null>(null);
  const [showOriginalPeek, setShowOriginalPeek] = useState(false);
  const [copiedToast, setCopiedToast] = useState<string | null>(null);
  const [copyCheckFlash, setCopyCheckFlash] = useState(false);
  const [thumbDataUrl, setThumbDataUrl] = useState<string | null>(null);
  const [explainResult, setExplainResult] = useState<InlineExplainResult | null>(null);
  const [contextInfo, setContextInfo] = useState<SelectionContextResponse | null>(null);
  const [contextLoading, setContextLoading] = useState(false);
  const [dockWidth, setDockWidth] = useState(410);

  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const sourceImgCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const dockRef = useRef<HTMLDivElement | null>(null);
  const promptInputRef = useRef<HTMLInputElement | null>(null);
  const inlineStreamIdRef = useRef<string | null>(null);
  const selectionSeqRef = useRef(0);
  const arSeqRef = useRef(0);
  const strokePointsRef = useRef<Point[]>([]);
  const particlesRef = useRef<SparkleParticle[]>([]);
  const rectStartRef = useRef<Point | null>(null);
  const rectCurrentRef = useRef<RectPx | null>(null);
  const backdropDragOriginRef = useRef<Point | null>(null);
  const activeToolDuringDragRef = useRef<SelectTool>("circle");
  const resizeRef = useRef<{
    handle: ResizeHandle;
    startX: number;
    startY: number;
    orig: RectPx;
  } | null>(null);
  const toastTimerRef = useRef<number | null>(null);

  const animFrameRef = useRef<number | null>(null);
  const isDrawingRef = useRef(false);

  const flashCopied = useCallback((msg: string) => {
    setCopiedToast(msg);
    if (toastTimerRef.current) window.clearTimeout(toastTimerRef.current);
    toastTimerRef.current = window.setTimeout(() => setCopiedToast(null), 2000);
  }, []);

  // Measure dock width accurately so horizontal clamping NEVER overflows any screen edge
  useLayoutEffect(() => {
    const el = dockRef.current;
    if (!el) return;
    const measure = () => {
      if (el.offsetWidth > 0) setDockWidth(el.offsetWidth);
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [selection, arMode, explainResult, arModelLabel]);

  // Draw frozen screenshot to an offscreen canvas once for instant bg color sampling & thumbnail preview
  useEffect(() => {
    if (!payload?.previewDataUrl) {
      sourceImgCanvasRef.current = null;
      return;
    }
    let cancelled = false;
    const img = new Image();
    img.onload = () => {
      if (cancelled) return;
      const off = document.createElement("canvas");
      off.width = img.naturalWidth;
      off.height = img.naturalHeight;
      const ctx = off.getContext("2d", { willReadFrequently: true });
      if (ctx) {
        ctx.drawImage(img, 0, 0);
        sourceImgCanvasRef.current = off;
        setCanvasVersion((v) => v + 1);
      }
    };
    img.src = payload.previewDataUrl;
    return () => {
      cancelled = true;
    };
  }, [payload?.previewDataUrl]);

  // Generate crisp thumbnail whenever selection OR offscreen canvas becomes ready
  useEffect(() => {
    const off = sourceImgCanvasRef.current;
    if (!selection || !off || selection.w < 12 || selection.h < 12) {
      setThumbDataUrl(null);
      return;
    }
    const sx = (selection.x / Math.max(1, window.innerWidth)) * off.width;
    const sy = (selection.y / Math.max(1, window.innerHeight)) * off.height;
    const sw = (selection.w / Math.max(1, window.innerWidth)) * off.width;
    const sh = (selection.h / Math.max(1, window.innerHeight)) * off.height;

    const thumb = document.createElement("canvas");
    const maxDim = 96;
    const ratio = Math.min(maxDim / Math.max(1, sw), maxDim / Math.max(1, sh), 1);
    thumb.width = Math.max(16, Math.round(sw * ratio));
    thumb.height = Math.max(16, Math.round(sh * ratio));
    const ctx = thumb.getContext("2d");
    if (ctx) {
      ctx.drawImage(off, sx, sy, sw, sh, 0, 0, thumb.width, thumb.height);
      setThumbDataUrl(thumb.toDataURL("image/jpeg", 0.86));
    }
  }, [selection, canvasVersion]);

  // Automatically analyze selection context (~45ms WinRT OCR + entity classifier) for custom 1-click suggestions!
  useEffect(() => {
    if (!selection || payload?.mode === "append" || selection.w < 16 || selection.h < 16) {
      selectionSeqRef.current++;
      setContextInfo(null);
      setContextLoading(false);
      return;
    }
    const seq = ++selectionSeqRef.current;
    setContextLoading(true);
    const timer = window.setTimeout(() => {
      if (resizeRef.current || selectionSeqRef.current !== seq) return;
      const vw = Math.max(1, window.innerWidth);
      const vh = Math.max(1, window.innerHeight);
      invoke<SelectionContextResponse>("analyze_selection_context", {
        req: {
          x: selection.x / vw,
          y: selection.y / vh,
          w: selection.w / vw,
          h: selection.h / vh,
        },
      })
        .then((res) => {
          if (selectionSeqRef.current === seq) {
            setContextInfo(res);
            setContextLoading(false);
          }
        })
        .catch(() => {
          if (selectionSeqRef.current === seq) {
            setContextLoading(false);
          }
        });
    }, 110);
    return () => window.clearTimeout(timer);
  }, [selection, payload?.mode]);

  // Window-level mouseup safety so word-drag or box-resize NEVER sticks if cursor leaves the box
  useEffect(() => {
    const onWinMouseUp = () => {
      if (isDraggingWords) setIsDraggingWords(false);
      if (resizeRef.current) resizeRef.current = null;
    };
    window.addEventListener("mouseup", onWinMouseUp);
    return () => window.removeEventListener("mouseup", onWinMouseUp);
  }, [isDraggingWords]);

  const clearCanvas = useCallback(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.clearRect(0, 0, window.innerWidth, window.innerHeight);
  }, []);

  const stopAnimLoop = useCallback(() => {
    if (animFrameRef.current !== null) {
      cancelAnimationFrame(animFrameRef.current);
      animFrameRef.current = null;
    }
  }, []);

  const ensureAnimLoop = useCallback(() => {
    if (animFrameRef.current !== null) return;

    const tick = () => {
      const canvas = canvasRef.current;
      if (!canvas) {
        animFrameRef.current = null;
        return;
      }
      const ctx = canvas.getContext("2d");
      if (!ctx) {
        animFrameRef.current = null;
        return;
      }

      ctx.clearRect(0, 0, window.innerWidth, window.innerHeight);

      const pts = strokePointsRef.current;
      if (pts.length > 1) {
        const first = pts[0];
        const last = pts[pts.length - 1];
        const grad = ctx.createLinearGradient(first.x, first.y, last.x + 1, last.y + 1);
        grad.addColorStop(0, "#4285f4");
        grad.addColorStop(0.33, "#ea4335");
        grad.addColorStop(0.66, "#fbbc05");
        grad.addColorStop(1, "#34a853");

        const traceSmooth = () => {
          ctx.beginPath();
          ctx.moveTo(pts[0].x, pts[0].y);
          for (let i = 1; i < pts.length - 1; i++) {
            const mx = (pts[i].x + pts[i + 1].x) / 2;
            const my = (pts[i].y + pts[i + 1].y) / 2;
            ctx.quadraticCurveTo(pts[i].x, pts[i].y, mx, my);
          }
          ctx.lineTo(last.x, last.y);
        };

        ctx.save();
        ctx.lineCap = "round";
        ctx.lineJoin = "round";
        ctx.strokeStyle = grad;
        ctx.lineWidth = 15;
        ctx.globalAlpha = 0.28;
        ctx.shadowColor = "#4285f4";
        ctx.shadowBlur = 22;
        traceSmooth();
        ctx.stroke();

        ctx.globalAlpha = 0.96;
        ctx.lineWidth = 4.2;
        ctx.shadowColor = "#fbbc05";
        ctx.shadowBlur = 10;
        traceSmooth();
        ctx.stroke();

        ctx.strokeStyle = "rgba(255,255,255,0.88)";
        ctx.lineWidth = 1.5;
        ctx.shadowBlur = 0;
        traceSmooth();
        ctx.stroke();
        ctx.restore();
      }

      const parts = particlesRef.current;
      for (let i = parts.length - 1; i >= 0; i--) {
        const p = parts[i];
        p.x += p.vx;
        p.y += p.vy;
        p.life -= 0.036;
        if (p.life <= 0) {
          parts.splice(i, 1);
          continue;
        }
        ctx.save();
        ctx.globalAlpha = p.life;
        ctx.fillStyle = p.color;
        ctx.shadowColor = p.color;
        ctx.shadowBlur = 8;
        const s = p.size * p.life;
        ctx.beginPath();
        ctx.moveTo(p.x, p.y - s);
        ctx.quadraticCurveTo(p.x, p.y, p.x + s, p.y);
        ctx.quadraticCurveTo(p.x, p.y, p.x, p.y + s);
        ctx.quadraticCurveTo(p.x, p.y, p.x - s, p.y);
        ctx.quadraticCurveTo(p.x, p.y, p.x, p.y - s);
        ctx.fill();
        ctx.restore();
      }

      const liveRect = rectCurrentRef.current;
      if (liveRect && liveRect.w > 2 && liveRect.h > 2) {
        ctx.save();
        const grad = ctx.createLinearGradient(
          liveRect.x,
          liveRect.y,
          liveRect.x + liveRect.w,
          liveRect.y + liveRect.h
        );
        grad.addColorStop(0, "#4285f4");
        grad.addColorStop(0.35, "#ea4335");
        grad.addColorStop(0.7, "#fbbc05");
        grad.addColorStop(1, "#34a853");
        ctx.strokeStyle = grad;
        ctx.lineWidth = 2.5;
        ctx.shadowColor = "#4285f4";
        ctx.shadowBlur = 12;
        ctx.strokeRect(liveRect.x, liveRect.y, liveRect.w, liveRect.h);
        ctx.restore();
      }

      const hasActive =
        isDrawingRef.current ||
        strokePointsRef.current.length > 0 ||
        particlesRef.current.length > 0 ||
        rectCurrentRef.current !== null;

      if (hasActive) {
        animFrameRef.current = requestAnimationFrame(tick);
      } else {
        animFrameRef.current = null;
      }
    };

    animFrameRef.current = requestAnimationFrame(tick);
  }, []);

  const clearArAndExplain = useCallback(() => {
    arSeqRef.current++;
    if (inlineStreamIdRef.current) {
      invoke("cancel_overlay_inline").catch(() => {});
      inlineStreamIdRef.current = null;
    }
    setArMode("idle");
    setArLoading(false);
    setArBlocks([]);
    setOcrWords([]);
    setSelAnchorIdx(null);
    setSelFocusIdx(null);
    setIsDraggingWords(false);
    setArFullText("");
    setArModelLabel("");
    setArError(null);
    setShowOriginalPeek(false);
    setExplainResult(null);
    setShowLangMenu(false);
  }, []);

  const resetOverlayState = useCallback(
    (clearPayload = false) => {
      selectionSeqRef.current++;
      clearArAndExplain();
      setContextInfo(null);
      setContextLoading(false);
      setSelection(null);
      setHoveredWin(null);
      setLiveDragRect(null);
      setIsDrawing(false);
      isDrawingRef.current = false;
      setCustomPrompt("");
      setCommitting(false);
      setCopiedToast(null);
      setCopyCheckFlash(false);
      strokePointsRef.current = [];
      particlesRef.current = [];
      rectStartRef.current = null;
      rectCurrentRef.current = null;
      backdropDragOriginRef.current = null;
      resizeRef.current = null;
      stopAnimLoop();
      clearCanvas();
      if (clearPayload) {
        setPayload(null);
      }
    },
    [clearArAndExplain, clearCanvas, stopAnimLoop]
  );

  // Sync canvas physical DPR
  useEffect(() => {
    const syncSize = () => {
      const canvas = canvasRef.current;
      if (!canvas) return;
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      const dpr = window.devicePixelRatio || 1;
      canvas.width = Math.floor(window.innerWidth * dpr);
      canvas.height = Math.floor(window.innerHeight * dpr);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    };
    syncSize();
    window.addEventListener("resize", syncSize);
    return () => {
      window.removeEventListener("resize", syncSize);
      stopAnimLoop();
    };
  }, [stopAnimLoop]);

  // Listen to capture & inline LaTeX stream events
  useEffect(() => {
    const unlisteners: Promise<() => void>[] = [];

    invoke<CapturePayload | null>("get_pending_capture").then((p) => {
      if (p) {
        resetOverlayState(false);
        setPayload(p);
        setPulseKey((k) => k + 1);
      }
    });

    unlisteners.push(
      listen<CapturePayload>("capture-ready", (evt) => {
        resetOverlayState(false);
        setPayload(evt.payload);
        setPulseKey((k) => k + 1);
      })
    );

    unlisteners.push(
      listen<GeminiChunkEvent>("overlay-chunk", (evt) => {
        if (inlineStreamIdRef.current !== evt.payload.streamId) return;
        setExplainResult((prev) => {
          if (!prev || prev.streamId !== evt.payload.streamId) return prev;
          return {
            ...prev,
            text: prev.text + evt.payload.delta,
            statusHint:
              evt.payload.statusHint !== undefined
                ? evt.payload.statusHint ?? null
                : prev.statusHint,
            agyConversationId:
              evt.payload.agyConversationId ?? prev.agyConversationId,
          };
        });
      })
    );

    unlisteners.push(
      listen<GeminiDoneEvent>("overlay-done", (evt) => {
        if (inlineStreamIdRef.current !== evt.payload.streamId) return;
        inlineStreamIdRef.current = null;
        setExplainResult((prev) => {
          if (!prev || prev.streamId !== evt.payload.streamId) return prev;
          const finalRaw = stripLatexFences(prev.text || evt.payload.fullText);
          return {
            ...prev,
            text: finalRaw,
            streaming: false,
            statusHint: null,
            agyConversationId:
              evt.payload.agyConversationId ?? prev.agyConversationId,
          };
        });
        flashCopied("✓ 已辨識並自動複製純 LaTeX");
      })
    );

    unlisteners.push(
      listen<GeminiErrorEvent>("overlay-error", (evt) => {
        if (inlineStreamIdRef.current !== evt.payload.streamId) return;
        inlineStreamIdRef.current = null;
        setExplainResult((prev) => {
          if (!prev || prev.streamId !== evt.payload.streamId) return prev;
          return {
            ...prev,
            streaming: false,
            statusHint: null,
            error: evt.payload.error,
          };
        });
      })
    );

    return () => {
      unlisteners.forEach((p) => p.then((fn) => fn()));
    };
  }, [resetOverlayState, flashCopied]);

  const handleCancel = useCallback(async () => {
    resetOverlayState(true);
    await invoke("cancel_capture");
  }, [resetOverlayState]);

  const handleRunAr = useCallback(
    async (mode: "translate" | "ocr", langOverride?: string, useAi = false) => {
      if (!selection) return;
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      if (vw <= 0 || vh <= 0) return;

      const resolvedLang = langOverride ?? targetLang;
      const myArSeq = ++arSeqRef.current;
      setExplainResult(null);
      setShowLangMenu(false);
      setShowOriginalPeek(false);
      setArMode(mode);
      setArLoading(true);
      setArError(null);
      setArBlocks([]);
      setOcrWords([]);
      setSelAnchorIdx(null);
      setSelFocusIdx(null);
      setIsDraggingWords(false);

      try {
        const res = await invoke<OverlayArResponse>("run_overlay_ar_blocks", {
          req: {
            x: selection.x / vw,
            y: selection.y / vh,
            w: selection.w / vw,
            h: selection.h / vh,
            mode,
            targetLang: resolvedLang,
            useAi,
          },
        });
        if (arSeqRef.current !== myArSeq) return;

        const sortedBlocks = [...res.blocks].sort((a, b) => a.box_2d[0] - b.box_2d[0]);

        const rendered: RenderedArBlock[] = sortedBlocks.map((b, idx) => {
          const [ymin, xmin, ymax, xmax] = b.box_2d;
          const bw = ((xmax - xmin) / 1000) * selection.w;
          const bh = ((ymax - ymin) / 1000) * selection.h;

          // Compute vertical room before next horizontally-overlapping block to prevent collisions
          let nextTopNorm = 1000;
          for (let j = idx + 1; j < sortedBlocks.length; j++) {
            const [ny1, nx1, , nx2] = sortedBlocks[j].box_2d;
            const overlapW = Math.min(xmax, nx2) - Math.max(xmin, nx1);
            if (overlapW > Math.min(xmax - xmin, nx2 - nx1) * 0.25 && ny1 >= ymax - 12) {
              nextTopNorm = Math.min(nextTopNorm, ny1);
              break;
            }
          }
          const maxAvailH = Math.max(bh, ((nextTopNorm - ymin - 4) / 1000) * selection.h);

          const { bgCss, fgCss, isDarkBg } = sampleBlockColors(
            sourceImgCanvasRef.current,
            selection,
            b.box_2d
          );
          const display = mode === "ocr" ? b.original : b.translated || b.original;
          const { fontSizePx, isHeading } = estimateTypography(display, bw, bh, maxAvailH);
          return { ...b, bgCss, fgCss, isDarkBg, isHeading, fontSizePx };
        });

        const wordsList: OcrWordBox[] =
          res.words && res.words.length > 0
            ? res.words
            : sortedBlocks.map((b, idx) => ({
                box_2d: b.box_2d,
                text: b.original || b.translated,
                lineIdx: idx,
                isCjk: true,
              }));

        setArBlocks(rendered);
        setOcrWords(wordsList);
        setArFullText(res.fullText);
        setArModelLabel(res.modelLabel);
        setArLoading(false);

        if (mode === "ocr") {
          flashCopied(
            res.autoCopied
              ? "✓ 已自動複製全文，也可直接在圖上拖曳反白選字"
              : "✓ 已就緒，請直接在圖上拖曳反白選字（雙擊選整行）"
          );
        }
      } catch (err) {
        if (arSeqRef.current !== myArSeq) return;
        setArLoading(false);
        setArError(String(err));
      }
    },
    [selection, targetLang, flashCopied]
  );

  const handleRunExplain = useCallback(async () => {
    if (!selection) return;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    if (vw <= 0 || vh <= 0) return;

    setArMode("idle");
    setArBlocks([]);
    setShowLangMenu(false);

    try {
      const started = await invoke<OverlayInlineStarted>("run_overlay_inline", {
        req: {
          x: selection.x / vw,
          y: selection.y / vh,
          w: selection.w / vw,
          h: selection.h / vh,
          action: "latex",
          prompt: null,
        },
      });
      inlineStreamIdRef.current = started.streamId;
      setExplainResult({
        streamId: started.streamId,
        imageDataUrl: started.imageDataUrl,
        prompt: "請逐步解釋並推導這條公式：",
        modelLabel: started.modelLabel,
        text: "",
        statusHint: "正在轉寫為 LaTeX / KaTeX...",
        streaming: true,
        error: null,
        agyConversationId: null,
      });
    } catch (err) {
      setExplainResult({
        streamId: "",
        imageDataUrl: "",
        prompt: "",
        modelLabel: "",
        text: "",
        statusHint: null,
        streaming: false,
        error: String(err),
        agyConversationId: null,
      });
    }
  }, [selection]);

  const handleEscalateExplain = useCallback(async () => {
    if (!explainResult) return;
    const clean = stripLatexFences(explainResult.text);
    const req = {
      imageDataUrl: explainResult.imageDataUrl,
      prompt: explainResult.prompt,
      responseText: clean ? `$$\n${clean}\n$$` : explainResult.error || "",
      agyConversationId: explainResult.agyConversationId,
      title: "公式推導與問答",
    };
    resetOverlayState(true);
    await invoke("escalate_overlay_to_panel", { req });
  }, [explainResult, resetOverlayState]);

  const handleCommit = useCallback(
    async (
      action:
        | "ask"
        | "web_gemini"
        | "google_search"
        | "copy_image"
        | "save_image"
        | "append",
      promptOverride?: string
    ) => {
      if (!selection || committing) return;
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      if (vw <= 0 || vh <= 0) return;

      setCommitting(true);
      try {
        await invoke("commit_selection", {
          req: {
            x: selection.x / vw,
            y: selection.y / vh,
            w: selection.w / vw,
            h: selection.h / vh,
            action,
            prompt: promptOverride ?? customPrompt.trim(),
          },
        });
        resetOverlayState(true);
      } catch (err) {
        console.error("commit_selection failed:", err);
        setCommitting(false);
      }
    },
    [selection, committing, customPrompt, resetOverlayState]
  );

  const handleExecuteSuggestion = useCallback(
    async (s: SmartSuggestion) => {
      switch (s.actionType) {
        case "open_url":
          await safeOpenExternalUrl(s.payload, false);
          await handleCancel();
          break;
        case "open_side_url":
          await safeOpenExternalUrl(s.payload, true);
          await handleCancel();
          break;
        case "export_ics":
          try {
            await invoke("export_and_open_ics", { payload: s.payload });
            flashCopied("✓ 已建立並開啟 .ics 行事曆檔案");
          } catch (err) {
            flashCopied(`行事曆匯出失敗：${err}`);
          }
          break;
        case "ask_ai":
          await handleCommit("ask", s.payload);
          break;
        case "run_ar_translate":
          await handleRunAr("translate");
          break;
        case "run_latex":
          await handleRunExplain();
          break;
        case "run_ocr":
          await handleRunAr("ocr");
          break;
        case "copy_text":
          await invoke("copy_text", { text: s.payload });
          flashCopied(`✓ 已複製：${s.payload.slice(0, 32)}`);
          break;
        case "google_lens":
          await handleCommit("google_search", "");
          break;
      }
    },
    [flashCopied, handleCancel, handleCommit, handleRunAr, handleRunExplain]
  );

  const selectedOcrText =
    selAnchorIdx !== null && selFocusIdx !== null && ocrWords.length > 0
      ? joinWordRange(ocrWords, selAnchorIdx, selFocusIdx)
      : "";

  const handleSmartCopy = useCallback(async () => {
    if (!selection) return;
    try {
      if (arMode === "ocr" && selectedOcrText) {
        await invoke("copy_text", { text: selectedOcrText });
        flashCopied("✓ 已複製反白選取的文字");
      } else if (arFullText.trim() && arMode !== "idle") {
        await invoke("copy_text", { text: arFullText.trim() });
        flashCopied(arMode === "translate" ? "✓ 已複製全部譯文" : "✓ 已複製全部文字");
      } else if (explainResult?.text.trim()) {
        await invoke("copy_text", { text: stripLatexFences(explainResult.text) });
        flashCopied("✓ 已複製純 LaTeX");
      } else {
        const vw = Math.max(1, window.innerWidth);
        const vh = Math.max(1, window.innerHeight);
        await invoke("copy_selection_image", {
          req: {
            x: selection.x / vw,
            y: selection.y / vh,
            w: selection.w / vw,
            h: selection.h / vh,
          },
        });
        flashCopied("✓ 已複製無損原圖至剪貼簿 (Ctrl+C)");
      }
      setCopyCheckFlash(true);
      setTimeout(() => setCopyCheckFlash(false), 1200);
    } catch (err) {
      flashCopied(`複製失敗：${err}`);
    }
  }, [selection, arMode, selectedOcrText, arFullText, explainResult, flashCopied]);

  const handleSaveImageInPlace = useCallback(async () => {
    if (!selection) return;
    try {
      const vw = Math.max(1, window.innerWidth);
      const vh = Math.max(1, window.innerHeight);
      const fileName = await invoke<string>("save_selection_image", {
        req: {
          x: selection.x / vw,
          y: selection.y / vh,
          w: selection.w / vw,
          h: selection.h / vh,
        },
      });
      flashCopied(`✓ 已儲存至 圖片\\CircleToGemini\\${fileName}（並已複製）`);
    } catch (err) {
      flashCopied(`儲存失敗：${err}`);
    }
  }, [selection, flashCopied]);

  // Global keyboard shortcuts
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const activeTag = document.activeElement?.tagName;
      const inInput = activeTag === "INPUT" || activeTag === "TEXTAREA";

      if (e.key === "Escape") {
        e.preventDefault();
        if (showLangMenu) {
          setShowLangMenu(false);
        } else if (arMode !== "idle" || explainResult) {
          clearArAndExplain();
        } else {
          handleCancel();
        }
        return;
      }

      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c" && selection) {
        const selectedDomText = window.getSelection()?.toString();
        if (selectedDomText) return;
        if (!inInput) {
          e.preventDefault();
          handleSmartCopy();
          return;
        }
      }

      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s" && selection && !inInput) {
        e.preventDefault();
        handleSaveImageInPlace();
        return;
      }

      if (e.key === "Enter" && selection && !inInput && arMode === "idle" && !explainResult) {
        e.preventDefault();
        handleCommit(payload?.mode === "append" ? "append" : "ask");
        return;
      }

      if (!selection && !inInput) {
        if (e.key === "1") setTool("circle");
        else if (e.key === "2") setTool("rect");
        else if (e.key === "3") setTool("window");
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    selection,
    showLangMenu,
    arMode,
    explainResult,
    payload,
    clearArAndExplain,
    handleCancel,
    handleCommit,
    handleSmartCopy,
    handleSaveImageInPlace,
  ]);

  const findWindowAt = useCallback(
    (cx: number, cy: number): WindowRectNorm | null => {
      if (!payload) return null;
      const nx = cx / window.innerWidth;
      const ny = cy / window.innerHeight;
      for (const w of payload.windows) {
        if (nx >= w.x && nx <= w.x + w.w && ny >= w.y && ny <= w.y + w.h) {
          return w;
        }
      }
      return null;
    },
    [payload]
  );

  const handleMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;

    // Clicking outside dropdown menu simply closes the menu without nuking the overlay!
    if (showLangMenu) {
      setShowLangMenu(false);
      return;
    }

    const x = e.clientX;
    const y = e.clientY;
    const effectiveTool: SelectTool = e.shiftKey ? "rect" : tool;
    activeToolDuringDragRef.current = effectiveTool;

    if (selection) {
      // Allow dragging on dark backdrop to immediately re-circle a new area, or plain click to dismiss!
      backdropDragOriginRef.current = { x, y };
      setIsDrawing(true);
      isDrawingRef.current = true;
      if (effectiveTool === "circle" || effectiveTool === "window") {
        activeToolDuringDragRef.current = "circle";
        strokePointsRef.current = [{ x, y }];
        rectCurrentRef.current = null;
      } else {
        rectStartRef.current = { x, y };
        rectCurrentRef.current = { x, y, w: 0, h: 0 };
        strokePointsRef.current = [];
      }
      ensureAnimLoop();
      return;
    }

    backdropDragOriginRef.current = null;

    if (effectiveTool === "window") {
      const hit = findWindowAt(x, y);
      if (hit) {
        setSelection({
          x: hit.x * window.innerWidth,
          y: hit.y * window.innerHeight,
          w: hit.w * window.innerWidth,
          h: hit.h * window.innerHeight,
        });
      }
      return;
    }

    setIsDrawing(true);
    isDrawingRef.current = true;
    setHoveredWin(null);

    if (effectiveTool === "circle") {
      strokePointsRef.current = [{ x, y }];
      rectCurrentRef.current = null;
      setLiveDragRect(null);
    } else {
      rectStartRef.current = { x, y };
      rectCurrentRef.current = { x, y, w: 0, h: 0 };
      strokePointsRef.current = [];
    }
    ensureAnimLoop();
  };

  const handleMouseMove = (e: React.MouseEvent<HTMLDivElement>) => {
    const x = e.clientX;
    const y = e.clientY;

    if (isDraggingWords && selection && ocrWords.length > 0) {
      const relX = ((x - selection.x) / Math.max(1, selection.w)) * 1000;
      const relY = ((y - selection.y) / Math.max(1, selection.h)) * 1000;
      const idx = findNearestWordIdx(ocrWords, relX, relY);
      if (idx !== null) setSelFocusIdx(idx);
      return;
    }

    if (resizeRef.current && selection) {
      const { handle, startX, startY, orig } = resizeRef.current;
      const dx = x - startX;
      const dy = y - startY;
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      let { x: nx, y: ny, w: nw, h: nh } = orig;

      if (handle === "move") {
        nx = Math.max(0, Math.min(vw - nw, orig.x + dx));
        ny = Math.max(0, Math.min(vh - nh, orig.y + dy));
      } else {
        if (handle.includes("w")) {
          const right = orig.x + orig.w;
          nx = Math.max(0, Math.min(right - 20, orig.x + dx));
          nw = right - nx;
        }
        if (handle.includes("e")) {
          nw = Math.max(20, Math.min(vw - orig.x, orig.w + dx));
        }
        if (handle.includes("n")) {
          const bottom = orig.y + orig.h;
          ny = Math.max(0, Math.min(bottom - 20, orig.y + dy));
          nh = bottom - ny;
        }
        if (handle.includes("s")) {
          nh = Math.max(20, Math.min(vh - orig.y, orig.h + dy));
        }
      }
      setSelection({ x: nx, y: ny, w: nw, h: nh });
      return;
    }

    if (!isDrawing) {
      if (!selection && (tool === "circle" || tool === "window")) {
        setHoveredWin(findWindowAt(x, y));
      } else {
        setHoveredWin(null);
      }
      return;
    }

    const active = activeToolDuringDragRef.current;
    if (active === "circle") {
      const pts = strokePointsRef.current;
      const prev = pts[pts.length - 1];
      if (!prev || Math.hypot(x - prev.x, y - prev.y) >= 3) {
        pts.push({ x, y });
        if (Math.random() < 0.42) {
          particlesRef.current.push({
            x: x + (Math.random() - 0.5) * 14,
            y: y + (Math.random() - 0.5) * 14,
            vx: (Math.random() - 0.5) * 1.3,
            vy: (Math.random() - 0.5) * 1.3 - 0.35,
            life: 1,
            size: 3.5 + Math.random() * 4.5,
            color:
              SPARKLE_COLORS[Math.floor(Math.random() * SPARKLE_COLORS.length)],
          });
        }
      }
    } else if (active === "rect" && rectStartRef.current) {
      const sx = rectStartRef.current.x;
      const sy = rectStartRef.current.y;
      const r: RectPx = {
        x: Math.min(sx, x),
        y: Math.min(sy, y),
        w: Math.abs(x - sx),
        h: Math.abs(y - sy),
      };
      rectCurrentRef.current = r;
      setLiveDragRect(r);
    }
  };

  const handleMouseUp = (e: React.MouseEvent<HTMLDivElement>) => {
    if (isDraggingWords) {
      setIsDraggingWords(false);
      return;
    }
    if (resizeRef.current) {
      resizeRef.current = null;
      return;
    }
    if (!isDrawing) return;
    setIsDrawing(false);
    isDrawingRef.current = false;
    setLiveDragRect(null);

    const backdropOrigin = backdropDragOriginRef.current;
    backdropDragOriginRef.current = null;

    const active = activeToolDuringDragRef.current;
    const vw = window.innerWidth;
    const vh = window.innerHeight;

    // Check if user merely clicked on dark backdrop while a selection already existed
    if (backdropOrigin && Math.hypot(e.clientX - backdropOrigin.x, e.clientY - backdropOrigin.y) < 10) {
      strokePointsRef.current = [];
      rectCurrentRef.current = null;
      rectStartRef.current = null;
      if (arMode !== "idle" || explainResult) {
        clearArAndExplain();
      } else {
        handleCancel();
      }
      return;
    }

    if (active === "circle") {
      const pts = strokePointsRef.current;
      let minX = Infinity,
        minY = Infinity,
        maxX = -Infinity,
        maxY = -Infinity;
      for (const p of pts) {
        if (p.x < minX) minX = p.x;
        if (p.y < minY) minY = p.y;
        if (p.x > maxX) maxX = p.x;
        if (p.y > maxY) maxY = p.y;
      }

      const spanW = maxX - minX;
      const spanH = maxY - minY;
      const capturedStroke = [...pts];
      strokePointsRef.current = [];

      if (spanW < 14 && spanH < 14) {
        if (!backdropOrigin) {
          const hit = findWindowAt(e.clientX, e.clientY);
          if (hit) {
            clearArAndExplain();
            setSelection({
              x: hit.x * vw,
              y: hit.y * vh,
              w: hit.w * vw,
              h: hit.h * vh,
            });
          }
        }
        return;
      }

      // Intelligent Visual Object Detection & Snapping (NOT raw 4 stroke vertices)
      const { rect, snapped } = snapStrokeToObject(
        sourceImgCanvasRef.current,
        capturedStroke,
        vw,
        vh
      );

      if (rect.w >= 16 && rect.h >= 16) {
        clearArAndExplain();
        setSelection(rect);
        if (snapped) {
          flashCopied("✦ 已智慧識別並框選物體（拖曳圓點可微調）");
        }
      }
    } else if (active === "rect" && rectCurrentRef.current) {
      const r = rectCurrentRef.current;
      rectCurrentRef.current = null;
      rectStartRef.current = null;
      if (r.w >= 16 && r.h >= 16) {
        clearArAndExplain();
        setSelection(r);
      } else if (!backdropOrigin) {
        const hit = findWindowAt(e.clientX, e.clientY);
        if (hit) {
          clearArAndExplain();
          setSelection({
            x: hit.x * vw,
            y: hit.y * vh,
            w: hit.w * vw,
            h: hit.h * vh,
          });
        }
      }
    }
  };

  const startResize = (handle: ResizeHandle) => (e: React.MouseEvent) => {
    e.stopPropagation();
    if (!selection || arMode !== "idle") return;
    resizeRef.current = {
      handle,
      startX: e.clientX,
      startY: e.clientY,
      orig: { ...selection },
    };
  };

  const activeBox = selection || liveDragRect;
  const physW =
    activeBox && payload
      ? Math.round((activeBox.w / window.innerWidth) * payload.monWidth)
      : 0;
  const physH =
    activeBox && payload
      ? Math.round((activeBox.h / window.innerHeight) * payload.monHeight)
      : 0;

  // Compute Unified Smart Dock position (below selection -> above selection -> bottom-inside fallback)
  const dockPlacement = (() => {
    if (!selection) return { style: {} as React.CSSProperties, placedBelow: true, topPx: 0 };
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const dockH = 48;
    const left = Math.max(
      12,
      Math.min(vw - dockWidth - 12, selection.x + selection.w / 2 - dockWidth / 2)
    );

    const belowTop = selection.y + selection.h + 12;
    if (belowTop + dockH <= vh - 8) {
      return { style: { left, top: belowTop }, placedBelow: true, topPx: belowTop };
    }
    const aboveTop = selection.y - dockH - 12;
    if (aboveTop >= 8) {
      return { style: { left, top: aboveTop }, placedBelow: false, topPx: aboveTop };
    }
    const insideBottom = Math.max(12, vh - dockH - 16);
    return { style: { left, top: insideBottom }, placedBelow: false, topPx: insideBottom };
  })();

  // Compute Contextual Side Card position (Right -> Left -> Below Dock without EVER colliding with Dock!)
  const getSideCardStyle = (cardW: number, cardMaxH: number): React.CSSProperties => {
    if (!selection) return {};
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const gap = 16;
    const w = Math.min(cardW, vw - 24);

    const spaceRight = vw - (selection.x + selection.w);
    const spaceLeft = selection.x;

    if (spaceRight >= w + gap + 10) {
      return {
        left: selection.x + selection.w + gap,
        top: Math.max(14, Math.min(vh - cardMaxH - 14, selection.y)),
        width: w,
        maxHeight: cardMaxH,
      };
    }
    if (spaceLeft >= w + gap + 10) {
      return {
        left: selection.x - w - gap,
        top: Math.max(14, Math.min(vh - cardMaxH - 14, selection.y)),
        width: w,
        maxHeight: cardMaxH,
      };
    }

    // Wide selection spanning most of screen: place cleanly below Dock (or top-right inside with margin)
    const left = Math.max(14, Math.min(vw - w - 14, selection.x + selection.w - w));
    const afterDock = dockPlacement.placedBelow
      ? dockPlacement.topPx + 56
      : selection.y + selection.h + gap;
    if (afterDock + 185 <= vh - 8) {
      return { left, top: afterDock, width: w, maxHeight: Math.min(cardMaxH, vh - afterDock - 12) };
    }
    return {
      left,
      top: Math.max(16, selection.y + 14),
      width: w,
      maxHeight: Math.min(cardMaxH, vh - 84),
    };
  };

  const activeLangShort =
    TARGET_LANGS.find((l) => l.id === targetLang)?.shortLabel ?? "繁體中文";

  return (
    <div
      className="fixed inset-0 w-screen h-screen overflow-hidden select-none"
      style={{ cursor: selection && !isDrawing ? "default" : "crosshair" }}
      onMouseDown={handleMouseDown}
      onMouseMove={handleMouseMove}
      onMouseUp={handleMouseUp}
      onContextMenu={(e) => {
        e.preventDefault();
        if (showLangMenu) {
          setShowLangMenu(false);
        } else if (arMode !== "idle" || explainResult) {
          clearArAndExplain();
        } else if (selection) {
          resetOverlayState(false);
        } else {
          handleCancel();
        }
      }}
    >
      {/* Frozen 1:1 physical-pixel monitor screenshot */}
      {payload && (
        <img
          src={payload.previewDataUrl}
          alt="Screen capture"
          draggable={false}
          className="fixed inset-0 w-screen h-screen object-fill pointer-events-none"
        />
      )}

      {/* Dimmed backdrop with crystal-clear rounded cutout */}
      {selection ? (
        <svg className="fixed inset-0 w-screen h-screen pointer-events-none">
          <defs>
            <mask id="c2g-cutout-mask">
              <rect x="0" y="0" width="100%" height="100%" fill="white" />
              <rect
                x={selection.x}
                y={selection.y}
                width={selection.w}
                height={selection.h}
                rx="16"
                ry="16"
                fill="black"
              />
            </mask>
          </defs>
          <rect
            x="0"
            y="0"
            width="100%"
            height="100%"
            fill="rgba(5, 7, 13, 0.56)"
            mask="url(#c2g-cutout-mask)"
          />
        </svg>
      ) : (
        <div className="fixed inset-0 bg-[#080a12]/22 pointer-events-none" />
      )}

      {/* Activation edge aurora pulse */}
      {payload && (
        <div
          key={pulseKey}
          className="fixed inset-0 pointer-events-none c2g-screen-pulse z-20"
        />
      )}

      {/* Hovered window auto-snap highlight */}
      {!selection && !isDrawing && hoveredWin && (
        <div
          className="fixed pointer-events-none rounded-2xl border-2 border-[#5ec4e8]/90 bg-[#4285f4]/10 shadow-[0_0_26px_rgba(66,133,244,0.38)] transition-all duration-75"
          style={{
            left: `${hoveredWin.x * 100}%`,
            top: `${hoveredWin.y * 100}%`,
            width: `${hoveredWin.w * 100}%`,
            height: `${hoveredWin.h * 100}%`,
          }}
        >
          <div className="absolute -top-7 left-2 max-w-[360px] truncate px-2.5 py-0.5 rounded-full c2g-glass-card text-[11px] text-sky-200">
            點擊吸附視窗：{hoveredWin.title}
          </div>
        </div>
      )}

      {/* Live drag dimensions badge */}
      {liveDragRect && liveDragRect.w > 12 && liveDragRect.h > 12 && (
        <div
          className="fixed pointer-events-none px-2.5 py-0.5 rounded-full bg-[#0e111a]/94 border border-white/15 text-[11px] font-mono text-slate-100 shadow-lg z-30"
          style={{
            left: Math.max(8, liveDragRect.x),
            top: Math.max(8, liveDragRect.y - 28),
          }}
        >
          {physW} × {physH} px
        </div>
      )}

      {/* Freehand glowing Circle-to-Search canvas */}
      <canvas
        ref={canvasRef}
        className="fixed inset-0 w-screen h-screen pointer-events-none z-25"
      />

      {/* Confirmed Selection Box with Google 4-Color Soft Halo + In-Place Overlays */}
      {selection && (
        <div
          onMouseDown={(e) => {
            e.stopPropagation();
            if (showLangMenu) setShowLangMenu(false);
            if (arMode === "idle") startResize("move")(e);
          }}
          className={`fixed rounded-2xl c2g-pulse-ring overflow-hidden ${
            arMode === "idle" ? "cursor-move" : "cursor-text"
          }`}
          style={{
            left: selection.x,
            top: selection.y,
            width: selection.w,
            height: selection.h,
          }}
        >
          {/* Scan shimmer while detecting & translating blocks */}
          {arLoading && (
            <div className="absolute inset-0 pointer-events-none z-20 overflow-hidden rounded-2xl">
              <div className="w-full h-1/2 c2g-lens-scan" />
              <div className="absolute bottom-3 left-1/2 -translate-x-1/2 flex items-center gap-1.5 px-3 py-1 rounded-full bg-black/80 border border-white/15 text-[11px] text-sky-200 backdrop-blur-md shadow-lg whitespace-nowrap">
                <Loader2 className="w-3.5 h-3.5 animate-spin text-[#8ab4f8]" />
                <span>
                  {arMode === "translate"
                    ? "正在原地辨識並翻譯畫面文字..."
                    : "正在偵測畫面文字座標..."}
                </span>
              </div>
            </div>
          )}

          {/* Direct Word-by-Word Drag Selection on Image */}
          {!arLoading && arMode === "ocr" && ocrWords.length > 0 && (
            <div
              onMouseDown={(e) => {
                e.stopPropagation();
                if (e.button !== 0 || !selection) return;
                const relX = ((e.clientX - selection.x) / Math.max(1, selection.w)) * 1000;
                const relY = ((e.clientY - selection.y) / Math.max(1, selection.h)) * 1000;
                const idx = findNearestWordIdx(ocrWords, relX, relY);
                if (idx !== null) {
                  setSelAnchorIdx(idx);
                  setSelFocusIdx(idx);
                  setIsDraggingWords(true);
                }
              }}
              onDoubleClick={(e) => {
                e.stopPropagation();
                if (!selection) return;
                const relX = ((e.clientX - selection.x) / Math.max(1, selection.w)) * 1000;
                const relY = ((e.clientY - selection.y) / Math.max(1, selection.h)) * 1000;
                const idx = findNearestWordIdx(ocrWords, relX, relY);
                if (idx !== null) {
                  const targetLine = ocrWords[idx].lineIdx;
                  let first = idx;
                  let last = idx;
                  for (let i = 0; i < ocrWords.length; i++) {
                    if (ocrWords[i].lineIdx === targetLine) {
                      first = Math.min(first, i);
                      last = Math.max(last, i);
                    }
                  }
                  setSelAnchorIdx(first);
                  setSelFocusIdx(last);
                }
              }}
              className="absolute inset-0 z-10 cursor-text"
            >
              {ocrWords.map((w, i) => {
                const [ymin, xmin, ymax, xmax] = w.box_2d;
                const lo =
                  selAnchorIdx !== null && selFocusIdx !== null
                    ? Math.min(selAnchorIdx, selFocusIdx)
                    : -1;
                const hi =
                  selAnchorIdx !== null && selFocusIdx !== null
                    ? Math.max(selAnchorIdx, selFocusIdx)
                    : -1;
                const isSelected = lo >= 0 && i >= lo && i <= hi;

                return (
                  <div
                    key={i}
                    style={{
                      left: `${xmin / 10}%`,
                      top: `${ymin / 10}%`,
                      width: `${(xmax - xmin) / 10}%`,
                      height: `${(ymax - ymin) / 10}%`,
                    }}
                    className={`absolute rounded-[3px] transition-colors duration-75 ${
                      isSelected
                        ? "bg-[#93c5fd]/42 ring-1 ring-[#bfdbfe]/60"
                        : "hover:bg-white/[0.12]"
                    }`}
                  />
                );
              })}

              {/* Floating Quick Actions right next to highlighted words */}
              {!isDraggingWords &&
                selAnchorIdx !== null &&
                selFocusIdx !== null &&
                selectedOcrText &&
                (() => {
                  const endIdx = Math.max(selAnchorIdx, selFocusIdx);
                  const endWord = ocrWords[endIdx];
                  if (!endWord) return null;
                  const [ymin, , ymax, xmax] = endWord.box_2d;
                  const leftPct = Math.min(68, xmax / 10 + 1.5);
                  const topPct = Math.min(84, (ymin + ymax) / 20 - 3);
                  return (
                    <div
                      onMouseDown={(e) => e.stopPropagation()}
                      style={{ left: `${Math.max(2, leftPct)}%`, top: `${Math.max(2, topPct)}%` }}
                      className="absolute z-30 flex items-center gap-0.5 p-1 rounded-xl bg-[#181b24]/96 border border-white/15 shadow-2xl c2g-pop-in whitespace-nowrap"
                    >
                      <button
                        onClick={async (e) => {
                          e.stopPropagation();
                          await invoke("copy_text", { text: selectedOcrText });
                          flashCopied("✓ 已複製反白文字");
                        }}
                        className="flex items-center gap-1 px-2 py-1 rounded-lg hover:bg-white/12 text-slate-100 text-[11px] font-medium cursor-pointer"
                      >
                        <Copy className="w-3.5 h-3.5 text-[#8ab4f8]" />
                        <span>複製</span>
                      </button>
                      <div className="w-px h-3.5 bg-white/12" />
                      <button
                        onClick={async (e) => {
                          e.stopPropagation();
                          await invoke("open_google_search", {
                            imageDataUrl: null,
                            query: selectedOcrText,
                          });
                          handleCancel();
                        }}
                        title="用網頁搜尋這段文字"
                        className="flex items-center gap-1 px-2 py-1 rounded-lg hover:bg-white/12 text-slate-100 text-[11px] font-medium cursor-pointer"
                      >
                        <Search className="w-3.5 h-3.5 text-sky-300" />
                        <span>搜尋</span>
                      </button>
                      <div className="w-px h-3.5 bg-white/12" />
                      <button
                        onClick={(e) => {
                          e.stopPropagation();
                          handleCommit("ask", `請解釋畫面中的「${selectedOcrText}」：`);
                        }}
                        title="將反白文字連同截圖送往 Gemini 詢問"
                        className="flex items-center gap-1 px-2 py-1 rounded-lg hover:bg-[#4285f4]/25 text-[#a8c7fa] text-[11px] font-medium cursor-pointer"
                      >
                        <Sparkles className="w-3 h-3" />
                        <span>問 AI</span>
                      </button>
                    </div>
                  );
                })()}
            </div>
          )}

          {/* In-Place AR Translation Overlay */}
          {!arLoading && !showOriginalPeek && arMode === "translate" && arBlocks.length > 0 && (
            <div
              onMouseDown={(e) => e.stopPropagation()}
              className="absolute inset-0 z-10 select-text"
            >
              {arBlocks.map((b, i) => {
                const [ymin, xmin, ymax, xmax] = b.box_2d;
                const leftPct = xmin / 10;
                const topPct = ymin / 10;
                const widthPct = (xmax - xmin) / 10;
                const heightPct = (ymax - ymin) / 10;
                const textToShow = b.translated || b.original;

                return (
                  <div
                    key={i}
                    onDoubleClick={async (e) => {
                      e.stopPropagation();
                      await invoke("copy_text", { text: textToShow.trim() });
                      flashCopied("✓ 已複製此段譯文");
                    }}
                    title={
                      b.original
                        ? `雙擊複製譯文 · 原文：${b.original}`
                        : "雙擊複製此段譯文（點下方原圖鈕可對照原文）"
                    }
                    style={{
                      left: `calc(${leftPct}% - 2px)`,
                      top: `calc(${topPct}% - 1.5px)`,
                      width: `calc(${widthPct}% + 4px)`,
                      minHeight: `calc(${heightPct}% + 3px)`,
                      backgroundColor: b.bgCss,
                      color: b.fgCss,
                      boxShadow: `0 0 6px 3px ${b.bgCss}`,
                      textShadow: b.isDarkBg
                        ? "0 0.5px 1px rgba(0, 0, 0, 0.35)"
                        : "none",
                      fontSize: `${b.fontSizePx}px`,
                      animationDelay: `${Math.min(i * 22, 200)}ms`,
                      textAlign:
                        b.align === "center"
                          ? "center"
                          : b.align === "right"
                          ? "right"
                          : "left",
                    }}
                    className={`c2g-ar-block absolute rounded-[5px] leading-[1.38] px-1.5 py-0.5 flex flex-col justify-center whitespace-pre-line select-text overflow-hidden hover:ring-1 hover:ring-[#8ab4f8]/55 transition-shadow selection:bg-[#4285f4]/45 ${
                      b.isHeading
                        ? "font-semibold tracking-[-0.01em]"
                        : "font-normal tracking-[0.01em]"
                    }`}
                  >
                    {textToShow}
                  </div>
                );
              })}
            </div>
          )}

          {/* Fallback if AR returned error or plain text without boxes */}
          {!arLoading && (arError || (arMode !== "idle" && arBlocks.length === 0 && arFullText)) && (
            <div
              onMouseDown={(e) => e.stopPropagation()}
              className="absolute inset-3 z-20 rounded-xl c2g-glass-card p-3.5 overflow-y-auto select-text text-xs leading-relaxed"
            >
              {arError ? (
                <div className="text-rose-300">{arError}</div>
              ) : (
                <div className="text-slate-100 whitespace-pre-wrap">{arFullText}</div>
              )}
            </div>
          )}
        </div>
      )}

      {/* Resize handles placed outside overflow-hidden box when idle */}
      {selection && arMode === "idle" && (
        <div
          className="fixed pointer-events-none"
          style={{
            left: selection.x,
            top: selection.y,
            width: selection.w,
            height: selection.h,
          }}
        >
          {(
            [
              ["nw", "-top-1.5 -left-1.5 cursor-nwse-resize"],
              ["n", "-top-1.5 left-1/2 -translate-x-1/2 cursor-ns-resize"],
              ["ne", "-top-1.5 -right-1.5 cursor-nesw-resize"],
              ["e", "top-1/2 -right-1.5 -translate-y-1/2 cursor-ew-resize"],
              ["se", "-bottom-1.5 -right-1.5 cursor-nwse-resize"],
              ["s", "-bottom-1.5 left-1/2 -translate-x-1/2 cursor-ns-resize"],
              ["sw", "-bottom-1.5 -left-1.5 cursor-nesw-resize"],
              ["w", "top-1/2 -left-1.5 -translate-y-1/2 cursor-ew-resize"],
            ] as [ResizeHandle, string][]
          ).map(([h, cls]) => (
            <div
              key={h}
              onMouseDown={startResize(h)}
              className={`pointer-events-auto absolute w-2.5 h-2.5 rounded-full bg-white border-2 border-[#4285f4] shadow-md hover:scale-135 transition-transform ${cls}`}
            />
          ))}
        </div>
      )}

      {/* Top-Center Selection Mode HUD (visible BEFORE selection is made) */}
      {!selection && (
        <div
          onMouseDown={(e) => e.stopPropagation()}
          className="fixed top-4 left-1/2 z-30 flex items-center gap-1 px-2 py-1.5 rounded-full c2g-glass-card c2g-hud-drop text-xs backdrop-blur-2xl whitespace-nowrap"
        >
          {payload?.mode === "append" && (
            <span className="px-2.5 py-1 rounded-full bg-emerald-500/18 border border-emerald-400/35 text-emerald-300 font-medium text-[11px] mr-1">
              + 追加截圖
            </span>
          )}

          {(
            [
              ["circle", "自由圈選", Lasso, "1"],
              ["rect", "矩形框選", Square, "2"],
              ["window", "視窗吸附", AppWindow, "3"],
            ] as const
          ).map(([id, label, Icon, keyHint]) => (
            <button
              key={id}
              onClick={() => setTool(id)}
              title={`切換${label}（按鍵 ${keyHint}）`}
              className={`flex items-center gap-1.5 px-3 py-1 rounded-full transition-all cursor-pointer ${
                tool === id
                  ? "c2g-aurora-btn text-white font-medium"
                  : "text-slate-300 hover:text-white hover:bg-white/[0.07]"
              }`}
            >
              <Icon className="w-3.5 h-3.5" />
              <span>{label}</span>
            </button>
          ))}

          <div className="h-4 w-px bg-white/10 mx-1" />

          <span className="text-[11px] text-slate-400 px-1.5 hidden md:inline">
            畫圈智慧識別物體 · 點擊吸附視窗 · Shift 精確矩形 · Esc 取消
          </span>

          <button
            onClick={handleCancel}
            title="取消 (Esc)"
            className="p-1.5 rounded-full text-slate-400 hover:text-white hover:bg-rose-500/25 transition-colors cursor-pointer"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {/* ========================================================================
          SINGLE UNIFIED SMART ACTION DOCK (Zero Duplicate Toolbars!)
          Anchored cleanly to selection — smoothly adapts across Append / OCR / Default
         ======================================================================== */}
      {selection && (
        <div
          ref={dockRef}
          onMouseDown={(e) => e.stopPropagation()}
          style={dockPlacement.style}
          className="fixed z-40 flex items-center gap-1 p-1.5 rounded-full bg-[#181b24]/95 border border-white/[0.13] shadow-[0_16px_42px_rgba(0,0,0,0.68)] backdrop-blur-2xl c2g-pop-in whitespace-nowrap text-xs"
        >
          {payload?.mode === "append" ? (
            <>
              <button
                disabled={committing}
                onClick={() => handleCommit("append")}
                className="flex items-center gap-1.5 px-3.5 py-1.5 rounded-full c2g-aurora-btn text-white font-medium cursor-pointer"
              >
                <Check className="w-3.5 h-3.5" />
                <span>加入目前對話 (Enter)</span>
              </button>
              <button
                onClick={() => resetOverlayState(false)}
                className="flex items-center gap-1 px-2.5 py-1.5 rounded-full hover:bg-white/10 text-slate-200 cursor-pointer"
              >
                <RotateCcw className="w-3.5 h-3.5" />
                <span>重選</span>
              </button>
              <button
                onClick={handleCancel}
                className="p-1.5 rounded-full text-slate-400 hover:text-white hover:bg-rose-500/25 cursor-pointer"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            </>
          ) : arMode === "ocr" ? (
            /* Contextual OCR Dock — stays right at selection! */
            <>
              <button
                onClick={() => clearArAndExplain()}
                title="返回工具列 (Esc)"
                className="flex items-center gap-1 px-2.5 py-1.5 rounded-full text-slate-300 hover:text-white hover:bg-white/10 cursor-pointer"
              >
                <ArrowLeft className="w-3.5 h-3.5" />
                <span>返回</span>
              </button>

              <div className="w-px h-4 bg-white/12 mx-0.5" />

              <button
                disabled={!arFullText.trim()}
                onClick={async () => {
                  await invoke("copy_text", { text: arFullText.trim() });
                  flashCopied("✓ 已複製全部辨識文字");
                }}
                className="flex items-center gap-1.5 px-3 py-1.5 rounded-full bg-white/[0.08] hover:bg-white/[0.15] text-slate-100 font-medium cursor-pointer disabled:opacity-40 transition-colors"
              >
                <Copy className="w-3.5 h-3.5 text-[#8ab4f8]" />
                <span>複製全部文字</span>
              </button>

              <button
                disabled={arLoading}
                onClick={() => handleRunAr("ocr", targetLang, true)}
                title="改用 AI 視覺精準辨識日文／手寫／複雜排版"
                className="flex items-center gap-1 px-2.5 py-1.5 rounded-full hover:bg-purple-500/20 text-purple-200 cursor-pointer disabled:opacity-40 transition-colors"
              >
                <Sparkles className="w-3.5 h-3.5 text-purple-300" />
                <span>AI 重辨</span>
              </button>

              <button
                disabled={arLoading}
                onClick={() => handleRunAr("translate")}
                title="直接將此區域切換為原地 AR 覆蓋翻譯"
                className="flex items-center gap-1 px-2.5 py-1.5 rounded-full hover:bg-sky-500/20 text-sky-200 cursor-pointer disabled:opacity-40 transition-colors"
              >
                <Languages className="w-3.5 h-3.5 text-sky-300" />
                <span>轉翻譯</span>
              </button>

              {arModelLabel && (
                <span className="px-2 py-0.5 rounded-full bg-white/[0.06] text-[10.5px] text-slate-400">
                  {arModelLabel}
                </span>
              )}

              <div className="w-px h-4 bg-white/12 mx-0.5" />

              <button
                onClick={() => resetOverlayState(false)}
                title="重新圈選"
                className="p-1.5 rounded-full text-slate-400 hover:text-white hover:bg-white/10 cursor-pointer"
              >
                <RotateCcw className="w-3.5 h-3.5" />
              </button>
              <button
                onClick={handleCancel}
                title="關閉 (Esc)"
                className="p-1.5 rounded-full text-slate-400 hover:text-white hover:bg-rose-500/25 cursor-pointer"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            </>
          ) : (
            /* Unified Primary Action Dock (Search · Web · OCR · AR Translate · LaTeX · Copy/Save) */
            <>
              <button
                disabled={committing}
                onClick={() => handleCommit("google_search")}
                title={
                  customPrompt.trim()
                    ? "用網頁搜尋輸入文字"
                    : "網頁以圖搜圖（開啟瀏覽器側邊視窗並貼入圖片）"
                }
                className="p-1.5 rounded-full text-sky-300 hover:bg-white/12 transition-colors cursor-pointer"
              >
                <Search className="w-4 h-4" />
              </button>

              <button
                disabled={committing}
                onClick={() => handleCommit("web_gemini")}
                title="送往瀏覽器網頁獨立小視窗"
                className="p-1.5 rounded-full text-[#8ab4f8] hover:bg-[#4285f4]/20 transition-colors cursor-pointer"
              >
                <Globe className="w-4 h-4" />
              </button>

              <div className="w-px h-4 bg-white/12 mx-0.5" />

              {/* Word-Level OCR */}
              <button
                disabled={arLoading}
                onClick={() => handleRunAr("ocr")}
                title="原地逐字反白選取文字（本地硬體加速 OCR）"
                className="flex items-center gap-1 px-2.5 py-1 rounded-full text-slate-200 hover:text-emerald-200 hover:bg-emerald-500/18 transition-colors cursor-pointer"
              >
                <ScanText className="w-3.5 h-3.5 text-emerald-300" />
                <span>文字</span>
              </button>

              {/* AR In-Place Translate + Language Dropdown */}
              <div className="relative flex items-center">
                <div
                  className={`flex items-center rounded-full transition-all ${
                    arMode === "translate"
                      ? "bg-[#355389] text-[#dbeafe] ring-1 ring-[#60a5fa]/45"
                      : "hover:bg-white/[0.1] text-slate-100"
                  }`}
                >
                  <button
                    disabled={arLoading}
                    onClick={() => handleRunAr("translate")}
                    title="直接在原圖位置覆蓋翻譯"
                    className="flex items-center gap-1 pl-2.5 pr-1 py-1 cursor-pointer"
                  >
                    <Languages className="w-3.5 h-3.5 text-[#8ab4f8]" />
                    <span className="font-medium">{activeLangShort}</span>
                  </button>
                  <button
                    onClick={() => setShowLangMenu((s) => !s)}
                    title="切換目標語言或 AI 深度視覺精譯"
                    className="pr-2 pl-0.5 py-1 text-slate-300 hover:text-white cursor-pointer"
                  >
                    <ChevronDown className="w-3 h-3" />
                  </button>
                </div>

                {showLangMenu && (
                  <div
                    className={`absolute left-0 ${
                      dockPlacement.placedBelow ? "bottom-full mb-2" : "top-full mt-2"
                    } w-52 rounded-2xl c2g-glass-card c2g-pop-in p-1.5 z-50 space-y-0.5`}
                  >
                    {TARGET_LANGS.map((l) => (
                      <button
                        key={l.id}
                        onClick={() => {
                          setTargetLang(l.id);
                          handleRunAr("translate", l.id, false);
                        }}
                        className={`w-full flex items-center justify-between px-2.5 py-1.5 rounded-xl text-left text-xs cursor-pointer ${
                          targetLang === l.id
                            ? "bg-[#4285f4]/25 text-[#a8c7fa] font-medium"
                            : "text-slate-200 hover:bg-white/[0.08]"
                        }`}
                      >
                        <span>{l.shortLabel}</span>
                        {targetLang === l.id && <Check className="w-3.5 h-3.5" />}
                      </button>
                    ))}
                    <div className="pt-1 mt-1 border-t border-white/[0.08]">
                      <button
                        onClick={() => handleRunAr("translate", targetLang, true)}
                        className="w-full flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl text-left text-[11px] text-purple-200 hover:bg-purple-500/20 cursor-pointer"
                      >
                        <Sparkles className="w-3 h-3 text-purple-300" />
                        <span>AI 深度視覺精譯（日文／論文）</span>
                      </button>
                    </div>
                  </div>
                )}
              </div>

              {/* Peek Original Toggle when AR Translation is Active */}
              {arMode === "translate" && arBlocks.length > 0 && (
                <button
                  onClick={() => setShowOriginalPeek((p) => !p)}
                  title={showOriginalPeek ? "恢復顯示翻譯覆蓋" : "暫時對照原圖"}
                  className={`p-1.5 rounded-full transition-colors cursor-pointer ${
                    showOriginalPeek
                      ? "bg-amber-500/25 text-amber-200"
                      : "text-slate-300 hover:bg-white/10"
                  }`}
                >
                  {showOriginalPeek ? (
                    <EyeOff className="w-3.5 h-3.5" />
                  ) : (
                    <Eye className="w-3.5 h-3.5" />
                  )}
                </button>
              )}

              {/* Fast Formula -> LaTeX / KaTeX */}
              <button
                onClick={handleRunExplain}
                title="辨識數學公式並自動複製 LaTeX / KaTeX 語法"
                className={`flex items-center gap-1 px-2.5 py-1 rounded-full transition-colors cursor-pointer ${
                  explainResult
                    ? "bg-purple-500/32 text-purple-100 ring-1 ring-purple-400/45"
                    : "text-slate-200 hover:bg-purple-500/20 hover:text-purple-200"
                }`}
              >
                <Sigma className="w-3.5 h-3.5 text-purple-300" />
                <span>公式</span>
              </button>

              {arModelLabel && arMode === "translate" && (
                <span className="px-2 py-0.5 rounded-full bg-white/[0.06] text-[10px] text-slate-400 hidden sm:inline">
                  {arModelLabel}
                </span>
              )}

              <div className="w-px h-4 bg-white/12 mx-0.5" />

              {/* Non-Destructive Smart Copy */}
              <button
                onClick={handleSmartCopy}
                title={
                  arMode === "translate"
                    ? "複製全部譯文 (Ctrl+C)"
                    : explainResult
                    ? "複製純 LaTeX (Ctrl+C)"
                    : "複製無損原圖至剪貼簿 (Ctrl+C)"
                }
                className="p-1.5 rounded-full text-slate-200 hover:bg-white/12 transition-colors cursor-pointer"
              >
                {copyCheckFlash ? (
                  <Check className="w-4 h-4 text-emerald-400" />
                ) : (
                  <Copy className="w-4 h-4" />
                )}
              </button>

              {/* Non-Destructive Save PNG */}
              <button
                onClick={handleSaveImageInPlace}
                title="儲存無損原圖至 圖片\CircleToGemini (Ctrl+S)"
                className="p-1.5 rounded-full text-slate-200 hover:bg-white/12 transition-colors cursor-pointer"
              >
                <Download className="w-4 h-4" />
              </button>

              {/* Reselect */}
              <button
                onClick={() => resetOverlayState(false)}
                title="清除選區重新圈選（也可直接在暗處拖曳重畫）"
                className="p-1.5 rounded-full text-slate-400 hover:text-white hover:bg-white/12 transition-colors cursor-pointer"
              >
                <RotateCcw className="w-3.5 h-3.5" />
              </button>

              {/* Close */}
              <button
                onClick={handleCancel}
                title="關閉浮層 (Esc)"
                className="p-1.5 rounded-full text-slate-400 hover:text-white hover:bg-rose-500/25 transition-colors cursor-pointer"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            </>
          )}
        </div>
      )}

      {/* ========================================================================
          SINGLE CONTEXTUAL SIDE COMPANION CARD (`Ask Gemini` <-> `Σ LaTeX`)
          Dynamically adapts to selection content (Product / Calendar / Map / Formula / Code)
         ======================================================================== */}
      {selection && payload?.mode !== "append" && arMode !== "ocr" && !explainResult && (
        <div
          onMouseDown={(e) => e.stopPropagation()}
          style={getSideCardStyle(368, 336)}
          className="fixed z-40 rounded-2xl c2g-glass-card backdrop-blur-2xl c2g-pop-in overflow-hidden"
        >
          {/* Card Header with Dynamic Category Badge */}
          <div className="flex items-center justify-between gap-2 px-3.5 py-2 border-b border-white/[0.07] bg-white/[0.02] text-[11px] text-slate-400">
            <div className="flex items-center gap-1.5 min-w-0">
              <Sparkles className="w-3.5 h-3.5 text-[#8ab4f8] shrink-0" />
              <span className="font-semibold text-slate-100 shrink-0">Ask Gemini</span>
              {contextInfo && (
                <span
                  className={`px-2 py-0.5 rounded-full border text-[10px] font-medium truncate ${getCategoryChipClass(
                    contextInfo.categoryId
                  )}`}
                >
                  {contextInfo.categoryLabel}
                </span>
              )}
              <span className="text-[10px] font-mono text-slate-500 shrink-0">
                {physW}×{physH}
              </span>
            </div>
            <button
              onClick={handleCancel}
              title="關閉 (Esc)"
              className="p-1 rounded-lg text-slate-400 hover:text-white hover:bg-white/10 cursor-pointer shrink-0"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          </div>

          <div className="p-3 space-y-2.5">
            {/* Highlighted Entity Preview (Date / Price / Address / Conversion / URL) */}
            {contextInfo?.entityPreview && (
              <div className="px-2.5 py-1.5 rounded-xl bg-white/[0.035] border border-white/[0.07] text-[11px] text-sky-200 truncate">
                {contextInfo.entityPreview}
              </div>
            )}

            {/* Context-Aware Tailored Action Suggestions */}
            {contextLoading ? (
              <div className="flex items-center gap-1.5">
                <div className="h-6 w-24 rounded-full c2g-chip-shimmer" />
                <div className="h-6 w-28 rounded-full c2g-chip-shimmer" />
              </div>
            ) : (
              contextInfo &&
              contextInfo.suggestions.length > 0 && (
                <div className="flex flex-wrap gap-1.5">
                  {contextInfo.suggestions.map((s, idx) => (
                    <button
                      key={s.id}
                      disabled={committing}
                      onClick={() => handleExecuteSuggestion(s)}
                      title={s.subtitle || s.label}
                      className={`flex items-center gap-1.5 px-2.5 py-1 rounded-full border text-[11px] font-medium transition-all cursor-pointer disabled:opacity-50 ${getAccentBadgeClass(
                        s.accent,
                        idx === 0
                      )}`}
                    >
                      {renderSuggestionIcon(s.icon)}
                      <span className="truncate max-w-[200px]">{s.label}</span>
                    </button>
                  ))}
                </div>
              )
            )}

            {/* Thumbnail + Input + Direct Send */}
            <div className="flex items-center gap-2 pt-0.5">
              {thumbDataUrl && (
                <img
                  src={thumbDataUrl}
                  alt="crop-preview"
                  className="h-9 w-auto max-w-[68px] rounded-lg border border-white/15 object-cover bg-black/50 shrink-0"
                />
              )}
              <input
                ref={promptInputRef}
                type="text"
                autoFocus
                value={customPrompt}
                onChange={(e) => setCustomPrompt(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    if (e.shiftKey) {
                      handleCommit("web_gemini");
                    } else {
                      handleCommit("ask");
                    }
                  }
                }}
                placeholder="問任何問題，或自訂指令..."
                className="flex-1 min-w-0 bg-white/[0.03] border border-white/[0.08] focus:border-[#60a5fa]/65 rounded-xl px-2.5 py-1.5 text-[12.5px] text-slate-100 placeholder-slate-400 focus:outline-none transition-colors"
              />
              <button
                disabled={committing}
                onClick={() => handleCommit("ask")}
                title="送往主對話面板詢問 (Enter)"
                className="w-8 h-8 rounded-full c2g-aurora-btn text-white flex items-center justify-center cursor-pointer transition-all disabled:opacity-50 shrink-0"
              >
                {committing ? (
                  <Loader2 className="w-4 h-4 animate-spin" />
                ) : (
                  <ArrowUp className="w-4 h-4" />
                )}
              </button>
            </div>

            {/* Subtle Footer Hint (actions stay uncluttered on bottom Dock) */}
            <div className="flex items-center justify-between text-[10px] text-slate-500 px-0.5">
              <span>Enter 送主對話 · Shift+Enter 開小視窗</span>
              <span className="font-mono">Ctrl+C 複製</span>
            </div>
          </div>
        </div>
      )}

      {/* LaTeX / KaTeX Formula Extractor Card (Same Side Slot!) */}
      {selection && explainResult && (() => {
        const previewLatex = stripLatexFences(explainResult.text);
        return (
          <div
            onMouseDown={(e) => e.stopPropagation()}
            style={getSideCardStyle(420, Math.floor(window.innerHeight * 0.62))}
            className="fixed z-50 flex flex-col rounded-2xl c2g-glass-card c2g-pop-in backdrop-blur-2xl overflow-hidden"
          >
            <div className="flex items-center justify-between gap-2 px-3 py-2.5 border-b border-white/[0.08] bg-white/[0.025] shrink-0">
              <div className="flex items-center gap-1.5 min-w-0">
                <button
                  onClick={() => setExplainResult(null)}
                  title="返回提問卡片"
                  className="p-1 rounded-lg text-slate-400 hover:text-white hover:bg-white/10 cursor-pointer"
                >
                  <ArrowLeft className="w-3.5 h-3.5" />
                </button>
                <Sigma
                  className={`w-4 h-4 text-purple-300 shrink-0 ${
                    explainResult.streaming ? "animate-pulse" : ""
                  }`}
                />
                <span className="text-xs font-semibold text-slate-100 truncate">
                  LaTeX / KaTeX 公式擷取
                </span>
                {!explainResult.streaming && previewLatex && (
                  <span className="px-2 py-0.5 rounded-full bg-emerald-500/18 border border-emerald-400/35 text-emerald-300 text-[10px] shrink-0">
                    ✓ 已複製
                  </span>
                )}
              </div>
              <div className="flex items-center gap-1.5 shrink-0">
                {explainResult.modelLabel && (
                  <span className="px-2 py-0.5 rounded-full bg-purple-500/18 border border-purple-400/30 text-[10px] text-purple-200">
                    {explainResult.modelLabel}
                  </span>
                )}
                <button
                  onClick={() => setExplainResult(null)}
                  className="p-1 rounded-lg text-slate-400 hover:text-white hover:bg-white/10 cursor-pointer"
                >
                  <X className="w-3.5 h-3.5" />
                </button>
              </div>
            </div>

            <div className="flex-1 overflow-y-auto p-3.5 space-y-3 select-text">
              {explainResult.error ? (
                <div className="text-rose-300 text-xs">{explainResult.error}</div>
              ) : explainResult.text ? (
                <>
                  {/* Live KaTeX Visual Preview */}
                  <div className="p-3 rounded-xl bg-white/[0.04] border border-white/[0.08] overflow-x-auto text-center">
                    <MarkdownView content={`$$\n${previewLatex}\n$$`} />
                  </div>

                  {/* Editable Raw LaTeX Source — preserves spaces & newlines freely! */}
                  <textarea
                    value={explainResult.text}
                    onChange={(e) =>
                      setExplainResult((prev) =>
                        prev ? { ...prev, text: e.target.value } : prev
                      )
                    }
                    rows={3}
                    spellCheck={false}
                    className="w-full bg-black/45 border border-white/10 rounded-xl p-2.5 font-mono text-[12px] text-sky-200 leading-relaxed focus:outline-none focus:border-purple-400/70 resize-none"
                  />
                </>
              ) : (
                <div className="flex items-center gap-2 py-6 justify-center text-xs text-purple-200">
                  <Loader2 className="w-4 h-4 animate-spin" />
                  <span>{explainResult.statusHint || "辨識公式中..."}</span>
                </div>
              )}
            </div>

            <div className="flex items-center justify-between gap-1.5 px-3 py-2 border-t border-white/[0.08] bg-white/[0.02] text-[11px] shrink-0">
              <div className="flex items-center gap-1">
                <button
                  disabled={!previewLatex}
                  onClick={async () => {
                    await invoke("copy_text", { text: previewLatex });
                    flashCopied("✓ 已複製純 LaTeX");
                  }}
                  className="flex items-center gap-1 px-2.5 py-1 rounded-lg c2g-aurora-btn text-white font-medium cursor-pointer disabled:opacity-40"
                >
                  <Copy className="w-3 h-3" />
                  <span>純 LaTeX</span>
                </button>
                <button
                  disabled={!previewLatex}
                  onClick={async () => {
                    await invoke("copy_text", { text: `$${previewLatex}$` });
                    flashCopied("✓ 已複製行內 $...$");
                  }}
                  className="px-2 py-1 rounded-lg bg-white/[0.06] hover:bg-white/[0.12] text-slate-200 font-mono cursor-pointer disabled:opacity-40"
                >
                  $...$
                </button>
                <button
                  disabled={!previewLatex}
                  onClick={async () => {
                    await invoke("copy_text", { text: `$$\n${previewLatex}\n$$` });
                    flashCopied("✓ 已複製區塊 $$...$$");
                  }}
                  className="px-2 py-1 rounded-lg bg-white/[0.06] hover:bg-white/[0.12] text-slate-200 font-mono cursor-pointer disabled:opacity-40"
                >
                  $$...$$
                </button>
              </div>
              <button
                disabled={!previewLatex}
                onClick={handleEscalateExplain}
                title="把這條公式轉進主對話面板進行推導或問答"
                className="flex items-center gap-1 px-2 py-1 rounded-lg bg-white/[0.05] hover:bg-[#4285f4]/25 text-[#a8c7fa] cursor-pointer disabled:opacity-40"
              >
                <span>去對話推導</span>
                <ArrowUpRight className="w-3 h-3" />
              </button>
            </div>
          </div>
        );
      })()}

      {/* Unified Floating Toast inside Overlay */}
      {copiedToast && (
        <div className="fixed top-4 right-5 z-50 px-3.5 py-1.5 rounded-full c2g-glass-card c2g-pop-in text-emerald-300 text-xs pointer-events-none shadow-2xl">
          {copiedToast}
        </div>
      )}
    </div>
  );
}
