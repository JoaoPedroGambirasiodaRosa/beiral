//! Sessões de áudio (WASAPI) compartilhadas pela privacidade (captura) e pelo volume do app e
//! pela mídia (saída): enumeração na hora, casamento sessão -> app e o [`Observador`], que mantém
//! as assinaturas por evento (dispositivos, sessões novas, estado/volume de cada sessão).
//!
//! Os callbacks COM só avisam (`Avisar`); quem trata é a thread de trabalho de cada módulo,
//! fora do callback. Tudo roda em MTA.

use crate::apps::nome_app;
use crate::win::{nome_processo, Enviavel};
use std::ops::ControlFlow;
use std::sync::Arc;
use windows::core::{implement, Interface, Ref, Result as WinResult, BOOL, GUID, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    AudioSessionDisconnectReason, AudioSessionState, EDataFlow, ERole, IAudioSessionControl, IAudioSessionControl2,
    IAudioSessionEvents, IAudioSessionEvents_Impl, IAudioSessionManager2, IAudioSessionNotification,
    IAudioSessionNotification_Impl, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl,
    MMDeviceEnumerator, DEVICE_STATE, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

/// Enumerador de dispositivos de áudio (a thread já deve ter COM; ver `win::com_mta`).
pub(crate) fn enumerador() -> WinResult<IMMDeviceEnumerator> {
    // SAFETY: criação padrão de objeto COM.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

/// Gerentes de sessão de cada endpoint ativo do fluxo (falha num endpoint não impede os demais).
fn gerentes(e: &IMMDeviceEnumerator, fluxo: EDataFlow) -> WinResult<Vec<IAudioSessionManager2>> {
    // SAFETY: chamadas COM simples; as interfaces devolvidas são gerenciadas pelo crate.
    unsafe {
        let ds = e.EnumAudioEndpoints(fluxo, DEVICE_STATE_ACTIVE)?;
        let n = ds.GetCount()?;
        Ok((0..n)
            .filter_map(|i| ds.Item(i).ok())
            .filter_map(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).ok())
            .collect())
    }
}

/// Sessões existentes num gerente (lista vazia se a enumeração falhar).
fn sessoes_de(g: &IAudioSessionManager2) -> Vec<IAudioSessionControl> {
    // SAFETY: chamadas COM simples; as interfaces devolvidas são gerenciadas pelo crate.
    unsafe {
        let Ok(ss) = g.GetSessionEnumerator() else { return Vec::new() };
        (0..ss.GetCount().unwrap_or(0)).filter_map(|j| ss.GetSession(j).ok()).collect()
    }
}

/// Chama `f` para cada sessão de cada endpoint ativo do fluxo até `f` devolver `Break`.
/// Erro só se nem a lista de endpoints der para ler.
pub(crate) fn para_cada_sessao(
    e: &IMMDeviceEnumerator,
    fluxo: EDataFlow,
    mut f: impl FnMut(&IAudioSessionControl) -> ControlFlow<()>,
) -> WinResult<()> {
    for g in gerentes(e, fluxo)? {
        for c in sessoes_de(&g) {
            if f(&c).is_break() {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// PID do processo dono da sessão (0 = sistema/desconhecido).
pub(crate) fn pid_da_sessao(c: &IAudioSessionControl) -> u32 {
    let Ok(c2) = c.cast::<IAudioSessionControl2>() else { return 0 };
    // SAFETY: consulta simples a uma interface COM válida.
    unsafe { c2.GetProcessId() }.unwrap_or(0)
}

/// A sessão de áudio pertence ao app (nome amigável, como em `nome_app`)? Compara pelo
/// executável do processo dono, não pelo PID (o Firefox toca áudio num processo filho).
pub(crate) fn sessao_casa_app(c: &IAudioSessionControl, app: &str) -> bool {
    if app.is_empty() {
        return false;
    }
    let pid = pid_da_sessao(c);
    pid != 0 && nome_processo(pid).is_some_and(|exe| nome_app(&exe) == app)
}

// ---- observador por eventos ----

/// O que os callbacks COM informam à thread de trabalho.
pub(crate) enum EventoSessoes {
    /// Sessão nova num endpoint assinado (ainda não casada nem assinada).
    Nova(Enviavel<IAudioSessionControl>),
    /// Estado (ou volume, se pedido) de uma sessão assinada mudou: reler.
    Mudou,
    /// A sessão assinada `id` foi desconectada: esquecer.
    Desconectou(u64),
    /// Dispositivos mudaram: reassinar tudo.
    Reconfigurar,
}

/// Destino dos avisos (normalmente um `Sender` embrulhado pelo módulo).
pub(crate) type Avisar = Arc<dyn Fn(EventoSessoes) + Send + Sync>;

#[implement(IAudioSessionNotification)]
struct NotifSessao {
    avisar: Avisar,
}

impl IAudioSessionNotification_Impl for NotifSessao_Impl {
    fn OnSessionCreated(&self, nova: Ref<IAudioSessionControl>) -> WinResult<()> {
        // Casar e assinar fica para a thread de trabalho, não dentro do callback.
        if let Some(c) = nova.as_ref() {
            (self.avisar)(EventoSessoes::Nova(Enviavel(c.clone())));
        }
        Ok(())
    }
}

#[implement(IAudioSessionEvents)]
struct EventosSessao {
    id: u64,
    /// Mudança de volume da sessão também conta como `Mudou` (volume do app; o microfone não liga).
    volume_importa: bool,
    avisar: Avisar,
}

impl IAudioSessionEvents_Impl for EventosSessao_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> WinResult<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> WinResult<()> {
        Ok(())
    }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> WinResult<()> {
        if self.volume_importa {
            (self.avisar)(EventoSessoes::Mudou);
        }
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> WinResult<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> WinResult<()> {
        Ok(())
    }
    fn OnStateChanged(&self, _: AudioSessionState) -> WinResult<()> {
        (self.avisar)(EventoSessoes::Mudou);
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> WinResult<()> {
        (self.avisar)(EventoSessoes::Desconectou(self.id));
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct ClienteDispositivos {
    fluxo: EDataFlow,
    avisar: Avisar,
}

impl ClienteDispositivos_Impl {
    fn reconfigurar(&self) -> WinResult<()> {
        (self.avisar)(EventoSessoes::Reconfigurar);
        Ok(()) // as interfaces COM pedem Result; avisar nunca falha
    }
}

impl IMMNotificationClient_Impl for ClienteDispositivos_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> WinResult<()> {
        self.reconfigurar()
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> WinResult<()> {
        self.reconfigurar()
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> WinResult<()> {
        self.reconfigurar()
    }
    fn OnDefaultDeviceChanged(&self, fluxo: EDataFlow, _: ERole, _: &PCWSTR) -> WinResult<()> {
        if fluxo == self.fluxo {
            self.reconfigurar()?;
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> WinResult<()> {
        Ok(())
    }
}

/// Sessão assinada: o objeto de eventos precisa ficar guardado, senão o Windows para de notificar.
struct Assinada {
    id: u64,
    controle: IAudioSessionControl,
    eventos: IAudioSessionEvents,
}

/// Assinaturas vivas num fluxo (captura ou saída): dispositivos, sessões novas em cada endpoint
/// ativo e eventos de cada sessão aceita. Tudo é desfeito no Drop (inclusive por pânico).
pub(crate) struct Observador {
    fluxo: EDataFlow,
    volume_importa: bool,
    avisar: Avisar,
    enumerador: IMMDeviceEnumerator,
    cliente: IMMNotificationClient,
    gerentes: Vec<(IAudioSessionManager2, IAudioSessionNotification)>,
    sessoes: Vec<Assinada>,
    proximo_id: u64,
}

impl Observador {
    /// Assina só os dispositivos; as sessões entram em `reconfigurar`.
    pub(crate) fn novo(fluxo: EDataFlow, volume_importa: bool, avisar: Avisar) -> WinResult<Self> {
        let enumerador = enumerador()?;
        let cliente: IMMNotificationClient = ClienteDispositivos { fluxo, avisar: avisar.clone() }.into();
        // SAFETY: o cliente fica guardado em `self` enquanto registrado; o Drop desfaz o registro.
        unsafe { enumerador.RegisterEndpointNotificationCallback(&cliente)? };
        Ok(Self { fluxo, volume_importa, avisar, enumerador, cliente, gerentes: Vec::new(), sessoes: Vec::new(), proximo_id: 1 })
    }

    pub(crate) fn enumerador(&self) -> &IMMDeviceEnumerator {
        &self.enumerador
    }

    /// Sessões assinadas agora.
    pub(crate) fn sessoes(&self) -> impl Iterator<Item = &IAudioSessionControl> {
        self.sessoes.iter().map(|s| &s.controle)
    }

    /// Assina os eventos da sessão (quem chama já decidiu que ela interessa).
    pub(crate) fn assinar(&mut self, controle: IAudioSessionControl) {
        let id = self.proximo_id;
        self.proximo_id += 1;
        let eventos: IAudioSessionEvents =
            EventosSessao { id, volume_importa: self.volume_importa, avisar: self.avisar.clone() }.into();
        // SAFETY: `eventos` fica guardado ao lado da sessão até o cancelamento do registro.
        if unsafe { controle.RegisterAudioSessionNotification(&eventos) }.is_ok() {
            self.sessoes.push(Assinada { id, controle, eventos });
        }
    }

    pub(crate) fn esquecer(&mut self, id: u64) {
        if let Some(i) = self.sessoes.iter().position(|s| s.id == id) {
            let s = self.sessoes.swap_remove(i);
            // SAFETY: desfaz o registro feito em `assinar`.
            let _ = unsafe { s.controle.UnregisterAudioSessionNotification(&s.eventos) };
        }
    }

    /// Desfaz as assinaturas de sessões e endpoints (os dispositivos continuam assinados).
    pub(crate) fn limpar(&mut self) {
        for s in self.sessoes.drain(..) {
            // SAFETY: desfaz o registro feito em `assinar`.
            let _ = unsafe { s.controle.UnregisterAudioSessionNotification(&s.eventos) };
        }
        for (g, n) in self.gerentes.drain(..) {
            // SAFETY: desfaz o registro feito em `reconfigurar`.
            let _ = unsafe { g.UnregisterSessionNotification(&n) };
        }
    }

    /// (Re)assina todos os endpoints ativos do fluxo e as sessões existentes que `aceita`.
    pub(crate) fn reconfigurar(&mut self, aceita: impl Fn(&IAudioSessionControl) -> bool) {
        self.limpar();
        let Ok(lista) = gerentes(&self.enumerador, self.fluxo) else { return };
        for g in lista {
            let notif: IAudioSessionNotification = NotifSessao { avisar: self.avisar.clone() }.into();
            // SAFETY: `notif` fica guardado com o gerente até o cancelamento do registro.
            if unsafe { g.RegisterSessionNotification(&notif) }.is_err() {
                continue;
            }
            // O Windows só entrega as notificações depois de uma enumeração (documentado), que
            // também traz as sessões já existentes.
            for c in sessoes_de(&g) {
                if aceita(&c) {
                    self.assinar(c);
                }
            }
            self.gerentes.push((g, notif));
        }
    }
}

impl Drop for Observador {
    fn drop(&mut self) {
        self.limpar();
        // SAFETY: desfaz o registro feito em `novo`.
        let _ = unsafe { self.enumerador.UnregisterEndpointNotificationCallback(&self.cliente) };
    }
}
