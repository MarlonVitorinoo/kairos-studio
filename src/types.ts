export interface AudioFilter {
  kind: string;
  enabled: boolean;
  gainDb: number;
  thresholdDb: number;
  ratio: number;
  attackMs: number;
  releaseMs: number;
  kneeDb: number;
  lowDb: number;
  midDb: number;
  highDb: number;
  cutoffHz: number;
}

export interface AppConfig {
  sourceKind: "monitor" | "window";
  monitorIndex: number;
  windowHwnd: number;
  layout: "vertical" | "landscape";
  fitMode: "fit" | "fill";
  width: number;
  height: number;
  fps: number;
  encoder: string;
  bitrateKbps: number;
  keyframeSecs: number;
  drawMouse: boolean;
  audioDesktopId: string;
  audioMicId: string;
  audioAppName: string;
  audioAppPid: number;
  desktopGain: number;
  micGain: number;
  desktopMuted: boolean;
  micMuted: boolean;
  desktopFilters: AudioFilter[];
  micFilters: AudioFilter[];
  rtmpUrl: string;
  streamKey: string;
  restreamToken: string;
  restreamChatUrl: string;
  recordEnabled: boolean;
  recordDir: string;
  previewEnabled: boolean;
  // Defaults do Rust (types.rs): escuro, verde, conforto, 1.0, false, false,
  // mkv, false, { iniciar: F9, mudoMic: F8, mudoDesktop: F7, resto: "" }.
  theme: "escuro" | "claro";
  accent: "verde" | "rosa" | "ambar";
  density: "conforto" | "compacto";
  uiScale: number;
  reduceMotion: boolean;
  highContrast: boolean;
  recordFormat: "mkv" | "mp4";
  alwaysOnTop: boolean;
  hotkeys: Record<string, string>;
}

export interface Monitor {
  index: number;
  name: string;
  x: number;
  y: number;
  width: number;
  height: number;
  primary: boolean;
}

export interface WindowInfo {
  hwnd: number;
  title: string;
  process: string;
  class: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface Sources {
  monitors: Monitor[];
  windows: WindowInfo[];
}

export interface AudioDevice {
  id: string;
  name: string;
  isDefault: boolean;
}

export interface AudioDevices {
  outputs: AudioDevice[];
  inputs: AudioDevice[];
}

export interface AudioProcess {
  pid: number;
  name: string;
}

export interface EncoderInfo {
  id: string;
  label: string;
  hardware: boolean;
  available: boolean;
  detail: string;
}

export type Phase = "idle" | "starting" | "live" | "reconnecting" | "error" | "stopping";

export interface StreamStats {
  fps: number;
  bitrateKbps: number;
  dropped: number;
  dup: number;
  uptimeSecs: number;
  sizeBytes: number;
  speed: number;
}

export interface EngineStatus {
  phase: Phase;
  message: string;
  stats: StreamStats | null;
  attempt: number;
}

export interface Levels {
  desktop: number;
  mic: number;
}

export interface EnvInfo {
  ffmpeg: string | null;
  ffmpegVersion: string;
  version: string;
}

export interface LogLine {
  t: number;
  level: "info" | "warn" | "error";
  msg: string;
}
