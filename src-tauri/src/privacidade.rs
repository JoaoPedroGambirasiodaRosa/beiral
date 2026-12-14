//! Privacidade: câmera e microfone em uso. Evento `privacidade` (só quando muda):
//! `{ camera, microfone, apps, appsCamera, appsMicrofone }`. Nada é consultado em intervalo;
//! a thread dorme até um callback do Windows.
//!
//! - Microfone: sessões de captura ativas em todos os endpoints de captura ativos, acordando por
//!   evento (`sessoes_audio::Observador`). O Windows 25H2 não atualiza mais o ConsentStore, por
//!   isso ele não é usado para o microfone.
//! - Câmera: `MFCreateSensorActivityMonitor` + `IMFSensorActivitiesReportCallback`. Se a API
//!   falhar, cai para o registro antigo (ConsentStore).

use crate::apps::{capitalizar, nome_do_processo};
use crate::registro::hr;
use crate::sessoes_audio::{enumerador, para_cada_sessao, pid_da_sessao, EventoSessoes, Observador};
use crate::tipos::{Emissor, Guardado};
use crate::win::{com_mta, Chave, Enviavel};
use serde_json::{json, Value};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Once};
use std::time::Duration;
use windows::core::{implement, Interface, Ref, Result as WinResult, BOOL, HSTRING};
use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::{eCapture, AudioSessionStateActive, IAudioSessionControl2, IMMDeviceEnumerator};
use windows::Win32::Media::MediaFoundation::{
    IMFSensorActivitiesReport, IMFSensorActivitiesReportCallback, IMFSensorActivitiesReportCallback_Impl,
    IMFSensorActivityMonitor, MFCreateSensorActivityMonitor, MFStartup, MFSTARTUP_LITE, MF_VERSION,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, KEY_READ};

static ULTIMA: Guardado<Value> = Guardado::novo();

/// Mensagens para a thread de privacidade.
enum Msg {
    Camera,
    Sessoes(EventoSessoes),
}

// ---- câmera: monitor de atividade de sensores ----

/// Último relatório do monitor: apps usando a câmera.
static CAMERA_APPS: Guardado<Vec<String>> = Guardado::novo();
/// O monitor de sensores iniciou? Se não, usa o registro como reserva.
static CAMERA_MONITOR_OK: AtomicBool = AtomicBool::new(false);

#[implement(IMFSensorActivitiesReportCallback)]
struct CallbackCamera {
    tx: Sender<Msg>,
}

impl IMFSensorActivitiesReportCallback_Impl for CallbackCamera_Impl {
    fn OnActivitiesReport(&self, relatorio: Ref<IMFSensorActivitiesReport>) -> WinResult<()> {
        let meu_pid = std::process::id();
        let mut apps = Vec::new();
        if let Some(r) = relatorio.as_ref() {
            // SAFETY: as interfaces do relatório são válidas durante o callback.
            unsafe {
                for i in 0..r.GetCount().unwrap_or(0) {
                    let Ok(rel) = r.GetActivityReport(i) else { continue };
                    for p in 0..rel.GetProcessCount().unwrap_or(0) {
                        let Ok(atv) = rel.GetProcessActivity(p) else { continue };
                        if !atv.GetStreamingState().is_ok_and(BOOL::as_bool) {
                            continue;
                        }
                        let pid = atv.GetProcessId().unwrap_or(0);
                        if pid != meu_pid {
                            apps.push(if pid == 0 { "App".to_string() } else { nome_do_processo(pid) });
                        }
                    }
                }
            }
        }
        CAMERA_APPS.guardar(apps);
        let _ = self.tx.send(Msg::Camera);
        Ok(())
    }
}

/// Inicia o monitor de sensores; o objeto devolvido precisa ficar vivo.
fn iniciar_monitor_camera(tx: Sender<Msg>) -> WinResult<IMFSensorActivityMonitor> {
    let cb: IMFSensorActivitiesReportCallback = CallbackCamera { tx }.into();
    // SAFETY: MFStartup antes do monitor (contrato da API); o monitor guarda o callback.
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        let monitor = MFCreateSensorActivityMonitor(&cb)?;
        monitor.Start()?;
        Ok(monitor)
    }
}

// ---- câmera pela reserva: ConsentStore ----

const RAIZ_CONSENT: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

/// Nome mostrado para uma subchave do ConsentStore: caminho de exe (`C:#...#app.exe`) para não
/// empacotados, nome de pacote (`Empresa.App_hash`) para empacotados.
fn nome_curto(sub: &str, nao_empacotado: bool) -> String {
    if nao_empacotado {
        let ultimo = sub.rsplit('#').next().unwrap_or(sub);
        let base = ultimo.rsplit_once('.').map_or(ultimo, |(a, _)| a);
        capitalizar(base)
    } else {
        let id = sub.split('_').next().unwrap_or(sub);
        capitalizar(id.rsplit('.').next().unwrap_or(id))
    }
}

/// Em uso = começou e ainda não parou.
fn em_uso(k: &Chave) -> bool {
    let qword = |nome: &str| k.valor::<8>(&HSTRING::from(nome)).map_or(0, u64::from_le_bytes);
    qword("LastUsedTimeStart") != 0 && qword("LastUsedTimeStop") == 0
}

/// Apps usando uma capacidade ("webcam" ou "microphone") segundo o ConsentStore.
fn apps_em_uso(capacidade: &str) -> Vec<String> {
    let mut apps = Vec::new();
    let Ok(raiz) = Chave::abrir(HKEY_CURRENT_USER, &HSTRING::from(format!(r"{RAIZ_CONSENT}\{capacidade}")), KEY_READ)
    else {
        return apps;
    };
    for nome in raiz.subchaves() {
        let Ok(k) = Chave::abrir(raiz.hkey(), &HSTRING::from(nome.as_str()), KEY_READ) else { continue };
        if nome == "NonPackaged" {
            for exe in k.subchaves() {
                if Chave::abrir(k.hkey(), &HSTRING::from(exe.as_str()), KEY_READ).is_ok_and(|e| em_uso(&e)) {
                    apps.push(nome_curto(&exe, true));
                }
            }
        } else if em_uso(&k) {
            apps.push(nome_curto(&nome, false));
        }
    }
    apps
}

// ---- microfone ----

/// Apps com sessão de captura ativa em qualquer endpoint de captura ativo.
fn apps_microfone(e: &IMMDeviceEnumerator) -> WinResult<Vec<String>> {
    let meu_pid = std::process::id();
    let mut apps = Vec::new();
    para_cada_sessao(e, eCapture, |c| {
        // SAFETY: consulta simples a uma interface COM válida.
        if unsafe { c.GetState() }.is_ok_and(|s| s == AudioSessionStateActive) {
            // IsSystemSoundsSession: S_OK = sons do sistema (não conta), S_FALSE = sessão comum.
            // SAFETY: idem.
            let do_sistema = c.cast::<IAudioSessionControl2>().map(|c2| unsafe { c2.IsSystemSoundsSession() } == S_OK);
            let pid = if do_sistema == Ok(false) { pid_da_sessao(c) } else { 0 };
            if pid != 0 && pid != meu_pid {
                apps.push(nome_do_processo(pid));
            }
        }
        ControlFlow::Continue(())
    })?;
    Ok(apps)
}

/// Lê câmera e microfone e monta o payload. `e`: enumerador já criado (ou cria um na hora).
fn ler(e: Option<&IMMDeviceEnumerator>) -> Value {
    let cam = if CAMERA_MONITOR_OK.load(Ordering::Relaxed) {
        CAMERA_APPS.ler().unwrap_or_default()
    } else {
        apps_em_uso("webcam")
    };
    let mic = match e.map_or_else(|| enumerador().and_then(|e| apps_microfone(&e)), apps_microfone) {
        Ok(v) => v,
        Err(e) => {
            aviso!("privacidade", "leitura do microfone falhou: {}", hr(&e));
            Vec::new()
        }
    };
    montar(&cam, &mic)
}

fn montar(cam: &[String], mic: &[String]) -> Value {
    let mut apps: Vec<&String> = cam.iter().chain(mic).collect();
    apps.sort();
    apps.dedup();
    json!({
        "camera": !cam.is_empty(), "microfone": !mic.is_empty(), "apps": apps,
        "appsCamera": cam, "appsMicrofone": mic,
    })
}

/// Último payload emitido (ou lido na hora, se a thread ainda não rodou).
pub fn estado_atual() -> Value {
    ULTIMA.ler().unwrap_or_else(|| {
        com_mta();
        ler(None)
    })
}

fn executar(emitir: &Emissor) {
    com_mta();
    let (tx, rx) = channel::<Msg>();
    // O monitor de câmera precisa viver até o fim da thread.
    let _camera = match iniciar_monitor_camera(tx.clone()) {
        Ok(m) => {
            CAMERA_MONITOR_OK.store(true, Ordering::Relaxed);
            Some(m)
        }
        Err(e) => {
            aviso!(
                "privacidade",
                "monitor de sensores falhou ({}); câmera via registro (pode estar desatualizado no 25H2)",
                hr(&e)
            );
            None
        }
    };
    let avisar = Arc::new(move |ev| {
        let _ = tx.send(Msg::Sessoes(ev));
    });
    let mut mic = match Observador::novo(eCapture, false, avisar) {
        Ok(mut m) => {
            m.reconfigurar(|_| true);
            Some(m)
        }
        Err(e) => {
            aviso!("privacidade", "eventos do microfone indisponíveis: {}", hr(&e));
            None
        }
    };
    let mut ultimo: Option<Value> = None;
    loop {
        let atual = ler(mic.as_ref().map(Observador::enumerador));
        if ultimo.as_ref() != Some(&atual) {
            ULTIMA.guardar(atual.clone());
            emitir("privacidade", atual.clone());
            ultimo = Some(atual);
        }
        // Dorme até chegar um evento (câmera, sessão de áudio ou dispositivo).
        let Ok(primeira) = rx.recv() else { return };
        std::thread::sleep(Duration::from_millis(100)); // junta rajadas
        let mut reconfigurar = false;
        for m in std::iter::once(primeira).chain(rx.try_iter()) {
            let (Msg::Sessoes(ev), Some(mic)) = (m, mic.as_mut()) else { continue };
            match ev {
                EventoSessoes::Nova(Enviavel(c)) => mic.assinar(c),
                EventoSessoes::Desconectou(id) => mic.esquecer(id),
                EventoSessoes::Reconfigurar => reconfigurar = true,
                EventoSessoes::Mudou => {}
            }
        }
        if let (true, Some(mic)) = (reconfigurar, mic.as_mut()) {
            mic.reconfigurar(|_| true);
        }
    }
}

pub fn iniciar(emitir: Emissor) {
    static UMA_VEZ: Once = Once::new();
    UMA_VEZ.call_once(|| crate::registro::supervisionar("beiral-privacidade", move || executar(&emitir)));
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn nome_curto_do_consent_store() {
        assert_eq!(nome_curto(r"C:#Program Files#Zoom#bin#zoom.exe", true), "Zoom");
        assert_eq!(nome_curto("semponto", true), "Semponto");
        assert_eq!(nome_curto("Microsoft.WindowsCamera_8wekyb3d8bbwe", false), "WindowsCamera");
    }

    #[test]
    fn payload_junta_e_ordena_apps() {
        let v = montar(&["Zoom".into()], &["Discord".into(), "Zoom".into()]);
        assert_eq!(v["camera"], true);
        assert_eq!(v["microfone"], true);
        assert_eq!(v["apps"], json!(["Discord", "Zoom"]));
        assert_eq!(v["appsMicrofone"], json!(["Discord", "Zoom"]));
        let vazio = montar(&[], &[]);
        assert_eq!(vazio["camera"], false);
        assert_eq!(vazio["apps"], json!([]));
    }
}
