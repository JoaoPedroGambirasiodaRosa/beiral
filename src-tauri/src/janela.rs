//! Janela do Beiral: estilos, posição por monitor/DPI, clique-através (bit WS_EX_TRANSPARENT
//! alternado por nós) e tela cheia (eventos do Windows, sem consulta periódica).
//!
//! Duas threads: `beiral-cursor` (clique-através e troca de monitor por GetCursorPos adaptativo;
//! um hook de mouse global adicionaria latência aos jogos) e `beiral-hooks` (SetWinEventHook fora
//! de contexto + laço de mensagens, que rechecam a tela cheia).

use crate::tipos::{Emissor, EmissorFixo, Guardado};
use crate::win::{oculta_pelo_dwm, pid_da_janela};
use serde_json::{json, Value};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use tauri::WebviewWindow;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
};
use windows::core::{Interface, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HDC, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetClassNameW, GetCursorPos, GetForegroundWindow, GetMessageW, GetTopWindow, GetWindow,
    GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindow, IsWindowVisible, IsZoomed, KillTimer, SetForegroundWindow,
    SetTimer, SetWindowLongPtrW, SetWindowPos, TranslateMessage, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, GWL_EXSTYLE, GWL_STYLE, GW_HWNDNEXT, HWND_TOPMOST, MSG,
    OBJID_WINDOW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WS_CAPTION, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

// Janela lógica: cabe a maior forma (a aberta larga com +15% de tamanho, as curvas da gaveta) e a sombra.
const LARGURA: f64 = 700.0;
const ALTURA: f64 = 232.0;
/// Cursor a menos disso (px físicos) do topo do monitor = "perto": checagem a ~30 Hz; senão ~4 Hz.
const ZONA_TOPO_PX: i32 = 260;
const PASSO_PERTO: Duration = Duration::from_millis(33);
const PASSO_LONGE: Duration = Duration::from_millis(250);
/// De quanto em quanto tempo confere se a ilha continua no lugar certo do monitor.
const CONFERE_POSICAO: Duration = Duration::from_secs(1);
/// Junta rajadas de eventos de janela (arrastar, animações) numa rechecagem só.
const ATRASO_RECHECAGEM_MS: u32 = 60;

// ---- área interativa ----

/// Área (px lógicos relativos à janela) onde a janela recebe o mouse.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Area {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// Padrão inicial: o tracinho (72x8 centralizado no topo) com folga de 6 px.
static AREA: Mutex<Area> = Mutex::new(Area { x: (LARGURA - 72.0) / 2.0 - 6.0, y: 0.0, w: 84.0, h: 14.0 });

pub(crate) fn definir_area(x: f64, y: f64, largura: f64, altura: f64) {
    *AREA.lock().unwrap_or_else(PoisonError::into_inner) = Area { x, y, w: largura, h: altura };
}

fn area_atual() -> Area {
    *AREA.lock().unwrap_or_else(PoisonError::into_inner)
}

/// O ponto (px físicos de tela) está na área interativa da janela que começa em `janela`?
fn dentro_da_area(p: POINT, janela: &RECT, a: &Area, escala: f64) -> bool {
    let (ax, ay) = (f64::from(janela.left) + a.x * escala, f64::from(janela.top) + a.y * escala);
    let (px, py) = (f64::from(p.x), f64::from(p.y));
    px >= ax && px < ax + a.w * escala && py >= ay && py < ay + a.h * escala
}

// ---- geometria (pura) ----

fn cruza(a: &RECT, b: &RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

fn cobre(r: &RECT, m: &RECT) -> bool {
    r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
}

/// Retângulo (x, y, largura, altura) da ilha em px físicos: topo central do monitor, colada na
/// borda de cima (a ilha é uma gaveta que sai da borda da tela).
fn retangulo_da_ilha(m: &RECT, escala: f64) -> (i32, i32, i32, i32) {
    let larg = (LARGURA * escala).round() as i32;
    let alt = (ALTURA * escala).round() as i32;
    (m.left + ((m.right - m.left) - larg) / 2, m.top, larg, alt)
}

// ---- monitores ----

#[derive(Clone, Copy)]
struct Monitor {
    h: HMONITOR,
    rect: RECT,
    escala: f64,
}

// SAFETY: HMONITOR é só um identificador do sistema, válido em qualquer thread.
unsafe impl Send for Monitor {}

fn monitor_de(h: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: `info` local com cbSize correto.
    if !unsafe { GetMonitorInfoW(h, &mut info) }.as_bool() {
        return None;
    }
    let (mut dx, mut dy) = (96u32, 96u32);
    // SAFETY: ponteiros para variáveis locais.
    if unsafe { GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) }.is_err() || dx == 0 {
        dx = 96;
    }
    Some(Monitor { h, rect: info.rcMonitor, escala: f64::from(dx) / 96.0 })
}

fn monitor_handle_no_ponto(p: POINT) -> HMONITOR {
    // SAFETY: chamada simples; com DEFAULTTONEAREST sempre devolve um monitor.
    unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST) }
}

fn indice_do_monitor(alvo: HMONITOR) -> usize {
    unsafe extern "system" fn cb(h: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        // SAFETY: `l` aponta para o Vec abaixo, vivo durante a enumeração (síncrona).
        let lista = unsafe { &mut *(l.0 as *mut Vec<HMONITOR>) };
        lista.push(h);
        BOOL(1)
    }
    let mut lista: Vec<HMONITOR> = Vec::new();
    // SAFETY: o ponteiro do Vec vale durante a chamada síncrona.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut lista as *mut Vec<HMONITOR> as isize)) };
    lista.iter().position(|&m| m == alvo).unwrap_or(0)
}

fn cursor() -> Option<POINT> {
    let mut p = POINT::default();
    // SAFETY: `p` é um POINT local.
    unsafe { GetCursorPos(&mut p) }.ok().map(|()| p)
}

fn retangulo(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    // SAFETY: `r` é um RECT local.
    unsafe { GetWindowRect(h, &mut r) }.ok().map(|()| r)
}

// ---- estilos e posição ----

fn hwnd_de(w: &WebviewWindow) -> Option<HWND> {
    // A versão do crate windows usada pelo tauri pode diferir; convertemos pelo ponteiro.
    w.hwnd().ok().map(|h| HWND(h.0 as _))
}

/// Estilos que a ilha precisa: não ativável, janela de ferramenta (fora do Alt+Tab), em camadas
/// e começando clique-através. O tao só reescreve o estilo estendido quando uma flag dele muda
/// (o que não fazemos depois do show), então os bits persistem sem reaplicar.
fn aplicar_estilos(hwnd: HWND) {
    let bits = (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize;
    // SAFETY: hwnd é a janela da ilha, do nosso processo; só estilo e ordem Z (sem ativar).
    unsafe {
        let atual = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, atual | bits);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// Liga/desliga o clique-através mexendo só no bit WS_EX_TRANSPARENT (mantém LAYERED e NOACTIVATE).
fn definir_clique_atraves(hwnd: HWND, ignorar: bool) {
    let bit = WS_EX_TRANSPARENT.0 as isize;
    // SAFETY: hwnd é a janela da ilha; leitura e escrita do estilo estendido.
    unsafe {
        let atual = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let novo = if ignorar { atual | bit } else { atual & !bit };
        if novo != atual {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, novo);
        }
    }
}

fn posicionar(hwnd: HWND, m: &Monitor) {
    let (x, y, larg, alt) = retangulo_da_ilha(&m.rect, m.escala);
    // SAFETY: hwnd é a janela da ilha; não ativa.
    let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, larg, alt, SWP_NOACTIVATE) };
}

// ---- modo teclado ----

static TECLADO: AtomicBool = AtomicBool::new(false);
/// Janela que estava em primeiro plano antes do modo teclado (HWND como número; 0 = nenhuma).
static ANTERIOR: AtomicIsize = AtomicIsize::new(0);

/// Liga/desliga o bit WS_EX_NOACTIVATE (a ilha normalmente nunca é ativada).
fn definir_nao_ativavel(hwnd: HWND, nao_ativavel: bool) {
    let bit = WS_EX_NOACTIVATE.0 as isize;
    // SAFETY: hwnd é a janela da ilha; leitura e escrita do estilo estendido, e SetWindowPos só
    // para a mudança de estilo valer (sem mover, dimensionar nem ativar).
    unsafe {
        let atual = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let novo = if nao_ativavel { atual | bit } else { atual & !bit };
        if novo != atual {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, novo);
            let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED);
        }
    }
}

fn hwnd_da_ilha() -> Option<HWND> {
    let v = HWND_ILHA.load(Ordering::Relaxed);
    (v != 0).then_some(HWND(v as *mut _))
}

/// Sai do modo teclado (se estava nele): repõe o estilo e, se `devolver_foco` e a ilha ainda for a
/// janela em primeiro plano, devolve o foco à janela de antes (se ela ainda existir).
/// Quando sai por conta própria (outro app, tela cheia) avisa a interface com o evento `teclado`.
fn sair_do_teclado(devolver_foco: bool) {
    if !TECLADO.swap(false, Ordering::AcqRel) {
        return;
    }
    let Some(hwnd) = hwnd_da_ilha() else { return };
    definir_nao_ativavel(hwnd, true);
    let anterior = HWND(ANTERIOR.swap(0, Ordering::AcqRel) as *mut _);
    if devolver_foco && !anterior.0.is_null() {
        // SAFETY: consultas simples e SetForegroundWindow numa janela de outro app que ainda existe;
        // só quando a ilha ainda é a janela ativa (senão o usuário já foi para outro lugar).
        unsafe {
            if IsWindow(Some(anterior)).as_bool() && GetForegroundWindow() == hwnd {
                let _ = SetForegroundWindow(anterior);
            }
        }
    }
    if !devolver_foco {
        EMISSOR.emitir("teclado", json!({ "ativo": false }));
    }
    debug!("janela", "modo teclado desligado");
}

/// Comando `janela_teclado`: a UI só chama depois de um CLIQUE num campo de texto. Nunca simula
/// teclas nem usa AttachThreadInput: o clique dá à ilha o direito de ir para o primeiro plano.
pub(crate) fn definir_teclado(ativo: bool) -> Result<(), String> {
    if !ativo {
        sair_do_teclado(true);
        // Sempre repõe o estilo (idempotente), mesmo que o modo já tivesse terminado sozinho.
        if let Some(h) = hwnd_da_ilha() {
            definir_nao_ativavel(h, true);
        }
        return Ok(());
    }
    let hwnd = hwnd_da_ilha().ok_or("a janela da ilha ainda não existe")?;
    if tela_cheia() {
        return Err("a ilha está oculta por um app em tela cheia".into());
    }
    if TECLADO.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    // SAFETY: consulta simples.
    let fg = unsafe { GetForegroundWindow() };
    if !fg.0.is_null() && fg != hwnd {
        ANTERIOR.store(fg.0 as isize, Ordering::Release);
    }
    definir_nao_ativavel(hwnd, false);
    // SAFETY: hwnd é a janela da ilha; o clique do usuário nela dá direito ao primeiro plano.
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = SetForegroundWindow(hwnd);
    }
    if let Some(j) = JANELA.get() {
        let _ = j.set_focus();
    }
    debug!("janela", "modo teclado ligado");
    Ok(())
}

// ---- memória do WebView2 ----

/// Meta de memória pedida por último: 0 = normal (padrão do WebView2), 1 = baixa.
static MEMORIA_BAIXA: AtomicU8 = AtomicU8::new(0);
/// O runtime não tem `ICoreWebView2_19` (anterior ao 114): não tenta mais nesta execução.
static MEMORIA_SEM_SUPORTE: AtomicBool = AtomicBool::new(false);

/// Comando `janela_memoria`: com a ilha fechada a UI pede meta BAIXA (o WebView2 descarta caches
/// e pode devolver memória ao sistema) e, ao abrir, NORMAL. Aplicado na thread da janela; precisa
/// do runtime do WebView2 com `ICoreWebView2_19` (114+). Sem ele, registra uma vez e ignora.
pub(crate) fn definir_memoria(baixa: bool) -> Result<(), String> {
    if MEMORIA_SEM_SUPORTE.load(Ordering::Relaxed) {
        return Ok(());
    }
    let janela = JANELA.get().ok_or("a janela da ilha ainda não existe")?;
    if MEMORIA_BAIXA.swap(u8::from(baixa), Ordering::AcqRel) == u8::from(baixa) {
        return Ok(()); // já está nessa meta
    }
    let nivel = if baixa { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL };
    let r = janela.with_webview(move |w| {
        // SAFETY: chamada COM no controlador do WebView2, na thread da janela (onde o Tauri entrega
        // este fechamento), com a interface válida durante a chamada.
        let Ok(wv) = (unsafe { w.controller().CoreWebView2() }).and_then(|c| c.cast::<ICoreWebView2_19>()) else {
            MEMORIA_SEM_SUPORTE.store(true, Ordering::Relaxed);
            aviso!("janela", "WebView2 sem meta de memória (runtime antigo); janela_memoria ignorada");
            return;
        };
        // SAFETY: idem; o valor é uma das duas constantes do enum.
        match unsafe { wv.SetMemoryUsageTargetLevel(nivel) } {
            Ok(()) => debug!("janela", "meta de memória do WebView2: {}", if baixa { "baixa" } else { "normal" }),
            Err(e) => {
                MEMORIA_BAIXA.store(u8::from(!baixa), Ordering::Release); // o próximo pedido tenta de novo
                aviso!("janela", "meta de memória do WebView2 falhou: {}", crate::registro::hr(&e));
            }
        }
    });
    r.map_err(|e| {
        MEMORIA_BAIXA.store(u8::from(!baixa), Ordering::Release);
        format!("não foi possível acessar o WebView2: {e}")
    })
}

// ---- tela cheia ----

fn eh_shell(h: HWND) -> bool {
    let mut buf = [0u16; 64];
    // SAFETY: buffer local; o Windows devolve quantos caracteres escreveu.
    let n = unsafe { GetClassNameW(h, &mut buf) }.max(0) as usize;
    matches!(
        String::from_utf16_lossy(&buf[..n]).as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

/// Janela que o usuário de fato vê: visível, não minimizada, não "cloaked", sem ser sobreposição
/// clique-através, ferramenta, não ativável, nossa ou do shell.
fn janela_de_verdade(h: HWND, meu_pid: u32) -> bool {
    // SAFETY: apenas consultas a uma janela.
    let visivel = unsafe {
        IsWindowVisible(h).as_bool()
            && !IsIconic(h).as_bool()
            && GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & (WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0)
                == 0
    };
    visivel && !oculta_pelo_dwm(h) && pid_da_janela(h) != meu_pid && !eh_shell(h)
}

/// Cobre o monitor inteiro? Janela maximizada com barra de título não conta (com a barra de
/// tarefas oculta automaticamente ela também ocupa a tela toda, e a ilha deve continuar ali).
fn cobre_monitor(h: HWND, m: &Monitor) -> bool {
    let Some(r) = retangulo(h) else { return false };
    // SAFETY: apenas consultas a uma janela.
    let maximizada_com_barra = unsafe {
        IsZoomed(h).as_bool() && GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0
    };
    !maximizada_com_barra && cobre(&r, &m.rect)
}

/// A janela mais alta na ordem Z que aparece no monitor (ignorando as que não contam).
fn janela_do_topo(m: &Monitor) -> Option<HWND> {
    let meu_pid = std::process::id();
    // SAFETY: apenas consultas; o laço é limitado.
    let mut h = unsafe { GetTopWindow(None) }.ok()?;
    for _ in 0..1024 {
        if janela_de_verdade(h, meu_pid) {
            if let Some(r) = retangulo(h).filter(|r| r.right > r.left && r.bottom > r.top) {
                if cruza(&r, &m.rect) {
                    return Some(h);
                }
            }
        }
        // SAFETY: consulta simples; erro = fim da lista.
        h = unsafe { GetWindow(h, GW_HWNDNEXT) }.ok()?;
    }
    None
}

/// Algo em tela cheia no monitor da ilha? Vale também quando o foco está em outro monitor
/// (ex. jogo em "tela cheia sem bordas" aqui e o chat aberto no outro).
fn tela_cheia_em(m: &Monitor) -> bool {
    // SAFETY: consulta simples.
    let fg = unsafe { GetForegroundWindow() };
    // SAFETY: consulta simples a uma janela.
    let fg_aqui = !fg.0.is_null()
        && pid_da_janela(fg) != std::process::id()
        && !eh_shell(fg)
        && unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) } == m.h;
    if fg_aqui {
        // SAFETY: consulta simples.
        let estado = unsafe { SHQueryUserNotificationState() };
        if estado.is_ok_and(|e| e == QUNS_RUNNING_D3D_FULL_SCREEN || e == QUNS_PRESENTATION_MODE) {
            return true;
        }
    }
    janela_do_topo(m).is_some_and(|h| cobre_monitor(h, m))
}

// ---- estado compartilhado ----

static TELA_CHEIA: AtomicBool = AtomicBool::new(false);
/// Monitor onde a ilha está agora (a decisão de tela cheia vale para ele) e o payload `monitor`.
static MONITOR: Guardado<(Monitor, Value)> = Guardado::novo();
static EMISSOR: EmissorFixo = EmissorFixo::novo();
/// Janela da ilha (para dar foco ao WebView no modo teclado) e seu HWND como número.
static JANELA: OnceLock<WebviewWindow> = OnceLock::new();
static HWND_ILHA: AtomicIsize = AtomicIsize::new(0);
/// Serializa as rechecagens (thread dos hooks e thread do cursor) para os eventos saírem em ordem.
static RECHECAGEM: Mutex<()> = Mutex::new(());

/// Estado de tela cheia (para `estado_inicial`): a UI o pede depois de registrar os ouvintes.
pub(crate) fn tela_cheia_atual() -> Value {
    json!({ "ativa": TELA_CHEIA.load(Ordering::Relaxed) })
}

/// Há tela cheia no monitor da ilha (ilha oculta)?
pub(crate) fn tela_cheia() -> bool {
    TELA_CHEIA.load(Ordering::Relaxed)
}

/// Monitor atual da ilha (para `estado_inicial`); nulo antes de a janela existir.
pub(crate) fn monitor_atual() -> Value {
    MONITOR.com(|g| g.as_ref().map_or(Value::Null, |(_, p)| p.clone()))
}

fn monitor_da_ilha() -> Option<Monitor> {
    MONITOR.com(|g| g.as_ref().map(|(m, _)| *m))
}

/// Guarda o monitor da ilha e devolve o payload do evento `monitor`.
fn guardar_monitor(m: &Monitor) -> Value {
    let p = json!({
        "indice": indice_do_monitor(m.h),
        "escala": m.escala,
        "larguraLogica": (f64::from(m.rect.right - m.rect.left) / m.escala).round(),
        "alturaLogica": (f64::from(m.rect.bottom - m.rect.top) / m.escala).round(),
    });
    MONITOR.guardar((*m, p.clone()));
    p
}

/// Recalcula a tela cheia no monitor da ilha e emite só se mudou.
fn rechecar_tela_cheia() {
    let _serie = RECHECAGEM.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(m) = monitor_da_ilha() else { return };
    let t = tela_cheia_em(&m);
    if TELA_CHEIA.swap(t, Ordering::Relaxed) != t {
        info!("janela", "{}", if t { "tela cheia no monitor da ilha: ilha oculta" } else { "tela cheia encerrada: ilha visível" });
        EMISSOR.emitir("tela-cheia", json!({ "ativa": t }));
        if t {
            sair_do_teclado(false);
        }
    }
}

// ---- tela cheia por eventos do Windows (SetWinEventHook, fora de contexto) ----

/// Já há uma rechecagem agendada? Junta rajadas de eventos.
static RECHECAGEM_PENDENTE: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn ao_timer(_: HWND, _: u32, id: usize, _: u32) {
    // SAFETY: timer de thread (hwnd nulo) criado por `agendar_rechecagem` nesta mesma thread.
    let _ = unsafe { KillTimer(None, id) };
    RECHECAGEM_PENDENTE.store(false, Ordering::Release);
    rechecar_tela_cheia();
}

fn agendar_rechecagem() {
    if RECHECAGEM_PENDENTE.swap(true, Ordering::AcqRel) {
        return;
    }
    // SAFETY: SetTimer sem janela, na thread do laço de mensagens que despacha o WM_TIMER.
    let id = unsafe { SetTimer(None, 0, ATRASO_RECHECAGEM_MS, Some(ao_timer)) };
    if id == 0 {
        RECHECAGEM_PENDENTE.store(false, Ordering::Release);
    }
}

thread_local! {
    /// Hook de mudança de posição só do processo em primeiro plano: (hook, pid). Mudança de posição
    /// é o evento mais frequente do sistema (cursor, cursor de texto, animações de qualquer app);
    /// filtrar pelo processo na origem evita acordar a ilha por eventos que ela descartaria.
    static HOOK_POSICAO: Cell<Option<(HWINEVENTHOOK, u32)>> = const { Cell::new(None) };
}

/// Passa a acompanhar a posição das janelas do processo `pid` (0 = nenhum).
fn seguir_posicao_de(pid: u32) {
    HOOK_POSICAO.with(|atual| {
        match atual.get() {
            Some((_, p)) if p == pid => return,
            Some((h, _)) => {
                // SAFETY: hook criado abaixo, nesta mesma thread.
                let _ = unsafe { UnhookWinEvent(h) };
                atual.set(None);
            }
            None => {}
        }
        if pid == 0 || pid == std::process::id() {
            return;
        }
        // SAFETY: fora de contexto; o callback roda nesta thread, dentro do laço de mensagens.
        let h = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(ao_evento),
                pid,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if h.0.is_null() {
            debug!("janela", "SetWinEventHook de posição falhou para o pid {pid}");
        } else {
            atual.set(Some((h, pid)));
        }
    });
}

unsafe extern "system" fn ao_evento(_: HWINEVENTHOOK, evento: u32, hwnd: HWND, id_objeto: i32, _: i32, _: u32, _: u32) {
    if evento == EVENT_SYSTEM_FOREGROUND {
        // Outro app ficou em primeiro plano (a ilha é pulada): o modo teclado termina sem devolver foco.
        sair_do_teclado(false);
        seguir_posicao_de(pid_da_janela(hwnd));
    } else if evento == EVENT_OBJECT_LOCATIONCHANGE {
        // Mudança de posição só interessa quando é da própria janela em primeiro plano.
        // SAFETY: consulta simples.
        if id_objeto != OBJID_WINDOW.0 || hwnd != unsafe { GetForegroundWindow() } {
            return;
        }
    }
    agendar_rechecagem();
}

/// Hooks desta thread; desfeitos ao sair (inclusive por pânico, antes de a supervisão reiniciar).
struct Hooks(Vec<HWINEVENTHOOK>);

impl Drop for Hooks {
    fn drop(&mut self) {
        seguir_posicao_de(0);
        for h in self.0.drain(..) {
            // SAFETY: hook criado por SetWinEventHook nesta mesma thread.
            let _ = unsafe { UnhookWinEvent(h) };
        }
    }
}

fn thread_hooks() {
    let mut hooks = Hooks(Vec::new());
    let faixas = [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
        (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
    ];
    for (de, ate) in faixas {
        // SKIPOWNPROCESS: os movimentos da própria ilha não interessam.
        // SAFETY: fora de contexto; os hooks e o laço de mensagens vivem nesta thread e `hooks`
        // os desfaz ao sair.
        let h = unsafe { SetWinEventHook(de, ate, None, Some(ao_evento), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS) };
        if h.0.is_null() {
            aviso!("janela", "SetWinEventHook falhou para o evento {de:#x}; tela cheia pode demorar a ser notada");
        } else {
            hooks.0.push(h);
        }
    }
    // SAFETY: consulta simples.
    seguir_posicao_de(pid_da_janela(unsafe { GetForegroundWindow() }));
    let mut msg = MSG::default();
    // SAFETY: laço de mensagens padrão desta thread (despacha os hooks e o timer).
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// A ilha saiu do lugar sem trocar de monitor? Acontece quando a resolução, a escala ou a posição
/// do monitor muda: devolve os dados novos para reposicionar. `None` = tudo no lugar.
fn conferir_posicao(hwnd: HWND, atual: &Monitor) -> Option<Monitor> {
    let m = monitor_de(atual.h)?;
    let r = retangulo(hwnd)?;
    let certo = (r.left, r.top, r.right - r.left, r.bottom - r.top) == retangulo_da_ilha(&m.rect, m.escala);
    (!certo || m.rect != atual.rect || m.escala != atual.escala).then_some(m)
}

/// Laço do cursor: clique-através pela área interativa e troca de monitor. Recomeça do monitor
/// guardado (se a supervisão reiniciar a thread, nada se perde).
fn thread_cursor(hwnd: HWND, emitir: &Emissor) {
    let Some(mut atual) = monitor_da_ilha() else { return };
    // Estado conhecido ao (re)começar: clique-através ligado até o cursor entrar na área.
    let mut ignorando = true;
    definir_clique_atraves(hwnd, true);
    let mut conferida = Instant::now();
    loop {
        let mut perto = false;
        if conferida.elapsed() >= CONFERE_POSICAO {
            conferida = Instant::now();
            if let Some(m) = conferir_posicao(hwnd, &atual) {
                let mudou = m.rect != atual.rect || m.escala != atual.escala;
                atual = m;
                posicionar(hwnd, &atual);
                if mudou {
                    let payload = guardar_monitor(&atual);
                    info!("janela", "resolução ou escala mudou (escala {}); ilha reposicionada", atual.escala);
                    emitir("monitor", payload);
                    rechecar_tela_cheia();
                }
            }
        }
        if let Some(p) = cursor() {
            // Só o handle a cada passo; a informação completa do monitor só quando ele troca.
            let h = monitor_handle_no_ponto(p);
            if h != atual.h {
                if let Some(m) = monitor_de(h) {
                    atual = m;
                    posicionar(hwnd, &atual);
                    let payload = guardar_monitor(&atual);
                    info!("janela", "ilha trocou para o monitor {} (escala {})", payload["indice"], atual.escala);
                    emitir("monitor", payload);
                    rechecar_tela_cheia(); // a decisão vale para o novo monitor
                }
            }
            let area = area_atual();
            // Área vazia (ilha oculta por tela cheia): só a troca de monitor importa, no passo
            // lento, mesmo com o cursor perto do topo (ex. menu de jogo).
            if h == atual.h && area.w > 0.0 && area.h > 0.0 {
                perto = p.y >= atual.rect.top && p.y - atual.rect.top < ZONA_TOPO_PX;
            }
            let dentro = retangulo(hwnd).is_some_and(|r| dentro_da_area(p, &r, &area, atual.escala));
            if ignorando == dentro {
                ignorando = !dentro;
                definir_clique_atraves(hwnd, ignorando);
            }
        }
        std::thread::sleep(if perto { PASSO_PERTO } else { PASSO_LONGE });
    }
}

pub(crate) fn iniciar(janela: WebviewWindow, emitir: Emissor) {
    let Some(hwnd) = hwnd_de(&janela) else {
        erro!("janela", "não foi possível obter o HWND da janela da ilha");
        return;
    };
    let Some(atual) = monitor_de(monitor_handle_no_ponto(cursor().unwrap_or_default())) else {
        erro!("janela", "nenhum monitor encontrado; ilha não posicionada");
        return;
    };
    EMISSOR.definir(emitir.clone());
    HWND_ILHA.store(hwnd.0 as isize, Ordering::Relaxed);
    let _ = JANELA.set(janela.clone());
    posicionar(hwnd, &atual);
    let _ = janela.set_focusable(false);
    let _ = janela.show();
    // Depois do show: o tao reescreve o estilo estendido ao mostrar; daqui em diante só nós o tocamos.
    aplicar_estilos(hwnd);
    let payload = guardar_monitor(&atual);
    info!("janela", "monitor inicial {} (escala {})", payload["indice"], atual.escala);
    emitir("monitor", payload);
    rechecar_tela_cheia(); // estado inicial: a UI o lê por `estado_inicial`

    crate::registro::supervisionar("beiral-hooks", thread_hooks);
    // HWND não é Send; passa o valor do ponteiro (a janela vive até o fim do processo).
    let hwnd_raw = hwnd.0 as isize;
    crate::registro::supervisionar("beiral-cursor", move || thread_cursor(HWND(hwnd_raw as *mut _), &emitir));
}

#[cfg(test)]
mod testes {
    use super::*;

    fn r(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    #[test]
    fn cobre_e_cruza_monitor() {
        let m = r(0, 0, 1920, 1080);
        assert!(cobre(&r(0, 0, 1920, 1080), &m));
        assert!(cobre(&r(-8, -8, 1928, 1088), &m), "borda invisível de janela maximizada");
        assert!(!cobre(&r(0, 0, 1920, 1040), &m), "sem cobrir a barra de tarefas");
        let segundo = r(1920, 0, 3840, 1080);
        assert!(!cobre(&r(0, 0, 1920, 1080), &segundo));
        assert!(cruza(&r(1900, 10, 2000, 20), &segundo));
        assert!(!cruza(&r(0, 0, 1920, 1080), &segundo), "encostar na borda não cruza");
    }

    #[test]
    fn ilha_no_topo_central() {
        assert_eq!(retangulo_da_ilha(&r(0, 0, 1920, 1080), 1.0), (610, 0, 700, 232));
        assert_eq!(retangulo_da_ilha(&r(1920, 0, 4480, 1440), 1.25), (1920 + 842, 0, 875, 290));
    }

    #[test]
    fn area_interativa_com_escala() {
        let janela = r(100, 50, 705, 350);
        let a = Area { x: 10.0, y: 0.0, w: 20.0, h: 10.0 };
        assert!(dentro_da_area(POINT { x: 113, y: 50 }, &janela, &a, 1.25));
        assert!(!dentro_da_area(POINT { x: 112, y: 50 }, &janela, &a, 1.25));
        assert!(dentro_da_area(POINT { x: 137, y: 62 }, &janela, &a, 1.25));
        assert!(!dentro_da_area(POINT { x: 138, y: 62 }, &janela, &a, 1.25), "borda direita é exclusiva");
        assert!(!dentro_da_area(POINT { x: 120, y: 63 }, &janela, &a, 1.25));
    }
}
