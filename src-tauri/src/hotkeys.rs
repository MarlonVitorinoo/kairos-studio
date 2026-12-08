//! Atalhos globais (funcionam com o Kairós Studio em segundo plano).
//!
//! `RegisterHotKey` associa o combo à thread que o registra; por isso o
//! registro e o loop de mensagens vivem numa thread própria (`kairos-hotkeys`).

use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::sync::{mpsc, OnceLock};
use tauri::{AppHandle, Emitter};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN, VK_0, VK_A, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F24, VK_HOME,
    VK_INSERT, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, PeekMessageW, PostThreadMessageW, MSG, PM_NOREMOVE, WM_HOTKEY, WM_QUIT,
};

/// Combo canônico: `Ctrl+Alt+Shift+Win+Tecla`, nessa ordem.
/// Teclas modificadoras isoladas não viram atalho.
pub fn combo_from_key(key: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> Option<String> {
    let key = normalize_key(key)?;
    let mut combo = String::new();
    for (ativo, nome) in [(ctrl, "Ctrl"), (alt, "Alt"), (shift, "Shift"), (meta, "Win")] {
        if ativo {
            combo.push_str(nome);
            combo.push('+');
        }
    }
    combo.push_str(&key);
    Some(combo)
}

fn normalize_key(key: &str) -> Option<String> {
    let key = match key {
        " " => "Space",
        "Escape" => "Esc",
        "ArrowUp" => "Up",
        "ArrowDown" => "Down",
        "ArrowLeft" => "Left",
        "ArrowRight" => "Right",
        outra => outra,
    };
    if key.is_empty() || matches!(key, "Control" | "Shift" | "Alt" | "Meta") {
        return None;
    }
    Some(if key.chars().count() == 1 {
        key.to_uppercase()
    } else {
        key.to_string()
    })
}

/// Divide um combo em `(modificadores MOD_*, VK)`. `None` para o que não conhece.
pub fn parse_combo(combo: &str) -> Option<(u32, u32)> {
    let mut mods = 0u32;
    let mut vk = None;
    for part in combo.split('+') {
        let part = part.trim();
        if part.is_empty() {
            return None;
        }
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL.0,
            "alt" => mods |= MOD_ALT.0,
            "shift" => mods |= MOD_SHIFT.0,
            "win" | "meta" => mods |= MOD_WIN.0,
            _ => {
                if vk.is_some() {
                    return None;
                }
                vk = Some(key_vk(part)?);
            }
        }
    }
    Some((mods, vk?))
}

fn key_vk(key: &str) -> Option<u32> {
    let upper = key.to_ascii_uppercase();
    if let Some(n) = upper.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        if (1..=24).contains(&n) {
            return Some(VK_F1.0 as u32 + n - 1);
        }
    }
    let mut chars = upper.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_uppercase() {
            return Some(VK_A.0 as u32 + (c as u32 - 'A' as u32));
        }
        if c.is_ascii_digit() {
            return Some(VK_0.0 as u32 + (c as u32 - '0' as u32));
        }
    }
    match upper.as_str() {
        "SPACE" => Some(VK_SPACE.0 as u32),
        "ENTER" | "RETURN" => Some(VK_RETURN.0 as u32),
        "TAB" => Some(VK_TAB.0 as u32),
        "ESC" | "ESCAPE" => Some(VK_ESCAPE.0 as u32),
        "INSERT" => Some(VK_INSERT.0 as u32),
        "DELETE" => Some(VK_DELETE.0 as u32),
        "HOME" => Some(VK_HOME.0 as u32),
        "END" => Some(VK_END.0 as u32),
        "PAGEUP" | "PRIOR" => Some(VK_PRIOR.0 as u32),
        "PAGEDOWN" | "NEXT" => Some(VK_NEXT.0 as u32),
        "UP" | "ARROWUP" => Some(VK_UP.0 as u32),
        "DOWN" | "ARROWDOWN" => Some(VK_DOWN.0 as u32),
        "LEFT" | "ARROWLEFT" => Some(VK_LEFT.0 as u32),
        "RIGHT" | "ARROWRIGHT" => Some(VK_RIGHT.0 as u32),
        _ => None,
    }
}

struct Registro {
    thread_id: u32,
    join: std::thread::JoinHandle<()>,
}

static REGISTRO: OnceLock<Mutex<Option<Registro>>> = OnceLock::new();

fn registro() -> &'static Mutex<Option<Registro>> {
    REGISTRO.get_or_init(|| Mutex::new(None))
}

fn encerrar() {
    let anterior = registro().lock().take();
    if let Some(anterior) = anterior {
        unsafe {
            let _ = PostThreadMessageW(anterior.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        let _ = anterior.join.join();
    }
}

/// Encerra a thread de atalhos (chamar ao fechar o app).
pub fn shutdown() {
    encerrar();
}

/// Reaplica o mapa de atalhos (`ação -> combo`). Retorna os avisos do que foi
/// ignorado ou não pôde ser registrado; nunca derruba o app.
pub fn apply(app: &AppHandle, hotkeys: &BTreeMap<String, String>) -> Vec<String> {
    encerrar();

    let mut avisos = Vec::new();
    let mut pendentes = Vec::new();
    for (acao, combo) in hotkeys {
        let combo = combo.trim();
        if combo.is_empty() {
            continue;
        }
        let Some((mods, vk)) = parse_combo(combo) else {
            avisos.push(format!(
                "Atalho \"{combo}\" não reconhecido; use F1–F24 ou combos com Ctrl/Alt/Shift/Win."
            ));
            continue;
        };
        // Tecla única comum (ex.: "A") sequestraria a digitação: só local.
        let funcao = (VK_F1.0 as u32..=VK_F24.0 as u32).contains(&vk);
        if !funcao && mods == 0 {
            avisos.push(format!(
                "Atalho \"{combo}\" vale só com o Kairós Studio em foco (tecla única)."
            ));
            continue;
        }
        pendentes.push((acao.clone(), combo.to_string(), mods, vk));
    }

    if pendentes.is_empty() {
        return avisos;
    }

    let (ready_tx, ready_rx) = mpsc::channel::<(Option<u32>, Vec<String>)>();
    let app = app.clone();
    let join = std::thread::Builder::new()
        .name("kairos-hotkeys".into())
        .spawn(move || {
            let thread_id = unsafe { GetCurrentThreadId() };
            // Cria a fila de mensagens antes de qualquer WM_QUIT poder ser postado.
            let mut msg = MSG::default();
            unsafe {
                let _ = PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_NOREMOVE);
            }

            let mut ids = Vec::new();
            let mut acoes = BTreeMap::new();
            let mut falhas = Vec::new();
            for (indice, (acao, combo, mods, vk)) in pendentes.into_iter().enumerate() {
                let id = indice as i32 + 1;
                let resultado = unsafe {
                    RegisterHotKey(
                        HWND::default(),
                        id,
                        HOT_KEY_MODIFIERS(mods | MOD_NOREPEAT.0),
                        vk,
                    )
                };
                match resultado {
                    Ok(()) => {
                        ids.push(id);
                        acoes.insert(id, acao);
                    }
                    Err(e) => falhas.push(format!(
                        "Não foi possível registrar \"{combo}\" ({e}); outro app pode estar usando."
                    )),
                }
            }
            let vivos = (!ids.is_empty()).then_some(thread_id);
            let _ = ready_tx.send((vivos, falhas));

            if ids.is_empty() {
                return;
            }

            let mut msg = MSG::default();
            loop {
                let ret = unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) };
                if ret.0 == 0 || ret.0 == -1 {
                    break;
                }
                if msg.message == WM_HOTKEY {
                    if let Some(acao) = acoes.get(&(msg.wParam.0 as i32)) {
                        let _ = app.emit("global-hotkey", acao.clone());
                    }
                }
            }
            for id in ids {
                let _ = unsafe { UnregisterHotKey(HWND::default(), id) };
            }
        })
        .expect("não foi possível criar a thread de atalhos globais");

    match ready_rx.recv() {
        Ok((Some(thread_id), falhas)) => {
            avisos.extend(falhas);
            *registro().lock() = Some(Registro { thread_id, join });
        }
        Ok((None, falhas)) => {
            avisos.extend(falhas);
            let _ = join.join();
        }
        Err(_) => {
            let _ = join.join();
        }
    }
    avisos
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_1, VK_F9};

    #[test]
    fn round_trip_dos_combos() {
        for (combo, mods, vk) in [
            ("Ctrl+Shift+F9", MOD_CONTROL.0 | MOD_SHIFT.0, VK_F9.0 as u32),
            ("F9", 0, VK_F9.0 as u32),
            ("Alt+1", MOD_ALT.0, VK_1.0 as u32),
        ] {
            assert_eq!(parse_combo(combo), Some((mods, vk)), "{combo}");
        }

        assert_eq!(
            combo_from_key("F9", true, false, true, false).as_deref(),
            Some("Ctrl+Shift+F9")
        );
        assert_eq!(
            combo_from_key("F9", false, false, false, false).as_deref(),
            Some("F9")
        );
        assert_eq!(
            combo_from_key("1", false, true, false, false).as_deref(),
            Some("Alt+1")
        );
        for key in ["Ctrl+Shift+F9", "F9", "Alt+1"] {
            assert!(parse_combo(key).is_some(), "{key}");
        }
    }

    #[test]
    fn normaliza_nomes_de_tecla() {
        assert_eq!(
            combo_from_key(" ", false, false, false, false).as_deref(),
            Some("Space")
        );
        assert_eq!(
            combo_from_key("Escape", false, false, false, false).as_deref(),
            Some("Esc")
        );
        assert_eq!(
            combo_from_key("a", false, false, false, false).as_deref(),
            Some("A")
        );
        assert_eq!(parse_combo("Space"), Some((0, VK_SPACE.0 as u32)));
    }

    #[test]
    fn invalidos_viram_none() {
        assert_eq!(combo_from_key("Shift", false, false, true, false), None);
        assert_eq!(combo_from_key("Control", true, false, false, false), None);
        assert_eq!(parse_combo("Ctrl+"), None);
        assert_eq!(parse_combo("Ctrl+Shift"), None);
        assert_eq!(parse_combo("F25"), None);
        assert_eq!(parse_combo("F9+A"), None);
        assert_eq!(parse_combo("Banana"), None);
        assert_eq!(parse_combo(""), None);
    }
}
