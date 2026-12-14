//! Bateria e carregador por notificação de energia (`PowerSettingRegisterNotification`, % restante
//! e fonte AC/DC), sem consulta periódica. Evento `bateria`:
//! `{ temBateria, nivel, carregando, evento: "fraca"|"carregador-ligado"|"carregador-desligado"|null }`,
//! só quando algo muda (com `evento` nas transições).

use crate::tipos::{Emissor, Guardado};
use serde_json::{json, Value};
use std::ffi::c_void;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Once, OnceLock};
use std::time::Duration;
use windows::core::GUID;
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, PowerSettingRegisterNotification, DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::SystemServices::{GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING};
use windows::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_CALLBACK;

/// Nível (%) a partir do qual a bateria fora da tomada conta como fraca.
const NIVEL_FRACA: u32 = 15;

/// Leitura interpretada do `SYSTEM_POWER_STATUS`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Leitura {
    tem_bateria: bool,
    nivel: u32,
    na_tomada: bool,
}

impl Leitura {
    fn de(s: &SYSTEM_POWER_STATUS) -> Self {
        Leitura {
            // 128 = sem bateria; 255 = estado desconhecido.
            tem_bateria: s.BatteryFlag != 128 && s.BatteryFlag != 255,
            nivel: if s.BatteryLifePercent == 255 { 0 } else { u32::from(s.BatteryLifePercent) },
            na_tomada: s.ACLineStatus == 1,
        }
    }

    fn payload(self) -> Value {
        json!({
            "temBateria": self.tem_bateria, "nivel": self.nivel,
            "carregando": self.tem_bateria && self.na_tomada, "evento": null,
        })
    }
}

fn ler() -> Option<Leitura> {
    let mut s = SYSTEM_POWER_STATUS::default();
    // SAFETY: `s` é uma estrutura local do tamanho esperado.
    match unsafe { GetSystemPowerStatus(&mut s) } {
        Ok(()) => Some(Leitura::de(&s)),
        Err(e) => {
            aviso!("bateria", "GetSystemPowerStatus falhou: {}", crate::registro::hr(&e));
            None
        }
    }
}

const SEM_LEITURA: Leitura = Leitura { tem_bateria: false, nivel: 0, na_tomada: false };

/// Estado lido na hora (é barato).
pub fn estado_atual() -> Value {
    ler().unwrap_or(SEM_LEITURA).payload()
}

/// Memória das transições: carregador e aviso de bateria fraca (um por descida abaixo de 15%).
struct Transicoes {
    tomada_ant: bool,
    fraca_avisada: bool,
}

impl Transicoes {
    fn nova(l: Leitura) -> Self {
        Transicoes { tomada_ant: l.na_tomada, fraca_avisada: l.nivel <= NIVEL_FRACA && !l.na_tomada }
    }

    /// Evento da nova leitura (carregador tem prioridade sobre "fraca").
    fn evento(&mut self, l: Leitura) -> Option<&'static str> {
        let mut evento = None;
        if l.tem_bateria && l.na_tomada != self.tomada_ant {
            evento = Some(if l.na_tomada { "carregador-ligado" } else { "carregador-desligado" });
        }
        if l.tem_bateria && !l.na_tomada && l.nivel <= NIVEL_FRACA {
            if !self.fraca_avisada {
                self.fraca_avisada = true;
                evento = evento.or(Some("fraca"));
            }
        } else {
            self.fraca_avisada = false;
        }
        self.tomada_ant = l.na_tomada;
        evento
    }
}

// ---- notificação de energia ----

/// Canal da thread atual (trocado se a supervisão a reiniciar; o callback é um só por processo).
static CANAL: Guardado<Sender<()>> = Guardado::novo();

/// Chamado pelo Windows (thread do pool) quando muda a % de bateria ou a fonte de energia.
unsafe extern "system" fn ao_mudar_energia(_: *const c_void, _: u32, _: *const c_void) -> u32 {
    CANAL.com(|tx| {
        if let Some(tx) = tx {
            let _ = tx.send(());
        }
    });
    0
}

fn assinar_energia(guid: &GUID) -> bool {
    // O Windows guarda o ponteiro dos parâmetros: fica alocado pelo resto do processo.
    let params = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(ao_mudar_energia),
        Context: std::ptr::null_mut(),
    }));
    let mut registro: *mut c_void = std::ptr::null_mut();
    // SAFETY: `params` vive para sempre (vazado acima); `registro` é uma variável local válida.
    let r = unsafe {
        PowerSettingRegisterNotification(
            guid,
            DEVICE_NOTIFY_CALLBACK,
            HANDLE((params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast()),
            &mut registro,
        )
    };
    if r != ERROR_SUCCESS {
        aviso!("bateria", "PowerSettingRegisterNotification falhou (código {})", r.0);
    }
    r == ERROR_SUCCESS
}

fn executar(emitir: &Emissor) {
    // Assina uma vez só por processo (se a supervisão reiniciar a thread, o callback já existe
    // e passa a usar o canal novo guardado em CANAL).
    static ASSINADA: OnceLock<bool> = OnceLock::new();
    let (tx, rx) = channel::<()>();
    CANAL.guardar(tx);
    let inicial = ler().unwrap_or(SEM_LEITURA);
    let mut transicoes = Transicoes::nova(inicial);
    let mut ultimo = inicial.payload();
    emitir("bateria", ultimo.clone());
    let assinada = *ASSINADA.get_or_init(|| {
        let a = assinar_energia(&GUID_BATTERY_PERCENTAGE_REMAINING);
        let b = assinar_energia(&GUID_ACDC_POWER_SOURCE);
        a || b
    });
    if !assinada {
        return; // sem notificações não há o que esperar; fica o estado inicial
    }
    // Dorme até o Windows avisar (as duas notificações também chegam uma vez ao registrar).
    while rx.recv().is_ok() {
        std::thread::sleep(Duration::from_millis(50)); // junta as notificações em rajada
        while rx.try_recv().is_ok() {}
        let leitura = ler().unwrap_or(SEM_LEITURA);
        let evento = transicoes.evento(leitura);
        let payload = leitura.payload();
        // Só emite se algo mudou (a UI não precisa de repetição periódica).
        if evento.is_some() || payload != ultimo {
            let mut com_evento = payload.clone();
            com_evento["evento"] = evento.map_or(Value::Null, Value::from);
            emitir("bateria", com_evento);
            ultimo = payload;
        }
    }
}

pub fn iniciar(emitir: Emissor) {
    static UMA_VEZ: Once = Once::new();
    UMA_VEZ.call_once(|| crate::registro::supervisionar("beiral-bateria", move || executar(&emitir)));
}

#[cfg(test)]
mod testes {
    use super::*;

    fn l(nivel: u32, na_tomada: bool) -> Leitura {
        Leitura { tem_bateria: true, nivel, na_tomada }
    }

    #[test]
    fn interpreta_power_status() {
        let s = SYSTEM_POWER_STATUS { ACLineStatus: 1, BatteryFlag: 8, BatteryLifePercent: 80, ..Default::default() };
        assert_eq!(Leitura::de(&s), l(80, true));
        let sem = SYSTEM_POWER_STATUS { ACLineStatus: 1, BatteryFlag: 128, BatteryLifePercent: 255, ..Default::default() };
        assert_eq!(Leitura::de(&sem), Leitura { tem_bateria: false, nivel: 0, na_tomada: true });
        assert_eq!(l(80, true).payload()["carregando"], true);
        assert_eq!(Leitura::de(&sem).payload()["carregando"], false);
    }

    #[test]
    fn transicoes_de_carregador_e_fraca() {
        let mut t = Transicoes::nova(l(50, true));
        assert_eq!(t.evento(l(50, true)), None);
        assert_eq!(t.evento(l(50, false)), Some("carregador-desligado"));
        assert_eq!(t.evento(l(15, false)), Some("fraca"));
        assert_eq!(t.evento(l(14, false)), None, "fraca só uma vez por descida");
        assert_eq!(t.evento(l(14, true)), Some("carregador-ligado"));
        // Desligou de novo já fraca: o carregador tem prioridade, e a fraca fica avisada.
        assert_eq!(t.evento(l(14, false)), Some("carregador-desligado"));
        assert_eq!(t.evento(l(13, false)), None);
    }

    #[test]
    fn comeca_fraca_sem_avisar() {
        let mut t = Transicoes::nova(l(10, false));
        assert_eq!(t.evento(l(9, false)), None);
    }
}
