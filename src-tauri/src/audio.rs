//! Áudio geral: volume/mudo do dispositivo de saída padrão (`IAudioEndpointVolume` com callback)
//! e troca do dispositivo padrão (`IMMNotificationClient`). Emite `volume`.

use crate::registro::hr;
use crate::sessoes_audio::enumerador;
use crate::tipos::{Emissor, Guardado};
use crate::win::com_mta;
use serde_json::{json, Value};
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;
use windows::core::{implement, Result as WinResult, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    eConsole, eRender, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
};
use windows::Win32::System::Com::{CLSCTX_ALL, STGM_READ};

static ESTADO: Guardado<Value> = Guardado::novo();

fn payload(nivel: f32, mudo: bool, dispositivo: &str) -> Value {
    json!({
        "nivel": (nivel * 100.0).round().clamp(0.0, 100.0) as u32,
        "mudo": mudo,
        "dispositivo": dispositivo,
    })
}

pub(crate) fn nome_dispositivo(d: &IMMDevice) -> String {
    // SAFETY: consultas simples à loja de propriedades de um dispositivo válido.
    let r = unsafe { d.OpenPropertyStore(STGM_READ).and_then(|loja| loja.GetValue(&PKEY_Device_FriendlyName)) };
    match r {
        Ok(v) => v.to_string(),
        Err(e) => {
            aviso!("audio", "nome do dispositivo indisponível: {}", hr(&e));
            String::new()
        }
    }
}

// ---- callbacks COM ----

/// Volume/mudo do dispositivo mudou (por qualquer app ou pela ilha): emite na hora.
#[implement(IAudioEndpointVolumeCallback)]
struct CallbackVolume {
    emitir: Emissor,
    dispositivo: String,
}

impl IAudioEndpointVolumeCallback_Impl for CallbackVolume_Impl {
    fn OnNotify(&self, dados: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> WinResult<()> {
        // SAFETY: o Windows passa um ponteiro válido (ou nulo) durante a chamada.
        let Some(d) = (unsafe { dados.as_ref() }) else { return Ok(()) };
        let v = payload(d.fMasterVolume, d.bMuted.as_bool(), &self.dispositivo);
        ESTADO.guardar(v.clone());
        (self.emitir)("volume", v);
        Ok(())
    }
}

/// Só a troca do dispositivo padrão de saída (console) interessa: acorda a thread.
#[implement(IMMNotificationClient)]
struct AvisoTrocaPadrao {
    tx: Sender<()>,
}

impl IMMNotificationClient_Impl for AvisoTrocaPadrao_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> WinResult<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> WinResult<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> WinResult<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, fluxo: EDataFlow, funcao: ERole, _: &PCWSTR) -> WinResult<()> {
        if fluxo == eRender && funcao == eConsole {
            let _ = self.tx.send(());
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> WinResult<()> {
        Ok(())
    }
}

// ---- conexão com o dispositivo padrão ----

/// Callback registrado no dispositivo padrão atual; desfeito no Drop.
struct Registro {
    volume: IAudioEndpointVolume,
    callback: IAudioEndpointVolumeCallback,
}

impl Drop for Registro {
    fn drop(&mut self) {
        // SAFETY: desfaz o registro feito em `conectar`.
        let _ = unsafe { self.volume.UnregisterControlChangeNotify(&self.callback) };
    }
}

fn volume_padrao(e: &IMMDeviceEnumerator) -> WinResult<(IMMDevice, IAudioEndpointVolume)> {
    // SAFETY: chamadas COM simples; as interfaces devolvidas são gerenciadas pelo crate.
    unsafe {
        let disp = e.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let volume = disp.Activate(CLSCTX_ALL, None)?;
        Ok((disp, volume))
    }
}

/// Lê o estado do dispositivo padrão e, se `emitir` vier, registra o callback de volume nele.
fn conectar(e: &IMMDeviceEnumerator, emitir: Option<&Emissor>) -> WinResult<(Value, Option<Registro>)> {
    let (disp, volume) = volume_padrao(e)?;
    let nome = nome_dispositivo(&disp);
    // SAFETY: consultas simples a uma interface válida.
    let (nivel, mudo) = unsafe { (volume.GetMasterVolumeLevelScalar()?, volume.GetMute()?.as_bool()) };
    let estado = payload(nivel, mudo, &nome);
    let registro = match emitir {
        Some(emitir) => {
            let callback: IAudioEndpointVolumeCallback = CallbackVolume { emitir: emitir.clone(), dispositivo: nome }.into();
            // SAFETY: o callback fica guardado no `Registro`, que desfaz o registro no Drop.
            unsafe { volume.RegisterControlChangeNotify(&callback)? };
            Some(Registro { volume, callback })
        }
        None => None,
    };
    Ok((estado, registro))
}

/// Último estado (ou lido na hora, se a thread ainda não rodou).
pub fn estado_atual() -> Value {
    if let Some(v) = ESTADO.ler() {
        return v;
    }
    com_mta();
    match enumerador().and_then(|e| conectar(&e, None)) {
        Ok((v, _)) => {
            ESTADO.guardar(v.clone());
            v
        }
        Err(e) => {
            aviso!("audio", "leitura do volume falhou: {}", hr(&e));
            payload(0.0, false, "")
        }
    }
}

pub fn iniciar(emitir: Emissor) {
    crate::registro::supervisionar("beiral-audio", move || executar(&emitir));
}

/// Desfaz o registro do aviso de troca ao sair da thread (inclusive por pânico).
struct RegistroAviso {
    enumerador: IMMDeviceEnumerator,
    aviso: IMMNotificationClient,
}

impl Drop for RegistroAviso {
    fn drop(&mut self) {
        // SAFETY: desfaz o registro feito em `executar`.
        let _ = unsafe { self.enumerador.UnregisterEndpointNotificationCallback(&self.aviso) };
    }
}

fn executar(emitir: &Emissor) {
    com_mta();
    let enumerador = match enumerador() {
        Ok(e) => e,
        Err(e) => {
            erro!("audio", "MMDeviceEnumerator indisponível: {}; volume desativado", hr(&e));
            return;
        }
    };
    let (tx, rx) = channel::<()>();
    let aviso: IMMNotificationClient = AvisoTrocaPadrao { tx }.into();
    // SAFETY: o aviso fica guardado em `_aviso`, que desfaz o registro ao sair.
    let _aviso = match unsafe { enumerador.RegisterEndpointNotificationCallback(&aviso) } {
        Ok(()) => Some(RegistroAviso { enumerador: enumerador.clone(), aviso }),
        Err(e) => {
            aviso!("audio", "sem aviso de troca de dispositivo: {}", hr(&e));
            None
        }
    };

    let mut registro = match conectar(&enumerador, Some(emitir)) {
        Ok((estado, reg)) => {
            ESTADO.guardar(estado);
            reg
        }
        Err(e) => {
            aviso!("audio", "sem dispositivo de saída padrão: {}", hr(&e));
            None
        }
    };

    // Dorme até o Windows avisar que o dispositivo padrão mudou.
    while rx.recv().is_ok() {
        std::thread::sleep(Duration::from_millis(150)); // junta notificações em rajada
        while rx.try_recv().is_ok() {}
        registro = None; // desregistra o anterior antes de conectar o novo
        match conectar(&enumerador, Some(emitir)) {
            Ok((estado, reg)) => {
                ESTADO.guardar(estado.clone());
                registro = reg;
                info!("audio", "dispositivo de saída padrão: {}", estado["dispositivo"].as_str().unwrap_or("?"));
                // Trocou o dispositivo: informa o novo (nome, nível e mudo).
                emitir("volume", estado);
            }
            Err(e) => aviso!("audio", "troca de dispositivo: reconexão falhou: {}", hr(&e)),
        }
    }
    drop(registro);
}

/// Define o volume (0–100) do dispositivo de saída padrão. O callback registrado emite `volume`.
pub fn definir_nivel(nivel: f64) -> Result<(), String> {
    if !nivel.is_finite() {
        return Err("nível inválido".into());
    }
    let n = (nivel / 100.0).clamp(0.0, 1.0) as f32;
    com_volume(|v| {
        // SAFETY: contexto de evento nulo é permitido; `v` é uma interface válida.
        unsafe {
            v.SetMasterVolumeLevelScalar(n, std::ptr::null())?;
            // Nível > 0 também tira o mudo (o callback emite `volume` com o estado final).
            if n > 0.0 && v.GetMute()?.as_bool() {
                v.SetMute(false, std::ptr::null())?;
            }
        }
        Ok(())
    })
}

/// Alterna o mudo do dispositivo de saída padrão.
pub fn alternar_mudo() -> Result<(), String> {
    com_volume(|v| {
        // SAFETY: contexto de evento nulo é permitido; `v` é uma interface válida.
        unsafe {
            let mudo = v.GetMute()?.as_bool();
            v.SetMute(!mudo, std::ptr::null())
        }
    })
}

fn com_volume(f: impl FnOnce(&IAudioEndpointVolume) -> WinResult<()>) -> Result<(), String> {
    com_mta();
    enumerador().and_then(|e| volume_padrao(&e)).and_then(|(_, v)| f(&v)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn payload_arredonda_e_limita() {
        assert_eq!(payload(0.456, false, "Fones"), json!({ "nivel": 46, "mudo": false, "dispositivo": "Fones" }));
        assert_eq!(payload(1.2, true, "")["nivel"], 100);
        assert_eq!(payload(-0.1, false, "")["nivel"], 0);
    }
}
