import { useCallback, useEffect, useRef, useState } from "react";
import type { JSX } from "react";

/* ------------------------------------------------------------------ */
/* Tipos públicos                                                      */
/* ------------------------------------------------------------------ */

export type ChatPlatform =
  | "restream"
  | "twitch"
  | "youtube"
  | "facebook"
  | "discord"
  | "kick"
  | "x"
  | "rumble"
  | "trovo"
  | "linkedin"
  | "dlive"
  | "outro";

export type ChatMessage = {
  id: string;
  platform: ChatPlatform;
  eventSourceId: number;
  author: string;
  text: string;
  segments: Array<{ kind: "text"; text: string } | { kind: "emote"; url: string; alt: string }>;
  color?: string | null;
  badges: string[];
  bot: boolean;
  donation?: { amount: string; currency: string } | null;
  at: number;
};

export type ChatStatus = "off" | "connecting" | "on" | "error";

export type ChatConnection = {
  id: string;
  platform: ChatPlatform;
  label: string;
  status: "connecting" | "connected" | "error";
};

/* ------------------------------------------------------------------ */
/* Constantes                                                          */
/* ------------------------------------------------------------------ */

const CHAT_WS = "wss://chat.api.restream.io/ws";
const BACKOFF_SECONDS = [2, 4, 8, 15, 30];
const MAX_MESSAGES = 200;
const HEARTBEAT_MS = 60_000;

const PLATFORM_LABEL: Record<ChatPlatform, string> = {
  restream: "Restream",
  twitch: "Twitch",
  youtube: "YouTube",
  facebook: "Facebook",
  discord: "Discord",
  kick: "Kick",
  x: "X",
  rumble: "Rumble",
  trovo: "Trovo",
  linkedin: "LinkedIn",
  dlive: "DLive",
  outro: "Outro",
};

const PLATFORM_SHORT: Record<ChatPlatform, string> = {
  restream: "RS",
  twitch: "TW",
  youtube: "YT",
  facebook: "FB",
  discord: "DC",
  kick: "KK",
  x: "X",
  rumble: "RM",
  trovo: "TR",
  linkedin: "LI",
  dlive: "DL",
  outro: "··",
};

const STATUS_LABEL: Record<ChatStatus, string> = {
  off: "Desconectado",
  connecting: "Conectando",
  on: "Conectado",
  error: "Erro",
};

const CONNECTION_LABEL: Record<ChatConnection["status"], string> = {
  connecting: "conectando",
  connected: "conectada",
  error: "com erro",
};

/* ------------------------------------------------------------------ */
/* Leitura tolerante do JSON do Restream                                */
/* ------------------------------------------------------------------ */

type ChatSegment = ChatMessage["segments"][number];

function asRecord(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function scalar(value: unknown): string | undefined {
  if (typeof value === "string" && value.trim()) return value.trim();
  if (typeof value === "number" && Number.isFinite(value)) return String(value);
  return undefined;
}

function firstScalar(...values: unknown[]): string | undefined {
  for (const value of values) {
    const text = scalar(value);
    if (text) return text;
  }
  return undefined;
}

function toNumber(value: unknown): number | undefined {
  const n = typeof value === "number" ? value : typeof value === "string" ? Number(value) : NaN;
  return Number.isFinite(n) ? n : undefined;
}

function safeParse(raw: string): unknown {
  try {
    return JSON.parse(raw);
  } catch {
    return null;
  }
}

function platformOf(sourceId: number | undefined): ChatPlatform {
  switch (sourceId) {
    case 1:
      return "restream";
    case 2:
      return "twitch";
    case 13:
      return "youtube";
    case 19:
    case 20:
      return "facebook";
    case 24:
      return "dlive";
    case 25:
      return "discord";
    case 26:
      return "linkedin";
    case 27:
      return "trovo";
    case 28:
      return "x";
    case 29:
      return "kick";
    case 33:
      return "rumble";
    default:
      return "outro";
  }
}

/** Só aceita hex e descarta quase-preto/quase-branco, que somem nos dois temas. */
function readableColor(value: unknown): string | null {
  const raw = typeof value === "string" ? value.trim().replace(/^#/, "") : "";
  if (!/^(?:[0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(raw)) return null;
  const hex =
    raw.length === 3
      ? raw
          .split("")
          .map((c) => c + c)
          .join("")
      : raw;
  const r = parseInt(hex.slice(0, 2), 16) / 255;
  const g = parseInt(hex.slice(2, 4), 16) / 255;
  const b = parseInt(hex.slice(4, 6), 16) / 255;
  const lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  if (lum < 0.16 || lum > 0.94) return null;
  return `#${hex.slice(0, 6)}`;
}

function readBadges(value: unknown): string[] {
  const out: string[] = [];
  const add = (item: unknown) => {
    const text = scalar(item);
    if (text && !out.includes(text)) out.push(text);
  };
  if (Array.isArray(value)) {
    for (const item of value) {
      const obj = asRecord(item);
      if (obj) add(obj.title ?? obj.name ?? obj.label ?? obj.url);
      else add(item);
    }
  } else {
    const obj = asRecord(value);
    if (obj) {
      for (const [key, item] of Object.entries(obj)) {
        const entry = asRecord(item);
        if (entry) add(entry.title ?? entry.name ?? entry.label ?? entry.url ?? key);
        else add(item);
      }
    } else {
      add(value);
    }
  }
  return out.slice(0, 4);
}

function readDonation(value: unknown): { amount: string; currency: string } | null {
  const obj = asRecord(value);
  if (!obj) return null;
  const amount = firstScalar(obj.amount, obj.formattedAmount, obj.displayAmount, obj.value);
  const currency = (firstScalar(obj.currency, obj.currencyCode) ?? "").toUpperCase();
  if (!amount && !currency) return null;
  return { amount: amount ?? "", currency };
}

function safeUrl(value: unknown): string | null {
  const text = scalar(value);
  return text && /^https?:\/\//i.test(text) ? text : null;
}

/** Posições de `replaces` são aplicadas do fim para o começo; aqui elas viram faixas. */
function buildSegments(text: string, replaces: unknown): ChatSegment[] {
  const ranges: Array<{ from: number; to: number; url: string; alt: string }> = [];
  if (Array.isArray(replaces)) {
    for (const item of replaces) {
      const obj = asRecord(item);
      if (!obj) continue;
      const from = toNumber(obj.from ?? obj.start);
      const to = toNumber(obj.to ?? obj.end);
      if (from === undefined || to === undefined) continue;
      const a = Math.max(0, Math.min(text.length, Math.floor(from)));
      const b = Math.max(0, Math.min(text.length, Math.floor(to)));
      if (b <= a) continue;
      const payload = asRecord(obj.payload);
      const url = safeUrl(payload?.url ?? obj.url);
      if (!url) continue;
      // o primeiro válido é o mais à direita; sobreposições menores são ignoradas
      if (ranges.some((range) => a < range.to && b > range.from)) continue;
      ranges.push({ from: a, to: b, url, alt: firstScalar(payload?.name) ?? text.slice(a, b) });
    }
  }
  ranges.sort((x, y) => x.from - y.from);

  const segments: ChatSegment[] = [];
  let cursor = 0;
  for (const range of ranges) {
    if (range.from > cursor) segments.push({ kind: "text", text: text.slice(cursor, range.from) });
    segments.push({ kind: "emote", url: range.url, alt: range.alt });
    cursor = range.to;
  }
  if (cursor < text.length) segments.push({ kind: "text", text: text.slice(cursor) });
  if (segments.length === 0 && text) segments.push({ kind: "text", text });
  return segments;
}

function parseEvent(
  payload: Record<string, unknown>,
  id: string,
  fallbackTimestamp?: number,
): ChatMessage | null {
  const sourceId = toNumber(payload.eventSourceId);
  const platform = platformOf(sourceId);
  const timestamp = toNumber(payload.timestamp) ?? fallbackTimestamp;
  const at =
    timestamp !== undefined && timestamp > 0
      ? timestamp < 1e12
        ? timestamp * 1000
        : timestamp
      : Date.now();

  const rawEvent = payload.eventPayload;
  const event = (typeof rawEvent === "string" ? asRecord(safeParse(rawEvent)) : asRecord(rawEvent)) ?? {};
  const author = asRecord(event.author);

  const authorName =
    firstScalar(author?.displayName, author?.name, author?.username, event.displayName, event.username) ??
    (typeof event.author === "string" ? scalar(event.author) : undefined) ??
    "Anônimo";

  const text =
    typeof event.text === "string" ? event.text : typeof event.message === "string" ? event.message : "";
  const segments = buildSegments(text, event.replaces);
  const donation = readDonation(event.donation);
  if (!text && segments.length === 0 && !donation) return null;

  return {
    id,
    platform,
    eventSourceId: sourceId ?? 0,
    author: authorName,
    text,
    segments,
    color: readableColor(author?.color ?? event.color),
    badges: readBadges(author?.badges ?? event.badges),
    bot: event.bot === true || author?.bot === true || author?.isBot === true,
    donation,
    at,
  };
}

/* ------------------------------------------------------------------ */
/* Hook                                                                */
/* ------------------------------------------------------------------ */

export function useRestreamChat(token: string | null | undefined): {
  status: ChatStatus;
  error: string | null;
  messages: ChatMessage[];
  connections: ChatConnection[];
  clear: () => void;
  reconnect: () => void;
} {
  const [status, setStatus] = useState<ChatStatus>("off");
  const [error, setError] = useState<string | null>(null);
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [connections, setConnections] = useState<ChatConnection[]>([]);
  const [generation, setGeneration] = useState(0);
  const sequence = useRef(0);

  useEffect(() => {
    const accessToken = token;
    if (!accessToken) {
      setStatus("off");
      setError(null);
      setConnections([]);
      return;
    }

    let disposed = false;
    let socket: WebSocket | null = null;
    let retryTimer: number | undefined;
    let beatTimer: number | undefined;
    let attempt = 0;
    let opened = false;

    const stopBeat = () => {
      if (beatTimer !== undefined) window.clearTimeout(beatTimer);
      beatTimer = undefined;
    };

    const dropSocket = () => {
      const ws = socket;
      socket = null;
      if (!ws) return;
      ws.onopen = null;
      ws.onmessage = null;
      ws.onerror = null;
      ws.onclose = null;
      try {
        ws.close();
      } catch {
        /* já fechado */
      }
    };

    const scheduleRetry = () => {
      if (disposed || retryTimer !== undefined) return;
      const delay = BACKOFF_SECONDS[Math.min(attempt, BACKOFF_SECONDS.length - 1)];
      attempt += 1;
      setStatus("connecting");
      retryTimer = window.setTimeout(() => {
        retryTimer = undefined;
        connect();
      }, delay * 1000);
    };

    const scheduleBeat = () => {
      stopBeat();
      beatTimer = window.setTimeout(() => {
        beatTimer = undefined;
        if (disposed) return;
        dropSocket();
        setError("Sem resposta do chat do Restream. Reconectando…");
        scheduleRetry();
      }, HEARTBEAT_MS);
    };

    const handle = (raw: string) => {
      const message = asRecord(safeParse(raw));
      if (!message) return;
      const action = scalar(message.action);
      if (!action) return;
      const payload = message.payload;

      if (action === "event") {
        const eventPayload = asRecord(payload);
        if (!eventPayload) return;
        const chat = parseEvent(eventPayload, `chat-${sequence.current++}`, toNumber(message.timestamp));
        if (!chat) return;
        setMessages((previous) => {
          const next = [...previous];
          const index = next.findIndex((item) => item.at > chat.at);
          if (index === -1) next.push(chat);
          else next.splice(index, 0, chat);
          return next.length > MAX_MESSAGES ? next.slice(next.length - MAX_MESSAGES) : next;
        });
        return;
      }

      if (action === "connection_info") {
        const items = Array.isArray(payload) ? payload : [payload];
        const updates: ChatConnection[] = [];
        for (const item of items) {
          const info = asRecord(item);
          if (!info) continue;
          const sourceId = toNumber(info.eventSourceId);
          const platform = platformOf(sourceId);
          const statusRaw = scalar(info.status);
          updates.push({
            id: firstScalar(info.connectionIdentifier, info.connectionUuid) ?? `${platform}-${sourceId ?? "?"}`,
            platform,
            label: PLATFORM_LABEL[platform],
            status: statusRaw === "connected" ? "connected" : statusRaw === "error" ? "error" : "connecting",
          });
        }
        if (updates.length) {
          setConnections((previous) => {
            const merged = new Map(previous.map((connection) => [connection.id, connection]));
            for (const update of updates) merged.set(update.id, update);
            return [...merged.values()].slice(0, 16);
          });
        }
        return;
      }

      if (action === "connection_closed") {
        const info = asRecord(payload);
        const id = info ? firstScalar(info.connectionIdentifier, info.connectionUuid) : undefined;
        if (id) setConnections((previous) => previous.filter((connection) => connection.id !== id));
        return;
      }
      // heartbeat, reply_* e relay_*: nada a exibir nesta versão
    };

    const connect = () => {
      if (disposed) return;
      dropSocket();
      stopBeat();
      setStatus("connecting");
      let ws: WebSocket;
      try {
        ws = new WebSocket(`${CHAT_WS}?accessToken=${encodeURIComponent(accessToken)}`);
      } catch {
        setError("Não foi possível abrir a conexão com o chat do Restream.");
        scheduleRetry();
        return;
      }
      socket = ws;
      ws.onopen = () => {
        if (disposed || socket !== ws) return;
        opened = true;
        attempt = 0;
        setError(null);
        setStatus("on");
        scheduleBeat();
      };
      ws.onmessage = (event) => {
        if (disposed || socket !== ws) return;
        scheduleBeat();
        if (typeof event.data === "string") handle(event.data);
      };
      ws.onerror = () => {
        // o close logo em seguida trata o erro; nunca registrar o token
      };
      ws.onclose = (event) => {
        if (disposed || socket !== ws) return;
        socket = null;
        stopBeat();
        if (event.code === 1008 || event.code === 4401 || event.code === 4403) {
          setStatus("error");
          setError("Token do Restream sem permissão para o chat. Confira o token nas configurações.");
          return;
        }
        setError(
          opened
            ? "Conexão com o chat caiu. Reconectando…"
            : "Não foi possível conectar ao chat do Restream. Reconectando…",
        );
        scheduleRetry();
      };
    };

    setConnections([]);
    connect();

    return () => {
      disposed = true;
      if (retryTimer !== undefined) window.clearTimeout(retryTimer);
      stopBeat();
      dropSocket();
    };
  }, [token, generation]);

  const clear = useCallback(() => setMessages([]), []);
  const reconnect = useCallback(() => setGeneration((value) => value + 1), []);

  return { status, error, messages, connections, clear, reconnect };
}

/* ------------------------------------------------------------------ */
/* Dock                                                                */
/* ------------------------------------------------------------------ */

function MessageLine({ message }: { message: ChatMessage }): JSX.Element {
  return (
    <div className={message.donation ? "chat-msg chat-msg-donation" : "chat-msg"}>
      <span className="chat-platform" title={PLATFORM_LABEL[message.platform]}>
        {PLATFORM_SHORT[message.platform]}
      </span>
      <div className="chat-body">
        <div className="chat-meta">
          <span className="chat-author" style={message.color ? { color: message.color } : undefined}>
            {message.author}
          </span>
          {message.bot ? <span className="chat-tag">BOT</span> : null}
          {message.badges.map((badge, index) => (
            <span className="chat-badge" key={`${badge}-${index}`} title={badge}>
              {badge}
            </span>
          ))}
          {message.donation ? (
            <span className="chat-donation">
              ★ {[message.donation.amount, message.donation.currency].filter(Boolean).join(" ")}
            </span>
          ) : null}
        </div>
        <div className="chat-text">
          {message.segments.length === 0
            ? message.text
            : message.segments.map((segment, index) =>
                segment.kind === "text" ? (
                  <span key={index}>{segment.text}</span>
                ) : (
                  <img
                    className="chat-emote"
                    key={index}
                    src={segment.url}
                    alt={segment.alt}
                    title={segment.alt}
                    loading="lazy"
                  />
                ),
              )}
        </div>
      </div>
    </div>
  );
}

export function ChatDock(props: {
  token: string | null | undefined;
  onOpenSettings?: () => void;
}): JSX.Element {
  const { token, onOpenSettings } = props;
  const { status, error, messages, connections, clear, reconnect } = useRestreamChat(token);
  const listRef = useRef<HTMLDivElement>(null);
  const stickToBottom = useRef(true);

  useEffect(() => {
    const list = listRef.current;
    if (list && stickToBottom.current) list.scrollTop = list.scrollHeight;
  }, [messages]);

  const handleScroll = () => {
    const list = listRef.current;
    if (!list) return;
    stickToBottom.current = list.scrollHeight - list.scrollTop - list.clientHeight < 24;
  };

  const handleClear = () => {
    stickToBottom.current = true;
    clear();
  };

  return (
    <section className="chat-dock" aria-label="Chat do Restream">
      <header className="chat-head">
        <div className="chat-head-title">
          <span className="chat-title">Chat</span>
          <span
            className={`chat-dot chat-dot-${status}`}
            role="img"
            aria-label={STATUS_LABEL[status]}
            title={STATUS_LABEL[status]}
          />
        </div>
        <div className="chat-actions">
          <button
            type="button"
            className="chat-btn"
            onClick={handleClear}
            aria-label="Limpar mensagens do chat"
          >
            Limpar
          </button>
          <button
            type="button"
            className="chat-btn"
            onClick={reconnect}
            disabled={!token}
            aria-label="Reconectar ao chat do Restream"
          >
            ↻ Reconectar
          </button>
        </div>
      </header>

      <div
        className="chat-list"
        ref={listRef}
        onScroll={handleScroll}
        role="log"
        aria-live="polite"
        aria-relevant="additions"
        aria-label="Mensagens do chat"
      >
        {messages.map((message) => (
          <MessageLine key={message.id} message={message} />
        ))}
        {messages.length === 0 ? (
          <div className="chat-empty">
            {!token ? (
              <>
                <p>Conecte sua conta Restream nas configurações para ver o chat.</p>
                {onOpenSettings ? (
                  <button type="button" className="chat-btn" onClick={onOpenSettings}>
                    Abrir configurações
                  </button>
                ) : null}
              </>
            ) : status === "connecting" ? (
              <p>Conectando ao chat do Restream…</p>
            ) : status === "error" ? (
              <p>{error ?? "Não foi possível conectar ao chat do Restream."}</p>
            ) : status === "on" ? (
              <p>Aguardando mensagens do chat…</p>
            ) : (
              <p>Chat desconectado.</p>
            )}
          </div>
        ) : null}
      </div>

      <footer className="chat-foot">
        {connections.length > 0 ? (
          <div className="chat-conns" aria-label="Plataformas conectadas">
            {connections.map((connection) => (
              <span
                className={`chat-conn chat-conn-${connection.status}`}
                key={connection.id}
                title={`${connection.label}: ${CONNECTION_LABEL[connection.status]}`}
              >
                <span className="chat-conn-dot" aria-hidden="true" />
                {connection.label}
              </span>
            ))}
          </div>
        ) : null}
        {error && messages.length > 0 ? (
          <p className="chat-error" role="status">
            {error}
          </p>
        ) : null}
        <p className="chat-note">Recebimento via Restream Chat API</p>
      </footer>
    </section>
  );
}
