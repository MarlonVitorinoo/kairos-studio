import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import "./styles.css";

/* ------------------------------------------------------------------
   Casca de aplicativo: desliga os comportamentos de navegador do
   WebView2 (menu de contexto, atalhos, zoom, seleção, arrastar).
   ------------------------------------------------------------------ */
const CAMPO = /^(INPUT|TEXTAREA|SELECT)$/;

function ehCampo(alvo: EventTarget | null): boolean {
  const el = alvo as HTMLElement | null;
  if (!el) return false;
  return el.isContentEditable || CAMPO.test(el.tagName);
}

// 1) Menu de contexto do Edge ("Voltar", "Atualizar", "Imprimir"...)
window.addEventListener("contextmenu", (e) => e.preventDefault(), { capture: true });

// 2) Atalhos de navegador
window.addEventListener(
  "keydown",
  (e) => {
    const k = e.key.toLowerCase();
    const ctrl = e.ctrlKey || e.metaKey;
    if (e.key === "F5" || e.key === "F7" || e.key === "F12") {
      e.preventDefault();
      return;
    }
    if (ctrl && e.shiftKey && (k === "i" || k === "j" || k === "c")) {
      e.preventDefault();
      return;
    }
    if (ctrl && (k === "r" || k === "p" || k === "s" || k === "u" || k === "o")) {
      e.preventDefault();
      return;
    }
    if (ctrl && (k === "=" || k === "+" || k === "-" || k === "0")) {
      e.preventDefault();
      return;
    }
    if (e.altKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
      e.preventDefault();
      return;
    }
    // Backspace fora de campo não pode "voltar"
    if (e.key === "Backspace" && !ehCampo(e.target)) e.preventDefault();
  },
  { capture: true },
);

// 3) Zoom por Ctrl+scroll e gesto de pinça
window.addEventListener(
  "wheel",
  (e) => {
    if (e.ctrlKey) e.preventDefault();
  },
  { passive: false, capture: true },
);

// 4) Arrastar imagem/arquivo para dentro da janela
["dragstart", "dragover", "drop"].forEach((tipo) => {
  window.addEventListener(tipo, (e) => e.preventDefault(), true);
});

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);
