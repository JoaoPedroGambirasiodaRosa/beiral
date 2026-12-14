//! Identificação de apps: AUMID/executável -> nome amigável ("Spotify", "Firefox"...) e
//! "trazer o player para a frente". Usado pela mídia, pelo volume do app e pela privacidade.

use crate::win::{com_mta, enumerar_janelas, nome_processo, oculta_pelo_dwm, pid_da_janela};
use std::ops::ControlFlow;
use std::sync::{Mutex, PoisonError};
use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, PROPERTYKEY};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{ApplicationActivationManager, IApplicationActivationManager, AO_NONE};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindow, GetWindowLongPtrW, GetWindowTextLengthW, IsIconic, IsWindowVisible, SetForegroundWindow,
    ShowWindow, GWL_EXSTYLE, GW_OWNER, SW_RESTORE, WS_EX_TOOLWINDOW,
};

/// Trechos (em minúsculas) de AUMID/exe de apps conhecidos e o nome mostrado.
const CONHECIDOS: [(&str, &str); 14] = [
    ("spotify", "Spotify"),
    ("firefox", "Firefox"),
    ("chrome", "Chrome"),
    ("msedge", "Edge"),
    ("brave", "Brave"),
    ("vlc", "VLC"),
    ("zunemusic", "Media Player"),
    ("microsoft.media.player", "Media Player"),
    ("applemusic", "Apple Music"),
    ("itunes", "iTunes"),
    ("tidal", "TIDAL"),
    ("deezer", "Deezer"),
    ("foobar", "foobar2000"),
    ("musicbee", "MusicBee"),
];

/// Primeira letra maiúscula.
pub(crate) fn capitalizar(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(p) => p.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// O Firefox publica o AUMID como 16 dígitos hexadecimais (ex. `308046B0AF4A39CB`).
fn eh_aumid_hex(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Nome amigável a partir do AUMID da sessão de mídia ou do nome do executável.
pub(crate) fn nome_app(id: &str) -> String {
    if eh_aumid_hex(id) {
        return nome_por_aumid_hex(id);
    }
    let baixo = id.to_lowercase();
    if let Some((_, nome)) = CONHECIDOS.iter().find(|(chave, _)| baixo.contains(chave)) {
        return nome.to_string();
    }
    let base = id.split('!').next().unwrap_or(id);
    // Executável: nome inteiro sem a extensão (em qualquer caixa: "WINWORD.EXE" -> "WINWORD").
    if let Some(ext) = base.len().checked_sub(4).and_then(|i| base.get(i..)) {
        if ext.eq_ignore_ascii_case(".exe") {
            return capitalizar(&base[..base.len() - 4]);
        }
    }
    // AUMID empacotado ("Empresa.App_<hash do publicador>"): descarta o hash e usa o último trecho.
    let sem_hash = base.split('_').next().unwrap_or(base);
    capitalizar(sem_hash.rsplit('.').next().unwrap_or(sem_hash))
}

/// Nome amigável do processo `pid` ("App" quando não dá para saber).
pub(crate) fn nome_do_processo(pid: u32) -> String {
    nome_processo(pid)
        .map(|e| nome_app(&e))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "App".to_string())
}

// ---- AUMID em hexadecimal (Firefox) ----

/// AUMID hex -> nome achado pelo processo (só entra quando achou de verdade).
static CACHE_AUMID: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// AUMID só hexadecimal não diz nada: procura uma janela de nível superior com esse AUMID,
/// pega o exe do processo dela e usa o nome; senão "Firefox" (único app conhecido que publica
/// assim). Resultado em cache.
fn nome_por_aumid_hex(id: &str) -> String {
    let cache = || CACHE_AUMID.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, n)) = cache().iter().find(|(k, _)| k == id) {
        return n.clone();
    }
    // Fora do lock: a busca percorre todas as janelas.
    match exe_da_janela_com_aumid(id).map(|exe| nome_app(&exe)).filter(|n| !n.is_empty()) {
        Some(n) => {
            cache().push((id.to_string(), n.clone()));
            n
        }
        // A janela pode ainda não existir: não guarda o palpite.
        None => "Firefox".to_string(),
    }
}

/// Executável do processo dono da primeira janela cujo AUMID (PKEY_AppUserModel_ID) é `id`.
fn exe_da_janela_com_aumid(id: &str) -> Option<String> {
    const PKEY_APP_USER_MODEL_ID: PROPERTYKEY =
        PROPERTYKEY { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };
    let mut pid = 0u32;
    enumerar_janelas(|h| {
        // SAFETY: consulta à loja de propriedades de uma janela existente.
        let aumid = unsafe { SHGetPropertyStoreForWindow::<IPropertyStore>(h) }
            // SAFETY: loja válida devolvida acima; chave constante.
            .and_then(|loja| unsafe { loja.GetValue(&PKEY_APP_USER_MODEL_ID) })
            .map(|v| v.to_string());
        if aumid.is_ok_and(|a| a.eq_ignore_ascii_case(id)) {
            pid = pid_da_janela(h);
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    });
    if pid == 0 {
        return None;
    }
    nome_processo(pid)
}

// ---- trazer o player para a frente ----

/// Executável (minúsculo) do app dono da sessão, quando o AUMID não é de app empacotado.
fn exe_do_player(aumid: &str) -> String {
    let base = aumid.rsplit(['\\', '/']).next().unwrap_or(aumid).to_lowercase();
    if base.ends_with(".exe") {
        return base;
    }
    if eh_aumid_hex(aumid) {
        return exe_da_janela_com_aumid(aumid).map(|e| e.to_lowercase()).unwrap_or_else(|| "firefox.exe".into());
    }
    match nome_app(aumid).as_str() {
        "Chrome" => "chrome.exe".into(),
        "Edge" => "msedge.exe".into(),
        "Brave" => "brave.exe".into(),
        "Firefox" => "firefox.exe".into(),
        _ => format!("{}.exe", aumid.split('!').next().unwrap_or(aumid).to_lowercase()),
    }
}

/// Primeira janela (ordem Z) principal do executável: visível, com título, sem dono, que não
/// seja ferramenta nem esteja "cloaked".
fn janela_principal_do_exe(exe: &str) -> Option<HWND> {
    let mut achada = None;
    // Várias janelas por processo: o nome do exe é consultado uma vez por PID.
    let mut visto: Vec<(u32, bool)> = Vec::new();
    enumerar_janelas(|h| {
        // SAFETY: apenas consultas a uma janela existente.
        let principal = unsafe {
            IsWindowVisible(h).as_bool()
                && !GetWindow(h, GW_OWNER).is_ok_and(|dono| !dono.0.is_null())
                &&GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
                && GetWindowTextLengthW(h) != 0
        };
        if !principal || oculta_pelo_dwm(h) {
            return ControlFlow::Continue(());
        }
        let pid = pid_da_janela(h);
        let bate = match visto.iter().find(|(p, _)| *p == pid) {
            Some(&(_, v)) => v,
            None => {
                let v = nome_processo(pid).is_some_and(|n| n.eq_ignore_ascii_case(exe));
                visto.push((pid, v));
                v
            }
        };
        if bate {
            achada = Some(h);
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    });
    achada
}

/// Traz o app para a frente: empacotado (AUMID com `!`) por ativação; os demais pela janela
/// principal do processo. Se o Windows negar o foco, fica o comportamento padrão (o ícone pisca
/// na barra); não usamos truques para forçá-lo.
pub(crate) fn trazer_para_frente(aumid: &str) -> Result<(), String> {
    if aumid.contains('!') {
        com_mta();
        // SAFETY: criação padrão de objeto COM.
        let m: IApplicationActivationManager =
            unsafe { CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_ALL) }.map_err(|e| e.to_string())?;
        // SAFETY: `HSTRING` termina em nulo e vive durante a chamada.
        return unsafe { m.ActivateApplication(&HSTRING::from(aumid), PCWSTR::null(), AO_NONE) }
            .map(drop)
            .map_err(|e| e.to_string());
    }
    let h = janela_principal_do_exe(&exe_do_player(aumid)).ok_or_else(|| "janela do player não encontrada".to_string())?;
    // SAFETY: janela de outro processo; as chamadas só pedem a ação (sem forçar foco).
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn nome_app_conhecidos_e_exes() {
        assert_eq!(nome_app("Spotify.exe"), "Spotify");
        assert_eq!(nome_app("firefox.exe"), "Firefox");
        assert_eq!(nome_app("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), "Media Player");
        assert_eq!(nome_app("MSEdge"), "Edge");
        assert_eq!(nome_app("vlc.exe"), "VLC");
        // Executável desconhecido: nome inteiro, sem ".exe", com a primeira letra maiúscula.
        assert_eq!(nome_app("obs64.exe"), "Obs64");
        assert_eq!(nome_app("notepad++.exe"), "Notepad++");
        // AUMID sem `_`: último trecho depois do ponto.
        assert_eq!(nome_app("Empresa.Leitor"), "Leitor");
        assert_eq!(nome_app(""), "");
        // Extensão em maiúsculas e AUMID empacotado com hash do publicador.
        assert_eq!(nome_app("WINWORD.EXE"), "WINWORD");
        assert_eq!(nome_app("Empresa.Leitor_8wekyb3d8bbwe!App"), "Leitor");
        assert_eq!(nome_app("my_tool.exe"), "My_tool");
    }

    #[test]
    fn aumid_hex() {
        assert!(eh_aumid_hex("308046B0AF4A39CB"));
        assert!(!eh_aumid_hex("308046B0AF4A39CG"));
        assert!(!eh_aumid_hex("308046B0AF4A39C"));
    }

    #[test]
    fn capitaliza() {
        assert_eq!(capitalizar("éxito"), "Éxito");
        assert_eq!(capitalizar("a"), "A");
        assert_eq!(capitalizar(""), "");
    }

    #[test]
    fn exe_do_player_sem_janela() {
        assert_eq!(exe_do_player(r"C:\Apps\Spotify.exe"), "spotify.exe");
        assert_eq!(exe_do_player("Chrome"), "chrome.exe");
        assert_eq!(exe_do_player("MSEdge"), "msedge.exe");
        assert_eq!(exe_do_player("foo!bar"), "foo.exe");
    }
}
