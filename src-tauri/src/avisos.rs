//! Avisos do sistema, todos por evento (nada de consulta em intervalo) e só em mudança real:
//! - Caps Lock: Raw Input (`RIDEV_INPUTSINK`) numa janela só de mensagens; nada de hook global.
//! - Modo avião: `RegNotifyChangeKeyValue` em `...\RadioManagement\SystemRadioState` (somente leitura).
//! - Rede: `NetworkInformation::NetworkStatusChanged` com debounce de ~3 s.
//!
//! Evento `aviso`: `{ tipo: "capslock", ativo }` | `{ tipo: "aviao", ativo }` |
//! `{ tipo: "rede", conectado, nome, wifi }`. Nada é emitido no arranque.
//! Privacidade: o nome da rede vai para a UI, nunca para o log.

use crate::registro::hr;
use crate::tipos::{Emissor, EmissorFixo, Guardado};
use crate::win::{com_mta, Chave};
use serde_json::{json, Value};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;
use windows::core::{w, PCWSTR};
use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler};
use windows::Win32::Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegNotifyChangeKeyValue, HKEY_LOCAL_MACHINE, KEY_NOTIFY, KEY_READ, REG_NOTIFY_CHANGE_LAST_SET,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CAPITAL};
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RIDEV_INPUTSINK,
    RID_INPUT, RIM_TYPEKEYBOARD,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassExW, TranslateMessage, HWND_MESSAGE,
    MSG, RI_KEY_BREAK, WINDOW_EX_STYLE, WINDOW_STYLE, WM_INPUT, WNDCLASSEXW,
};

static EMISSOR: EmissorFixo = EmissorFixo::novo();
/// Estado do Caps Lock mantido por nós: o GetKeyState de uma thread sem foco não é confiável.
static CAPS: AtomicBool = AtomicBool::new(false);
/// Último estado conhecido (para `estado_inicial` e a aba Sistema); vazio = ainda não lido.
static AVIAO: Guardado<bool> = Guardado::novo();
static REDE: Guardado<Rede> = Guardado::novo();

/// Estado atual de Caps Lock, modo avião e rede: `{ capslock, aviao, rede: { conectado, nome, wifi } | null }`.
pub fn estado_atual() -> Value {
    json!({
        "capslock": CAPS.load(Ordering::Relaxed),
        "aviao": AVIAO.ler(),
        "rede": REDE.ler().map(|r| r.payload()),
    })
}

fn emitir(v: Value) {
    EMISSOR.emitir("aviso", v);
}

// ---- Caps Lock ----

unsafe extern "system" fn proc_janela(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_INPUT {
        // SAFETY: lp é o HRAWINPUT recebido neste WM_INPUT.
        unsafe { tratar_entrada(HRAWINPUT(lp.0 as *mut c_void)) };
    }
    // SAFETY: o WM_INPUT também precisa passar pelo DefWindowProc (libera o dado bruto).
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Alterna o estado do Caps Lock quando a tecla é solta. Roda a cada tecla do sistema (inclusive
/// em jogo), por isso lê direto num RAWINPUT na pilha, sem alocar.
///
/// # Safety
/// `h` deve ser o handle de um WM_INPUT em tratamento.
unsafe fn tratar_entrada(h: HRAWINPUT) {
    let mut ri = RAWINPUT::default();
    let mut tam = size_of::<RAWINPUT>() as u32;
    let cab = size_of::<RAWINPUTHEADER>() as u32;
    // SAFETY: `ri` tem `tam` bytes e o alinhamento de RAWINPUT. Só o teclado está registrado e o
    // dado dele sempre cabe; se não couber, a chamada falha (u32::MAX) sem escrever.
    let lido = unsafe { GetRawInputData(h, RID_INPUT, Some((&mut ri as *mut RAWINPUT).cast::<c_void>()), &mut tam, cab) };
    if lido == u32::MAX || lido == 0 || ri.header.dwType != RIM_TYPEKEYBOARD.0 {
        return;
    }
    // SAFETY: dwType diz que a união contém o teclado.
    let kb = unsafe { ri.data.keyboard };
    if kb.VKey == VK_CAPITAL.0 && u32::from(kb.Flags) & RI_KEY_BREAK != 0 {
        let ativo = !CAPS.fetch_xor(true, Ordering::Relaxed);
        emitir(json!({ "tipo": "capslock", "ativo": ativo }));
    }
}

fn thread_capslock() {
    // SAFETY: janela, classe e laço de mensagens pertencem a esta thread; a janela é só de
    // mensagens (HWND_MESSAGE), invisível e sem foco.
    unsafe {
        let Ok(inst) = GetModuleHandleW(None) else { return };
        let inst = HINSTANCE(inst.0);
        let classe = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc_janela),
            hInstance: inst,
            lpszClassName: w!("BeiralAvisos"),
            ..Default::default()
        };
        // Classe já registrada = a supervisão reiniciou esta thread; serve a mesma.
        if RegisterClassExW(&classe) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            erro!("avisos", "RegisterClassExW falhou (código {}); Caps Lock desativado", GetLastError().0);
            return;
        }
        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BeiralAvisos"),
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(inst),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                erro!("avisos", "janela de mensagens do Caps Lock falhou: {}", hr(&e));
                return;
            }
        };
        let dispositivo = RAWINPUTDEVICE {
            usUsagePage: 0x01, // desktop genérico
            usUsage: 0x06,     // teclado
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        if let Err(e) = RegisterRawInputDevices(&[dispositivo], size_of::<RAWINPUTDEVICE>() as u32) {
            erro!("avisos", "RegisterRawInputDevices falhou: {}; Caps Lock desativado", hr(&e));
            return;
        }
        CAPS.store(GetKeyState(i32::from(VK_CAPITAL.0)) & 1 != 0, Ordering::Relaxed);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

// ---- modo avião ----

const CHAVE_AVIAO: PCWSTR = w!(r"SYSTEM\CurrentControlSet\Control\RadioManagement\SystemRadioState");

/// O estado é o valor padrão (sem nome) da subchave: 1 = modo avião ligado.
fn ler_aviao(chave: &Chave) -> Option<bool> {
    chave.valor::<4>(PCWSTR::null()).map(|d| u32::from_le_bytes(d) != 0)
}

fn thread_aviao() {
    // Só leitura/notificação; a chave fecha no Drop.
    let chave = match Chave::abrir(HKEY_LOCAL_MACHINE, CHAVE_AVIAO, KEY_READ | KEY_NOTIFY) {
        Ok(c) => c,
        Err(r) => {
            aviso!("avisos", "chave do modo avião indisponível (código {}); aviso de avião desativado", r.0);
            return;
        }
    };
    // SAFETY: evento de reinício automático, usado só por esta thread.
    let Ok(evento) = (unsafe { CreateEventW(None, false, false, None) }) else { return };
    let mut anterior: Option<bool> = None;
    let mut primeira = true;
    loop {
        // Arma a notificação ANTES de ler, para não perder uma mudança no intervalo.
        // SAFETY: chave e evento válidos durante o laço.
        let r = unsafe { RegNotifyChangeKeyValue(chave.hkey(), false, REG_NOTIFY_CHANGE_LAST_SET, Some(evento), true) };
        if r.is_err() {
            aviso!("avisos", "RegNotifyChangeKeyValue falhou (código {}); aviso de avião parado", r.0);
            break;
        }
        if let Some(a) = ler_aviao(&chave) {
            if !primeira && anterior != Some(a) {
                emitir(json!({ "tipo": "aviao", "ativo": a }));
            }
            anterior = Some(a);
            AVIAO.guardar(a);
        }
        primeira = false;
        // SAFETY: espera no evento criado acima.
        unsafe { WaitForSingleObject(evento, INFINITE) };
    }
}

// ---- rede ----

#[derive(Clone, PartialEq)]
struct Rede {
    conectado: bool,
    nome: String,
    wifi: bool,
}

impl Rede {
    fn payload(&self) -> Value {
        json!({ "conectado": self.conectado, "nome": self.nome, "wifi": self.wifi })
    }
}

/// `ultima`: ao ficar offline o perfil some; mantemos o último nome e tipo conhecidos.
fn ler_rede(ultima: Option<&Rede>) -> Rede {
    match NetworkInformation::GetInternetConnectionProfile() {
        Ok(p) => Rede {
            conectado: p.GetNetworkConnectivityLevel().is_ok_and(|n| n == NetworkConnectivityLevel::InternetAccess),
            nome: p.ProfileName().map(|s| s.to_string()).unwrap_or_default(),
            wifi: p.IsWlanConnectionProfile().unwrap_or(false),
        },
        Err(_) => Rede {
            conectado: false,
            nome: ultima.map(|r| r.nome.clone()).unwrap_or_default(),
            wifi: ultima.is_some_and(|r| r.wifi),
        },
    }
}

fn thread_rede() {
    com_mta();
    let (tx, rx) = channel::<()>();
    let registro = NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(move |_| {
        let _ = tx.send(());
        Ok(())
    }));
    if let Err(e) = registro {
        aviso!("avisos", "NetworkStatusChanged indisponível: {}; aviso de rede desativado", hr(&e));
        return;
    }
    let mut ultima = ler_rede(None);
    REDE.guardar(ultima.clone());
    while rx.recv().is_ok() {
        // Debounce: espera 3 s sem novos eventos antes de ler (Wi-Fi reconectando pisca muito).
        loop {
            match rx.recv_timeout(Duration::from_secs(3)) {
                Ok(()) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        let atual = ler_rede(Some(&ultima));
        if atual != ultima {
            let mut v = atual.payload();
            v["tipo"] = json!("rede");
            emitir(v);
            REDE.guardar(atual.clone());
            ultima = atual;
        }
    }
}

pub fn iniciar(emitir: Emissor) {
    if !EMISSOR.definir(emitir) {
        return; // já iniciado
    }
    let tarefas: [(&str, fn()); 3] =
        [("avisos-caps", thread_capslock), ("avisos-aviao", thread_aviao), ("avisos-rede", thread_rede)];
    for (nome, f) in tarefas {
        crate::registro::supervisionar(nome, f);
    }
}
