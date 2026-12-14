//! Brilho da tela interna via WMI (root\WMI, WmiMonitorBrightnessEvent). Emite `brilho`.
//! Sem tela interna com controle de brilho (ex.: só monitor externo) o módulo não emite nada e
//! a thread termina logo (zero CPU).

use crate::registro::hr;
use crate::tipos::{Emissor, Guardado};
use crate::win::com_mta;
use serde_json::{json, Value};
use std::time::Duration;
use windows::core::{w, Param, Result as WinResult, BSTR, IUnknown, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoSetProxyBlanket, CLSCTX_INPROC_SERVER, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Wmi::{
    IEnumWbemClassObject, IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE,
};

static ESTADO: Guardado<u8> = Guardado::novo();

/// Constantes de RPC (o crate só as expõe com a feature Win32_System_Rpc).
const RPC_C_AUTHN_WINNT: u32 = 10;
const RPC_C_AUTHZ_NONE: u32 = 0;

/// Segurança padrão do WMI no proxy (cada interface remota precisa da sua).
fn ajustar_proxy(proxy: impl Param<IUnknown>) -> WinResult<()> {
    // SAFETY: `proxy` é uma interface COM válida; demais parâmetros são constantes.
    unsafe {
        CoSetProxyBlanket(
            proxy,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
    }
}

fn conectar() -> WinResult<IWbemServices> {
    // SAFETY: criação e conexão padrão do WMI local (strings vazias = usuário atual).
    let svc = unsafe {
        let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        loc.ConnectServer(&BSTR::from("ROOT\\WMI"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)?
    };
    ajustar_proxy(&svc)?;
    Ok(svc)
}

fn consulta(svc: &IWbemServices, wql: &str) -> WinResult<IEnumWbemClassObject> {
    // SAFETY: consulta WQL simples num serviço válido.
    unsafe {
        svc.ExecQuery(&BSTR::from("WQL"), &BSTR::from(wql), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)
    }
}

/// Próximo objeto do enumerador; `Ok(None)` = tempo esgotado sem objeto.
fn proximo(e: &IEnumWbemClassObject, timeout_ms: i32) -> WinResult<Option<IWbemClassObject>> {
    let mut objs: [Option<IWbemClassObject>; 1] = [None];
    let mut n = 0u32;
    // SAFETY: `objs` tem uma posição e `n` recebe quantas foram preenchidas.
    unsafe { e.Next(timeout_ms, &mut objs, &mut n) }.ok()?;
    Ok(if n == 0 { None } else { objs[0].take() })
}

fn ler_u8(o: &IWbemClassObject, campo: PCWSTR) -> Option<u8> {
    let mut v = VARIANT::default();
    // SAFETY: `v` local recebe o valor do campo pedido.
    unsafe { o.Get(campo, 0, &mut v, None, None) }.ok()?;
    v.to_string().trim().parse::<u32>().ok().map(|n| n.min(255) as u8)
}

/// Brilho atual da tela interna, ou None se não houver suporte.
fn ler_atual(svc: &IWbemServices) -> Option<u8> {
    let e = consulta(svc, "SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active=TRUE").ok()?;
    let o = proximo(&e, 2000).ok()??;
    ler_u8(&o, w!("CurrentBrightness"))
}

pub fn estado_atual() -> Value {
    let nivel = ESTADO.ler().or_else(|| {
        com_mta();
        conectar().ok().and_then(|s| ler_atual(&s))
    });
    json!({ "nivel": nivel })
}

pub fn iniciar(emitir: Emissor) {
    crate::registro::supervisionar("beiral-brilho", move || executar(&emitir));
}

fn executar(emitir: &Emissor) {
    com_mta();
    let svc = match conectar() {
        Ok(s) => s,
        Err(e) => {
            aviso!("brilho", "WMI indisponível: {}; brilho desativado", hr(&e));
            return;
        }
    };
    match ler_atual(&svc) {
        Some(n) => ESTADO.guardar(n),
        None => {
            info!("brilho", "sem tela interna com controle de brilho; módulo inativo");
            return;
        }
    }
    let eventos = match consulta(&svc, "SELECT * FROM WmiMonitorBrightnessEvent") {
        Ok(e) => e,
        Err(e) => {
            aviso!("brilho", "não foi possível assinar os eventos de brilho: {}", hr(&e));
            return;
        }
    };
    let _ = ajustar_proxy(&eventos);
    let mut vazios = 0u32;
    // Dorme no Next sem prazo até o Windows gerar um evento de brilho.
    loop {
        match proximo(&eventos, WBEM_INFINITE) {
            Ok(Some(o)) => {
                vazios = 0;
                if let Some(v) = ler_u8(&o, w!("Brightness")) {
                    ESTADO.guardar(v);
                    emitir("brilho", json!({ "nivel": v.min(100) }));
                }
            }
            Ok(None) => {
                // Sem prazo isso não deveria acontecer; se repetir, evita girar à toa.
                vazios += 1;
                if vazios > 3 {
                    std::thread::sleep(Duration::from_secs(5));
                }
            }
            Err(e) => {
                aviso!("brilho", "eventos de brilho pararam: {}", hr(&e));
                return;
            }
        }
    }
}
