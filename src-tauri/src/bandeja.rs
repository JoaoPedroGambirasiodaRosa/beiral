//! Ícone na bandeja (Configurações, Iniciar com o Windows, Abrir pasta de logs, Reiniciar, Sair) e instância única.

use crate::config::tr;
use crate::tipos::Emissor;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::OnceLock;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{App, AppHandle, Wry};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};
use windows::Win32::System::Threading::CreateMutexW;

const CHAVE_RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALOR_RUN: PCWSTR = w!("Beiral");

/// Handle do mutex da instância única (vive até o fim do processo, ou até o "Reiniciar").
static MUTEX: AtomicIsize = AtomicIsize::new(0);

/// Garante uma única instância (mutex nomeado por sessão). Devolve false se já existe outra.
pub(crate) fn instancia_unica() -> bool {
    // SAFETY: nome literal terminado em nulo; o handle fica guardado em MUTEX.
    match unsafe { CreateMutexW(None, false, w!("Local\\BeiralInstancia")) } {
        Ok(h) => {
            // SAFETY: GetLastError logo após o CreateMutexW, na mesma thread.
            if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
                // SAFETY: handle recém-criado, não usado em outro lugar.
                let _ = unsafe { CloseHandle(h) };
                return false;
            }
            MUTEX.store(h.0 as isize, Ordering::Relaxed);
            true
        }
        // Se nem o mutex dá para criar, é melhor abrir do que não abrir.
        Err(e) => {
            aviso!("bandeja", "CreateMutexW falhou ({}); seguindo sem instância única", crate::registro::hr(&e));
            true
        }
    }
}

/// Solta o mutex para o processo novo do "Reiniciar" não achar que já existe uma instância.
fn soltar_mutex() {
    let h = MUTEX.swap(0, Ordering::Relaxed);
    if h != 0 {
        // SAFETY: handle criado em `instancia_unica` e ainda não fechado (o swap garante uma vez só).
        let _ = unsafe { CloseHandle(HANDLE(h as *mut _)) };
    }
}

pub(crate) fn iniciar_com_windows_ativo() -> bool {
    // SAFETY: consulta só a existência do valor (sem buffer de dados).
    unsafe { RegGetValueW(HKEY_CURRENT_USER, CHAVE_RUN, VALOR_RUN, RRF_RT_REG_SZ, None, None, None) == ERROR_SUCCESS }
}

/// Liga/desliga a entrada em HKCU\...\Run (caminho do exe entre aspas).
pub(crate) fn definir_iniciar_com_windows(ativar: bool) {
    if !ativar {
        // SAFETY: constantes terminadas em nulo.
        let r = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, CHAVE_RUN, VALOR_RUN) };
        if r == ERROR_SUCCESS {
            info!("bandeja", "iniciar com o Windows desligado");
        } else {
            aviso!("bandeja", "iniciar com o Windows: RegDeleteKeyValueW falhou (código {})", r.0);
        }
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        erro!("bandeja", "iniciar com o Windows: caminho do executável indisponível");
        return;
    };
    let caminho = exe.to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let texto = HSTRING::from(format!("\"{caminho}\""));
    // REG_SZ inclui o nulo final no tamanho (o buffer do HSTRING sempre termina em nulo).
    let bytes = ((texto.len() + 1) * size_of::<u16>()) as u32;
    // SAFETY: `texto` vive durante a chamada e tem `bytes` bytes a partir de `as_ptr`.
    let r = unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, CHAVE_RUN, VALOR_RUN, REG_SZ.0, Some(texto.as_ptr().cast()), bytes)
    };
    if r == ERROR_SUCCESS {
        info!("bandeja", "iniciar com o Windows ligado: {caminho}");
    } else {
        erro!("bandeja", "iniciar com o Windows: RegSetKeyValueW falhou (código {})", r.0);
    }
}

/// Abre a pasta de logs no Explorer (ShellExecuteW "open", sem cmd).
fn abrir_pasta_logs() {
    let Some(pasta) = crate::registro::pasta() else {
        aviso!("bandeja", "LOCALAPPDATA indefinido; sem pasta de logs");
        return;
    };
    let _ = std::fs::create_dir_all(&pasta);
    if let Err(e) = crate::armazem::abrir_com_shell(&pasta.to_string_lossy()) {
        aviso!("bandeja", "não foi possível abrir a pasta de logs: {e}");
    }
}

fn reiniciar(app: &AppHandle) {
    info!("bandeja", "reiniciar pedido pela bandeja");
    crate::registro::encerrar(); // o restart sai do processo sem passar pelo RunEvent::Exit
    soltar_mutex();
    app.restart();
}

/// Itens do menu, para trocar textos e a marca quando as configurações mudam.
struct Itens {
    config: MenuItem<Wry>,
    auto: CheckMenuItem<Wry>,
    logs: MenuItem<Wry>,
    reiniciar: MenuItem<Wry>,
    sair: MenuItem<Wry>,
}

static ITENS: OnceLock<Itens> = OnceLock::new();

/// Reescreve os textos no idioma atual e relê no registro se o app inicia com o Windows.
pub(crate) fn atualizar_menu() {
    let Some(i) = ITENS.get() else { return };
    let _ = i.config.set_text(tr("Configurações", "Settings"));
    let _ = i.auto.set_text(tr("Iniciar com o Windows", "Start with Windows"));
    let _ = i.auto.set_checked(iniciar_com_windows_ativo());
    let _ = i.logs.set_text(tr("Abrir pasta de logs", "Open log folder"));
    let _ = i.reiniciar.set_text(tr("Reiniciar", "Restart"));
    let _ = i.sair.set_text(tr("Sair", "Quit"));
}

pub(crate) fn criar(app: &App, emitir: Emissor) -> tauri::Result<()> {
    let item = |id: &str| MenuItem::with_id(app, id, "", true, None::<&str>);
    let novos = Itens {
        config: item("config")?,
        auto: CheckMenuItem::with_id(app, "auto", "", true, false, None::<&str>)?,
        logs: item("logs")?,
        reiniciar: item("reiniciar")?,
        sair: item("sair")?,
    };
    let itens = ITENS.get_or_init(|| novos);
    atualizar_menu();
    let menu = Menu::with_items(app, &[&itens.config, &itens.auto, &itens.logs, &itens.reiniciar, &itens.sair])?;
    TrayIconBuilder::with_id("beiral")
        .icon(Image::from_bytes(include_bytes!("../icons/32x32.png"))?)
        .tooltip("Beiral")
        .menu(&menu)
        .on_menu_event(move |app, evento| match evento.id().as_ref() {
            "config" => emitir("abrir-config", serde_json::Value::Null),
            "auto" => {
                // O estado real é o do registro; o item só reflete.
                definir_iniciar_com_windows(!iniciar_com_windows_ativo());
                atualizar_menu();
                crate::config::emitir();
            }
            "logs" => abrir_pasta_logs(),
            "reiniciar" => reiniciar(app),
            "sair" => {
                info!("bandeja", "sair pedido pela bandeja");
                app.exit(0); // RunEvent::Exit chama registro::encerrar()
            }
            _ => {}
        })
        .build(app)?;
    Ok(())
}
