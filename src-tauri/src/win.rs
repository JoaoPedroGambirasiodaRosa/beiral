//! Utilitários Win32/COM usados por vários módulos: inicialização COM, processos, janelas e
//! registro. Tudo aqui é fino e sem estado (exceto o marcador de COM por thread).

use std::cell::Cell;
use std::ops::ControlFlow;
use windows::core::{Param, BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HWND, LPARAM, WIN32_ERROR};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, REG_SAM_FLAGS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId};

// ---- COM ----

/// Garante COM (MTA) na thread atual. Só a primeira chamada por thread vai ao Windows; o
/// resultado é ignorado de propósito: na thread principal (já STA, pelo WebView2) a chamada
/// devolve RPC_E_CHANGED_MODE e o COM continua utilizável no modelo que já existe.
pub(crate) fn com_mta() {
    thread_local!(static FEITO: Cell<bool> = const { Cell::new(false) });
    FEITO.with(|feito| {
        if !feito.replace(true) {
            // SAFETY: inicialização padrão do COM; nunca desfeita (a thread vive até o fim).
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        }
    });
}

/// Interface COM movida entre threads (ex. sessão de áudio que chega num callback e é assinada
/// na thread de trabalho). Os objetos de áudio usados aqui vivem em MTA, sem afinidade de thread.
pub(crate) struct Enviavel<T>(pub T);
// SAFETY: só é usado com objetos COM de áudio em MTA, que podem ser chamados de qualquer thread.
unsafe impl<T> Send for Enviavel<T> {}

// ---- processos e janelas ----

/// Nome do executável (ex. "firefox.exe") do processo `pid`, se acessível.
pub(crate) fn nome_processo(pid: u32) -> Option<String> {
    // SAFETY: OpenProcess só com permissão de consulta; o handle é fechado logo abaixo.
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 520];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` tem `len` posições; o Windows escreve no máximo isso e devolve o tamanho usado.
    let r = unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) };
    // SAFETY: handle aberto acima e ainda não fechado.
    let _ = unsafe { CloseHandle(h) };
    r.ok()?;
    let caminho = String::from_utf16_lossy(&buf[..len as usize]);
    caminho.rsplit(['\\', '/']).next().map(str::to_string)
}

/// PID do processo dono da janela (0 se a janela não existe mais).
pub(crate) fn pid_da_janela(h: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: só consulta; `pid` é uma variável local.
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

/// Janela "cloaked" pelo DWM (outra área de trabalho virtual, app UWP suspenso): existe e diz
/// que está visível, mas o usuário não a vê.
pub(crate) fn oculta_pelo_dwm(h: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: o atributo DWMWA_CLOAKED é um u32; o buffer local tem exatamente esse tamanho.
    let r = unsafe {
        DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), size_of::<u32>() as u32)
    };
    r.is_ok() && cloaked != 0
}

/// Percorre as janelas de nível superior (ordem Z) até `f` devolver `Break`.
pub(crate) fn enumerar_janelas<F: FnMut(HWND) -> ControlFlow<()>>(mut f: F) {
    unsafe extern "system" fn ponte<F: FnMut(HWND) -> ControlFlow<()>>(h: HWND, l: LPARAM) -> BOOL {
        // SAFETY: `l` é o `&mut F` passado abaixo, vivo durante todo o EnumWindows (síncrono).
        let f = unsafe { &mut *(l.0 as *mut F) };
        BOOL::from(f(h).is_continue())
    }
    // SAFETY: o ponteiro para `f` vale durante a chamada; a ponte é do mesmo tipo `F`.
    // O retorno é ignorado: parar cedo (Break) faz o EnumWindows devolver "erro" sem ser falha.
    let _ = unsafe { EnumWindows(Some(ponte::<F>), LPARAM(&mut f as *mut F as isize)) };
}

// ---- registro do Windows ----

/// Chave do registro aberta; fechada no Drop.
pub(crate) struct Chave(HKEY);

impl Chave {
    pub(crate) fn abrir(pai: HKEY, caminho: impl Param<PCWSTR>, acesso: REG_SAM_FLAGS) -> Result<Self, WIN32_ERROR> {
        let mut h = HKEY::default();
        // SAFETY: `h` é uma variável local; a chave aberta passa a ser do `Chave` devolvido.
        let r = unsafe { RegOpenKeyExW(pai, caminho, None, acesso, &mut h) };
        if r == ERROR_SUCCESS {
            Ok(Chave(h))
        } else {
            Err(r)
        }
    }

    pub(crate) fn hkey(&self) -> HKEY {
        self.0
    }

    /// Nomes das subchaves imediatas.
    pub(crate) fn subchaves(&self) -> Vec<String> {
        let mut v = Vec::new();
        let mut buf = [0u16; 512];
        for i in 0.. {
            let mut len = buf.len() as u32;
            // SAFETY: `buf` tem `len` posições; o Windows devolve em `len` quantas usou.
            let r = unsafe { RegEnumKeyExW(self.0, i, Some(PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None) };
            if r != ERROR_SUCCESS {
                break;
            }
            v.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        v
    }

    /// Valor binário de exatamente `N` bytes (DWORD = 4, QWORD = 8); nome nulo = valor padrão.
    pub(crate) fn valor<const N: usize>(&self, nome: impl Param<PCWSTR>) -> Option<[u8; N]> {
        let mut dado = [0u8; N];
        let mut tam = N as u32;
        // SAFETY: o buffer local tem `tam` bytes; o Windows não escreve além disso.
        let r = unsafe { RegQueryValueExW(self.0, nome, None, None, Some(dado.as_mut_ptr()), Some(&mut tam)) };
        (r == ERROR_SUCCESS && tam as usize == N).then_some(dado)
    }
}

impl Drop for Chave {
    fn drop(&mut self) {
        // SAFETY: chave aberta em `abrir` e fechada só aqui.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}
