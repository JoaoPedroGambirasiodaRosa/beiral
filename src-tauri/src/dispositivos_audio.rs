//! Dispositivos de áudio: saídas ativas (para trocar o padrão com um clique) e mudo do microfone.
//!
//! Evento `audio-dispositivos` { saidas: [{ id, nome, padrao }], microfoneMudo, temMicrofone }, só
//! quando muda; comandos `audio_definir_saida(id)` e `microfone_alternar_mudo()`.
//!
//! - Saídas: `IMMDeviceEnumerator::EnumAudioEndpoints(eRender, ACTIVE)`, o padrão (eConsole)
//!   primeiro, no máximo 4. Trocar o padrão usa `IPolicyConfig::SetDefaultEndpoint` (interface COM
//!   não documentada, a mesma do EarTrumpet) para os três papéis (console, multimídia, comunicações).
//! - Microfone: o endpoint de captura padrão de CONSOLE (`eCapture`/`eConsole`), o dispositivo que
//!   a maioria dos apps usa e o que as Configurações de Som mostram como padrão. Se o padrão de
//!   COMUNICAÇÕES for outro dispositivo, o mudo é aplicado nos dois (mesmo estado). O estado lido é
//!   o do de console. `IAudioEndpointVolumeCallback` avisa mudanças feitas fora da ilha.
//! - Atualização por evento: `IMMNotificationClient` (dispositivo adicionado/removido/estado/padrão
//!   mudou) e o callback de volume do microfone acordam a thread; ela agrupa rajadas (150 ms),
//!   relê e só emite se o conteúdo mudou.
//!
//! Aproveita `sessoes_audio::enumerador` e `audio::nome_dispositivo`. Nomes de dispositivos nunca
//! vão ao log.

use crate::audio::nome_dispositivo;
use crate::registro::hr;
use crate::sessoes_audio::enumerador;
use crate::tipos::{Emissor, EmissorFixo, Guardado};
use crate::win::com_mta;
use serde_json::{json, Value};
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;
use windows::core::{implement, Result as WinResult, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
    DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

/// Máximo de saídas mostradas (o padrão sempre entra).
const MAX_SAIDAS: usize = 4;

static ESTADO: Guardado<Value> = Guardado::novo();
static EMISSOR: EmissorFixo = EmissorFixo::novo();

// ---- IPolicyConfig (não documentada) ----

/// CLSID_PolicyConfigClient {870af99c-171d-4f9e-af0d-e63df40c2bc9}.
const CLSID_POLICY_CONFIG_CLIENT: windows::core::GUID = windows::core::GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// IPolicyConfig (Windows 7 em diante). Só `SetDefaultEndpoint` é usado; os outros métodos existem
/// para manter a posição na vtable e nunca são chamados.
#[allow(non_snake_case, dead_code)]
mod politica {
    use std::ffi::c_void;
    use windows::core::{HRESULT, PCWSTR};
    use windows::Win32::Media::Audio::ERole;

    #[windows::core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    pub unsafe trait IPolicyConfig: windows::core::IUnknown {
    unsafe fn GetMixFormat(&self, a: PCWSTR, b: *mut *mut c_void) -> HRESULT;
    unsafe fn GetDeviceFormat(&self, a: PCWSTR, b: i32, c: *mut *mut c_void) -> HRESULT;
    unsafe fn ResetDeviceFormat(&self, a: PCWSTR) -> HRESULT;
    unsafe fn SetDeviceFormat(&self, a: PCWSTR, b: *mut c_void, c: *mut c_void) -> HRESULT;
    unsafe fn GetProcessingPeriod(&self, a: PCWSTR, b: i32, c: *mut i64, d: *mut i64) -> HRESULT;
    unsafe fn SetProcessingPeriod(&self, a: PCWSTR, b: *mut i64) -> HRESULT;
    unsafe fn GetShareMode(&self, a: PCWSTR, b: *mut c_void) -> HRESULT;
    unsafe fn SetShareMode(&self, a: PCWSTR, b: *mut c_void) -> HRESULT;
    unsafe fn GetPropertyValue(&self, a: PCWSTR, b: i32, c: *const c_void, d: *mut c_void) -> HRESULT;
    unsafe fn SetPropertyValue(&self, a: PCWSTR, b: i32, c: *const c_void, d: *mut c_void) -> HRESULT;
    pub unsafe fn SetDefaultEndpoint(&self, id: PCWSTR, funcao: ERole) -> HRESULT;
    unsafe fn SetEndpointVisibility(&self, a: PCWSTR, b: i32) -> HRESULT;
    }
}
use politica::IPolicyConfig;

// ---- lógica pura ----

/// Uma saída de áudio ativa.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Saida {
    id: String,
    nome: String,
    padrao: bool,
}

/// Monta a lista mostrada: padrão primeiro, depois as demais na ordem do sistema, no máximo
/// `MAX_SAIDAS`. Ids repetidos entram uma vez só.
fn montar_saidas(dispositivos: Vec<(String, String)>, padrao: Option<&str>) -> Vec<Saida> {
    let mut todos: Vec<Saida> = Vec::new();
    for (id, nome) in dispositivos {
        if todos.iter().any(|s| s.id == id) {
            continue;
        }
        let e_padrao = padrao == Some(id.as_str());
        todos.push(Saida { id, nome, padrao: e_padrao });
    }
    // Estável: o padrão vai para a frente e o resto mantém a ordem.
    todos.sort_by_key(|s| !s.padrao);
    todos.truncate(MAX_SAIDAS);
    todos
}

fn montar_payload(saidas: &[Saida], microfone_mudo: bool, tem_microfone: bool) -> Value {
    let lista: Vec<Value> = saidas.iter().map(|s| json!({ "id": s.id, "nome": s.nome, "padrao": s.padrao })).collect();
    let mut p = json!({ "microfoneMudo": microfone_mudo && tem_microfone, "temMicrofone": tem_microfone });
    p["saidas"] = Value::Array(lista);
    p
}

// ---- leitura ----

fn id_do_dispositivo(d: &IMMDevice) -> WinResult<String> {
    // SAFETY: GetId devolve uma string do alocador COM, liberada logo depois de copiada.
    unsafe {
        let p = d.GetId()?;
        let s = p.to_string().map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_FAIL));
        CoTaskMemFree(Some(p.0.cast_const().cast()));
        s
    }
}

fn padrao(e: &IMMDeviceEnumerator, fluxo: EDataFlow, funcao: ERole) -> Option<IMMDevice> {
    // SAFETY: chamada COM simples; falha (sem dispositivo) vira None.
    unsafe { e.GetDefaultAudioEndpoint(fluxo, funcao) }.ok()
}

fn volume_de(d: &IMMDevice) -> WinResult<IAudioEndpointVolume> {
    // SAFETY: ativação padrão da interface de volume do endpoint.
    unsafe { d.Activate(CLSCTX_ALL, None) }
}

/// (id, nome) de cada saída ativa, na ordem do sistema.
fn saidas_ativas(e: &IMMDeviceEnumerator) -> WinResult<Vec<(String, String)>> {
    // SAFETY: chamadas COM simples; as interfaces devolvidas são gerenciadas pelo crate.
    unsafe {
        let ds = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let n = ds.GetCount()?;
        Ok((0..n)
            .filter_map(|i| ds.Item(i).ok())
            .filter_map(|d| Some((id_do_dispositivo(&d).ok()?, nome_dispositivo(&d))))
            .collect())
    }
}

/// Lê o estado completo (saídas, mudo e presença do microfone).
fn ler(e: &IMMDeviceEnumerator) -> WinResult<Value> {
    let ativas = saidas_ativas(e)?;
    let id_padrao = padrao(e, eRender, eConsole).and_then(|d| id_do_dispositivo(&d).ok());
    let saidas = montar_saidas(ativas, id_padrao.as_deref());
    let mic = padrao(e, eCapture, eConsole).and_then(|d| volume_de(&d).ok());
    let mudo = mic
        .as_ref()
        // SAFETY: consulta simples a uma interface válida.
        .and_then(|v| unsafe { v.GetMute() }.ok())
        .is_some_and(|b| b.as_bool());
    Ok(montar_payload(&saidas, mudo, mic.is_some()))
}

/// Último estado (ou lido na hora, se a thread ainda não rodou).
pub fn estado_atual() -> Value {
    if let Some(v) = ESTADO.ler() {
        return v;
    }
    com_mta();
    match enumerador().and_then(|e| ler(&e)) {
        Ok(v) => {
            ESTADO.guardar(v.clone());
            v
        }
        Err(e) => {
            aviso!("dispositivos", "leitura dos dispositivos falhou: {}", hr(&e));
            montar_payload(&[], false, false)
        }
    }
}

// ---- callbacks COM (só acordam a thread) ----

#[implement(IMMNotificationClient)]
struct AvisoDispositivos {
    tx: Sender<()>,
}

impl IMMNotificationClient_Impl for AvisoDispositivos_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> WinResult<()> {
        let _ = self.tx.send(());
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> WinResult<()> {
        let _ = self.tx.send(());
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> WinResult<()> {
        let _ = self.tx.send(());
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> WinResult<()> {
        let _ = self.tx.send(());
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> WinResult<()> {
        Ok(()) // muda o tempo todo (ex. nível de volume); não interessa
    }
}

#[implement(IAudioEndpointVolumeCallback)]
struct AvisoMicrofone {
    tx: Sender<()>,
}

impl IAudioEndpointVolumeCallback_Impl for AvisoMicrofone_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> WinResult<()> {
        let _ = self.tx.send(());
        Ok(())
    }
}

/// Callback de mudo registrado no microfone padrão; desfeito no Drop.
struct RegistroMic {
    volume: IAudioEndpointVolume,
    callback: IAudioEndpointVolumeCallback,
}

impl Drop for RegistroMic {
    fn drop(&mut self) {
        // SAFETY: desfaz o registro feito em `registrar_mic`.
        let _ = unsafe { self.volume.UnregisterControlChangeNotify(&self.callback) };
    }
}

fn registrar_mic(e: &IMMDeviceEnumerator, tx: &Sender<()>) -> Option<RegistroMic> {
    let volume = volume_de(&padrao(e, eCapture, eConsole)?).ok()?;
    let callback: IAudioEndpointVolumeCallback = AvisoMicrofone { tx: tx.clone() }.into();
    // SAFETY: o callback fica guardado no `RegistroMic`, que desfaz o registro no Drop.
    unsafe { volume.RegisterControlChangeNotify(&callback) }.ok()?;
    Some(RegistroMic { volume, callback })
}

/// Desfaz o registro do aviso de dispositivos ao sair da thread (inclusive por pânico).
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

// ---- thread de serviço ----

pub fn iniciar(emitir: Emissor) {
    EMISSOR.definir(emitir);
    crate::registro::supervisionar("beiral-dispositivos-audio", executar);
}

fn executar() {
    com_mta();
    let enumerador = match enumerador() {
        Ok(e) => e,
        Err(e) => {
            erro!("dispositivos", "MMDeviceEnumerator indisponível: {}; dispositivos de áudio desativados", hr(&e));
            return;
        }
    };
    let (tx, rx) = channel::<()>();
    let aviso: IMMNotificationClient = AvisoDispositivos { tx: tx.clone() }.into();
    // SAFETY: o aviso fica guardado em `_aviso`, que desfaz o registro ao sair.
    let _aviso = match unsafe { enumerador.RegisterEndpointNotificationCallback(&aviso) } {
        Ok(()) => Some(RegistroAviso { enumerador: enumerador.clone(), aviso }),
        Err(e) => {
            aviso!("dispositivos", "sem aviso de mudança de dispositivos: {}", hr(&e));
            None
        }
    };
    let mut ultimo: Option<Value> = None;
    let mut _mic: Option<RegistroMic> = None;
    loop {
        // O microfone padrão pode ter mudado: refaz o registro do callback dele.
        drop(_mic.take());
        _mic = registrar_mic(&enumerador, &tx);
        match ler(&enumerador) {
            Ok(v) => {
                if ultimo.as_ref() != Some(&v) {
                    ESTADO.guardar(v.clone());
                    ultimo = Some(v.clone());
                    EMISSOR.emitir("audio-dispositivos", v);
                }
            }
            Err(e) => aviso!("dispositivos", "leitura dos dispositivos falhou: {}", hr(&e)),
        }
        // Dorme até o Windows avisar; junta rajadas de avisos.
        if rx.recv().is_err() {
            break;
        }
        std::thread::sleep(Duration::from_millis(150));
        while rx.try_recv().is_ok() {}
    }
}

// ---- comandos ----

fn policy_config() -> Result<IPolicyConfig, String> {
    // SAFETY: criação padrão de objeto COM (sem agregação).
    unsafe { CoCreateInstance::<_, IPolicyConfig>(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) }
        .map_err(|e| format!("não foi possível acessar a configuração de áudio do Windows ({})", hr(&e)))
}

/// Define a saída `id` como padrão nos três papéis. O `id` precisa ser de uma saída ativa.
pub fn definir_saida(id: &str) -> Result<(), String> {
    com_mta();
    let e = enumerador().map_err(|e| hr(&e))?;
    let ativas = saidas_ativas(&e).map_err(|e| hr(&e))?;
    if !ativas.iter().any(|(i, _)| i == id) {
        return Err("essa saída de áudio não está mais disponível".into());
    }
    let pc = policy_config()?;
    let id16: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
    let mut ultimo_erro = None;
    for funcao in [eConsole, eMultimedia, eCommunications] {
        // SAFETY: `id16` termina em nulo e vive durante a chamada; `pc` é uma interface válida.
        let r = unsafe { pc.SetDefaultEndpoint(PCWSTR(id16.as_ptr()), funcao) };
        if r.is_err() {
            ultimo_erro = Some(r);
        }
    }
    match ultimo_erro {
        None => Ok(()),
        Some(r) => Err(format!("o Windows recusou a troca de saída ({})", hr(&windows::core::Error::from(r)))),
    }
}

/// Liga/desliga o mudo do microfone padrão (console; e o de comunicações, se for outro).
pub fn microfone_alternar_mudo() -> Result<(), String> {
    com_mta();
    let e = enumerador().map_err(|e| hr(&e))?;
    let principal = padrao(&e, eCapture, eConsole).ok_or("não há microfone")?;
    let volume = volume_de(&principal).map_err(|e| hr(&e))?;
    // SAFETY: consulta simples a uma interface válida.
    let novo = !unsafe { volume.GetMute() }.map_err(|e| hr(&e))?.as_bool();
    // SAFETY: contexto de evento nulo é permitido.
    unsafe { volume.SetMute(novo, std::ptr::null()) }.map_err(|e| hr(&e))?;
    // O padrão de comunicações pode ser outro microfone: mesmo estado nele.
    let id_principal = id_do_dispositivo(&principal).ok();
    if let Some(com) = padrao(&e, eCapture, eCommunications) {
        if id_do_dispositivo(&com).ok() != id_principal {
            if let Ok(v) = volume_de(&com) {
                // SAFETY: contexto de evento nulo é permitido; falha aqui não desfaz o principal.
                let _ = unsafe { v.SetMute(novo, std::ptr::null()) };
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn d(id: &str, nome: &str) -> (String, String) {
        (id.to_string(), nome.to_string())
    }

    #[test]
    fn padrao_vai_primeiro_e_marca() {
        let r = montar_saidas(vec![d("a", "Fones"), d("b", "Caixas"), d("c", "Monitor")], Some("c"));
        assert_eq!(r.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["c", "a", "b"]);
        assert_eq!(r.iter().filter(|s| s.padrao).count(), 1);
        assert!(r[0].padrao);
    }

    #[test]
    fn limita_a_quatro_mantendo_o_padrao() {
        let todos: Vec<_> = (0..7).map(|i| d(&format!("d{i}"), &format!("Saída {i}"))).collect();
        let r = montar_saidas(todos, Some("d6"));
        assert_eq!(r.len(), MAX_SAIDAS);
        assert_eq!(r[0].id, "d6");
        assert_eq!(r.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["d6", "d0", "d1", "d2"]);
    }

    #[test]
    fn sem_padrao_ou_repetidos() {
        let r = montar_saidas(vec![d("a", "A"), d("a", "A de novo"), d("b", "B")], None);
        assert_eq!(r.len(), 2);
        assert!(r.iter().all(|s| !s.padrao));
        assert!(montar_saidas(vec![], Some("x")).is_empty());
    }

    #[test]
    fn payload_no_formato_do_contrato() {
        let saidas = montar_saidas(vec![d("a", "Fones"), d("b", "Caixas")], Some("b"));
        assert_eq!(
            montar_payload(&saidas, true, true),
            json!({
                "saidas": [{ "id": "b", "nome": "Caixas", "padrao": true }, { "id": "a", "nome": "Fones", "padrao": false }],
                "microfoneMudo": true,
                "temMicrofone": true,
            })
        );
        // Sem microfone nunca está "mudo".
        let p = montar_payload(&[], true, false);
        assert_eq!(p["microfoneMudo"], false);
        assert_eq!(p["temMicrofone"], false);
        assert_eq!(p["saidas"], json!([]));
    }

    #[test]
    fn leitura_real_nao_quebra() {
        // Roda em qualquer máquina: sem dispositivos devolve listas vazias, com eles o formato é o mesmo.
        com_mta();
        if let Ok(e) = enumerador() {
            let v = ler(&e).expect("leitura");
            assert!(v["saidas"].is_array());
            assert!(v["saidas"].as_array().is_some_and(|a| a.len() <= MAX_SAIDAS));
            assert!(v["microfoneMudo"].is_boolean() && v["temMicrofone"].is_boolean());
        }
    }
}
