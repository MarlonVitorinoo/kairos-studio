import type { ReactNode } from "react";

/** Tipos alinhados ao contrato do backend (`src-tauri/src/scene.rs`). */
export type SceneKind =
  | "screen"
  | "window"
  | "camera"
  | "image"
  | "color"
  | "media"
  | "browser"
  | "text"
  | "scene"
  | "slideshow";

export type SourceMenuId =
  | SceneKind
  | "text"
  | "media"
  | "game"
  | "scene"
  | "slides"
  | "appAudio";

export interface VideoFilter {
  kind: string;
  enabled: boolean;
  width: number;
  height: number;
  x: number;
  y: number;
  color: string;
  similarity: number;
  blend: number;
  brightness: number;
  contrast: number;
  saturation: number;
  gamma: number;
}

export interface Layer {
  id: string;
  kind: string;
  name: string;
  visible: boolean;
  x: number;
  y: number;
  width: number;
  height: number;
  monitorIndex: number;
  windowHwnd: number;
  deviceId: string;
  sceneId: string;
  path: string;
  url: string;
  color: string;
  fit: string;
  opacity: number;
  drawMouse: boolean;
  text: string;
  fontSize: number;
  /** Segundos por imagem na apresentação de slides. */
  slideSecs: number;
  /** Filtros de vídeo da fonte, aplicados na ordem do vetor. */
  videoFilters: VideoFilter[];
}

export interface Scene {
  id: string;
  name: string;
  layers: Layer[];
}

export const KIND_SHORT: Record<SceneKind, string> = {
  screen: "Monitor",
  window: "Janela",
  camera: "Câmera",
  image: "Imagem",
  color: "Cor",
  media: "Mídia",
  browser: "Navegador",
  text: "Texto",
  scene: "Cena",
  slideshow: "Slides",
};

export const SOURCE_MENU: Array<{ id: SourceMenuId; label: string; enabled: boolean }> = [
  { id: "screen", label: "Captura de monitor", enabled: true },
  { id: "window", label: "Captura de janela", enabled: true },
  { id: "camera", label: "Dispositivo de captura de vídeo", enabled: true },
  { id: "image", label: "Imagem", enabled: true },
  { id: "color", label: "Cor", enabled: true },
  { id: "text", label: "Texto", enabled: true },
  { id: "media", label: "Mídia", enabled: true },
  { id: "browser", label: "Navegador", enabled: true },
  { id: "game", label: "Captura de jogo", enabled: true },
  { id: "scene", label: "Cena", enabled: true },
  { id: "slides", label: "Apresentação de slides", enabled: true },
  { id: "appAudio", label: "Captura de áudio de aplicativo", enabled: false },
];

/** Ids estáveis; cai para um gerador simples se `crypto.randomUUID` não existir. */
export function uid(prefix: string): string {
  const random =
    typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
      ? crypto.randomUUID()
      : `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
  return `${prefix}-${random}`;
}

export function uniqueName(existing: string[], base: string): string {
  const taken = new Set(existing);
  if (!taken.has(base)) return base;
  let n = 2;
  while (taken.has(`${base} ${n}`)) n += 1;
  return `${base} ${n}`;
}

const KIND_NAME: Record<SceneKind, string> = {
  screen: "Monitor",
  window: "Janela",
  camera: "Câmera",
  image: "Imagem",
  color: "Cor",
  media: "Mídia",
  browser: "Navegador",
  text: "Texto",
  scene: "Cena",
  slideshow: "Apresentação de slides",
};

/** `screen`, `window`, `color`, `media` e `browser` podem servir de base para a cena. */
export function isBaseKind(kind: string): boolean {
  return (
    kind === "screen" ||
    kind === "window" ||
    kind === "color" ||
    kind === "media" ||
    kind === "browser"
  );
}

export function createLayer(
  kind: SceneKind,
  existing: Layer[],
  firstWindowHwnd?: number,
): Layer {
  return {
    id: uid("layer"),
    kind,
    name: uniqueName(existing.map((l) => l.name), KIND_NAME[kind]),
    visible: true,
    x: kind === "text" ? 40 : 0,
    y: kind === "text" ? 120 : 0,
    width: 0,
    height: 0,
    monitorIndex: 0,
    windowHwnd: kind === "window" ? (firstWindowHwnd ?? 0) : 0,
    deviceId: "",
    sceneId: "",
    path: "",
    url: "",
    color: kind === "text" ? "#FFFFFF" : "#0B0D10",
    fit: "fit",
    opacity: 1,
    drawMouse: true,
    text: kind === "text" ? "Texto" : "",
    fontSize: 42,
    slideSecs: 5,
    videoFilters: [],
  };
}

export function createScene(existing: Scene[]): Scene {
  return {
    id: uid("scene"),
    name: uniqueName(existing.map((s) => s.name), `Cena ${existing.length + 1}`),
    layers: [],
  };
}

/* ------------------------------------------------------------------ */
/* Ícones em SVG inline (sem emoji), todos herdam `currentColor`.     */
/* ------------------------------------------------------------------ */

function Glyph({ children, size = 15 }: { children: ReactNode; size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.7}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      {children}
    </svg>
  );
}

export function IconMonitor({ size }: { size?: number }) {
  return (
    <Glyph size={size}>
      <rect x="2.5" y="3.5" width="19" height="13" rx="2" />
      <path d="M8 20h8M12 16.5V20" />
    </Glyph>
  );
}

export function IconWindow({ size }: { size?: number }) {
  return (
    <Glyph size={size}>
      <rect x="3" y="4" width="18" height="16" rx="2" />
      <path d="M3 8.5h18M6 6.3h.01M8.5 6.3h.01" />
    </Glyph>
  );
}

export function IconCamera({ size }: { size?: number }) {
  return (
    <Glyph size={size}>
      <rect x="2.5" y="6.5" width="13" height="11" rx="2" />
      <path d="m15.5 10.5 6-3.2v9.4l-6-3.2" />
    </Glyph>
  );
}

export function IconImage({ size }: { size?: number }) {
  return (
    <Glyph size={size}>
      <rect x="3" y="3" width="18" height="18" rx="2" />
      <circle cx="8.5" cy="8.5" r="1.5" />
      <path d="m21 15.5-4.8-4.8L5 21" />
    </Glyph>
  );
}

export function IconColor({ size }: { size?: number }) {
  return (
    <Glyph size={size}>
      <path d="M12 3s6 6.1 6 10a6 6 0 0 1-12 0c0-3.9 6-10 6-10Z" />
    </Glyph>
  );
}

export function IconText({ size }: { size?: number }) {
  return (
    <Glyph size={size}>
      <path d="M4 6h16M12 6v12M9 18h6" />
    </Glyph>
  );
}

export function IconMedia({ size }: { size?: number }) {
  return (
    <Glyph size={size}>
      <rect x="3" y="4" width="18" height="16" rx="2" />
      <path d="m10 9 5 3-5 3z" />
    </Glyph>
  );
}

export function IconBrowser({ size }: { size?: number }) {
  return (
    <Glyph size={size}>
      <circle cx="12" cy="12" r="9" />
      <path d="M3.5 12h17M12 3c2.6 2.5 4 5.6 4 9s-1.4 6.5-4 9c-2.6-2.5-4-5.6-4-9s1.4-6.5 4-9Z" />
    </Glyph>
  );
}

export function IconGame({ size }: { size?: number }) {
  return (
    <Glyph size={size}>
      <rect x="2.5" y="7" width="19" height="10.5" rx="4" />
      <path d="M7 10.5v3M5.5 12h3M16.5 11.2h.01M18.5 13.2h.01" />
    </Glyph>
  );
}

export function IconScene({ size }: { size?: number }) {
  return (
    <Glyph size={size}>
      <rect x="3" y="7" width="14" height="12" rx="2" />
      <path d="M7 7V5a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-2" />
    </Glyph>
  );
}

export function IconSlides({ size }: { size?: number }) {
  return (
    <Glyph size={size}>
      <rect x="2.5" y="3.5" width="19" height="13" rx="2" />
      <path d="M12 16.5V21M8 21h8" />
    </Glyph>
  );
}

export function IconAppAudio({ size }: { size?: number }) {
  return (
    <Glyph size={size}>
      <path d="M11 5 6.5 9H3v6h3.5L11 19V5Z" />
      <path d="M15 9.2a4 4 0 0 1 0 5.6M17.6 6.6a7.6 7.6 0 0 1 0 10.8" />
    </Glyph>
  );
}

export function KindIcon({ id, size }: { id: string; size?: number }) {
  switch (id) {
    case "screen":
      return <IconMonitor size={size} />;
    case "window":
      return <IconWindow size={size} />;
    case "camera":
      return <IconCamera size={size} />;
    case "image":
      return <IconImage size={size} />;
    case "color":
      return <IconColor size={size} />;
    case "text":
      return <IconText size={size} />;
    case "media":
      return <IconMedia size={size} />;
    case "browser":
      return <IconBrowser size={size} />;
    case "game":
      return <IconGame size={size} />;
    case "scene":
      return <IconScene size={size} />;
    case "slides":
    case "slideshow":
      return <IconSlides size={size} />;
    case "appAudio":
      return <IconAppAudio size={size} />;
    default:
      return <IconScene size={size} />;
  }
}

export function EyeIcon({ size = 14 }: { size?: number }) {
  return (
    <Glyph size={size}>
      <path d="M2.5 12S6 6.2 12 6.2 21.5 12 21.5 12 18 17.8 12 17.8 2.5 12 2.5 12Z" />
      <circle cx="12" cy="12" r="2.6" />
    </Glyph>
  );
}

export function EyeOffIcon({ size = 14 }: { size?: number }) {
  return (
    <Glyph size={size}>
      <path d="M3 3l18 18" />
      <path d="M10.6 6.4A9.7 9.7 0 0 1 12 6.2c6 0 9.5 5.8 9.5 5.8a17.3 17.3 0 0 1-3 3.5M6.3 7.4A17.5 17.5 0 0 0 2.5 12S6 17.8 12 17.8a9.6 9.6 0 0 0 3-.5" />
      <path d="M9.9 9.9a2.6 2.6 0 0 0 3.6 3.6" />
    </Glyph>
  );
}

export function PlusIcon({ size = 15 }: { size?: number }) {
  return (
    <Glyph size={size}>
      <path d="M12 5v14M5 12h14" />
    </Glyph>
  );
}

export function MinusIcon({ size = 15 }: { size?: number }) {
  return (
    <Glyph size={size}>
      <path d="M5 12h14" />
    </Glyph>
  );
}

export function UpIcon({ size = 15 }: { size?: number }) {
  return (
    <Glyph size={size}>
      <path d="m6 15 6-6 6 6" />
    </Glyph>
  );
}

export function DownIcon({ size = 15 }: { size?: number }) {
  return (
    <Glyph size={size}>
      <path d="m6 9 6 6 6-6" />
    </Glyph>
  );
}

export function CopyIcon({ size = 15 }: { size?: number }) {
  return (
    <Glyph size={size}>
      <rect x="9" y="9" width="11" height="11" rx="2" />
      <path d="M5 15V5a2 2 0 0 1 2-2h10" />
    </Glyph>
  );
}

export function TrashIcon({ size = 15 }: { size?: number }) {
  return (
    <Glyph size={size}>
      <path d="M4 7h16M9.5 7V5.2A1.2 1.2 0 0 1 10.7 4h2.6a1.2 1.2 0 0 1 1.2 1.2V7M6 7l1 13h10l1-13" />
    </Glyph>
  );
}

export function GearIcon({ size = 15 }: { size?: number }) {
  return (
    <Glyph size={size}>
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 15a1.7 1.7 0 0 0 .34 1.87l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.7 1.7 0 0 0-1.87-.34 1.7 1.7 0 0 0-1.03 1.56V21a2 2 0 1 1-4 0v-.09A1.7 1.7 0 0 0 8.9 19.3a1.7 1.7 0 0 0-1.87.34l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06A1.7 1.7 0 0 0 4.7 15a1.7 1.7 0 0 0-1.56-1.03H3a2 2 0 1 1 0-4h.09A1.7 1.7 0 0 0 4.7 8.9a1.7 1.7 0 0 0-.34-1.87l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.7 1.7 0 0 0 9 4.7h.09A1.7 1.7 0 0 0 10.1 3.14V3a2 2 0 1 1 4 0v.09a1.7 1.7 0 0 0 1.03 1.56 1.7 1.7 0 0 0 1.87-.34l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06A1.7 1.7 0 0 0 19.3 9v.09a1.7 1.7 0 0 0 1.56 1.03H21a2 2 0 1 1 0 4h-.09A1.7 1.7 0 0 0 19.4 15Z" />
    </Glyph>
  );
}

export function RecordIcon({ size = 14 }: { size?: number }) {
  return (
    <Glyph size={size}>
      <circle cx="12" cy="12" r="5.5" fill="currentColor" stroke="none" />
      <circle cx="12" cy="12" r="9" />
    </Glyph>
  );
}

export function CloseIcon({ size = 15 }: { size?: number }) {
  return (
    <Glyph size={size}>
      <path d="M6 6l12 12M18 6 6 18" />
    </Glyph>
  );
}
