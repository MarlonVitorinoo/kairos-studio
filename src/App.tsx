import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type {
  CSSProperties,
  KeyboardEvent as ReactKeyboardEvent,
  MouseEvent as ReactMouseEvent,
  ReactNode,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import kairosSymbol from "./assets/kairos-symbol.png";
import type {
  AppConfig as BaseConfig,
  AudioDevices,
  AudioFilter,
  EncoderInfo,
  EngineStatus,
  EnvInfo,
  Levels,
  LogLine,
  Sources,
  StreamStats,
} from "./types";
import {
  CloseIcon,
  CopyIcon,
  DownIcon,
  EyeIcon,
  EyeOffIcon,
  GearIcon,
  IconAppAudio,
  IconBrowser,
  IconColor,
  IconMonitor,
  IconSlides,
  IconText,
  KIND_SHORT,
  KindIcon,
  PlusIcon,
  RecordIcon,
  SOURCE_MENU,
  TrashIcon,
  UpIcon,
  createLayer,
  createScene,
  isBaseKind,
  uid,
  uniqueName,
} from "./scenes";
import type { Layer, Scene, SceneKind, SourceMenuId, VideoFilter } from "./scenes";
import { ContextMenu } from "./contextmenu";
import type { ContextMenuItem } from "./contextmenu";
import { ChatDock } from "./chat";

/**
 * `types.ts` continua sendo a base; as cenas vêm do contrato do backend
 * (src-tauri/src/types.rs + scene.rs) e são acrescentadas aqui.
 */
type AppConfig = BaseConfig & {
  scenes: Scene[];
  activeSceneId: string;
};

const PREVIEW_URL = "http://127.0.0.1:47810/frame";
const RESTREAM_RTMP = "rtmp://live.restream.io/live";

/**
 * Só aceita o embed oficial do chat: https, host e caminho exatos e token na
 * query. A URL é usada como o usuário colou; o token nunca é reescrito.
 */
function isRestreamChatUrl(value: string): boolean {
  try {
    const url = new URL(value.trim());
    return (
      url.protocol === "https:" &&
      url.host === "chat.restream.io" &&
      url.pathname === "/embed" &&
      (url.searchParams.get("token") ?? "").trim() !== ""
    );
  } catch {
    return false;
  }
}

/** A fonte Navegador aceita apenas endereços http(s). */
function isHttpUrl(value: string): boolean {
  try {
    const url = new URL(value.trim());
    return url.protocol === "http:" || url.protocol === "https:";
  } catch {
    return false;
  }
}

interface RestreamChannel {
  id: number;
  platformId: number;
  platform: string;
  displayName: string;
  channelUrl: string;
}

const EMPTY_STATUS: EngineStatus = {
  phase: "idle",
  message: "Pronto para começar",
  stats: null,
  attempt: 0,
};

const EMPTY_LAYERS: Layer[] = [];
const EMPTY_SCENES: Scene[] = [];

type SettingsTab =
  | "geral"
  | "aparencia"
  | "transmissao"
  | "saida"
  | "audio"
  | "video"
  | "atalhos"
  | "acessibilidade"
  | "avancado";

const ACCENTS: Record<string, string> = {
  verde: "2 241 128",
  rosa: "244 114 182",
  ambar: "245 185 66",
};

const ACCENT_LABELS: Record<string, string> = {
  verde: "verde",
  rosa: "rosa",
  ambar: "âmbar",
};

const SETTINGS_TABS: Array<{ id: SettingsTab; label: string; icon: ReactNode }> = [
  { id: "geral", label: "Geral", icon: <IconSlides /> },
  { id: "aparencia", label: "Aparência", icon: <IconColor /> },
  { id: "transmissao", label: "Transmissão", icon: <IconBrowser /> },
  { id: "saida", label: "Saída", icon: <RecordIcon /> },
  { id: "audio", label: "Áudio", icon: <IconAppAudio /> },
  { id: "video", label: "Vídeo", icon: <IconMonitor /> },
  { id: "atalhos", label: "Teclas de atalho", icon: <IconText /> },
  { id: "acessibilidade", label: "Acessibilidade", icon: <EyeIcon /> },
  { id: "avancado", label: "Avançado", icon: <GearIcon /> },
];

const HOTKEY_ROWS: Array<[string, string]> = [
  ["iniciar", "Iniciar / parar transmissão"],
  ["parar", "Parar transmissão"],
  ["mudoMic", "Silenciar microfone"],
  ["mudoDesktop", "Silenciar som do computador"],
  ["cena1", "Ir para a cena 1"],
  ["cena2", "Ir para a cena 2"],
  ["cena3", "Ir para a cena 3"],
  ["cena4", "Ir para a cena 4"],
  ["cena5", "Ir para a cena 5"],
];

const MODIFIER_KEYS = ["Control", "Shift", "Alt", "Meta"];

/** Nome canônico da tecla, espelhando hotkeys.rs. */
function keyName(k: string): string {
  if (k === " " || k === "Espaço") return "Space";
  if (k === "Escape") return "Esc";
  if (k === "ArrowUp") return "Up";
  if (k === "ArrowDown") return "Down";
  if (k === "ArrowLeft") return "Left";
  if (k === "ArrowRight") return "Right";
  return k.length === 1 ? k.toUpperCase() : k;
}

/** Combo canônico Ctrl+Alt+Shift+Win+Tecla (mesmo formato do Rust). */
function combo(e: KeyboardEvent): string | null {
  // Shift+1 chega como "!": o code do dígito mantém o VK que o Windows registra.
  const key = e.code.startsWith("Digit") ? e.code.slice(-1) : keyName(e.key);
  if (MODIFIER_KEYS.includes(key)) return null;
  const parts: string[] = [];
  if (e.ctrlKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (e.metaKey) parts.push("Win");
  parts.push(key);
  return parts.join("+");
}

/** Normaliza valores antigos (só a tecla) para o formato canônico. */
function canonicalCombo(value: string): string {
  return value
    .split("+")
    .map((part) => keyName(part.trim()))
    .join("+");
}

function fmtTime(total: number): string {
  const s = Math.max(0, Math.floor(total));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  return [h, m, sec].map((n) => String(n).padStart(2, "0")).join(":");
}

function fmtBytes(bytes: number): string {
  if (!bytes) return "0 MB";
  const mb = bytes / (1024 * 1024);
  if (mb < 1024) return `${mb.toFixed(mb < 10 ? 1 : 0)} MB`;
  return `${(mb / 1024).toFixed(2)} GB`;
}

function levelPercent(dbValue: number): number {
  if (dbValue <= -60) return 0;
  if (dbValue >= 0) return 100;
  return Math.round(((dbValue + 60) / 60) * 100);
}

function toDb(linear: number): number {
  if (!Number.isFinite(linear) || linear <= 0.0001) return -60;
  return Math.max(-60, 20 * Math.log10(linear));
}

const FILTER_KINDS = [
  { id: "ganho", label: "Ganho" },
  { id: "polaridade", label: "Inverter polaridade" },
  { id: "expansor", label: "Expansor" },
  { id: "compressor", label: "Compressor" },
  { id: "limitador", label: "Limitador" },
  { id: "equalizador", label: "Equalizador de 3 bandas" },
  { id: "passa_alta", label: "Passa-alta" },
] as const;

// Espelho exato de `AudioFilter::of_kind` (src-tauri/src/audio_filters.rs).
function novoFiltro(kind: string): AudioFilter {
  return {
    kind,
    enabled: true,
    gainDb: 0,
    thresholdDb: kind === "expansor" ? -40 : kind === "limitador" ? -6 : -18,
    ratio: kind === "expansor" ? 2 : 4,
    attackMs: kind === "expansor" ? 10 : 6,
    releaseMs: kind === "expansor" ? 50 : 60,
    kneeDb: 6,
    lowDb: 0,
    midDb: 0,
    highDb: 0,
    cutoffHz: 80,
  };
}

function filtroLabel(kind: string): string {
  return FILTER_KINDS.find((k) => k.id === kind)?.label ?? "Filtro";
}

const FILTER_HELP: Record<string, string> = {
  ganho: "Ajusta o volume do canal sem tocar no resto da cadeia.",
  polaridade: "Inverte a fase do sinal para cancelar interferências.",
  expansor: "Abaixa o que está abaixo do limiar — bom para cortar ruído de fundo.",
  compressor: "Reduz picos altos. Deixe o limiar em −18 dB e a razão em 4:1 para voz.",
  limitador: "Segura os picos no teto. Use −6 dB para não estourar a saída.",
  equalizador: "Realça ou corta graves, médios e agudos.",
  passa_alta: "Corta o ruído grave. 80 Hz limpa vento e vibração sem afinar a voz.",
};

const VIDEO_FILTER_KINDS = [
  { id: "corte", label: "Corte" },
  { id: "chroma", label: "Chroma key" },
  { id: "cor", label: "Correção de cor" },
] as const;

// Espelho de `VideoFilter::default` (src-tauri/src/scene.rs).
function novoFiltroVideo(kind: string): VideoFilter {
  return {
    kind,
    enabled: true,
    width: 0,
    height: 0,
    x: 0,
    y: 0,
    color: "0x00FF00",
    similarity: 0.2,
    blend: 0.1,
    brightness: 0,
    contrast: 1,
    saturation: 1,
    gamma: 1,
  };
}

function filtroVideoLabel(kind: string): string {
  return VIDEO_FILTER_KINDS.find((k) => k.id === kind)?.label ?? "Filtro";
}

/** `0xRRGGBB` -> `#RRGGBB` para o input de cor nativo. */
function hexDoFiltro(cor: string): string {
  const match = /^0x([0-9a-f]{6})$/i.exec(cor.trim());
  return match ? `#${match[1]}` : "#00FF00";
}

function FilterParam({
  label,
  value,
  min,
  max,
  step = 1,
  unit,
  onChange,
}: {
  label: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  unit: string;
  onChange: (v: number) => void;
}) {
  return (
    <label className="field-row">
      <span>{label}</span>
      <input
        type="range"
        min={min}
        max={max}
        step={step}
        value={value}
        aria-label={label}
        onChange={(e) => onChange(Number(e.target.value))}
      />
      <span className="gain">
        {Number.isInteger(value) ? value : Number(value.toFixed(2))}
        {unit}
      </span>
    </label>
  );
}

function mascararChave(chave: string): string {
  const limpa = chave.trim();
  if (limpa.length <= 8) return "••••••";
  return `${limpa.slice(0, 3)}••••••${limpa.slice(-4)}`;
}

function phaseLabel(status: EngineStatus): string {
  switch (status.phase) {
    case "live":
      return "Ao vivo";
    case "starting":
      return "Iniciando";
    case "reconnecting":
      return "Reconectando";
    case "stopping":
      return "Parando";
    case "error":
      return "Falhou";
    default:
      return "Parado";
  }
}

function sizeClass(cfg: AppConfig): "720" | "1080" {
  const short = Math.min(cfg.width, cfg.height);
  return short >= 1080 ? "1080" : "720";
}

function presetSize(
  layout: AppConfig["layout"],
  size: "720" | "1080",
): { width: number; height: number } {
  if (layout === "vertical") {
    return size === "1080" ? { width: 1080, height: 1920 } : { width: 720, height: 1280 };
  }
  return size === "1080" ? { width: 1920, height: 1080 } : { width: 1280, height: 720 };
}

function layerSubtitle(layer: Layer, sources: Sources, scenes: Scene[]): string {
  switch (layer.kind) {
    case "screen":
      return `Monitor ${layer.monitorIndex + 1}`;
    case "window": {
      const win = sources.windows.find((w) => w.hwnd === layer.windowHwnd);
      if (!win) return "Janela não selecionada";
      return win.process || win.title;
    }
    case "camera":
      return layer.deviceId || "Sem dispositivo";
    case "image":
    case "media":
      return layer.path ? layer.path.split(/[\\/]/).pop() || layer.path : "Sem arquivo";
    case "browser":
      return layer.url.trim() || "Sem URL";
    case "slideshow":
      return layer.path
        ? `${layer.path.split(/[\\/]/).filter(Boolean).pop() || layer.path} · ${layer.slideSecs}s`
        : "Sem pasta";
    case "color":
      return layer.color;
    case "text": {
      const text = layer.text.trim();
      if (!text) return "Texto vazio";
      return text.length > 32 ? `${text.slice(0, 32)}…` : text;
    }
    case "scene": {
      const alvo = scenes.find((s) => s.id === layer.sceneId);
      if (alvo) return alvo.name;
      return layer.sceneId ? "Cena removida" : "Escolha uma cena";
    }
    default:
      return layer.kind;
  }
}

function layerKindLabel(layer: Layer, scenes: Scene[]): string {
  if (layer.kind !== "scene") return KIND_SHORT[layer.kind as SceneKind] ?? layer.kind;
  const alvo = scenes.find((s) => s.id === layer.sceneId);
  if (alvo) return `Cena · ${alvo.name}`;
  return layer.sceneId ? "Cena removida" : "Cena";
}

/** Mantém `activeSceneId` válido e espelha a base da cena nos campos legados. */
function withSceneLink(cfg: AppConfig): AppConfig {
  const scenes = cfg.scenes ?? EMPTY_SCENES;
  const active = scenes.find((s) => s.id === cfg.activeSceneId) ?? scenes[0] ?? null;
  if (!active) {
    return { ...cfg, scenes, activeSceneId: "" };
  }
  const base = active.layers.find((l) => isBaseKind(l.kind)) ?? null;
  return {
    ...cfg,
    scenes,
    activeSceneId: active.id,
    sourceKind: base?.kind === "window" ? "window" : "monitor",
    monitorIndex: base?.kind === "screen" ? base.monitorIndex : cfg.monitorIndex,
    windowHwnd: base?.kind === "window" ? base.windowHwnd : cfg.windowHwnd,
    drawMouse: base?.kind === "screen" ? base.drawMouse : cfg.drawMouse,
  };
}

function Toggle({
  checked,
  onChange,
  label,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label: string;
}) {
  return (
    <button
      type="button"
      className={`toggle ${checked ? "on" : ""}`}
      role="switch"
      aria-checked={checked}
      aria-label={label}
      title={label}
      onClick={() => onChange(!checked)}
    >
      <span className="toggle-knob" />
    </button>
  );
}

function Panel({
  title,
  aside,
  tools,
  className,
  id,
  children,
}: {
  title: string;
  aside?: ReactNode;
  tools?: ReactNode;
  className?: string;
  id?: string;
  children: ReactNode;
}) {
  return (
    <section id={id} className={`panel ${className ?? ""}`}>
      <header className="panel-h">
        <span className="panel-title">{title}</span>
        {aside ? <span className="panel-aside">{aside}</span> : null}
      </header>
      <div className="panel-b">{children}</div>
      {tools ? <div className="panel-tools">{tools}</div> : null}
    </section>
  );
}

function ToolButton({
  label,
  onClick,
  disabled,
  children,
}: {
  label: string;
  onClick: () => void;
  disabled?: boolean;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      className="tool-btn"
      aria-label={label}
      title={label}
      onClick={onClick}
      disabled={disabled}
    >
      {children}
    </button>
  );
}

function LevelMeter({ value, muted }: { value: number; muted: boolean }) {
  const dbValue = toDb(value);
  const pct = muted ? 0 : levelPercent(dbValue);
  return (
    <div className={`meter ${muted ? "muted" : ""}`} aria-hidden="true">
      <div className="meter-fill" style={{ width: `${pct}%` }} />
      <div className="meter-ticks" />
    </div>
  );
}

function Splitter({
  axis,
  onDrag,
  onReset,
  label,
}: {
  axis: "x" | "y";
  onDrag: (delta: number) => void;
  onReset: () => void;
  label: string;
}) {
  const last = useRef(0);
  const pos = (e: React.PointerEvent) => (axis === "x" ? e.clientX : e.clientY);
  return (
    <div
      className={`splitter ${axis === "x" ? "v" : "h"}`}
      role="separator"
      aria-orientation={axis === "x" ? "vertical" : "horizontal"}
      aria-label={label}
      title={`${label} — arraste; duplo clique restaura`}
      tabIndex={0}
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        last.current = pos(e);
      }}
      onPointerMove={(e) => {
        if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
        const p = pos(e);
        const d = p - last.current;
        if (!d) return;
        last.current = p;
        onDrag(d);
      }}
      onDoubleClick={onReset}
      onKeyDown={(e) => {
        const step = 16;
        const neg = axis === "x" ? "ArrowLeft" : "ArrowUp";
        const posKey = axis === "x" ? "ArrowRight" : "ArrowDown";
        if (e.key === neg) {
          e.preventDefault();
          onDrag(-step);
        } else if (e.key === posKey) {
          e.preventDefault();
          onDrag(step);
        } else if (e.key === "Home") {
          e.preventDefault();
          onReset();
        }
      }}
    />
  );
}

function Modal({
  title,
  onClose,
  wide,
  children,
}: {
  title: string;
  onClose: () => void;
  wide?: boolean;
  children: ReactNode;
}) {
  const cardRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    document.addEventListener("keydown", onKey);
    cardRef.current?.focus();
    return () => document.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div
      className="modal-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        className={`modal ${wide ? "modal-wide" : ""}`}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        tabIndex={-1}
        ref={cardRef}
      >
        <header className="modal-h">
          <h2>{title}</h2>
          <button type="button" className="tool-btn" aria-label="Fechar" title="Fechar" onClick={onClose}>
            <CloseIcon />
          </button>
        </header>
        <div className="modal-b">{children}</div>
      </div>
    </div>
  );
}

type Layout = { left: number; right: number; cenas: number; fontes: number };

const LAYOUT_PADRAO: Layout = { left: 296, right: 334, cenas: 230, fontes: 300 };

const clamp = (v: number, min: number, max: number) => Math.min(max, Math.max(min, v));

/** Converte um input numérico em inteiro dentro da faixa; vazio/inválido não altera. */
function numeroCampo(raw: string, min: number, max: number): number | null {
  if (raw.trim() === "") return null;
  const n = Number(raw);
  return Number.isFinite(n) ? clamp(Math.round(n), min, max) : null;
}

export default function App() {
  const [cfg, setCfg] = useState<AppConfig | null>(null);
  const [sources, setSources] = useState<Sources>({ monitors: [], windows: [] });
  const [audio, setAudio] = useState<AudioDevices>({ outputs: [], inputs: [] });
  const [encoders, setEncoders] = useState<EncoderInfo[]>([]);
  const [env, setEnv] = useState<EnvInfo | null>(null);
  const [status, setStatus] = useState<EngineStatus>(EMPTY_STATUS);
  const [levels, setLevels] = useState<Levels>({ desktop: 0, mic: 0 });
  const [logs, setLogs] = useState<LogLine[]>([]);
  const [bootError, setBootError] = useState<string | null>(null);
  const [windowFilter, setWindowFilter] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [restreamTokenOpen, setRestreamTokenOpen] = useState(false);
  const [restreamBusy, setRestreamBusy] = useState(false);
  const [destino, setDestino] = useState<"restream" | "custom" | null>(null);
  const [canais, setCanais] = useState<RestreamChannel[]>([]);
  const [previewTick, setPreviewTick] = useState(0);
  const [previewBroken, setPreviewBroken] = useState(false);
  const [busy, setBusy] = useState(false);
  const [cameras, setCameras] = useState<string[]>([]);
  const [camerasLoaded, setCamerasLoaded] = useState(false);
  const [cameraBusy, setCameraBusy] = useState(false);
  const [cameraError, setCameraError] = useState<string | null>(null);

  // UI local
  const [selectedLayerId, setSelectedLayerId] = useState<string | null>(null);
  const [propsAberto, setPropsAberto] = useState(false);
  const [rascunho, setRascunho] = useState<Layer | null>(null);
  const [propsErro, setPropsErro] = useState("");
  const [corHex, setCorHex] = useState("");
  const [showAddSource, setShowAddSource] = useState(false);
  const [showSettings, setShowSettings] = useState(false);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("geral");
  const [capturandoAtalho, setCapturandoAtalho] = useState<string | null>(null);
  const [resetConfirm, setResetConfirm] = useState(false);
  const [renamingScene, setRenamingScene] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const [bottomTab, setBottomTab] = useState<"log" | "chat">("log");
  const [chatMode, setChatMode] = useState<"interno" | "restream" | null>(null);
  const [chatUrlDraft, setChatUrlDraft] = useState<string | null>(null);
  const savedChatUrl = cfg?.restreamChatUrl ?? "";
  const activeChatMode = chatMode ?? (savedChatUrl.trim() ? "restream" : "interno");
  const chatUrlValue = chatUrlDraft ?? savedChatUrl;
  const [filtrosAlvo, setFiltrosAlvo] = useState<"desktop" | "mic" | null>(null);
  const [filtroSel, setFiltroSel] = useState(0);
  const [layout, setLayout] = useState<Layout>(() => {
    try {
      const raw = localStorage.getItem("japa:layout");
      if (raw) return { ...LAYOUT_PADRAO, ...JSON.parse(raw) };
    } catch {}
    return LAYOUT_PADRAO;
  });

  useEffect(() => {
    try {
      localStorage.setItem("japa:layout", JSON.stringify(layout));
    } catch {}
  }, [layout]);
  const [menu, setMenu] = useState<{
    x: number;
    y: number;
    label?: string;
    items: ContextMenuItem[];
  } | null>(null);
  const cancelRename = useRef(false);

  const saveTimer = useRef<number | undefined>(undefined);
  const logRef = useRef<HTMLDivElement | null>(null);
  const addSourceRef = useRef<HTMLDivElement | null>(null);
  const settingsPaneRef = useRef<HTMLDivElement | null>(null);
  const sceneRefs = useRef(new Map<string, HTMLDivElement>());
  const layerRefs = useRef(new Map<string, HTMLDivElement>());
  const propsModalRef = useRef<HTMLDivElement | null>(null);
  const buscaJanelaRef = useRef<HTMLInputElement | null>(null);

  const pushLog = useCallback((level: LogLine["level"], msg: string) => {
    setLogs((prev) => [...prev.slice(-249), { t: Date.now(), level, msg }]);
  }, []);

  const openMenu = useCallback(
    (e: ReactMouseEvent, items: ContextMenuItem[], label?: string) => {
      e.preventDefault();
      e.stopPropagation();
      setShowAddSource(false);
      setMenu({ x: e.clientX, y: e.clientY, label, items });
    },
    [],
  );

  const refreshCameras = useCallback(async () => {
    setCameraBusy(true);
    try {
      const list = await invoke<string[]>("list_cameras");
      setCameras(list);
      setCameraError(null);
      setCamerasLoaded(true);
      return list;
    } catch (error) {
      setCameras([]);
      setCameraError(String(error));
      setCamerasLoaded(true);
      pushLog("warn", `Não foi possível listar as câmeras: ${error}`);
      return [];
    } finally {
      setCameraBusy(false);
    }
  }, [pushLog]);

  useEffect(() => {
    void refreshCameras();
  }, [refreshCameras]);

  useEffect(() => {
    let alive = true;
    (async () => {
      try {
        const [config, src, dev] = await Promise.all([
          invoke<AppConfig>("get_config"),
          invoke<Sources>("list_sources"),
          invoke<AudioDevices>("list_audio"),
        ]);
        if (!alive) return;
        setCfg(config);
        setSources(src);
        setAudio(dev);
        const st = await invoke<EngineStatus>("get_status");
        if (alive) setStatus(st);
        const env = await invoke<EnvInfo>("get_env");
        if (alive) {
          setEnv(env);
          if (env.ffmpeg) {
            pushLog("info", `FFmpeg pronto — ${env.ffmpegVersion}`);
          } else {
            pushLog("error", "FFmpeg não encontrado. Reinstale o Kairós Studio para capturar e transmitir.");
          }
        }
        invoke<EncoderInfo[]>("probe_encoders")
          .then((list) => alive && setEncoders(list))
          .catch((e) => pushLog("warn", `Não foi possível testar os encoders: ${e}`));
      } catch (e) {
        if (alive) setBootError(String(e));
      }
    })();
    return () => {
      alive = false;
    };
  }, [pushLog]);

  useEffect(() => {
    const unlisteners: Array<Promise<() => void>> = [
      listen<EngineStatus>("stream-state", (e) => setStatus(e.payload)),
      listen<StreamStats>("stream-stats", (e) =>
        setStatus((prev) => ({ ...prev, stats: e.payload })),
      ),
      listen<LogLine>("log", (e) => setLogs((prev) => [...prev.slice(-249), e.payload])),
    ];
    return () => {
      unlisteners.forEach((p) => p.then((fn) => fn()).catch(() => undefined));
    };
  }, []);

  useEffect(() => {
    const id = window.setInterval(() => {
      invoke<Levels>("get_levels")
        .then(setLevels)
        .catch(() => undefined);
    }, 120);
    return () => window.clearInterval(id);
  }, []);

  useEffect(() => {
    const id = window.setInterval(() => setPreviewTick((t) => t + 1), 66);
    return () => window.clearInterval(id);
  }, []);

  useEffect(() => {
    setPreviewBroken(false);
  }, [cfg?.activeSceneId, cfg?.layout, cfg?.width, cfg?.height]);

  useEffect(() => {
    if (!cfg) return;
    const root = document.documentElement;
    root.dataset.theme = cfg.theme || "escuro";
    root.dataset.density = cfg.density || "conforto";
    root.dataset.contrast = cfg.highContrast ? "alto" : "normal";
    root.dataset.motion = cfg.reduceMotion ? "off" : "on";
    const rgb = ACCENTS[cfg.accent] ?? ACCENTS.verde;
    root.style.setProperty("--accent-rgb", rgb);
    root.style.setProperty("--accent", `rgb(${rgb})`);
    root.style.setProperty("--ui-scale", String(cfg.uiScale ?? 1));
  }, [
    cfg?.theme,
    cfg?.accent,
    cfg?.density,
    cfg?.uiScale,
    cfg?.reduceMotion,
    cfg?.highContrast,
  ]);

  useEffect(() => {
    if (settingsPaneRef.current) settingsPaneRef.current.scrollTop = 0;
  }, [settingsTab]);

  useEffect(() => {
    if (logRef.current) logRef.current.scrollTop = logRef.current.scrollHeight;
  }, [logs]);

  useEffect(() => {
    if (!showAddSource) return;
    const onPointer = (e: MouseEvent) => {
      if (addSourceRef.current && !addSourceRef.current.contains(e.target as Node)) {
        setShowAddSource(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setShowAddSource(false);
    };
    document.addEventListener("mousedown", onPointer);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onPointer);
      document.removeEventListener("keydown", onKey);
    };
  }, [showAddSource]);

  const refreshSources = useCallback(async () => {
    try {
      setSources(await invoke<Sources>("list_sources"));
      pushLog("info", "Lista de monitores e janelas atualizada.");
    } catch (e) {
      pushLog("warn", `Não foi possível atualizar as fontes: ${e}`);
    }
  }, [pushLog]);

  const persist = useCallback(
    (next: AppConfig) => {
      window.clearTimeout(saveTimer.current);
      saveTimer.current = window.setTimeout(() => {
        invoke("save_config", { cfg: next }).catch((e) =>
          pushLog("error", `Falha ao salvar: ${e}`),
        );
        invoke("set_audio", {
          desktopGain: next.desktopGain,
          micGain: next.micGain,
          desktopMuted: next.desktopMuted,
          micMuted: next.micMuted,
        }).catch(() => undefined);
      }, 220);
    },
    [pushLog],
  );

  const patch = useCallback(
    (p: Partial<AppConfig>) => {
      setCfg((prev) => {
        if (!prev) return prev;
        const next = { ...prev, ...p };
        persist(next);
        return next;
      });
    },
    [persist],
  );

  const mutateConfig = useCallback(
    (update: (prev: AppConfig) => AppConfig) => {
      setCfg((prev) => {
        if (!prev) return prev;
        const next = withSceneLink(update(prev));
        persist(next);
        return next;
      });
    },
    [persist],
  );

  const abrirChatEmbed = () => {
    const url = chatUrlValue.trim();
    if (!isRestreamChatUrl(url)) return;
    setChatUrlDraft(url);
    patch({ restreamChatUrl: url });
  };

  const rtmpAtual = cfg?.rtmpUrl ?? "";
  const provider: "restream" | "custom" =
    destino ?? (!rtmpAtual.trim() || rtmpAtual.includes("restream.io") ? "restream" : "custom");

  useEffect(() => {
    if (cfg && provider === "restream" && cfg.rtmpUrl !== RESTREAM_RTMP) {
      patch({ rtmpUrl: RESTREAM_RTMP });
    }
  }, [cfg, provider, patch]);

  const applyPreset = useCallback(
    (size: "720" | "1080", fps: number) => {
      if (!cfg) return;
      const dims = presetSize(cfg.layout, size);
      const bitrate = size === "1080" ? 6000 : fps >= 60 ? 5000 : 4000;
      patch({ ...dims, fps, bitrateKbps: bitrate });
    },
    [cfg, patch],
  );

  const changeLayout = useCallback(
    (layout: AppConfig["layout"]) => {
      if (!cfg) return;
      const dims = presetSize(layout, sizeClass(cfg));
      patch({ layout, ...dims });
    },
    [cfg, patch],
  );

  const chooseProvider = (next: "restream" | "custom") => {
    setDestino(next);
    patch({ rtmpUrl: next === "restream" ? RESTREAM_RTMP : "" });
  };

  const buscarChaveRestream = async () => {
    const token = cfg?.restreamToken ?? "";
    setRestreamBusy(true);
    try {
      const chave = await invoke<string>("restream_key", { token });
      let lista: RestreamChannel[] = [];
      try {
        lista = await invoke<RestreamChannel[]>("restream_channels", { token });
      } catch (erro) {
        pushLog("warn", `Não foi possível listar os canais do Restream: ${erro}`);
      }
      setCanais(lista);
      patch({ streamKey: chave, rtmpUrl: RESTREAM_RTMP });
      setRestreamTokenOpen(false);
      pushLog("info", "Chave do Restream importada pela API.");
    } catch (erro) {
      pushLog("warn", String(erro));
    } finally {
      setRestreamBusy(false);
    }
  };

  const abrirConfigTransmissao = useCallback(() => {
    setSettingsTab("transmissao");
    setShowSettings(true);
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        document.getElementById("cfg-transmissao")?.scrollIntoView({ block: "start" });
      }),
    );
  }, []);

  const abrirConfigAudio = useCallback(() => {
    setSettingsTab("audio");
    setShowSettings(true);
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        document.getElementById("cfg-audio")?.scrollIntoView({ block: "start" });
      }),
    );
  }, []);

  const filtrosDoAlvo =
    filtrosAlvo === "mic" ? (cfg?.micFilters ?? []) : (cfg?.desktopFilters ?? []);
  const gravarFiltros = (lista: AudioFilter[]) => {
    if (filtrosAlvo === "mic") patch({ micFilters: lista });
    else patch({ desktopFilters: lista });
  };
  const abrirFiltros = (alvo: "desktop" | "mic") => {
    setFiltroSel(0);
    setFiltrosAlvo(alvo);
  };
  const filtroSelecionado = filtrosDoAlvo[filtroSel] ?? null;
  const atualizarFiltroSel = (mudanca: Partial<AudioFilter>) =>
    gravarFiltros(
      filtrosDoAlvo.map((x, j) => (j === filtroSel ? { ...x, ...mudanca } : x)),
    );

  const start = useCallback(async () => {
    setBusy(true);
    setLogs((prev) => [
      ...prev.slice(-249),
      { t: Date.now(), level: "info", msg: "Iniciando pipeline…" },
    ]);
    try {
      await invoke("start_stream");
    } catch (e) {
      pushLog("error", String(e));
    } finally {
      setBusy(false);
    }
  }, [pushLog]);

  const stop = useCallback(async () => {
    setBusy(true);
    try {
      await invoke("stop_stream");
    } catch (e) {
      pushLog("error", String(e));
    } finally {
      setBusy(false);
    }
  }, [pushLog]);

  const closeSettings = useCallback(() => {
    setShowSettings(false);
    setCapturandoAtalho(null);
    setResetConfirm(false);
  }, []);

  const activeScene = useMemo<Scene | null>(() => {
    const scenes = cfg?.scenes ?? EMPTY_SCENES;
    return scenes.find((s) => s.id === cfg?.activeSceneId) ?? scenes[0] ?? null;
  }, [cfg]);

  /* ------------------------------- cenas ------------------------------- */

  const setActiveScene = useCallback(
    (id: string) => {
      mutateConfig((prev) => ({ ...prev, activeSceneId: id }));
      setSelectedLayerId(null);
    },
    [mutateConfig],
  );

  const addScene = useCallback(() => {
    const scene = createScene(cfg?.scenes ?? EMPTY_SCENES);
    mutateConfig((prev) => ({
      ...prev,
      scenes: [...(prev.scenes ?? EMPTY_SCENES), scene],
      activeSceneId: scene.id,
    }));
    setSelectedLayerId(null);
    pushLog("info", "Nova cena criada.");
  }, [cfg, mutateConfig, pushLog]);

  const duplicateScene = useCallback(() => {
    const scenes = cfg?.scenes ?? EMPTY_SCENES;
    const current = scenes.find((s) => s.id === cfg?.activeSceneId) ?? scenes[0];
    if (!current) return;
    const copy: Scene = {
      id: uid("scene"),
      name: uniqueName(
        scenes.map((s) => s.name),
        `${current.name} cópia`,
      ),
      layers: current.layers.map((layer) => ({ ...layer, id: uid("layer") })),
    };
    mutateConfig((prev) => {
      const list = prev.scenes ?? EMPTY_SCENES;
      const index = list.findIndex((s) => s.id === current.id);
      const nextScenes =
        index < 0
          ? [...list, copy]
          : [...list.slice(0, index + 1), copy, ...list.slice(index + 1)];
      return { ...prev, scenes: nextScenes, activeSceneId: copy.id };
    });
    setSelectedLayerId(null);
    pushLog("info", "Cena duplicada.");
  }, [cfg, mutateConfig, pushLog]);

  const removeScene = useCallback(
    (sceneId?: string) => {
      mutateConfig((prev) => {
        const scenes = prev.scenes ?? EMPTY_SCENES;
        // A cena ativa nunca fica sem chão: o backend recriaria uma sozinho.
        if (scenes.length <= 1) return prev;
        const targetId = sceneId ?? prev.activeSceneId;
        const index = scenes.findIndex((s) => s.id === targetId);
        if (index < 0) return prev;
        const nextScenes = scenes.filter((s) => s.id !== targetId);
        const activeId =
          prev.activeSceneId === targetId
            ? (nextScenes[Math.max(0, index - 1)]?.id ?? nextScenes[0]?.id ?? "")
            : prev.activeSceneId;
        return { ...prev, scenes: nextScenes, activeSceneId: activeId };
      });
      setSelectedLayerId(null);
    },
    [mutateConfig],
  );

  const moveScene = useCallback(
    (sceneId: string, dir: number) => {
      mutateConfig((prev) => {
        const scenes = prev.scenes ?? EMPTY_SCENES;
        const index = scenes.findIndex((s) => s.id === sceneId);
        const target = index + dir;
        if (index < 0 || target < 0 || target >= scenes.length) return prev;
        const nextScenes = [...scenes];
        [nextScenes[index], nextScenes[target]] = [nextScenes[target], nextScenes[index]];
        return { ...prev, scenes: nextScenes };
      });
    },
    [mutateConfig],
  );

  const renameScene = useCallback(
    (sceneId: string, name: string) => {
      const trimmed = name.trim();
      if (!trimmed) return;
      mutateConfig((prev) => {
        const scenes = prev.scenes ?? EMPTY_SCENES;
        return {
          ...prev,
          scenes: scenes.map((s) => (s.id === sceneId ? { ...s, name: trimmed } : s)),
        };
      });
    },
    [mutateConfig],
  );

  const beginRename = useCallback((scene: Scene) => {
    cancelRename.current = false;
    setRenamingScene(scene.id);
    setRenameValue(scene.name);
  }, []);

  const commitRename = useCallback(() => {
    if (cancelRename.current) {
      cancelRename.current = false;
      setRenamingScene(null);
      return;
    }
    if (renamingScene) {
      renameScene(renamingScene, renameValue);
    }
    setRenamingScene(null);
  }, [renamingScene, renameValue, renameScene]);

  /* ------------------------------- fontes ------------------------------ */

  const abrirProps = useCallback((layer: Layer) => {
    setSelectedLayerId(layer.id);
    setRascunho({ ...layer });
    setCorHex(layer.color);
    setPropsErro("");
    setPropsAberto(true);
  }, []);

  const addLayer = useCallback(
    (kind: SceneKind, overrides?: Partial<Layer>): Layer => {
      setShowAddSource(false);
      const currentScenes = cfg?.scenes ?? EMPTY_SCENES;
      const currentScene =
        currentScenes.find((s) => s.id === cfg?.activeSceneId) ?? currentScenes[0] ?? null;
      const layer: Layer = {
        ...createLayer(kind, currentScene?.layers ?? EMPTY_LAYERS, sources.windows[0]?.hwnd),
        ...overrides,
      };
      if (kind === "text") {
        if (overrides?.x === undefined) layer.x = 40;
        if (overrides?.y === undefined) {
          layer.y = Math.max(0, (cfg?.height ?? 1280) - 140);
        }
      }
      mutateConfig((prev) => {
        let scenes = prev.scenes ?? EMPTY_SCENES;
        let active = scenes.find((s) => s.id === prev.activeSceneId) ?? scenes[0] ?? null;
        if (!active) {
          active = createScene(scenes);
          scenes = [...scenes, active];
        }
        const scene = active;
        const hasBase = scene.layers.some((l) => isBaseKind(l.kind));
        const layers =
          isBaseKind(kind) && !hasBase
            ? [layer, ...scene.layers]
            : [...scene.layers, layer];
        return {
          ...prev,
          scenes: scenes.map((s) => (s.id === scene.id ? { ...s, layers } : s)),
          activeSceneId: scene.id,
        };
      });
      setSelectedLayerId(layer.id);
      return layer;
    },
    [cfg, mutateConfig, sources.windows],
  );

  const addFromMenu = useCallback(
    async (id: SourceMenuId) => {
      if (id === "image" || id === "media") {
        setShowAddSource(false);
        const tipo = id === "image" ? "imagem" : "vídeo";
        try {
          const path = await invoke<string | null>(
            id === "image" ? "pick_image" : "pick_media",
          );
          if (path) addLayer(id, { path });
        } catch (error) {
          pushLog("warn", `Não foi possível abrir o seletor de ${tipo}: ${error}`);
        }
        return;
      }
      if (id === "slides") {
        setShowAddSource(false);
        try {
          const path = await invoke<string | null>("pick_folder", { initial: null });
          if (path) addLayer("slideshow", { path });
        } catch (error) {
          pushLog("warn", `Não foi possível abrir o seletor de pasta: ${error}`);
        }
        return;
      }
      if (id === "text") {
        addLayer("text");
        return;
      }
      if (id === "camera") {
        addLayer("camera", cameras.length > 0 ? { deviceId: cameras[0] } : undefined);
        return;
      }
      if (id === "color" || id === "screen" || id === "window") {
        addLayer(id);
        return;
      }
      if (id === "browser") {
        abrirProps(addLayer("browser"));
        return;
      }
      if (id === "game") {
        // Mesma camada de janela; o seletor de janelas abre no modal existente.
        const win = sources.windows[0];
        const layer = addLayer("window", { name: win ? `Jogo · ${win.title}` : "Jogo" });
        abrirProps(layer);
        return;
      }
      if (id === "scene") {
        const outras = (cfg?.scenes ?? EMPTY_SCENES).filter(
          (s) => s.id !== cfg?.activeSceneId,
        );
        const alvo = outras[0];
        if (!alvo) {
          setShowAddSource(false);
          pushLog("warn", "Crie outra cena antes de aninhar.");
          return;
        }
        addLayer("scene", { sceneId: alvo.id, name: `Cena · ${alvo.name}` });
      }
    },
    [addLayer, abrirProps, cameras, cfg, pushLog],
  );

  const removeLayer = useCallback(
    (id: string) => {
      mutateConfig((prev) => {
        const scenes = prev.scenes ?? EMPTY_SCENES;
        const active = scenes.find((s) => s.id === prev.activeSceneId) ?? scenes[0];
        if (!active) return prev;
        return {
          ...prev,
          scenes: scenes.map((s) =>
            s.id === active.id ? { ...s, layers: s.layers.filter((l) => l.id !== id) } : s,
          ),
        };
      });
      setSelectedLayerId((current) => (current === id ? null : current));
    },
    [mutateConfig],
  );

  const duplicateLayer = useCallback(
    (id: string) => {
      const novoId = uid("layer");
      mutateConfig((prev) => {
        const scenes = prev.scenes ?? EMPTY_SCENES;
        const ativa = scenes.find((s) => s.id === prev.activeSceneId) ?? scenes[0];
        if (!ativa) return prev;
        const indice = ativa.layers.findIndex((l) => l.id === id);
        if (indice < 0) return prev;
        const origem = ativa.layers[indice];
        const copia: Layer = {
          ...origem,
          id: novoId,
          name: uniqueName(
            ativa.layers.map((l) => l.name),
            `${origem.name} (cópia)`,
          ),
        };
        const layers = [...ativa.layers];
        layers.splice(indice + 1, 0, copia);
        return {
          ...prev,
          scenes: scenes.map((s) => (s.id === ativa.id ? { ...s, layers } : s)),
        };
      });
      setSelectedLayerId(novoId);
      pushLog("info", "Fonte duplicada.");
    },
    [mutateConfig, pushLog],
  );

  // Apaga a fonte selecionada com Delete / Backspace, desde que o foco
  // não esteja em um campo de texto nem haja modal de propriedades aberto.
  useEffect(() => {
    const aoTeclar = (e: KeyboardEvent) => {
      if (e.key !== "Delete" && e.key !== "Backspace") return;
      if (e.defaultPrevented) return; // outra lista (ex.: cenas) já tratou
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      if (propsAberto) return;
      const alvo = e.target as HTMLElement | null;
      if (alvo && (alvo.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(alvo.tagName))) {
        return;
      }
      if (!selectedLayerId) return;
      e.preventDefault();
      removeLayer(selectedLayerId);
    };
    document.addEventListener("keydown", aoTeclar);
    return () => document.removeEventListener("keydown", aoTeclar);
  }, [propsAberto, selectedLayerId, removeLayer]);

  const moveLayer = useCallback(
    (id: string, dir: number) => {
      mutateConfig((prev) => {
        const scenes = prev.scenes ?? EMPTY_SCENES;
        const active = scenes.find((s) => s.id === prev.activeSceneId) ?? scenes[0];
        if (!active) return prev;
        const index = active.layers.findIndex((l) => l.id === id);
        const target = index + dir;
        if (index < 0 || target < 0 || target >= active.layers.length) return prev;
        const layers = [...active.layers];
        [layers[index], layers[target]] = [layers[target], layers[index]];
        return {
          ...prev,
          scenes: scenes.map((s) => (s.id === active.id ? { ...s, layers } : s)),
        };
      });
    },
    [mutateConfig],
  );

  const toggleLayer = useCallback(
    (id: string) => {
      const scenes = cfg?.scenes ?? EMPTY_SCENES;
      const active = scenes.find((s) => s.id === cfg?.activeSceneId) ?? scenes[0];
      const layer = active?.layers.find((l) => l.id === id);
      const isBase = Boolean(
        layer &&
          isBaseKind(layer.kind) &&
          active?.layers.find((l) => isBaseKind(l.kind))?.id === id,
      );
      if (layer?.visible && isBase) {
        pushLog(
          "warn",
          "Uma cena precisa de uma fonte de tela, janela, cor, mídia ou navegador visível como base.",
        );
      }
      mutateConfig((prev) => {
        const list = prev.scenes ?? EMPTY_SCENES;
        const scene = list.find((s) => s.id === prev.activeSceneId) ?? list[0];
        if (!scene) return prev;
        return {
          ...prev,
          scenes: list.map((s) =>
            s.id === scene.id
              ? {
                  ...s,
                  layers: s.layers.map((l) =>
                    l.id === id ? { ...l, visible: !l.visible } : l,
                  ),
                }
              : s,
          ),
        };
      });
    },
    [cfg, mutateConfig, pushLog],
  );

  const selectLayer = useCallback((id: string) => {
    setSelectedLayerId(id);
  }, []);

  const updateLayer = useCallback(
    (id: string, changes: Partial<Layer>) => {
      mutateConfig((prev) => {
        const scenes = prev.scenes ?? EMPTY_SCENES;
        const active = scenes.find((s) => s.id === prev.activeSceneId) ?? scenes[0];
        if (!active) return prev;
        const base = active.layers.find((l) => isBaseKind(l.kind));
        const layers = active.layers.map((l) => (l.id === id ? { ...l, ...changes } : l));
        const fitMode =
          changes.fit && base?.id === id
            ? changes.fit === "fill"
              ? ("fill" as const)
              : ("fit" as const)
            : prev.fitMode;
        return {
          ...prev,
          fitMode,
          scenes: scenes.map((s) => (s.id === active.id ? { ...s, layers } : s)),
        };
      });
    },
    [mutateConfig],
  );

  /* --------------------------- propriedades (modal) --------------------------- */

  const fecharProps = useCallback(() => {
    setPropsAberto(false);
    setRascunho(null);
    setPropsErro("");
  }, []);

  const alterarRascunho = useCallback((m: Partial<Layer>) => {
    setRascunho((r) => (r ? { ...r, ...m } : r));
  }, []);

  const salvarProps = useCallback(() => {
    if (!rascunho) return;
    if (rascunho.width % 2 || rascunho.height % 2) {
      setPropsErro("Largura e altura precisam ser pares (o encoder exige).");
      return;
    }
    if (rascunho.kind === "browser" && !isHttpUrl(rascunho.url)) {
      setPropsErro("A URL do navegador precisa começar com http:// ou https://.");
      return;
    }
    updateLayer(rascunho.id, rascunho);
    pushLog("info", `Propriedades de "${rascunho.name}" aplicadas.`);
    fecharProps();
  }, [rascunho, updateLayer, fecharProps, pushLog]);

  const redefinirProps = useCallback(() => {
    if (!rascunho) return;
    const base = createLayer(rascunho.kind as SceneKind, []);
    setRascunho({ ...base, id: rascunho.id, name: rascunho.name });
    setCorHex(base.color);
  }, [rascunho]);

  // Fecha o modal se a seleção apontar para outra fonte (ou sumir).
  const idRascunho = rascunho?.id;
  useEffect(() => {
    if (selectedLayerId && idRascunho && idRascunho !== selectedLayerId) fecharProps();
  }, [selectedLayerId, idRascunho, fecharProps]);

  // O Modal foca o cartão; aqui o foco vai para a busca de janela ou o 1º controle.
  useEffect(() => {
    if (!propsAberto) return;
    const raf = requestAnimationFrame(() => {
      const alvo =
        rascunho?.kind === "window"
          ? buscaJanelaRef.current
          : propsModalRef.current?.querySelector<HTMLElement>(
              'input:not([type="color"]):not([readonly]), select, textarea, button',
            );
      alvo?.focus();
    });
    return () => cancelAnimationFrame(raf);
  }, [propsAberto, rascunho?.kind]);

  const rodandoAgora = ["starting", "live", "reconnecting", "stopping"].includes(status.phase);

  // Mesma ação para o keydown local e para o evento global vindo do Rust.
  const runHotkeyAction = useCallback(
    (acao: string) => {
      if (acao === "iniciar") {
        if (rodandoAgora) void stop();
        else void start();
      } else if (acao === "parar") {
        if (rodandoAgora) void stop();
      } else if (acao === "mudoMic") {
        patch({ micMuted: !(cfg?.micMuted ?? false) });
      } else if (acao === "mudoDesktop") {
        patch({ desktopMuted: !(cfg?.desktopMuted ?? false) });
      } else if (acao.startsWith("cena")) {
        const cena = cfg?.scenes[Number(acao.slice(4)) - 1];
        if (cena) setActiveScene(cena.id);
      }
    },
    [
      rodandoAgora,
      stop,
      start,
      patch,
      cfg?.micMuted,
      cfg?.desktopMuted,
      cfg?.scenes,
      setActiveScene,
    ],
  );

  // Atalhos com o app em foco. A captura roda em fase de captura para
  // que Esc cancele a captura sem fechar o modal.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const alvo = e.target as HTMLElement | null;
      if (alvo && (/^(INPUT|TEXTAREA|SELECT)$/.test(alvo.tagName) || alvo.isContentEditable)) return;
      if (capturandoAtalho) {
        e.preventDefault();
        e.stopPropagation();
        if (e.key === "Escape") {
          setCapturandoAtalho(null);
          return;
        }
        const capturado = combo(e);
        if (!capturado) return;
        patch({
          hotkeys: { ...(cfg?.hotkeys ?? {}), [capturandoAtalho]: capturado },
        });
        setCapturandoAtalho(null);
        return;
      }
      const atual = combo(e);
      if (!atual) return;
      const mapa = cfg?.hotkeys ?? {};
      const acao = Object.entries(mapa).find(([, k]) => k && canonicalCombo(k) === atual)?.[0];
      if (!acao) return;
      e.preventDefault();
      runHotkeyAction(acao);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [cfg?.hotkeys, capturandoAtalho, patch, runHotkeyAction]);

  // Eventos do registro global do Windows (hotkeys.rs). Com a janela em foco o
  // keydown local já tratou; aqui reagimos só quando o app está em segundo plano.
  useEffect(() => {
    const unlisten = [
      listen<string>("global-hotkey", (e) => {
        if (!document.hasFocus()) runHotkeyAction(e.payload);
      }),
      listen<string[]>("global-hotkey-warning", (e) => {
        e.payload.forEach((aviso) => pushLog("warn", aviso));
      }),
    ];
    return () => {
      unlisten.forEach((p) => p.then((fn) => fn()).catch(() => undefined));
    };
  }, [runHotkeyAction, pushLog]);

  const filteredWindows = useMemo(() => {
    const q = windowFilter.trim().toLowerCase();
    const list = sources.windows;
    if (!q) return list;
    return list.filter(
      (w) => w.title.toLowerCase().includes(q) || w.process.toLowerCase().includes(q),
    );
  }, [sources.windows, windowFilter]);

  if (bootError) {
    return (
      <div className="boot">
        <div className="boot-card">
          <h1>Kairós Studio</h1>
          <p className="error-text">Não foi possível carregar o aplicativo.</p>
          <pre>{bootError}</pre>
        </div>
      </div>
    );
  }

  if (!cfg) {
    return (
      <div className="boot">
        <div className="boot-card">
          <div className="brand-mark large"><img src={kairosSymbol} alt="" /></div>
          <h1>Kairós Studio</h1>
          <p>Carregando dispositivos e configurações…</p>
        </div>
      </div>
    );
  }

  const scenes = cfg.scenes ?? EMPTY_SCENES;
  const layers = activeScene?.layers ?? EMPTY_LAYERS;
  const selectedLayer = layers.find((l) => l.id === selectedLayerId) ?? null;
  const baseLayer = layers.find((l) => isBaseKind(l.kind)) ?? null;

  const isRunning = ["starting", "live", "reconnecting", "stopping"].includes(status.phase);
  const hasStreamTarget = Boolean(cfg.rtmpUrl.trim() && cfg.streamKey.trim());
  const destinoConfigurado = Boolean(cfg.rtmpUrl.trim() && cfg.streamKey.trim());
  const desktopDevice = audio.outputs.find((d) => d.id === cfg.audioDesktopId)?.name ?? "";
  const micDevice = audio.inputs.find((d) => d.id === cfg.audioMicId)?.name ?? "";
  const filtrosDesktopAtivos = (cfg.desktopFilters ?? []).filter((f) => f.enabled).length;
  const filtrosMicAtivos = (cfg.micFilters ?? []).filter((f) => f.enabled).length;
  const canStart = Boolean((hasStreamTarget || cfg.recordEnabled) && !isRunning);
  const stats = status.stats;
  const previewRatio = cfg.layout === "vertical" ? 9 / 16 : 16 / 9;

  const previewSourceLabel = baseLayer
    ? baseLayer.kind === "screen"
      ? `Monitor ${baseLayer.monitorIndex + 1}`
      : baseLayer.kind === "color"
        ? `Cor ${baseLayer.color.toUpperCase()}`
        : baseLayer.kind === "media"
          ? (baseLayer.path.split(/[\\/]/).pop() || "Mídia")
          : baseLayer.kind === "browser"
            ? (baseLayer.url.trim() || "Navegador sem URL")
            : (sources.windows.find((w) => w.hwnd === baseLayer.windowHwnd)?.title ??
              "Janela sem título")
    : "Sem fonte de base";

  const primaryLabel = hasStreamTarget
    ? "Iniciar transmissão"
    : cfg.recordEnabled
      ? "Iniciar gravação"
      : "Iniciar transmissão";

  const footerHint = isRunning
    ? "Transmissão ativa — mudanças de cena, fonte e formato valem no próximo início."
    : !hasStreamTarget && !cfg.recordEnabled
      ? "Cole a chave do Restream para ir ao ar, ou ative a gravação local."
      : hasStreamTarget
        ? "Tudo pronto. A prévia mostra a cena ativa; o app reconecta sozinho se a rede cair."
        : "Sem stream key: a gravação local já funciona. Ative a transmissão quando tiver a chave.";

  const handleSceneKey = (
    e: ReactKeyboardEvent<HTMLDivElement>,
    scene: Scene,
    index: number,
  ) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const delta = e.key === "ArrowDown" ? 1 : -1;
      const next = scenes[(index + delta + scenes.length) % scenes.length];
      if (next) {
        setActiveScene(next.id);
        requestAnimationFrame(() => sceneRefs.current.get(next.id)?.focus());
      }
    } else if (e.key === "F2") {
      e.preventDefault();
      beginRename(scene);
    } else if (e.key === "Enter") {
      e.preventDefault();
      setActiveScene(scene.id);
    } else if (e.key === "Delete") {
      e.preventDefault();
      removeScene(scene.id);
    }
  };

  const handleLayerKey = (
    e: ReactKeyboardEvent<HTMLDivElement>,
    layer: Layer,
    index: number,
  ) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const delta = e.key === "ArrowDown" ? 1 : -1;
      const next = layers[(index + delta + layers.length) % layers.length];
      if (next) {
        selectLayer(next.id);
        requestAnimationFrame(() => layerRefs.current.get(next.id)?.focus());
      }
    } else if (e.key === "Enter") {
      e.preventDefault();
      selectLayer(layer.id);
    } else if (e.key === " ") {
      e.preventDefault();
      toggleLayer(layer.id);
    }
  };

  return (
    <div className="shell">
      <header className="topbar">
        <div className="brand">
          <div className="brand-mark"><img src={kairosSymbol} alt="" /></div>
          <div className="brand-text">
            <strong>Kairós Studio</strong>
            <span>estúdio ao vivo</span>
          </div>
        </div>

        <div className="topbar-status" role="status" aria-live="polite">
          <span className={`status-pill ${status.phase}`}>
            <span className="dot" />
            {phaseLabel(status)}
          </span>
          <span className="timer">{fmtTime(stats?.uptimeSecs ?? 0)}</span>
          <span className="status-msg" title={status.message}>
            {status.message}
          </span>
        </div>

        <div className="topbar-actions">
          <div className="topbar-meta">
            <span className="meta-chip" title="Cena ativa">
              {activeScene ? activeScene.name : "Sem cena"}
            </span>
            <span className="meta-chip mono">
              {cfg.width}×{cfg.height} · {cfg.fps} fps
            </span>
          </div>
          <button
            type="button"
            className="topbar-action"
            onClick={() => setShowSettings(true)}
            aria-label="Abrir configurações"
            title="Configurações"
          >
            <GearIcon size={16} />
          </button>
        </div>
      </header>

      <main
        className="main"
        style={
          {
            ["--left-w" as string]: `${layout.left}px`,
            ["--right-w" as string]: `${layout.right}px`,
          } as CSSProperties
        }
      >
        {/* ------------------------------ esquerda ------------------------------ */}
        <div
          className="col-left"
          style={
            {
              ["--cenas-h" as string]: `${layout.cenas}px`,
              ["--fontes-h" as string]: `${layout.fontes}px`,
            } as CSSProperties
          }
        >
          <Panel
            title="Cenas"
            className="fill"
            aside={<span className="count">{scenes.length}</span>}
            tools={
              <>
                <ToolButton label="Nova cena" onClick={addScene}>
                  <PlusIcon />
                </ToolButton>
                <ToolButton
                  label="Duplicar cena"
                  onClick={duplicateScene}
                  disabled={!activeScene}
                >
                  <CopyIcon />
                </ToolButton>
                <ToolButton
                  label="Excluir cena"
                  onClick={() => removeScene()}
                  disabled={!activeScene || scenes.length <= 1}
                >
                  <TrashIcon />
                </ToolButton>
                <span className="tool-sep" />
                <ToolButton
                  label="Mover cena para cima"
                  onClick={() => activeScene && moveScene(activeScene.id, -1)}
                  disabled={!activeScene}
                >
                  <UpIcon />
                </ToolButton>
                <ToolButton
                  label="Mover cena para baixo"
                  onClick={() => activeScene && moveScene(activeScene.id, 1)}
                  disabled={!activeScene}
                >
                  <DownIcon />
                </ToolButton>
              </>
            }
          >
            {scenes.length === 0 ? (
              <div className="empty-state">
                <p>Nenhuma cena</p>
                <span>Crie a primeira no botão +.</span>
              </div>
            ) : (
              <ul
                className="list"
                role="listbox"
                aria-label="Cenas"
                onContextMenu={(e) =>
                  openMenu(
                    e,
                    [
                      { id: "nova", label: "Adicionar cena", icon: <PlusIcon />, onSelect: addScene },
                      {
                        id: "duplicar",
                        label: "Duplicar cena",
                        icon: <CopyIcon />,
                        disabled: !activeScene,
                        onSelect: duplicateScene,
                      },
                      {
                        id: "renomear",
                        label: "Renomear cena",
                        shortcut: "F2",
                        disabled: !activeScene,
                        onSelect: () => activeScene && beginRename(activeScene),
                      },
                      { kind: "separator" },
                      {
                        id: "remover",
                        label: "Remover cena",
                        icon: <TrashIcon />,
                        danger: true,
                        disabled: !activeScene,
                        onSelect: () => activeScene && removeScene(activeScene.id),
                      },
                    ],
                    "Cenas",
                  )
                }
              >
                {scenes.map((scene, index) => {
                  const isActive = scene.id === cfg.activeSceneId;
                  return (
                    <li key={scene.id}>
                      {renamingScene === scene.id ? (
                        <input
                          className="input rename-input"
                          autoFocus
                          value={renameValue}
                          aria-label="Renomear cena"
                          onChange={(e) => setRenameValue(e.target.value)}
                          onBlur={commitRename}
                          onKeyDown={(e) => {
                            if (e.key === "Enter") {
                              e.preventDefault();
                              commitRename();
                            } else if (e.key === "Escape") {
                              e.preventDefault();
                              cancelRename.current = true;
                              setRenamingScene(null);
                            }
                          }}
                        />
                      ) : (
                        <div
                          ref={(el) => {
                            if (el) sceneRefs.current.set(scene.id, el);
                            else sceneRefs.current.delete(scene.id);
                          }}
                          role="option"
                          aria-selected={isActive}
                          tabIndex={isActive ? 0 : -1}
                          className={`list-item scene-item ${isActive ? "selected" : ""}`}
                          onClick={() => setActiveScene(scene.id)}
                          onDoubleClick={() => beginRename(scene)}
                          onContextMenu={(e) =>
                            openMenu(
                              e,
                              [
                                {
                                  id: "ativar",
                                  label: "Ativar cena",
                                  onSelect: () => setActiveScene(scene.id),
                                },
                                {
                                  id: "renomear",
                                  label: "Renomear",
                                  shortcut: "F2",
                                  onSelect: () => beginRename(scene),
                                },
                                { kind: "separator" },
                                {
                                  id: "remover",
                                  label: "Remover cena",
                                  icon: <TrashIcon />,
                                  danger: true,
                                  onSelect: () => removeScene(scene.id),
                                },
                              ],
                              scene.name,
                            )
                          }
                          onKeyDown={(e) => handleSceneKey(e, scene, index)}
                          title={`${scene.name} — duplo clique para renomear`}
                        >
                          <span className="list-main">{scene.name}</span>
                          <span className="list-sub">
                            {scene.layers.length === 0
                              ? "sem fontes"
                              : `${scene.layers.length} fonte${scene.layers.length > 1 ? "s" : ""}`}
                          </span>
                        </div>
                      )}
                    </li>
                  );
                })}
              </ul>
            )}
          </Panel>

          <Splitter
            axis="y"
            label="Altura de Cenas"
            onDrag={(d) => setLayout((l) => ({ ...l, cenas: clamp(l.cenas + d, 96, 560) }))}
            onReset={() => setLayout((l) => ({ ...l, cenas: LAYOUT_PADRAO.cenas }))}
          />

          <Panel
            title="Fontes"
            className="fill"
            aside={activeScene ? activeScene.name : "sem cena"}
            tools={
              <>
                <div className="add-source-wrap" ref={addSourceRef}>
                  <ToolButton
                    label="Adicionar fonte"
                    onClick={() => {
                      if (!showAddSource) void refreshCameras();
                      setShowAddSource((v) => !v);
                    }}
                  >
                    <PlusIcon />
                  </ToolButton>
                  {showAddSource ? (
                    <div className="source-menu" role="menu" aria-label="Adicionar fonte">
                      {SOURCE_MENU.map((item) => {
                        const cameraReady = camerasLoaded && !cameraBusy;
                        const cameraEmpty =
                          item.id === "camera" &&
                          cameraReady &&
                          cameras.length === 0;
                        const cameraChecking =
                          item.id === "camera" && !cameraReady && cameras.length === 0;
                        const enabled = item.enabled && !cameraEmpty && !cameraChecking;
                        const label =
                          item.id === "camera" && cameraEmpty
                            ? `${item.label} — nenhuma detectada`
                            : item.id === "camera" && cameraChecking
                              ? `${item.label} — verificando…`
                              : item.label;
                        return (
                          <button
                            key={item.id}
                            type="button"
                            role="menuitem"
                            className={`source-menu-item ${enabled ? "" : "soon"}`}
                            disabled={!enabled}
                            onClick={() => {
                              if (enabled) void addFromMenu(item.id);
                            }}
                          >
                            <span className="source-menu-icon">
                              <KindIcon id={item.id} />
                            </span>
                            <span className="source-menu-label">{label}</span>
                            {item.enabled ? null : <span className="soon-tag">em breve</span>}
                          </button>
                        );
                      })}
                    </div>
                  ) : null}
                </div>
                <ToolButton
                  label="Remover fonte"
                  onClick={() => selectedLayer && removeLayer(selectedLayer.id)}
                  disabled={!selectedLayer}
                >
                  <TrashIcon />
                </ToolButton>
                <ToolButton
                  label="Mover fonte para cima"
                  onClick={() => selectedLayer && moveLayer(selectedLayer.id, -1)}
                  disabled={!selectedLayer}
                >
                  <UpIcon />
                </ToolButton>
                <ToolButton
                  label="Mover fonte para baixo"
                  onClick={() => selectedLayer && moveLayer(selectedLayer.id, 1)}
                  disabled={!selectedLayer}
                >
                  <DownIcon />
                </ToolButton>
                <span className="tool-spacer" />
                <button type="button" className="link-btn" onClick={refreshSources}>
                  Atualizar
                </button>
              </>
            }
          >
            {!activeScene ? (
              <div className="empty-state">
                <p>Nenhuma cena</p>
                <span>Crie uma cena para adicionar fontes.</span>
              </div>
            ) : layers.length === 0 ? (
              <div className="empty-state">
                <p>Sem fontes nesta cena</p>
                <span>Use o + para adicionar.</span>
              </div>
            ) : (
              <>
                {baseLayer ? null : (
                  <p className="hint warn-text">
                    Sem fonte de base: adicione captura de monitor, janela, cor, mídia ou
                    navegador para gerar a prévia.
                  </p>
                )}
                <ul
                  className="list"
                  role="listbox"
                  aria-label="Fontes da cena ativa"
                  onContextMenu={(e) =>
                    openMenu(
                      e,
                      [
                        {
                          id: "adicionar",
                          label: "Adicionar fonte",
                          icon: <PlusIcon />,
                          onSelect: () => {
                            void refreshCameras();
                            setShowAddSource(true);
                          },
                        },
                        {
                          id: "duplicar",
                          label: "Duplicar fonte",
                          icon: <CopyIcon />,
                          disabled: !selectedLayer,
                          onSelect: () => selectedLayer && duplicateLayer(selectedLayer.id),
                        },
                        {
                          id: "propriedades",
                          label: "Propriedades",
                          icon: <GearIcon />,
                          disabled: !selectedLayer,
                          onSelect: () => {
                            if (selectedLayer) abrirProps(selectedLayer);
                          },
                        },
                        { kind: "separator" },
                        {
                          id: "remover",
                          label: "Remover fonte",
                          icon: <TrashIcon />,
                          shortcut: "Del",
                          danger: true,
                          disabled: !selectedLayer,
                          onSelect: () => selectedLayer && removeLayer(selectedLayer.id),
                        },
                      ],
                      "Fontes",
                    )
                  }
                >
                {layers.map((layer, index) => {
                  const isSelected = layer.id === selectedLayerId;
                  return (
                    <li key={layer.id}>
                      <div
                        ref={(el) => {
                          if (el) layerRefs.current.set(layer.id, el);
                          else layerRefs.current.delete(layer.id);
                        }}
                        role="option"
                        aria-selected={isSelected}
                        tabIndex={isSelected || (!selectedLayer && index === 0) ? 0 : -1}
                        className={`list-item layer-item ${isSelected ? "selected" : ""} ${
                          layer.visible ? "" : "hidden-layer"
                        }`}
                        onClick={() => selectLayer(layer.id)}
                        onDoubleClick={() => {
                          selectLayer(layer.id);
                          abrirProps(layer);
                        }}
                        onContextMenu={(e) =>
                          openMenu(
                            e,
                            [
                              {
                                id: "propriedades",
                                label: "Propriedades",
                                icon: <GearIcon />,
                                onSelect: () => {
                                  selectLayer(layer.id);
                                  abrirProps(layer);
                                },
                              },
                              {
                                id: "duplicar",
                                label: "Duplicar",
                                icon: <CopyIcon />,
                                onSelect: () => duplicateLayer(layer.id),
                              },
                              {
                                id: "visibilidade",
                                label: layer.visible ? "Ocultar fonte" : "Mostrar fonte",
                                icon: layer.visible ? <EyeOffIcon /> : <EyeIcon />,
                                onSelect: () => toggleLayer(layer.id),
                              },
                              { kind: "separator" },
                              {
                                id: "remover",
                                label: "Remover fonte",
                                icon: <TrashIcon />,
                                shortcut: "Del",
                                danger: true,
                                onSelect: () => removeLayer(layer.id),
                              },
                            ],
                            layer.name,
                          )
                        }
                        onKeyDown={(e) => handleLayerKey(e, layer, index)}
                        title="A primeira fonte é a base da cena."
                      >
                        <span className={`layer-icon kind-${layer.kind}`}>
                          <KindIcon id={layer.kind} size={14} />
                        </span>
                        <span className="layer-text">
                          <span className="list-main">{layer.name}</span>
                          <span className="list-sub">{layerSubtitle(layer, sources, scenes)}</span>
                        </span>
                        <button
                          type="button"
                          className="eye-btn"
                          aria-label={`${layer.visible ? "Ocultar" : "Mostrar"} ${layer.name}`}
                          aria-pressed={layer.visible}
                          title={layer.visible ? "Ocultar fonte" : "Mostrar fonte"}
                          onClick={(e) => {
                            e.stopPropagation();
                            toggleLayer(layer.id);
                          }}
                        >
                          {layer.visible ? <EyeIcon /> : <EyeOffIcon />}
                        </button>
                        <button
                          type="button"
                          className="row-action"
                          aria-label={`Remover ${layer.name}`}
                          title="Remover fonte (Delete)"
                          onClick={(e) => {
                            e.stopPropagation();
                            removeLayer(layer.id);
                          }}
                        >
                          <TrashIcon />
                        </button>
                      </div>
                    </li>
                  );
                })}
                </ul>
              </>
            )}
          </Panel>

          <Splitter
            axis="y"
            label="Altura de Fontes"
            onDrag={(d) => setLayout((l) => ({ ...l, fontes: clamp(l.fontes + d, 120, 760) }))}
            onReset={() => setLayout((l) => ({ ...l, fontes: LAYOUT_PADRAO.fontes }))}
          />

          <Panel title="Mixer de áudio" aside={status.phase === "live" ? "no ar" : "prévia"}>
            <div className="mixer-row">
              <div className="mixer-head">
                <span className="mixer-name">Computador</span>
                <span className="mixer-dev" title={desktopDevice}>
                  {desktopDevice || "Desligado"}
                </span>
              </div>
              <span className="mixer-db">
                {levels.desktop > 0 ? `${toDb(levels.desktop).toFixed(1)} dB` : "−∞ dB"}
              </span>
              <LevelMeter value={levels.desktop} muted={cfg.desktopMuted || !cfg.audioDesktopId} />
              <div className="mixer-controls">
                <button
                  type="button"
                  className={`icon-btn ${!cfg.desktopMuted && cfg.audioDesktopId ? "on" : ""}`}
                  onClick={() => patch({ desktopMuted: !cfg.desktopMuted })}
                  disabled={!cfg.audioDesktopId}
                  aria-label={
                    cfg.desktopMuted ? "Ativar som do computador" : "Silenciar som do computador"
                  }
                  title={cfg.desktopMuted ? "Ativar" : "Silenciar"}
                >
                  {cfg.desktopMuted || !cfg.audioDesktopId ? "Mudo" : "On"}
                </button>
                <button
                  type="button"
                  className="link-btn mixer-filters"
                  onClick={() => abrirFiltros("desktop")}
                >
                  Filtros{filtrosDesktopAtivos > 0 ? ` · ${filtrosDesktopAtivos}` : ""}
                </button>
                <input
                  type="range"
                  min={0}
                  max={150}
                  step={5}
                  value={Math.round(cfg.desktopGain * 100)}
                  onChange={(e) => patch({ desktopGain: Number(e.target.value) / 100 })}
                  disabled={!cfg.audioDesktopId}
                  aria-label="Volume do som do computador"
                />
                <span className="gain">{Math.round(cfg.desktopGain * 100)}%</span>
              </div>
            </div>

            <div className="mixer-row">
              <div className="mixer-head">
                <span className="mixer-name">Microfone</span>
                <span className="mixer-dev" title={micDevice}>
                  {micDevice || "Desligado"}
                </span>
              </div>
              <span className="mixer-db">
                {levels.mic > 0 ? `${toDb(levels.mic).toFixed(1)} dB` : "−∞ dB"}
              </span>
              <LevelMeter value={levels.mic} muted={cfg.micMuted || !cfg.audioMicId} />
              <div className="mixer-controls">
                <button
                  type="button"
                  className={`icon-btn ${!cfg.micMuted && cfg.audioMicId ? "on" : ""}`}
                  onClick={() => patch({ micMuted: !cfg.micMuted })}
                  disabled={!cfg.audioMicId}
                  aria-label={cfg.micMuted ? "Ativar microfone" : "Silenciar microfone"}
                  title={cfg.micMuted ? "Ativar" : "Silenciar"}
                >
                  {cfg.micMuted || !cfg.audioMicId ? "Mudo" : "On"}
                </button>
                <button
                  type="button"
                  className="link-btn mixer-filters"
                  onClick={() => abrirFiltros("mic")}
                >
                  Filtros{filtrosMicAtivos > 0 ? ` · ${filtrosMicAtivos}` : ""}
                </button>
                <input
                  type="range"
                  min={0}
                  max={150}
                  step={5}
                  value={Math.round(cfg.micGain * 100)}
                  onChange={(e) => patch({ micGain: Number(e.target.value) / 100 })}
                  disabled={!cfg.audioMicId}
                  aria-label="Volume do microfone"
                />
                <span className="gain">{Math.round(cfg.micGain * 100)}%</span>
              </div>
            </div>

            <button type="button" className="link-btn" onClick={abrirConfigAudio}>
              Trocar dispositivos
            </button>
          </Panel>
        </div>

        <Splitter
          axis="x"
          label="Largura da coluna esquerda"
          onDrag={(d) => setLayout((l) => ({ ...l, left: clamp(l.left + d, 220, 560) }))}
          onReset={() => setLayout((l) => ({ ...l, left: LAYOUT_PADRAO.left }))}
        />

        {/* ------------------------------ centro ------------------------------ */}
        <div className={"col-center" + (bottomTab === "chat" ? " chat-open" : "")}>
          <div className="preview-card">
            <div className="preview-head">
              <span className="panel-title">Prévia</span>
              <span className="preview-meta" title={`${activeScene?.name ?? ""} — ${previewSourceLabel}`}>
                {activeScene ? activeScene.name : "Sem cena"} · {previewSourceLabel} · {cfg.width}×
                {cfg.height}
              </span>
            </div>
            <div className="preview-stage">
              <div
                className="preview-frame"
                style={{ "--ar": previewRatio } as CSSProperties}
                onContextMenu={(e) =>
                  openMenu(
                    e,
                    [
                      {
                        id: "adicionar",
                        label: "Adicionar fonte",
                        icon: <PlusIcon />,
                        onSelect: () => {
                          void refreshCameras();
                          setShowAddSource(true);
                        },
                      },
                      {
                        id: "config",
                        label: "Configurações",
                        icon: <GearIcon />,
                        onSelect: () => setShowSettings(true),
                      },
                    ],
                    "Prévia",
                  )
                }
              >
                <img
                  alt="Prévia da cena ativa"
                  src={`${PREVIEW_URL}?t=${previewTick}`}
                  onError={() => setPreviewBroken(true)}
                  onLoad={() => setPreviewBroken(false)}
                  draggable={false}
                  style={{ opacity: previewBroken ? 0 : 1 }}
                />
                {previewBroken ? (
                  <div className="preview-empty">
                    <strong>Sem prévia</strong>
                    <span>Confira a fonte de tela ou janela da cena ativa.</span>
                  </div>
                ) : null}
                {status.phase === "live" ? <span className="live-badge">AO VIVO</span> : null}
              </div>
            </div>
            <div className="stats-strip">
              <div>
                <span>FPS</span>
                <strong>{stats ? stats.fps.toFixed(0) : "—"}</strong>
              </div>
              <div>
                <span>Bitrate</span>
                <strong>{stats ? `${(stats.bitrateKbps / 1000).toFixed(1)} Mbps` : "—"}</strong>
              </div>
              <div>
                <span>Quedas</span>
                <strong className={stats && stats.dropped > 0 ? "warn-text" : ""}>
                  {stats ? stats.dropped : "—"}
                </strong>
              </div>
              <div>
                <span>Tamanho</span>
                <strong>{stats ? fmtBytes(stats.sizeBytes) : "—"}</strong>
              </div>
              <div>
                <span>Velocidade</span>
                <strong>{stats ? `${stats.speed.toFixed(2)}×` : "—"}</strong>
              </div>
            </div>
          </div>

          <div className="bottom-dock">
            <div className="bottom-tabs" role="tablist" aria-label="Painel inferior">
              <button
                type="button"
                role="tab"
                aria-selected={bottomTab === "log"}
                onClick={() => setBottomTab("log")}
              >
                Registro
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={bottomTab === "chat"}
                onClick={() => setBottomTab("chat")}
              >
                Chat
              </button>
            </div>
            <div className="bottom-body">
              {bottomTab === "log" ? (
                <Panel
                  title="Registro"
                  className="fill log-panel"
                  aside={<span className="muted">{logs.length} linhas</span>}
                >
                  <div
                    className="log"
                    ref={logRef}
                    role="log"
                    aria-live="polite"
                    onContextMenu={(e) =>
                      openMenu(
                        e,
                        [
                          {
                            id: "copiar",
                            label: "Copiar registro",
                            icon: <CopyIcon />,
                            disabled: logs.length === 0,
                            onSelect: async () => {
                              const texto = logs
                                .map(
                                  (l) =>
                                    `${new Date(l.t).toLocaleTimeString("pt-BR")} [${l.level}] ${l.msg}`,
                                )
                                .join("\n");
                              try {
                                await navigator.clipboard.writeText(texto);
                                pushLog("info", "Registro copiado para a área de transferência.");
                              } catch (erro) {
                                pushLog("warn", `Não foi possível copiar o registro: ${erro}`);
                              }
                            },
                          },
                          {
                            id: "limpar",
                            label: "Limpar registro",
                            icon: <TrashIcon />,
                            danger: true,
                            disabled: logs.length === 0,
                            onSelect: () => setLogs([]),
                          },
                        ],
                        "Registro",
                      )
                    }
                  >
                    {logs.length === 0 ? (
                      <p className="muted small">
                        Os eventos do encoder, da rede e do áudio aparecem aqui.
                      </p>
                    ) : (
                      logs.map((line, i) => (
                        <div key={`${line.t}-${i}`} className={`log-line ${line.level}`}>
                          <span className="log-time">
                            {new Date(line.t).toLocaleTimeString("pt-BR", { hour12: false })}
                          </span>
                          <span className="log-msg">{line.msg}</span>
                        </div>
                      ))
                    )}
                  </div>
                </Panel>
              ) : null}
              <div
                className="chat-holder"
                style={{ display: bottomTab === "chat" ? "flex" : "none" }}
              >
                <div className="chat-embed-bar">
                  <div className="segmented" role="tablist" aria-label="Modo do chat">
                    <button
                      type="button"
                      role="tab"
                      aria-selected={activeChatMode === "interno"}
                      className={activeChatMode === "interno" ? "active" : ""}
                      onClick={() => setChatMode("interno")}
                    >
                      Interno
                    </button>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={activeChatMode === "restream"}
                      className={activeChatMode === "restream" ? "active" : ""}
                      onClick={() => setChatMode("restream")}
                    >
                      Restream
                    </button>
                  </div>
                  {activeChatMode === "restream" ? (
                    <>
                      <input
                        className="input chat-embed-input"
                        value={chatUrlValue}
                        placeholder="https://chat.restream.io/embed?token=…"
                        spellCheck={false}
                        autoComplete="off"
                        aria-label="URL do embed do chat do Restream"
                        onChange={(e) => setChatUrlDraft(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") abrirChatEmbed();
                        }}
                      />
                      <button
                        type="button"
                        className="chat-btn"
                        onClick={abrirChatEmbed}
                        disabled={!isRestreamChatUrl(chatUrlValue)}
                      >
                        Abrir
                      </button>
                      <button
                        type="button"
                        className="chat-btn"
                        title="Abre o painel do Restream no navegador"
                        onClick={() =>
                          invoke("open_restream").catch((e) => pushLog("warn", String(e)))
                        }
                      >
                        Abrir no navegador
                      </button>
                      {chatUrlValue.trim() !== "" && !isRestreamChatUrl(chatUrlValue) ? (
                        <span className="chat-embed-hint" role="status">
                          URL inválida. Use https://chat.restream.io/embed?token=…
                        </span>
                      ) : null}
                    </>
                  ) : null}
                </div>

                {activeChatMode === "restream" ? (
                  isRestreamChatUrl(cfg.restreamChatUrl) ? (
                    <iframe
                      className="chat-embed"
                      src={cfg.restreamChatUrl}
                      title="Chat do Restream"
                      allow="clipboard-write"
                      referrerPolicy="no-referrer"
                    />
                  ) : (
                    <div className="chat-embed-empty">
                      <p>
                        Cole a URL do embed do Restream (Chat Settings → Embed chat). Ela
                        permite responder no chat.
                      </p>
                    </div>
                  )
                ) : null}

                <div
                  className="chat-internal"
                  style={{ display: activeChatMode === "interno" ? "flex" : "none" }}
                >
                  <ChatDock
                    token={cfg.restreamToken}
                    onOpenSettings={() => setShowSettings(true)}
                  />
                </div>
              </div>
            </div>
          </div>
        </div>

        <Splitter
          axis="x"
          label="Largura da coluna direita"
          onDrag={(d) => setLayout((l) => ({ ...l, right: clamp(l.right - d, 260, 600) }))}
          onReset={() => setLayout((l) => ({ ...l, right: LAYOUT_PADRAO.right }))}
        />

        {/* ------------------------------ direita ------------------------------ */}
        <div className="col-right">
          <Panel
            title="Propriedades"
            id="painel-propriedades"
            aside={
              selectedLayer
                ? layerKindLabel(selectedLayer, scenes)
                : undefined
            }
          >
            {!selectedLayer ? (
              <div className="empty-state">
                <p>Nenhuma fonte selecionada</p>
                <span>Selecione uma fonte em Fontes.</span>
              </div>
            ) : (
              <>
                <div className="prop-head">
                  <span className={`layer-icon kind-${selectedLayer.kind}`}>
                    <KindIcon id={selectedLayer.kind} size={15} />
                  </span>
                  <div className="layer-text">
                    <span className="list-main">{selectedLayer.name}</span>
                    <span className="list-sub">
                      {layerKindLabel(selectedLayer, scenes)}
                    </span>
                  </div>
                </div>
                <div className="row">
                  <span>Visível</span>
                  <Toggle
                    checked={selectedLayer.visible}
                    onChange={() => toggleLayer(selectedLayer.id)}
                    label={selectedLayer.visible ? "Ocultar fonte" : "Mostrar fonte"}
                  />
                </div>
                <div className="row">
                  <span>Opacidade</span>
                  <span className="gain">{Math.round(selectedLayer.opacity * 100)}%</span>
                </div>
                <div className="row">
                  <span>Tamanho</span>
                  <span className="gain">
                    {selectedLayer.width === 0 && selectedLayer.height === 0
                      ? "0 × 0 (tela inteira)"
                      : `${selectedLayer.width} × ${selectedLayer.height}`}
                  </span>
                </div>
                <button
                  type="button"
                  className="btn full"
                  onClick={() => abrirProps(selectedLayer)}
                >
                  Propriedades…
                </button>
              </>
            )}
          </Panel>

          <Panel
            title="Transmissão"
            aside={
              destinoConfigurado ? (provider === "restream" ? "Restream" : "RTMP") : "sem chave"
            }
          >
            <div className="format-bar">
              <div className="segmented" role="group" aria-label="Formato do vídeo">
                <button
                  type="button"
                  className={cfg.layout === "vertical" ? "active" : ""}
                  onClick={() => changeLayout("vertical")}
                >
                  9:16
                </button>
                <button
                  type="button"
                  className={cfg.layout === "landscape" ? "active" : ""}
                  onClick={() => changeLayout("landscape")}
                >
                  16:9
                </button>
              </div>
              <div className="chip-group">
                <span className="chip-label">Resolução</span>
                <div className="chips" role="group" aria-label="Resolução">
                  <button
                    type="button"
                    className={`chip ${sizeClass(cfg) === "720" ? "active" : ""}`}
                    onClick={() => applyPreset("720", cfg.fps)}
                  >
                    720p
                  </button>
                  <button
                    type="button"
                    className={`chip ${sizeClass(cfg) === "1080" ? "active" : ""}`}
                    onClick={() => applyPreset("1080", cfg.fps)}
                  >
                    1080p
                  </button>
                </div>
              </div>
              <div className="chip-group">
                <span className="chip-label">Quadros</span>
                <div className="chips" role="group" aria-label="Quadros por segundo">
                  {[30, 60].map((fps) => (
                    <button
                      key={fps}
                      type="button"
                      className={`chip ${cfg.fps === fps ? "active" : ""}`}
                      onClick={() => applyPreset(sizeClass(cfg), fps)}
                    >
                      {fps} fps
                    </button>
                  ))}
                </div>
              </div>
            </div>

            {destinoConfigurado ? (
              <div className="stream-target">
                <span className={`stream-target-badge ${provider}`}>
                  {provider === "restream" ? "Restream" : "RTMP"}
                </span>
                <span className="stream-target-key" title="Chave salva">
                  {mascararChave(cfg.streamKey)}
                </span>
                <button type="button" className="link-btn" onClick={abrirConfigTransmissao}>
                  Alterar
                </button>
              </div>
            ) : (
              <div className="notice">
                <strong>Falta a chave de transmissão</strong>
                <p>
                  Abra as configurações para colar a chave do Restream. Sem chave, o app grava
                  localmente.
                </p>
                <button type="button" className="btn btn-ghost" onClick={abrirConfigTransmissao}>
                  Configurar transmissão
                </button>
              </div>
            )}

            <label className="field">
              <span>Encoder</span>
              <select
                className="input"
                value={cfg.encoder}
                onChange={(e) => patch({ encoder: e.target.value })}
              >
                <option value="auto">Automático (recomendado)</option>
                {encoders.map((enc) => (
                  <option key={enc.id} value={enc.id} disabled={!enc.available}>
                    {enc.label}
                    {enc.available ? "" : " — indisponível"}
                  </option>
                ))}
              </select>
              <p className="hint">
                {cfg.encoder === "auto"
                  ? "Escolhe a melhor GPU disponível e cai para CPU se precisar."
                  : "Se falhar, o app volta para o automático na próxima tentativa."}
              </p>
            </label>

            <label className="field">
              <span>Bitrate de vídeo</span>
              <div className="input-row">
                <input
                  type="range"
                  min={1500}
                  max={12000}
                  step={250}
                  value={cfg.bitrateKbps}
                  aria-label="Bitrate de vídeo"
                  onChange={(e) => patch({ bitrateKbps: Number(e.target.value) })}
                />
                <span className="gain">{cfg.bitrateKbps} kbps</span>
              </div>
              {cfg.bitrateKbps > 6000 ? (
                <p className="hint warn-text">
                  Acima de 6000 kbps a Twitch pode recusar o vídeo e os espectadores veem o Erro
                  #1000. Use até 6000.
                </p>
              ) : null}
            </label>
            <p className="hint">
              O Erro #1000 costuma ser do player: bitrate acima do limite, cache/cookies ou
              extensão do navegador. Nem sempre significa que a transmissão caiu.
            </p>

            <label className="field">
              <span>Intervalo de keyframe</span>
              <select
                className="input"
                value={cfg.keyframeSecs}
                onChange={(e) => patch({ keyframeSecs: Number(e.target.value) })}
              >
                <option value={1}>1 segundo</option>
                <option value={2}>2 segundos</option>
                <option value={4}>4 segundos</option>
              </select>
              {cfg.keyframeSecs > 2 ? (
                <p className="hint warn-text">A Twitch recomenda keyframe de até 2 s.</p>
              ) : null}
            </label>
          </Panel>

          <Panel title="Gravação local">
            <label className="row">
              <span>Gravar enquanto transmite</span>
              <Toggle
                checked={cfg.recordEnabled}
                onChange={(v) => patch({ recordEnabled: v })}
                label="Gravar enquanto transmite"
              />
            </label>
            <label className="field">
              <span>Pasta de gravação</span>
              <input
                className="input"
                value={cfg.recordDir}
                onChange={(e) => patch({ recordDir: e.target.value })}
                spellCheck={false}
              />
            </label>
            <button
              type="button"
              className="btn btn-ghost full"
              onClick={() => invoke("open_record_dir").catch((e) => pushLog("warn", String(e)))}
            >
              Abrir pasta
            </button>
            <p className="hint">
              Grava em <code>.mkv</code> com o mesmo vídeo já codificado para a live.
            </p>
          </Panel>
        </div>
      </main>

      <footer className="footer">
        <div className="footer-hint">{footerHint}</div>
        <div className="footer-actions">
          <button
            type="button"
            className={`btn btn-ghost record-toggle ${cfg.recordEnabled ? "on" : ""}`}
            aria-pressed={cfg.recordEnabled}
            onClick={() => patch({ recordEnabled: !cfg.recordEnabled })}
            title="A gravação local começa junto com a transmissão"
          >
            <RecordIcon />
            {cfg.recordEnabled ? "Gravação ativa" : "Ativar gravação"}
          </button>
          <button
            type="button"
            className={`btn btn-primary big ${isRunning ? "hidden" : ""}`}
            onClick={start}
            disabled={!canStart || busy}
            title={
              hasStreamTarget
                ? "Inicia a transmissão para o servidor RTMP"
                : "Sem stream key: usa a gravação local"
            }
          >
            {primaryLabel}
          </button>
          {isRunning ? (
            <button type="button" className="btn btn-stop big" onClick={stop} disabled={busy}>
              Parar transmissão
            </button>
          ) : null}
        </div>
      </footer>

      {showSettings ? (
        <Modal title="Configurações" wide onClose={closeSettings}>
          <div className="settings-body">
            <nav className="settings-nav" aria-label="Seções das configurações">
              {SETTINGS_TABS.map((aba) => (
                <button
                  key={aba.id}
                  type="button"
                  className={`settings-tab ${settingsTab === aba.id ? "active" : ""}`}
                  aria-current={settingsTab === aba.id ? "page" : undefined}
                  onClick={() => {
                    setSettingsTab(aba.id);
                    setCapturandoAtalho(null);
                  }}
                >
                  <span className="settings-tab-ico">{aba.icon}</span>
                  {aba.label}
                </button>
              ))}
            </nav>
            <div className="settings-pane" ref={settingsPaneRef}>
              {settingsTab === "geral" ? (
                <>
                  <section className="settings-group">
                    <h3>Geral</h3>
                    <label className="row">
                      <span>Prévia ao vivo</span>
                      <Toggle
                        checked={cfg.previewEnabled}
                        onChange={(v) => patch({ previewEnabled: v })}
                        label="Prévia ao vivo"
                      />
                    </label>
                    <p className="hint">Reinicia a prévia ao mudar.</p>
                    <div className="input-row">
                      <button
                        type="button"
                        className="btn btn-ghost"
                        onClick={() =>
                          void invoke("open_config_dir").catch((e) =>
                            pushLog("warn", String(e)),
                          )
                        }
                      >
                        Abrir pasta de configuração
                      </button>
                      <button
                        type="button"
                        className="btn btn-ghost"
                        onClick={() => {
                          if (!resetConfirm) {
                            setResetConfirm(true);
                            return;
                          }
                          setResetConfirm(false);
                          invoke<AppConfig>("reset_config")
                            .then((r) => {
                              setCfg(withSceneLink(r));
                              pushLog("info", "Configurações restauradas ao padrão.");
                            })
                            .catch((e) => pushLog("error", String(e)));
                        }}
                      >
                        {resetConfirm ? "Confirmar?" : "Restaurar padrões"}
                      </button>
                    </div>
                    <p className="hint">As cenas são mantidas. Clique duas vezes para confirmar.</p>
                  </section>
                  <section className="settings-group">
                    <h3>Sobre</h3>
                    <p className="hint">Kairós Studio {env?.version ?? "—"}</p>
                    <p className="hint">
                      FFmpeg: <code>{env?.ffmpeg ?? "não encontrado"}</code>
                    </p>
                    {env?.ffmpegVersion ? <p className="hint">{env.ffmpegVersion}</p> : null}
                  </section>
                </>
              ) : null}

              {settingsTab === "aparencia" ? (
                <>
                  <section className="settings-group">
                    <h3>Tema</h3>
                    <div className="segmented" role="group" aria-label="Tema">
                      <button
                        type="button"
                        className={cfg.theme === "escuro" ? "active" : ""}
                        onClick={() => patch({ theme: "escuro" })}
                      >
                        Escuro
                      </button>
                      <button
                        type="button"
                        className={cfg.theme === "claro" ? "active" : ""}
                        onClick={() => patch({ theme: "claro" })}
                      >
                        Claro
                      </button>
                    </div>
                  </section>
                  <section className="settings-group">
                    <h3>Cor de destaque</h3>
                    <div className="accent-row" role="group" aria-label="Cor de destaque">
                      {Object.entries(ACCENTS).map(([id, rgb]) => (
                        <button
                          key={id}
                          type="button"
                          className={`accent-dot ${cfg.accent === id ? "active" : ""}`}
                          style={{ background: `rgb(${rgb})` }}
                          aria-label={`Acento ${ACCENT_LABELS[id]}`}
                          title={ACCENT_LABELS[id]}
                          onClick={() => patch({ accent: id as AppConfig["accent"] })}
                        />
                      ))}
                    </div>
                  </section>
                  <section className="settings-group">
                    <h3>Densidade</h3>
                    <div className="segmented" role="group" aria-label="Densidade">
                      <button
                        type="button"
                        className={cfg.density !== "compacto" ? "active" : ""}
                        onClick={() => patch({ density: "conforto" })}
                      >
                        Conforto
                      </button>
                      <button
                        type="button"
                        className={cfg.density === "compacto" ? "active" : ""}
                        onClick={() => patch({ density: "compacto" })}
                      >
                        Compacto
                      </button>
                    </div>
                  </section>
                  <section className="settings-group">
                    <h3>Escala da interface</h3>
                    <div className="input-row">
                      <input
                        type="range"
                        min={0.85}
                        max={1.25}
                        step={0.05}
                        value={cfg.uiScale}
                        aria-label="Escala da interface"
                        onChange={(e) => patch({ uiScale: Number(e.target.value) })}
                      />
                      <span className="gain">{Math.round(cfg.uiScale * 100)}%</span>
                    </div>
                  </section>
                </>
              ) : null}

              {settingsTab === "saida" ? (
                <section className="settings-group" id="cfg-saida">
                  <h3>Gravação</h3>
                  <label className="row">
                    <span>Gravar enquanto transmite</span>
                    <Toggle
                      checked={cfg.recordEnabled}
                      onChange={(v) => patch({ recordEnabled: v })}
                      label="Gravar enquanto transmite"
                    />
                  </label>
                  <label className="field">
                    <span>Pasta de gravação</span>
                    <div className="input-row">
                      <input
                        className="input"
                        value={cfg.recordDir}
                        onChange={(e) => patch({ recordDir: e.target.value })}
                        spellCheck={false}
                      />
                      <button
                        type="button"
                        className="btn btn-ghost"
                        onClick={() => {
                          void invoke<string | null>("pick_folder", {
                            initial: cfg.recordDir,
                          })
                            .then((dir) => {
                              if (dir) patch({ recordDir: dir });
                            })
                            .catch((e) => pushLog("warn", String(e)));
                        }}
                      >
                        Escolher pasta
                      </button>
                    </div>
                  </label>
                  <div className="field">
                    <span>Formato</span>
                    <div className="segmented" role="group" aria-label="Formato de gravação">
                      <button
                        type="button"
                        className={cfg.recordFormat !== "mp4" ? "active" : ""}
                        onClick={() => patch({ recordFormat: "mkv" })}
                      >
                        MKV
                      </button>
                      <button
                        type="button"
                        className={cfg.recordFormat === "mp4" ? "active" : ""}
                        onClick={() => patch({ recordFormat: "mp4" })}
                      >
                        MP4
                      </button>
                    </div>
                    <p className="hint">
                      MP4 pode ficar sem índice se o app fechar de forma abrupta; MKV é o
                      recomendado.
                    </p>
                  </div>
                  <label className="field">
                    <span>Encoder</span>
                    <select
                      className="input"
                      value={cfg.encoder}
                      onChange={(e) => patch({ encoder: e.target.value })}
                    >
                      <option value="auto">Automático (recomendado)</option>
                      {encoders.map((enc) => (
                        <option key={enc.id} value={enc.id} disabled={!enc.available}>
                          {enc.label}
                          {enc.available ? "" : " — indisponível"}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label className="field">
                    <span>Bitrate de vídeo</span>
                    <div className="input-row">
                      <input
                        type="range"
                        min={1500}
                        max={12000}
                        step={250}
                        value={cfg.bitrateKbps}
                        aria-label="Bitrate de vídeo"
                        onChange={(e) => patch({ bitrateKbps: Number(e.target.value) })}
                      />
                      <span className="gain">{cfg.bitrateKbps} kbps</span>
                    </div>
                    {cfg.bitrateKbps > 6000 ? (
                      <p className="hint warn-text">
                        Acima de 6000 kbps a Twitch pode recusar o vídeo e os espectadores veem o
                        Erro #1000. Use até 6000.
                      </p>
                    ) : null}
                  </label>
                  <label className="field">
                    <span>Intervalo de keyframe</span>
                    <select
                      className="input"
                      value={cfg.keyframeSecs}
                      onChange={(e) => patch({ keyframeSecs: Number(e.target.value) })}
                    >
                      <option value={1}>1 segundo</option>
                      <option value={2}>2 segundos</option>
                      <option value={4}>4 segundos</option>
                    </select>
                    {cfg.keyframeSecs > 2 ? (
                      <p className="hint warn-text">A Twitch recomenda keyframe de até 2 s.</p>
                    ) : null}
                  </label>
                </section>
              ) : null}

              {settingsTab === "video" ? (
                <section className="settings-group" id="cfg-video">
                  <h3>Vídeo</h3>
                  <div className="segmented" role="group" aria-label="Formato do vídeo">
                    <button
                      type="button"
                      className={cfg.layout === "vertical" ? "active" : ""}
                      onClick={() => changeLayout("vertical")}
                    >
                      9:16 vertical
                    </button>
                    <button
                      type="button"
                      className={cfg.layout === "landscape" ? "active" : ""}
                      onClick={() => changeLayout("landscape")}
                    >
                      16:9 horizontal
                    </button>
                  </div>
                  <div className="chip-group">
                    <span className="chip-label">Resolução</span>
                    <div className="chips" role="group" aria-label="Resolução">
                      <button
                        type="button"
                        className={`chip ${sizeClass(cfg) === "720" ? "active" : ""}`}
                        onClick={() => applyPreset("720", cfg.fps)}
                      >
                        720p
                      </button>
                      <button
                        type="button"
                        className={`chip ${sizeClass(cfg) === "1080" ? "active" : ""}`}
                        onClick={() => applyPreset("1080", cfg.fps)}
                      >
                        1080p
                      </button>
                    </div>
                  </div>
                  <div className="chip-group">
                    <span className="chip-label">Quadros</span>
                    <div className="chips" role="group" aria-label="Quadros por segundo">
                      {[30, 60].map((fps) => (
                        <button
                          key={fps}
                          type="button"
                          className={`chip ${cfg.fps === fps ? "active" : ""}`}
                          onClick={() => applyPreset(sizeClass(cfg), fps)}
                        >
                          {fps} fps
                        </button>
                      ))}
                    </div>
                  </div>
                  <p className="hint">
                    Saída atual: <strong>{cfg.width}×{cfg.height}</strong> a {cfg.fps} fps
                  </p>
                  <div className="field">
                    <span>Enquadramento</span>
                    <div className="segmented" role="group" aria-label="Enquadramento">
                      <button
                        type="button"
                        className={cfg.fitMode !== "fill" ? "active" : ""}
                        onClick={() => patch({ fitMode: "fit" })}
                      >
                        Ajustar
                      </button>
                      <button
                        type="button"
                        className={cfg.fitMode === "fill" ? "active" : ""}
                        onClick={() => patch({ fitMode: "fill" })}
                      >
                        Preencher
                      </button>
                    </div>
                  </div>
                  <label className="row">
                    <span>Mostrar cursor do mouse</span>
                    <Toggle
                      checked={cfg.drawMouse}
                      onChange={(v) => {
                        if (baseLayer) updateLayer(baseLayer.id, { drawMouse: v });
                        else patch({ drawMouse: v });
                      }}
                      label="Mostrar cursor do mouse"
                    />
                  </label>
                </section>
              ) : null}

              {settingsTab === "atalhos" ? (
                <section className="settings-group">
                  <h3>Teclas de atalho</h3>
                  <div className="hotkey-list">
                    {HOTKEY_ROWS.map(([id, rotulo]) => (
                      <div className="hotkey-row" key={id}>
                        <span>{rotulo}</span>
                        <kbd>{capturandoAtalho === id ? "…" : cfg.hotkeys?.[id] || "—"}</kbd>
                        {capturandoAtalho === id ? (
                          <>
                            <span className="hint hotkey-capture">Pressione uma tecla…</span>
                            <button
                              type="button"
                              className="btn btn-ghost hotkey-btn"
                              onClick={() => setCapturandoAtalho(null)}
                            >
                              Cancelar
                            </button>
                          </>
                        ) : (
                          <>
                            <button
                              type="button"
                              className="btn btn-ghost hotkey-btn"
                              onClick={() => setCapturandoAtalho(id)}
                            >
                              Definir
                            </button>
                            <button
                              type="button"
                              className="btn btn-ghost hotkey-btn"
                              onClick={() =>
                                patch({ hotkeys: { ...(cfg.hotkeys ?? {}), [id]: "" } })
                              }
                            >
                              Limpar
                            </button>
                          </>
                        )}
                      </div>
                    ))}
                  </div>
                  <p className="hint">
                    Funcionam mesmo com o Kairós Studio em segundo plano (teclas F ou combos
                    com Ctrl/Alt/Shift). Combos de uma tecla comum valem só com o app em foco.
                  </p>
                </section>
              ) : null}

              {settingsTab === "acessibilidade" ? (
                <section className="settings-group">
                  <h3>Acessibilidade</h3>
                  <label className="row">
                    <span>Reduzir movimento</span>
                    <Toggle
                      checked={cfg.reduceMotion}
                      onChange={(v) => patch({ reduceMotion: v })}
                      label="Reduzir movimento"
                    />
                  </label>
                  <label className="row">
                    <span>Alto contraste</span>
                    <Toggle
                      checked={cfg.highContrast}
                      onChange={(v) => patch({ highContrast: v })}
                      label="Alto contraste"
                    />
                  </label>
                  <div className="field">
                    <span>Escala da interface</span>
                    <div className="input-row">
                      <input
                        type="range"
                        min={0.85}
                        max={1.25}
                        step={0.05}
                        value={cfg.uiScale}
                        aria-label="Escala da interface (acessibilidade)"
                        onChange={(e) => patch({ uiScale: Number(e.target.value) })}
                      />
                      <span className="gain">{Math.round(cfg.uiScale * 100)}%</span>
                    </div>
                  </div>
                  <p className="hint">A prévia usa o mesmo contraste do tema.</p>
                </section>
              ) : null}

              {settingsTab === "avancado" ? (
                <section className="settings-group">
                  <h3>Avançado</h3>
                  <label className="row">
                    <span>Manter janela sempre no topo</span>
                    <Toggle
                      checked={cfg.alwaysOnTop}
                      onChange={(v) => patch({ alwaysOnTop: v })}
                      label="Manter janela sempre no topo"
                    />
                  </label>
                  <p className="hint">Aplicado assim que salvar.</p>
                  <p className="hint">
                    FFmpeg: <code>{env?.ffmpeg ?? "não encontrado"}</code>
                  </p>
                  <div className="input-row">
                    <button
                      type="button"
                      className="btn btn-ghost"
                      onClick={() =>
                        void invoke("open_record_dir").catch((e) => pushLog("warn", String(e)))
                      }
                    >
                      Abrir pasta de gravação
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost"
                      onClick={() =>
                        void invoke("open_config_dir").catch((e) => pushLog("warn", String(e)))
                      }
                    >
                      Abrir pasta de configuração
                    </button>
                  </div>
                  <p className="hint">Versão {env?.version ?? "—"}</p>
                </section>
              ) : null}

              {settingsTab === "transmissao" ? (
                <section className="settings-group" id="cfg-transmissao">
                  <h3>Transmissão</h3>
            <div className="segmented" role="group" aria-label="Destino da transmissão">
              <button
                type="button"
                className={provider === "restream" ? "active" : ""}
                onClick={() => chooseProvider("restream")}
              >
                Restream
              </button>
              <button
                type="button"
                className={provider === "custom" ? "active" : ""}
                onClick={() => chooseProvider("custom")}
              >
                Outro RTMP
              </button>
            </div>

            {provider === "restream" ? (
              <div className="notice">
                <strong>Chave do Restream</strong>
                <ol className="steps">
                  <li>
                    Abra o Restream e copie sua chave (começa com <code>re_</code>).
                  </li>
                  <li>Cole no campo abaixo. A chave é fixa: cole uma vez e ela fica salva.</li>
                </ol>
                <div className="input-row">
                  <button
                    type="button"
                    className="btn btn-ghost"
                    onClick={() =>
                      invoke("open_restream").catch((e) => pushLog("warn", String(e)))
                    }
                  >
                    Abrir Restream
                  </button>
                  <button
                    type="button"
                    className="link-btn"
                    onClick={() => setRestreamTokenOpen((v) => !v)}
                  >
                    {restreamTokenOpen ? "Ocultar API" : "Tenho token da API"}
                  </button>
                </div>
                {restreamTokenOpen ? (
                  <div className="input-row">
                    <input
                      className="input"
                      type="password"
                      placeholder="token de acesso Restream"
                      value={cfg.restreamToken}
                      onChange={(e) => patch({ restreamToken: e.target.value })}
                      spellCheck={false}
                      autoComplete="off"
                    />
                    <button
                      type="button"
                      className="btn btn-ghost"
                      disabled={restreamBusy || !cfg.restreamToken.trim()}
                      onClick={() => void buscarChaveRestream()}
                    >
                      {restreamBusy ? "Buscando…" : "Buscar chave"}
                    </button>
                  </div>
                ) : null}
                {canais.length > 0 ? (
                  <div className="channel-row" aria-label="Plataformas conectadas no Restream">
                    {canais.map((c) => (
                      <span className="channel-chip" key={c.id} title={c.channelUrl}>
                        {c.platform}
                        {c.displayName ? ` · ${c.displayName}` : ""}
                      </span>
                    ))}
                  </div>
                ) : null}
                <p className="hint">
                  A API exige um app registrado em developers.restream.io e token com escopo
                  stream.read. O chat usa o mesmo token (escopos de chat/leitura). Sem token, use o
                  botão acima e cole a chave.
                </p>
              </div>
            ) : null}

            <label className="field">
              <span>Servidor RTMP</span>
              <input
                className="input"
                placeholder="rtmp://..."
                value={cfg.rtmpUrl}
                onChange={(e) => patch({ rtmpUrl: e.target.value })}
                readOnly={provider === "restream"}
                spellCheck={false}
              />
            </label>
            <label className="field">
              <span>{provider === "restream" ? "Chave do Restream" : "Chave da transmissão"}</span>
              <div className="input-row">
                <input
                  className="input"
                  type={showKey ? "text" : "password"}
                  placeholder={provider === "restream" ? "re_..." : "cole a chave aqui"}
                  value={cfg.streamKey}
                  onChange={(e) => patch({ streamKey: e.target.value })}
                  onPaste={async (e) => {
                    const texto = e.clipboardData.getData("text");
                    if (!texto.trim()) return;
                    if (!/rtmp:\/\/|srt:\/\/\s|\n/.test(texto) && texto.trim().length < 20) return;
                    e.preventDefault();
                    try {
                      const chave = await invoke<string | null>("restream_extract_key", {
                        texto,
                      });
                      if (chave) {
                        patch({ streamKey: chave });
                        pushLog("info", "Chave extraída do texto colado.");
                      } else {
                        pushLog("warn", "Não encontrei uma chave no texto colado.");
                      }
                    } catch (erro) {
                      pushLog("warn", String(erro));
                    }
                  }}
                  spellCheck={false}
                  autoComplete="off"
                />
                <button
                  type="button"
                  className="btn btn-ghost"
                  onClick={() => setShowKey((v) => !v)}
                  aria-label={showKey ? "Ocultar chave" : "Mostrar chave"}
                >
                  {showKey ? "Ocultar" : "Ver"}
                </button>
              </div>
            </label>
            <button
              type="button"
              className="btn btn-ghost"
              title="Volta ao estado inicial: Restream com a URL padrão e sem chave salva"
              onClick={() => {
                patch({ rtmpUrl: "", streamKey: "" });
                setDestino(null);
                setCanais([]);
              }}
            >
              Remover destino
            </button>
                </section>
              ) : null}

              {settingsTab === "audio" ? (
                <section className="settings-group" id="cfg-audio">
                  <h3>Áudio</h3>
            <label className="field">
              <span>Som do computador</span>
              <select
                className="input"
                value={cfg.audioDesktopId}
                onChange={(e) => patch({ audioDesktopId: e.target.value })}
              >
                <option value="">Desligado</option>
                {audio.outputs.map((d) => (
                  <option key={d.id} value={d.id}>
                    {d.name}
                    {d.isDefault ? " (padrão)" : ""}
                  </option>
                ))}
              </select>
            </label>
            <div className="audio-line">
              <LevelMeter
                value={levels.desktop}
                muted={cfg.desktopMuted || !cfg.audioDesktopId}
              />
              <button
                type="button"
                className={`icon-btn ${!cfg.desktopMuted && cfg.audioDesktopId ? "on" : ""}`}
                onClick={() => patch({ desktopMuted: !cfg.desktopMuted })}
                aria-label={
                  cfg.desktopMuted ? "Ativar som do computador" : "Silenciar som do computador"
                }
                title={cfg.desktopMuted ? "Ativar" : "Silenciar"}
              >
                {cfg.desktopMuted || !cfg.audioDesktopId ? "Mudo" : "On"}
              </button>
              <input
                type="range"
                min={0}
                max={150}
                step={5}
                value={Math.round(cfg.desktopGain * 100)}
                onChange={(e) => patch({ desktopGain: Number(e.target.value) / 100 })}
                aria-label="Volume do som do computador"
              />
              <span className="gain">{Math.round(cfg.desktopGain * 100)}%</span>
              <button
                type="button"
                className="icon-btn"
                onClick={() => abrirFiltros("desktop")}
                title="Filtros do som do computador"
                aria-label="Filtros do som do computador"
              >
                Filtros
                {filtrosDesktopAtivos > 0 ? ` · ${filtrosDesktopAtivos}` : ""}
              </button>
            </div>

            <label className="field">
              <span>Microfone</span>
              <select
                className="input"
                value={cfg.audioMicId}
                onChange={(e) => patch({ audioMicId: e.target.value })}
              >
                <option value="">Desligado</option>
                {audio.inputs.map((d) => (
                  <option key={d.id} value={d.id}>
                    {d.name}
                    {d.isDefault ? " (padrão)" : ""}
                  </option>
                ))}
              </select>
            </label>
            <div className="audio-line">
              <LevelMeter value={levels.mic} muted={cfg.micMuted || !cfg.audioMicId} />
              <button
                type="button"
                className={`icon-btn ${!cfg.micMuted && cfg.audioMicId ? "on" : ""}`}
                onClick={() => patch({ micMuted: !cfg.micMuted })}
                aria-label={cfg.micMuted ? "Ativar microfone" : "Silenciar microfone"}
                title={cfg.micMuted ? "Ativar" : "Silenciar"}
              >
                {cfg.micMuted || !cfg.audioMicId ? "Mudo" : "On"}
              </button>
              <input
                type="range"
                min={0}
                max={150}
                step={5}
                value={Math.round(cfg.micGain * 100)}
                onChange={(e) => patch({ micGain: Number(e.target.value) / 100 })}
                aria-label="Volume do microfone"
              />
              <span className="gain">{Math.round(cfg.micGain * 100)}%</span>
              <button
                type="button"
                className="icon-btn"
                onClick={() => abrirFiltros("mic")}
                title="Filtros do microfone"
                aria-label="Filtros do microfone"
              >
                Filtros
                {filtrosMicAtivos > 0 ? ` · ${filtrosMicAtivos}` : ""}
              </button>
            </div>
            <p className="hint">
              Dica: deixe o microfone entre 80% e 120% e o som do jogo perto de 60%.
            </p>
                </section>
              ) : null}
            </div>
          </div>
        </Modal>
      ) : null}

      {filtrosAlvo !== null ? (
        <Modal
          title={`Filtros de áudio — ${filtrosAlvo === "mic" ? "Microfone" : "Computador"}`}
          onClose={() => setFiltrosAlvo(null)}
        >
          <div className="filters-body">
            <div className="filters-list">
              {filtrosDoAlvo.length === 0 ? (
                <p className="hint">Nenhum filtro. Adicione abaixo.</p>
              ) : null}
              {filtrosDoAlvo.map((f, i) => (
                <div key={i} className={`filters-item ${i === filtroSel ? "active" : ""}`}>
                  <button
                    type="button"
                    className={`filters-eye ${f.enabled ? "on" : ""}`}
                    aria-label={
                      f.enabled
                        ? `Desativar ${filtroLabel(f.kind)}`
                        : `Ativar ${filtroLabel(f.kind)}`
                    }
                    title={f.enabled ? "Desativar" : "Ativar"}
                    onClick={() =>
                      gravarFiltros(
                        filtrosDoAlvo.map((x, j) =>
                          j === i ? { ...x, enabled: !x.enabled } : x,
                        ),
                      )
                    }
                  >
                    {f.enabled ? "◉" : "○"}
                  </button>
                  <button
                    type="button"
                    className="filters-name"
                    onClick={() => setFiltroSel(i)}
                  >
                    {filtroLabel(f.kind)}
                  </button>
                </div>
              ))}
              <div className="filters-tools">
                <select
                  className="input"
                  value=""
                  onChange={(e) => {
                    if (!e.target.value) return;
                    if (filtrosDoAlvo.length >= 10) {
                      pushLog("warn", "Limite de 10 filtros por canal.");
                      return;
                    }
                    const lista = [...filtrosDoAlvo, novoFiltro(e.target.value)];
                    gravarFiltros(lista);
                    setFiltroSel(lista.length - 1);
                  }}
                  aria-label="Adicionar filtro"
                >
                  <option value="">+ Adicionar filtro</option>
                  {FILTER_KINDS.map((k) => (
                    <option key={k.id} value={k.id}>
                      {k.label}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  className="icon-btn danger"
                  title="Remover filtro"
                  aria-label="Remover filtro"
                  disabled={filtrosDoAlvo.length === 0}
                  onClick={() => {
                    const lista = filtrosDoAlvo.filter((_, j) => j !== filtroSel);
                    gravarFiltros(lista);
                    setFiltroSel(Math.max(0, filtroSel - 1));
                  }}
                >
                  <TrashIcon />
                </button>
                <button
                  type="button"
                  className="icon-btn"
                  title="Subir"
                  aria-label="Mover para cima"
                  disabled={filtroSel <= 0}
                  onClick={() => {
                    const l = [...filtrosDoAlvo];
                    [l[filtroSel - 1], l[filtroSel]] = [l[filtroSel], l[filtroSel - 1]];
                    gravarFiltros(l);
                    setFiltroSel(filtroSel - 1);
                  }}
                >
                  ↑
                </button>
                <button
                  type="button"
                  className="icon-btn"
                  title="Descer"
                  aria-label="Mover para baixo"
                  disabled={filtroSel >= filtrosDoAlvo.length - 1}
                  onClick={() => {
                    const l = [...filtrosDoAlvo];
                    [l[filtroSel + 1], l[filtroSel]] = [l[filtroSel], l[filtroSel + 1]];
                    gravarFiltros(l);
                    setFiltroSel(filtroSel + 1);
                  }}
                >
                  ↓
                </button>
              </div>
            </div>
            <div className="filters-pane">
              {!filtroSelecionado ? (
                <p className="hint">Selecione um filtro à esquerda.</p>
              ) : (
                <>
                  <p className="hint">{FILTER_HELP[filtroSelecionado.kind]}</p>
                  {filtroSelecionado.kind === "ganho" ? (
                    <FilterParam
                      label="Ganho"
                      value={filtroSelecionado.gainDb}
                      min={-30}
                      max={30}
                      step={0.5}
                      unit=" dB"
                      onChange={(v) => atualizarFiltroSel({ gainDb: v })}
                    />
                  ) : null}
                  {filtroSelecionado.kind === "polaridade" ? (
                    <p className="hint">Sem propriedades disponíveis.</p>
                  ) : null}
                  {filtroSelecionado.kind === "expansor" ? (
                    <>
                      <FilterParam
                        label="Limiar"
                        value={filtroSelecionado.thresholdDb}
                        min={-60}
                        max={0}
                        unit=" dB"
                        onChange={(v) => atualizarFiltroSel({ thresholdDb: v })}
                      />
                      <FilterParam
                        label="Razão"
                        value={filtroSelecionado.ratio}
                        min={1}
                        max={10}
                        step={0.1}
                        unit=":1"
                        onChange={(v) => atualizarFiltroSel({ ratio: v })}
                      />
                      <FilterParam
                        label="Ataque"
                        value={filtroSelecionado.attackMs}
                        min={0.1}
                        max={100}
                        step={0.1}
                        unit=" ms"
                        onChange={(v) => atualizarFiltroSel({ attackMs: v })}
                      />
                      <FilterParam
                        label="Liberação"
                        value={filtroSelecionado.releaseMs}
                        min={5}
                        max={500}
                        unit=" ms"
                        onChange={(v) => atualizarFiltroSel({ releaseMs: v })}
                      />
                    </>
                  ) : null}
                  {filtroSelecionado.kind === "compressor" ? (
                    <>
                      <FilterParam
                        label="Limiar"
                        value={filtroSelecionado.thresholdDb}
                        min={-60}
                        max={0}
                        unit=" dB"
                        onChange={(v) => atualizarFiltroSel({ thresholdDb: v })}
                      />
                      <FilterParam
                        label="Razão"
                        value={filtroSelecionado.ratio}
                        min={1}
                        max={20}
                        step={0.1}
                        unit=":1"
                        onChange={(v) => atualizarFiltroSel({ ratio: v })}
                      />
                      <FilterParam
                        label="Ataque"
                        value={filtroSelecionado.attackMs}
                        min={0.1}
                        max={100}
                        step={0.1}
                        unit=" ms"
                        onChange={(v) => atualizarFiltroSel({ attackMs: v })}
                      />
                      <FilterParam
                        label="Liberação"
                        value={filtroSelecionado.releaseMs}
                        min={5}
                        max={500}
                        unit=" ms"
                        onChange={(v) => atualizarFiltroSel({ releaseMs: v })}
                      />
                      <FilterParam
                        label="Joelho"
                        value={filtroSelecionado.kneeDb}
                        min={0}
                        max={24}
                        unit=" dB"
                        onChange={(v) => atualizarFiltroSel({ kneeDb: v })}
                      />
                      <FilterParam
                        label="Ganho na saída"
                        value={filtroSelecionado.gainDb}
                        min={-30}
                        max={30}
                        step={0.5}
                        unit=" dB"
                        onChange={(v) => atualizarFiltroSel({ gainDb: v })}
                      />
                    </>
                  ) : null}
                  {filtroSelecionado.kind === "limitador" ? (
                    <>
                      <FilterParam
                        label="Limiar"
                        value={filtroSelecionado.thresholdDb}
                        min={-30}
                        max={0}
                        unit=" dB"
                        onChange={(v) => atualizarFiltroSel({ thresholdDb: v })}
                      />
                      <FilterParam
                        label="Liberação"
                        value={filtroSelecionado.releaseMs}
                        min={10}
                        max={1000}
                        unit=" ms"
                        onChange={(v) => atualizarFiltroSel({ releaseMs: v })}
                      />
                    </>
                  ) : null}
                  {filtroSelecionado.kind === "equalizador" ? (
                    <>
                      <FilterParam
                        label="Baixo"
                        value={filtroSelecionado.lowDb}
                        min={-20}
                        max={20}
                        unit=" dB"
                        onChange={(v) => atualizarFiltroSel({ lowDb: v })}
                      />
                      <FilterParam
                        label="Médio"
                        value={filtroSelecionado.midDb}
                        min={-20}
                        max={20}
                        unit=" dB"
                        onChange={(v) => atualizarFiltroSel({ midDb: v })}
                      />
                      <FilterParam
                        label="Alto"
                        value={filtroSelecionado.highDb}
                        min={-20}
                        max={20}
                        unit=" dB"
                        onChange={(v) => atualizarFiltroSel({ highDb: v })}
                      />
                    </>
                  ) : null}
                  {filtroSelecionado.kind === "passa_alta" ? (
                    <FilterParam
                      label="Frequência"
                      value={filtroSelecionado.cutoffHz}
                      min={20}
                      max={500}
                      step={5}
                      unit=" Hz"
                      onChange={(v) => atualizarFiltroSel({ cutoffHz: v })}
                    />
                  ) : null}
                  <button
                    type="button"
                    className="btn btn-ghost"
                    onClick={() =>
                      atualizarFiltroSel({
                        ...novoFiltro(filtroSelecionado.kind),
                        enabled: filtroSelecionado.enabled,
                      })
                    }
                  >
                    Redefinir
                  </button>
                </>
              )}
            </div>
          </div>
        </Modal>
      ) : null}

      {propsAberto && rascunho ? (
        <Modal title={`Propriedades de "${rascunho.name}"`} onClose={fecharProps}>
          <div
            className="props-modal"
            ref={propsModalRef}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !(e.target instanceof HTMLTextAreaElement)) {
                e.preventDefault();
                salvarProps();
              }
            }}
          >
            <div className="props-preview">
              <img
                src={`${PREVIEW_URL}?t=${previewTick}`}
                alt="Prévia da cena"
                onLoad={(e) => {
                  e.currentTarget.style.visibility = "visible";
                }}
                onError={(e) => {
                  e.currentTarget.style.visibility = "hidden";
                }}
              />
              <span>Prévia da cena ao vivo</span>
            </div>
            <div className="props-body">
              <section className="settings-group">
                <h3>Fonte</h3>
              <label className="props-row">
                <span>Nome</span>
                <input
                  className="input"
                  value={rascunho.name}
                  aria-label="Nome da fonte"
                  onChange={(e) => alterarRascunho({ name: e.target.value })}
                />
              </label>

              {rascunho.kind === "window" ? (
                <div className="props-row props-row-wide">
                  <span>Janela</span>
                  <div className="field">
                    <div className="input-row">
                      <input
                        ref={buscaJanelaRef}
                        className="input"
                        placeholder="Filtrar por jogo ou programa…"
                        value={windowFilter}
                        onChange={(e) => setWindowFilter(e.target.value)}
                        aria-label="Filtrar janelas"
                        spellCheck={false}
                      />
                      <button
                        type="button"
                        className="btn btn-ghost"
                        onClick={() => void refreshSources()}
                        title="Recarrega a lista de janelas abertas"
                      >
                        Atualizar lista
                      </button>
                    </div>
                    {!sources.windows.some((w) => w.hwnd === rascunho.windowHwnd) ? (
                      <div className="props-banner" role="status">
                        A janela salva não está aberta agora. Escolha outra para não transmitir
                        tela preta.{" "}
                        <button
                          type="button"
                          className="link-btn"
                          onClick={() => buscaJanelaRef.current?.focus()}
                        >
                          Escolher outra
                        </button>
                      </div>
                    ) : null}
                    <p className="hint">
                      Usa Windows Graphics Capture quando disponível; se o jogo for
                      protegido, use Captura de tela.
                    </p>
                    <div
                      className="list window-picker"
                      role="group"
                      aria-label="Janelas disponíveis"
                    >
                      {filteredWindows.length === 0 ? (
                        <p className="muted small">Nenhuma janela encontrada.</p>
                      ) : (
                        filteredWindows.map((w) => {
                          const ativo = rascunho.windowHwnd === w.hwnd;
                          return (
                            <button
                              key={w.hwnd}
                              type="button"
                              className={`list-item ${ativo ? "selected" : ""}`}
                              aria-pressed={ativo}
                              onClick={() => alterarRascunho({ windowHwnd: w.hwnd })}
                              title={w.title}
                            >
                              <span
                                className={`win-dot ${ativo ? "on" : ""}`}
                                aria-hidden="true"
                              />
                              <span className="layer-text">
                                <span className="list-main">{w.title}</span>
                                <span className="list-sub">
                                  {w.process} · {w.width}×{w.height}
                                </span>
                              </span>
                            </button>
                          );
                        })
                      )}
                    </div>
                  </div>
                </div>
              ) : null}

              {rascunho.kind === "screen" ? (
                <label className="props-row">
                  <span>Monitor</span>
                  <select
                    className="input"
                    value={rascunho.monitorIndex}
                    aria-label="Monitor capturado"
                    onChange={(e) =>
                      alterarRascunho({ monitorIndex: Number(e.target.value) })
                    }
                  >
                    {sources.monitors.length === 0 ? (
                      <option value={rascunho.monitorIndex}>
                        Monitor {rascunho.monitorIndex + 1}
                      </option>
                    ) : (
                      sources.monitors.map((m) => (
                        <option key={m.index} value={m.index}>
                          {m.name} — {m.width}×{m.height}
                          {m.primary ? " (principal)" : ""}
                        </option>
                      ))
                    )}
                  </select>
                </label>
              ) : null}

              {rascunho.kind === "camera" ? (
                <div className="props-row">
                  <span>Câmera</span>
                  <div className="field">
                    <div className="input-row">
                      <select
                        className="input"
                        value={rascunho.deviceId}
                        disabled={cameras.length === 0 && !rascunho.deviceId}
                        onChange={(e) => alterarRascunho({ deviceId: e.target.value })}
                      >
                        <option value="">
                          {cameraBusy
                            ? "Verificando câmeras…"
                            : cameras.length
                              ? "Escolha a câmera"
                              : "Nenhuma câmera detectada"}
                        </option>
                        {cameras.map((name) => (
                          <option key={name} value={name}>
                            {name}
                          </option>
                        ))}
                        {rascunho.deviceId && !cameras.includes(rascunho.deviceId) ? (
                          <option value={rascunho.deviceId}>{rascunho.deviceId}</option>
                        ) : null}
                      </select>
                      <button
                        type="button"
                        className="btn btn-ghost"
                        onClick={() => void refreshCameras()}
                        disabled={cameraBusy}
                      >
                        Atualizar
                      </button>
                    </div>
                    {cameraError ? <p className="hint warn-text">{cameraError}</p> : null}
                  </div>
                </div>
              ) : null}

              {rascunho.kind === "image" || rascunho.kind === "media" ? (
                <div className="props-row props-row-wide">
                  <span>{rascunho.kind === "image" ? "Imagem" : "Vídeo"}</span>
                  <div className="field">
                    <input
                      className="input"
                      readOnly
                      value={rascunho.path}
                      placeholder="Nenhum arquivo escolhido"
                      aria-label="Caminho do arquivo"
                      spellCheck={false}
                    />
                    <div className="input-row">
                      <button
                        type="button"
                        className="btn btn-ghost"
                        onClick={async () => {
                          try {
                            const path = await invoke<string | null>(
                              rascunho.kind === "image" ? "pick_image" : "pick_media",
                            );
                            if (path) alterarRascunho({ path });
                          } catch (error) {
                            pushLog(
                              "warn",
                              `Não foi possível abrir o seletor de arquivo: ${error}`,
                            );
                          }
                        }}
                      >
                        Escolher arquivo
                      </button>
                      <button
                        type="button"
                        className="btn btn-ghost"
                        disabled={!rascunho.path}
                        onClick={() => alterarRascunho({ path: "" })}
                      >
                        Remover
                      </button>
                    </div>
                    <p className="hint">
                      {rascunho.kind === "image"
                        ? "PNG, JPG, WEBP ou GIF. Use PNG com transparência para logo."
                        : "Toca em loop, sem áudio."}
                    </p>
                  </div>
                </div>
              ) : null}

              {rascunho.kind === "slideshow" ? (
                <>
                  <div className="props-row props-row-wide">
                    <span>Pasta</span>
                    <div className="field">
                      <input
                        className="input"
                        readOnly
                        value={rascunho.path}
                        placeholder="Nenhuma pasta"
                        aria-label="Pasta das imagens"
                        spellCheck={false}
                      />
                      <div className="input-row">
                        <button
                          type="button"
                          className="btn btn-ghost"
                          onClick={async () => {
                            try {
                              const path = await invoke<string | null>("pick_folder", {
                                initial: rascunho.path,
                              });
                              if (path) alterarRascunho({ path });
                            } catch (error) {
                              pushLog(
                                "warn",
                                `Não foi possível abrir o seletor de pasta: ${error}`,
                              );
                            }
                          }}
                        >
                          Escolher pasta
                        </button>
                        <button
                          type="button"
                          className="btn btn-ghost"
                          disabled={!rascunho.path}
                          onClick={() => alterarRascunho({ path: "" })}
                        >
                          Remover
                        </button>
                      </div>
                      <p className="hint">
                        Imagens da pasta rodam em loop. Use imagens do mesmo tamanho.
                      </p>
                    </div>
                  </div>
                  <label className="props-row">
                    <span>Segundos por imagem</span>
                    <input
                      className="input"
                      type="number"
                      min={1}
                      max={60}
                      value={rascunho.slideSecs}
                      aria-label="Segundos por imagem"
                      onChange={(e) =>
                        alterarRascunho({
                          slideSecs:
                            numeroCampo(e.target.value, 1, 60) ?? rascunho.slideSecs,
                        })
                      }
                    />
                  </label>
                </>
              ) : null}

              {rascunho.kind === "color" ? (
                <div className="props-row">
                  <span>Cor</span>
                  <div className="input-row">
                    <input
                      type="color"
                      className="color-input"
                      aria-label="Cor de fundo da fonte"
                      value={
                        /^#[0-9a-f]{6}$/i.test(rascunho.color) ? rascunho.color : "#0B0D10"
                      }
                      onChange={(e) => {
                        setCorHex(e.target.value);
                        alterarRascunho({ color: e.target.value });
                      }}
                    />
                    <input
                      className="input"
                      value={corHex}
                      aria-label="Código hexadecimal da cor"
                      spellCheck={false}
                      onChange={(e) => {
                        const texto = e.target.value.trim();
                        setCorHex(texto);
                        const completo = texto.startsWith("#") ? texto : `#${texto}`;
                        if (/^#[0-9a-f]{6}$/i.test(completo)) {
                          alterarRascunho({ color: completo.toUpperCase() });
                        }
                      }}
                    />
                  </div>
                </div>
              ) : null}

              {rascunho.kind === "text" ? (
                <>
                  <label className="props-row">
                    <span>Texto</span>
                    <textarea
                      className="input textarea"
                      rows={2}
                      value={rascunho.text}
                      aria-label="Texto da fonte"
                      onChange={(e) => alterarRascunho({ text: e.target.value })}
                    />
                  </label>
                  <div className="props-row">
                    <span>Tamanho e cor</span>
                    <div className="input-row">
                      <input
                        className="input"
                        type="number"
                        min={8}
                        max={200}
                        value={rascunho.fontSize}
                        aria-label="Tamanho da fonte"
                        onChange={(e) =>
                          alterarRascunho({
                            fontSize: numeroCampo(e.target.value, 8, 200) ?? rascunho.fontSize,
                          })
                        }
                      />
                      <input
                        type="color"
                        className="color-input"
                        aria-label="Cor do texto"
                        value={
                          /^#[0-9a-f]{6}$/i.test(rascunho.color) ? rascunho.color : "#FFFFFF"
                        }
                        onChange={(e) => alterarRascunho({ color: e.target.value })}
                      />
                    </div>
                  </div>
                </>
              ) : null}

              {rascunho.kind === "scene" ? (
                <div className="props-row props-row-wide">
                  <span>Cena</span>
                  <div className="field">
                    <select
                      className="input"
                      value={rascunho.sceneId}
                      aria-label="Cena referenciada"
                      onChange={(e) => alterarRascunho({ sceneId: e.target.value })}
                    >
                      <option value="">Escolha uma cena</option>
                      {scenes
                        .filter((s) => s.id !== cfg.activeSceneId)
                        .map((s) => (
                          <option key={s.id} value={s.id}>
                            {s.name}
                          </option>
                        ))}
                      {rascunho.sceneId &&
                      !scenes.some(
                        (s) => s.id === rascunho.sceneId && s.id !== cfg.activeSceneId,
                      ) ? (
                        <option value={rascunho.sceneId}>Cena indisponível</option>
                      ) : null}
                    </select>
                    {rascunho.sceneId ? null : (
                      <div className="props-banner" role="status">
                        Escolha uma cena: esta fonte não contribui para a composição até você
                        escolher.
                      </div>
                    )}
                    <p className="hint">
                      As fontes desta cena entram na composição. A posição/tamanho do grupo ainda
                      não é aplicada.
                    </p>
                  </div>
                </div>
              ) : null}

              {rascunho.kind === "browser" ? (
                <div className="props-row props-row-wide">
                  <span>Navegador</span>
                  <div className="field">
                    <input
                      className="input"
                      value={rascunho.url}
                      placeholder="https://..."
                      aria-label="URL da página do navegador"
                      spellCheck={false}
                      onChange={(e) => alterarRascunho({ url: e.target.value })}
                    />
                    <p className="hint">
                      Apenas endereços http:// ou https:// são aceitos.
                    </p>
                  </div>
                </div>
              ) : null}

              </section>

              <section className="settings-group">
                <h3>Posição e tamanho</h3>
                <div className="props-row">
                  <span>Posição X</span>
                  <input
                    className="input"
                    type="number"
                    value={rascunho.x}
                    aria-label="Posição X"
                    onChange={(e) =>
                      alterarRascunho({
                        x: numeroCampo(e.target.value, -9999, 9999) ?? rascunho.x,
                      })
                    }
                  />
                </div>
                <div className="props-row">
                  <span>Posição Y</span>
                  <input
                    className="input"
                    type="number"
                    value={rascunho.y}
                    aria-label="Posição Y"
                    onChange={(e) =>
                      alterarRascunho({
                        y: numeroCampo(e.target.value, -9999, 9999) ?? rascunho.y,
                      })
                    }
                  />
                </div>
                <div className="props-row">
                  <span>Largura</span>
                  <input
                    className="input"
                    type="number"
                    min={0}
                    max={3840}
                    step={2}
                    value={rascunho.width}
                    aria-label="Largura"
                    onChange={(e) =>
                      alterarRascunho({
                        width: numeroCampo(e.target.value, 0, 3840) ?? rascunho.width,
                      })
                    }
                  />
                </div>
                <div className="props-row">
                  <span>Altura</span>
                  <input
                    className="input"
                    type="number"
                    min={0}
                    max={3840}
                    step={2}
                    value={rascunho.height}
                    aria-label="Altura"
                    onChange={(e) =>
                      alterarRascunho({
                        height: numeroCampo(e.target.value, 0, 3840) ?? rascunho.height,
                      })
                    }
                  />
                </div>
                <p className="hint">
                  0 em largura/altura ocupa a tela inteira. Largura e altura precisam ser pares.
                </p>
              </section>

              <section className="settings-group">
                <h3>Aparência</h3>
                <div className="props-row">
                  <span>Enquadramento</span>
                  <select
                    className="input"
                    value={rascunho.fit === "fill" ? "fill" : "fit"}
                    onChange={(e) => alterarRascunho({ fit: e.target.value })}
                    aria-label="Enquadramento"
                  >
                    <option value="fit">Encaixar</option>
                    <option value="fill">Preencher</option>
                  </select>
                </div>
                <div className="props-row">
                  <span>Opacidade</span>
                  <div className="input-row">
                    <input
                      type="range"
                      min={0}
                      max={100}
                      step={1}
                      value={Math.round(rascunho.opacity * 100)}
                      aria-label="Opacidade da fonte"
                      onChange={(e) =>
                        alterarRascunho({ opacity: Number(e.target.value) / 100 })
                      }
                    />
                    <span className="gain">{Math.round(rascunho.opacity * 100)}%</span>
                  </div>
                </div>
              </section>

              <section className="settings-group">
                <h3>Filtros de vídeo</h3>
                {rascunho.videoFilters.length === 0 ? (
                  <p className="hint">Nenhum filtro de vídeo nesta fonte.</p>
                ) : null}
                {rascunho.videoFilters.map((f, i) => {
                  const atualizar = (m: Partial<VideoFilter>) =>
                    alterarRascunho({
                      videoFilters: rascunho.videoFilters.map((x, j) =>
                        j === i ? { ...x, ...m } : x,
                      ),
                    });
                  return (
                    <div className="video-filter" key={i}>
                      <div className="video-filter-head">
                        <button
                          type="button"
                          className={`filters-eye ${f.enabled ? "on" : ""}`}
                          aria-label={
                            f.enabled
                              ? `Desativar ${filtroVideoLabel(f.kind)}`
                              : `Ativar ${filtroVideoLabel(f.kind)}`
                          }
                          title={f.enabled ? "Desativar" : "Ativar"}
                          onClick={() => atualizar({ enabled: !f.enabled })}
                        >
                          {f.enabled ? "◉" : "○"}
                        </button>
                        <span className="video-filter-title">
                          {filtroVideoLabel(f.kind)}
                        </span>
                        <button
                          type="button"
                          className="icon-btn danger"
                          title="Remover filtro"
                          aria-label="Remover filtro de vídeo"
                          onClick={() =>
                            alterarRascunho({
                              videoFilters: rascunho.videoFilters.filter(
                                (_, j) => j !== i,
                              ),
                            })
                          }
                        >
                          <TrashIcon />
                        </button>
                      </div>
                      {f.kind === "corte" ? (
                        <>
                          <label className="props-row">
                            <span>Largura</span>
                            <input
                              className="input"
                              type="number"
                              min={0}
                              max={3840}
                              step={2}
                              value={f.width}
                              aria-label="Largura do corte"
                              onChange={(e) =>
                                atualizar({
                                  width: numeroCampo(e.target.value, 0, 3840) ?? f.width,
                                })
                              }
                            />
                          </label>
                          <label className="props-row">
                            <span>Altura</span>
                            <input
                              className="input"
                              type="number"
                              min={0}
                              max={2160}
                              step={2}
                              value={f.height}
                              aria-label="Altura do corte"
                              onChange={(e) =>
                                atualizar({
                                  height: numeroCampo(e.target.value, 0, 2160) ?? f.height,
                                })
                              }
                            />
                          </label>
                          <label className="props-row">
                            <span>Posição X</span>
                            <input
                              className="input"
                              type="number"
                              min={0}
                              max={9999}
                              value={f.x}
                              aria-label="X do corte"
                              onChange={(e) =>
                                atualizar({
                                  x: numeroCampo(e.target.value, 0, 9999) ?? f.x,
                                })
                              }
                            />
                          </label>
                          <label className="props-row">
                            <span>Posição Y</span>
                            <input
                              className="input"
                              type="number"
                              min={0}
                              max={9999}
                              value={f.y}
                              aria-label="Y do corte"
                              onChange={(e) =>
                                atualizar({
                                  y: numeroCampo(e.target.value, 0, 9999) ?? f.y,
                                })
                              }
                            />
                          </label>
                          <p className="hint">
                            0 em largura/altura usa o tamanho da fonte. O corte é limitado ao
                            que cabe na imagem.
                          </p>
                        </>
                      ) : null}
                      {f.kind === "chroma" ? (
                        <>
                          <div className="props-row">
                            <span>Cor</span>
                            <div className="input-row">
                              <input
                                type="color"
                                className="color-input"
                                aria-label="Cor do chroma key"
                                value={hexDoFiltro(f.color)}
                                onChange={(e) =>
                                  atualizar({
                                    color: `0x${e.target.value.slice(1).toUpperCase()}`,
                                  })
                                }
                              />
                              <input
                                className="input"
                                key={f.color}
                                defaultValue={f.color.replace(/^0x/i, "")}
                                aria-label="Código hexadecimal do chroma key"
                                spellCheck={false}
                                onBlur={(e) => {
                                  const hex = e.target.value
                                    .trim()
                                    .replace(/^#/, "")
                                    .replace(/^0x/i, "");
                                  if (/^[0-9a-f]{6}$/i.test(hex)) {
                                    atualizar({ color: `0x${hex.toUpperCase()}` });
                                  } else {
                                    e.target.value = f.color.replace(/^0x/i, "");
                                  }
                                }}
                              />
                            </div>
                          </div>
                          <FilterParam
                            label="Similaridade"
                            value={f.similarity}
                            min={0.01}
                            max={1}
                            step={0.01}
                            unit=""
                            onChange={(v) => atualizar({ similarity: v })}
                          />
                          <FilterParam
                            label="Mistura"
                            value={f.blend}
                            min={0}
                            max={1}
                            step={0.01}
                            unit=""
                            onChange={(v) => atualizar({ blend: v })}
                          />
                        </>
                      ) : null}
                      {f.kind === "cor" ? (
                        <>
                          <FilterParam
                            label="Brilho"
                            value={f.brightness}
                            min={-1}
                            max={1}
                            step={0.01}
                            unit=""
                            onChange={(v) => atualizar({ brightness: v })}
                          />
                          <FilterParam
                            label="Contraste"
                            value={f.contrast}
                            min={0}
                            max={4}
                            step={0.05}
                            unit=""
                            onChange={(v) => atualizar({ contrast: v })}
                          />
                          <FilterParam
                            label="Saturação"
                            value={f.saturation}
                            min={0}
                            max={3}
                            step={0.05}
                            unit=""
                            onChange={(v) => atualizar({ saturation: v })}
                          />
                          <FilterParam
                            label="Gama"
                            value={f.gamma}
                            min={0.1}
                            max={4}
                            step={0.05}
                            unit=""
                            onChange={(v) => atualizar({ gamma: v })}
                          />
                        </>
                      ) : null}
                    </div>
                  );
                })}
                <div className="input-row">
                  <select
                    className="input"
                    value=""
                    aria-label="Adicionar filtro de vídeo"
                    onChange={(e) => {
                      if (!e.target.value) return;
                      alterarRascunho({
                        videoFilters: [
                          ...rascunho.videoFilters,
                          novoFiltroVideo(e.target.value),
                        ],
                      });
                    }}
                  >
                    <option value="">+ Adicionar filtro</option>
                    {VIDEO_FILTER_KINDS.map((k) => (
                      <option key={k.id} value={k.id}>
                        {k.label}
                      </option>
                    ))}
                  </select>
                </div>
              </section>

              <section className="settings-group">
                <h3>Avançado</h3>
                <div className="props-row">
                  <span>Visível</span>
                  <Toggle
                    checked={rascunho.visible}
                    onChange={(v) => alterarRascunho({ visible: v })}
                    label="Fonte visível"
                  />
                </div>
                {rascunho.kind === "screen" ? (
                  <div className="props-row">
                    <span>Capturar o cursor</span>
                    <input
                      type="checkbox"
                      checked={rascunho.drawMouse}
                      aria-label="Capturar o cursor"
                      onChange={(e) => alterarRascunho({ drawMouse: e.target.checked })}
                    />
                  </div>
                ) : null}
                <div className="props-row">
                  <span>Método de captura</span>
                  <span
                    className="hint"
                    title={
                      rascunho.kind === "window"
                        ? "A janela usa Windows Graphics Capture quando disponível e PrintWindow como reserva."
                        : "O backend escolhe ddagrab automaticamente no Windows; não há ajuste manual por fonte."
                    }
                  >
                    {rascunho.kind === "window"
                      ? "Windows Graphics Capture com reserva PrintWindow (automático)"
                      : "ddagrab (automático)"}
                  </span>
                </div>
                <p className="hint">
                  O áudio não é separado por fonte: o Kairós Studio mixa computador + microfone.
                </p>
              </section>
            </div>
            {propsErro ? (
              <p className="props-error" role="alert">
                {propsErro}
              </p>
            ) : null}
            <div className="props-actions">
              <button
                type="button"
                className="btn btn-ghost"
                onClick={redefinirProps}
                title="Volta a fonte aos valores padrão"
              >
                Redefinir
              </button>
              <div className="props-actions-right">
                <button
                  type="button"
                  className="btn btn-ghost"
                  onClick={fecharProps}
                  title="Descarta as alterações (Esc)"
                >
                  Cancelar
                </button>
                <button
                  type="button"
                  className="btn btn-primary"
                  onClick={salvarProps}
                  title="Aplica as alterações (Enter)"
                >
                  OK
                </button>
              </div>
            </div>
          </div>
        </Modal>
      ) : null}

      {menu ? (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          items={menu.items}
          label={menu.label}
          onClose={() => setMenu(null)}
        />
      ) : null}
    </div>
  );
}
