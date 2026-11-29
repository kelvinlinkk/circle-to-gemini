export interface WindowRectNorm {
  title: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface CapturePayload {
  previewDataUrl: string;
  monWidth: number;
  monHeight: number;
  windows: WindowRectNorm[];
  mode: "new" | "append";
}

export interface AppSettings {
  apiKey: string;
  model: string;
  agyModel: string;
  hotkey: string;
  defaultMode: "agy" | "api" | "web";
  enableSearchGrounding: boolean;
  systemPrompt: string;
  alwaysOnTop: boolean;
}

export interface AgyModelInfo {
  id: string;
  label: string;
}

export interface GroundingSource {
  title: string;
  uri: string;
}

export interface ChatMessage {
  id: string;
  role: "user" | "model";
  text: string;
  images: string[];
  sources: GroundingSource[];
  timestamp: number;
}

export interface Conversation {
  id: string;
  title: string;
  updatedAt: number;
  agyConversationId?: string | null;
  messages: ChatMessage[];
}

export interface CaptureActionEvent {
  imageDataUrl: string;
  action: "ask" | "translate" | "explain" | "ocr";
  prompt: string;
  forceEngine?: "agy" | "api";
}

export interface AppendScreenshotEvent {
  imageDataUrl: string;
}

export interface GeminiChunkEvent {
  streamId: string;
  delta: string;
  sources: GroundingSource[];
  agyConversationId?: string | null;
  statusHint?: string | null;
}

export interface GeminiDoneEvent {
  streamId: string;
  fullText: string;
  sources: GroundingSource[];
  agyConversationId?: string | null;
}

export interface GeminiErrorEvent {
  streamId: string;
  error: string;
}
