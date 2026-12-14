//! Mídia: observa o SMTC (GlobalSystemMediaTransportControlsSessionManager) e emite `midia`.
//! O evento só sai quando algo muda de verdade (ver `precisa_emitir`): a UI extrapola a posição
//! a partir de `posicaoMs` + `atualizadoEm`, então não há evento periódico por posição.
//! Comandos: tocar_pausar, proxima, anterior, buscar, abrir_player.
//! A capa não vai pelo IPC: fica em memória e é servida pelo protocolo `ilha` (`servir_capa`).
//! Privacidade: título/artista/álbum só vão para a UI, nunca para o log.

use crate::apps::nome_app;
use crate::registro::hr;
use crate::sessoes_audio::{enumerador, para_cada_sessao, sessao_casa_app};
use crate::tipos::{agora_ms, Emissor, Guardado};
use crate::win::com_mta;
use serde_json::{json, Value};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use windows::core::{Interface, Result as WinResult, RuntimeType};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Sessao,
    GlobalSystemMediaTransportControlsSessionManager as Gerente,
    GlobalSystemMediaTransportControlsSessionMediaProperties as Propriedades,
    GlobalSystemMediaTransportControlsSessionPlaybackInfo as InfoReproducao,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::{Buffer, DataReader, InputStreamOptions};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{eRender, IMMDeviceEnumerator};

static ESTADO: Guardado<Value> = Guardado::novo();

/// Capas maiores que isso são ignoradas (sem biblioteca de imagem para reduzir).
const LIMITE_CAPA: u32 = 1_500_000;
/// Tentativas de ler a capa por faixa (o player às vezes a publica depois do título).
const TENTATIVAS_CAPA: u8 = 5;
/// Tempo de silêncio total do app, com o SMTC dizendo "tocando", para considerar a sessão travada
/// (ex. Firefox depois de recarregar o YouTube continua anunciando a faixa antiga).
const SILENCIO_TRAVADA: Duration = Duration::from_secs(8);
/// Pico mínimo do medidor para contar como "emitindo som".
const PICO_SOM: f32 = 0.0001;
/// Enquanto toca: a cada quanto conferir o som (sem emitir nada) e reler a sessão inteira
/// (pega players que não avisam a linha do tempo; só emite se `precisa_emitir` mandar).
const INTERVALO_SOM: Duration = Duration::from_secs(2);
const INTERVALO_SYNC: Duration = REFORCO;
/// Enquanto toca, no máximo um reforço de `midia` a cada tanto, mesmo sem mudança.
const REFORCO: Duration = Duration::from_secs(15);
/// Diferença entre a posição lida e a que a UI extrapola que conta como salto (busca, deriva).
const TOLERANCIA_SALTO_MS: i64 = 1500;
/// Junta rajadas de eventos do player numa leitura só.
const JUNTAR_EVENTOS: Duration = Duration::from_millis(60);

#[derive(Clone, Copy)]
enum Msg {
    Sessao,
    /// Propriedades da faixa ou estado de reprodução mudaram: reler tudo.
    Atualizar,
    /// Só a linha do tempo mudou (posição/duração): reler só ela.
    Linha,
}

/// O novo estado de `midia` precisa ir para a UI? `anterior` = o último EMITIDO (o que a UI tem).
/// Emite se qualquer campo além de `posicaoMs`/`atualizadoEm` mudou (faixa, estado, sessão, capa,
/// duração, podeBuscar, semSom), se a posição se afastou da que a UI extrapola (busca/salto) ou,
/// tocando, como reforço depois de `REFORCO` sem emitir.
fn precisa_emitir(anterior: Option<&Value>, novo: &Value, desde_ultima: Duration) -> bool {
    let Some(ant) = anterior else { return true };
    let (Some(n), Some(a)) = (novo.as_object(), ant.as_object()) else { return true };
    let so_tempo = |k: &str| k == "posicaoMs" || k == "atualizadoEm";
    if n.len() != a.len() || n.iter().any(|(k, v)| !so_tempo(k) && a.get(k) != Some(v)) {
        return true;
    }
    let tocando = novo["tocando"].as_bool() == Some(true);
    if tocando && desde_ultima >= REFORCO {
        return true;
    }
    let num = |v: &Value, k: &str| v[k].as_i64().unwrap_or(0);
    let mut esperada = num(ant, "posicaoMs");
    if tocando {
        esperada += (num(novo, "atualizadoEm") - num(ant, "atualizadoEm")).max(0);
    }
    let dur = num(novo, "duracaoMs");
    if dur > 0 {
        esperada = esperada.min(dur);
    }
    (num(novo, "posicaoMs") - esperada).abs() > TOLERANCIA_SALTO_MS
}

/// Handler WinRT que só acorda a thread de trabalho com `msg` (o trabalho fica fora do callback).
fn avisar<S: RuntimeType + 'static, A: RuntimeType + 'static>(tx: &Sender<Msg>, msg: Msg) -> TypedEventHandler<S, A> {
    let tx = tx.clone();
    TypedEventHandler::new(move |_, _| {
        let _ = tx.send(msg);
        Ok(())
    })
}

fn estado_vazio() -> Value {
    json!({
        "ativo": false, "tocando": false, "titulo": "", "artista": "", "album": "",
        "app": "", "capa": null, "posicaoMs": 0, "duracaoMs": 0, "atualizadoEm": agora_ms(),
        "podeBuscar": false, "semSom": false
    })
}

pub fn estado_atual() -> Value {
    ESTADO.ler().unwrap_or_else(estado_vazio)
}

// ---- capa ----

fn tipo_imagem(b: &[u8]) -> &'static str {
    if b.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        "image/png"
    } else if b.starts_with(&[0xFF, 0xD8]) {
        "image/jpeg"
    } else if b.starts_with(b"GIF8") {
        "image/gif"
    } else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        "image/webp"
    } else if b.starts_with(b"BM") {
        "image/bmp"
    } else {
        "image/png"
    }
}

/// Capa atual (só uma em memória): bytes + tipo, identificada por `id` (muda quando a capa muda).
struct CapaAtual {
    id: u64,
    bytes: Vec<u8>,
    mime: &'static str,
}

static CAPA: Guardado<CapaAtual> = Guardado::novo();
static PROX_ID_CAPA: AtomicU64 = AtomicU64::new(1);

/// Guarda a capa e devolve a URL servida pelo protocolo `ilha`.
fn guardar_capa(bytes: Vec<u8>) -> String {
    let id = PROX_ID_CAPA.fetch_add(1, Ordering::Relaxed);
    let mime = tipo_imagem(&bytes);
    CAPA.guardar(CapaAtual { id, bytes, mime });
    format!("http://beiral.localhost/capa/{id}")
}

/// Resposta do protocolo `ilha` para o caminho pedido (`/capa/<id>`): (status, tipo, corpo).
pub fn servir_capa(caminho: &str) -> (u16, &'static str, Vec<u8>) {
    let id = caminho.strip_prefix("/capa/").and_then(|s| s.parse::<u64>().ok());
    let achada = id.and_then(|id| CAPA.com(|c| c.as_ref().filter(|c| c.id == id).map(|c| (c.mime, c.bytes.clone()))));
    match achada {
        Some((mime, bytes)) => (200, mime, bytes),
        None => (404, "text/plain", Vec::new()),
    }
}

fn ler_capa(props: &Propriedades) -> WinResult<Option<Vec<u8>>> {
    let Ok(ref_capa) = props.Thumbnail() else { return Ok(None) };
    let stream = ref_capa.OpenReadAsync()?.join()?;
    let tam = stream.Size()? as u32;
    if tam == 0 || tam > LIMITE_CAPA {
        if tam != 0 {
            debug!("midia", "capa de {} KB ignorada (grande demais)", tam / 1024);
        }
        return Ok(None);
    }
    let buf = Buffer::Create(tam)?;
    let lido = stream.ReadAsync(&buf, tam, InputStreamOptions::None)?.join()?;
    let leitor = DataReader::FromBuffer(&lido)?;
    let mut bytes = vec![0u8; lido.Length()? as usize];
    leitor.ReadBytes(&mut bytes)?;
    Ok(Some(bytes))
}

// ---- linha do tempo ----

/// Ticks de 100 ns desde 1601 (DateTime do WinRT) -> ms desde epoch Unix.
fn datetime_para_ms(ticks: i64) -> i64 {
    (ticks - 116_444_736_000_000_000) / 10_000
}

/// TimeSpan (ticks de 100 ns) -> ms.
fn timespan_para_ms(ticks: i64) -> i64 {
    ticks / 10_000
}

/// Posição e duração (ms) como a UI vê, relativas ao início da linha do tempo. Tocando, a posição
/// avança pelo tempo desde a última atualização do player (se plausível: até 24 h).
/// Sem linha do tempo (ex. Firefox): (0, 0) e a UI esconde a barra.
fn posicao_e_duracao(ini: i64, fim: i64, pos: i64, atualizado_ms: Option<i64>, agora: i64, tocando: bool) -> (i64, i64) {
    let mut dur = fim - ini;
    let mut pos = pos - ini;
    if tocando {
        if let Some(atraso) = atualizado_ms.map(|u| agora - u).filter(|a| (0..86_400_000).contains(a)) {
            pos += atraso;
        }
    }
    if dur > 0 {
        pos = pos.min(dur);
    }
    pos = pos.max(0);
    dur = dur.max(0);
    if dur == 0 {
        pos = 0;
    }
    (pos, dur)
}

fn linha_do_tempo(s: &Sessao, agora: i64, tocando: bool) -> (i64, i64) {
    let Ok(t) = s.GetTimelineProperties() else { return (0, 0) };
    let ms = |d: windows::Foundation::TimeSpan| timespan_para_ms(d.Duration);
    let atualizado = if tocando { t.LastUpdatedTime().ok().map(|u| datetime_para_ms(u.UniversalTime)) } else { None };
    posicao_e_duracao(
        t.StartTime().map_or(0, ms),
        t.EndTime().map_or(0, ms),
        t.Position().map_or(0, ms),
        atualizado,
        agora,
        tocando,
    )
}

fn pode_buscar(info: Option<&InfoReproducao>) -> bool {
    info.and_then(|i| i.Controls().ok()).and_then(|c| c.IsPlaybackPositionEnabled().ok()).unwrap_or(false)
}

// ---- observação ----

struct Ctx {
    emitir: Emissor,
    /// Último `midia` emitido (o que a UI tem) e quando; base de `precisa_emitir`.
    emitido: Option<Value>,
    emitido_em: Instant,
    gerente: Gerente,
    sessao: Option<Sessao>,
    /// Assinaturas na sessão atual (media, playback, timeline), desfeitas ao trocar.
    tokens: Option<(i64, i64, i64)>,
    chave_faixa: String,
    capa: Option<String>,
    tentativas_capa: u8,
    tx: Sender<Msg>,
    /// Nome do app da sessão atual e se o SMTC diz que está tocando.
    app: String,
    smtc_tocando: bool,
    /// Último app registrado no log ("" = sem mídia): só a troca vira linha.
    app_registrado: String,
    /// Assinaturas no gerente (CurrentSessionChanged, SessionsChanged), desfeitas no Drop.
    tokens_gerente: (Option<i64>, Option<i64>),
    /// Desde quando o app está mudo enquanto o SMTC diz "tocando"; `sem_som` = travada.
    silencio_desde: Option<Instant>,
    sem_som: bool,
    /// Enumerador de áudio reaproveitado na conferência de som (refeito se falhar).
    enumerador: Option<IMMDeviceEnumerator>,
}

impl Ctx {
    fn desligar_sessao(&mut self) {
        if let (Some(s), Some((a, b, c))) = (&self.sessao, self.tokens) {
            let _ = s.RemoveMediaPropertiesChanged(a);
            let _ = s.RemovePlaybackInfoChanged(b);
            let _ = s.RemoveTimelinePropertiesChanged(c);
        }
        self.tokens = None;
        self.sessao = None;
    }

    fn zerar_som(&mut self) {
        self.silencio_desde = None;
        self.sem_som = false;
    }

    fn esquecer_faixa(&mut self) {
        self.chave_faixa.clear();
        self.capa = None;
        CAPA.limpar();
    }

    /// O app está emitindo som em alguma saída ativa? `None` = não deu para saber (vale o SMTC).
    /// O medidor é lido antes do dono da sessão: sessões mudas nem chegam a abrir o processo.
    fn app_emitindo_som(&mut self) -> Option<bool> {
        let e = match self.enumerador.take() {
            Some(e) => e,
            None => enumerador().ok()?,
        };
        let mut som = false;
        let r = para_cada_sessao(&e, eRender, |c| {
            // SAFETY: consulta simples ao medidor de uma sessão válida.
            let pico = c.cast::<IAudioMeterInformation>().map_or(0.0, |m| unsafe { m.GetPeakValue() }.unwrap_or(0.0));
            if pico > PICO_SOM && sessao_casa_app(c, &self.app) {
                som = true;
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        });
        // Erro (ex. serviço de áudio reiniciou): descarta o enumerador para refazer na próxima.
        r.ok()?;
        self.enumerador = Some(e);
        Some(som)
    }

    /// Confere se o app realmente emite som enquanto o SMTC diz "tocando".
    /// Devolve true se o veredito "travada" mudou (aí é preciso republicar).
    fn verificar_som(&mut self) -> bool {
        if !self.smtc_tocando {
            return false;
        }
        let sem = match self.app_emitindo_som() {
            Some(true) => {
                self.silencio_desde = None;
                false
            }
            Some(false) => self.silencio_desde.get_or_insert_with(Instant::now).elapsed() >= SILENCIO_TRAVADA,
            None => false,
        };
        let mudou = sem != self.sem_som;
        self.sem_som = sem;
        mudou
    }

    fn trocar_sessao(&mut self) {
        self.desligar_sessao();
        self.zerar_som();
        self.esquecer_faixa();
        let Ok(s) = self.gerente.GetCurrentSession() else { return }; // sem sessão
        let assinar = || -> WinResult<(i64, i64, i64)> {
            Ok((
                s.MediaPropertiesChanged(&avisar(&self.tx, Msg::Atualizar))?,
                s.PlaybackInfoChanged(&avisar(&self.tx, Msg::Atualizar))?,
                s.TimelinePropertiesChanged(&avisar(&self.tx, Msg::Linha))?,
            ))
        };
        match assinar() {
            Ok(t) => self.tokens = Some(t),
            Err(e) => aviso!("midia", "falha ao assinar os eventos da sessão: {}", hr(&e)),
        }
        self.sessao = Some(s);
    }

    /// A sessão ainda consta em `GetSessions()` do gerente? (erro ao listar = assume que sim)
    fn ainda_listada(&self, s: &Sessao) -> bool {
        let Ok(id) = s.SourceAppUserModelId() else { return false };
        match self.gerente.GetSessions() {
            Ok(lista) => lista.into_iter().any(|o| o.SourceAppUserModelId().is_ok_and(|i| i == id)),
            Err(_) => true,
        }
    }

    /// Lê o estado da sessão e emite.
    fn atualizar(&mut self) {
        self.smtc_tocando = false;
        let Some(s) = self.sessao.clone() else {
            self.zerar_som();
            return self.publicar(estado_vazio());
        };
        let info = s.GetPlaybackInfo().ok();
        let status = info.as_ref().and_then(|i| i.PlaybackStatus().ok());
        // Sessão fechada/parada ou que sumiu da lista do gerente = sem mídia.
        if matches!(status, Some(Status::Closed | Status::Stopped)) || !self.ainda_listada(&s) {
            self.esquecer_faixa();
            self.zerar_som();
            return self.publicar(estado_vazio());
        }
        match self.ler_sessao(&s, info.as_ref(), status == Some(Status::Playing)) {
            Ok(v) => self.publicar(v),
            Err(e) => {
                // Sessão que morreu entre a checagem e a leitura: trata como sem mídia.
                aviso!("midia", "leitura da sessão falhou (tratada como sem mídia): {}", hr(&e));
                self.smtc_tocando = false;
                self.zerar_som();
                self.publicar(estado_vazio())
            }
        }
    }

    fn ler_sessao(&mut self, s: &Sessao, info: Option<&InfoReproducao>, tocando: bool) -> WinResult<Value> {
        let props = s.TryGetMediaPropertiesAsync()?.join()?;
        let titulo = props.Title()?.to_string();
        let artista = props.Artist()?.to_string();
        let album = props.AlbumTitle()?.to_string();
        let app = nome_app(&s.SourceAppUserModelId()?.to_string());

        let chave = format!("{app}\u{1}{titulo}\u{1}{artista}\u{1}{album}");
        if chave != self.chave_faixa {
            self.esquecer_faixa();
            self.chave_faixa = chave;
            self.tentativas_capa = 0;
            self.zerar_som(); // faixa nova = sessão viva
        }
        self.app.clone_from(&app);
        self.smtc_tocando = tocando;
        if !tocando {
            self.zerar_som();
        }
        // "Tocando" sem som há um tempo = sessão travada: a UI tira o card da tela.
        let sem_som = tocando && self.sem_som;
        let tocando = tocando && !sem_som;
        if self.capa.is_none() && self.tentativas_capa < TENTATIVAS_CAPA {
            self.tentativas_capa += 1;
            match ler_capa(&props) {
                Ok(c) => self.capa = c.map(guardar_capa),
                Err(e) => aviso!("midia", "leitura da capa falhou: {}", hr(&e)),
            }
        }
        let agora = agora_ms();
        let (pos, dur) = linha_do_tempo(s, agora, tocando);
        Ok(json!({
            "ativo": true, "tocando": tocando, "titulo": titulo, "artista": artista,
            "album": album, "app": app, "capa": self.capa, "posicaoMs": pos,
            "duracaoMs": dur, "atualizadoEm": agora, "semSom": sem_som,
            "podeBuscar": pode_buscar(info)
        }))
    }

    fn publicar(&mut self, v: Value) {
        // Avisa o volume por app qual app está tocando ("" = sem mídia).
        let app = if v["ativo"].as_bool() == Some(true) { v["app"].as_str().unwrap_or("") } else { "" };
        crate::volume_app::definir_app(app);
        // Só o nome do app vai para o log (nunca título/artista/álbum).
        if app != self.app_registrado {
            if app.is_empty() {
                info!("midia", "sem mídia ativa");
            } else {
                info!("midia", "app de mídia: {app}");
            }
            self.app_registrado = app.to_string();
        }
        if precisa_emitir(self.emitido.as_ref(), &v, self.emitido_em.elapsed()) {
            self.emitido = Some(v.clone());
            self.emitido_em = Instant::now();
            (self.emitir)("midia", v.clone());
        }
        // O estado guardado (para `estado_inicial`) é sempre o mais recente.
        ESTADO.guardar(v);
    }

    /// Só a linha do tempo mudou: relê posição/duração sobre o último estado, sem pedir de novo
    /// as propriedades da faixa ao player (chamada assíncrona ao serviço do SMTC).
    fn atualizar_linha(&mut self) {
        let atual = ESTADO.ler().filter(|v| v["ativo"].as_bool() == Some(true));
        let (Some(s), Some(mut v)) = (self.sessao.clone(), atual) else { return self.atualizar() };
        let agora = agora_ms();
        let (pos, dur) = linha_do_tempo(&s, agora, v["tocando"].as_bool() == Some(true));
        v["posicaoMs"] = pos.into();
        v["duracaoMs"] = dur.into();
        v["atualizadoEm"] = agora.into();
        self.publicar(v);
    }
}

impl Drop for Ctx {
    /// Desfaz as assinaturas (também quando a thread morre por pânico e a supervisão reinicia).
    fn drop(&mut self) {
        self.desligar_sessao();
        if let Some(t) = self.tokens_gerente.0 {
            let _ = self.gerente.RemoveCurrentSessionChanged(t);
        }
        if let Some(t) = self.tokens_gerente.1 {
            let _ = self.gerente.RemoveSessionsChanged(t);
        }
    }
}

pub fn iniciar(emitir: Emissor) {
    crate::registro::supervisionar("beiral-midia", move || executar(&emitir));
}

fn executar(emitir: &Emissor) {
    com_mta();
    let gerente = match Gerente::RequestAsync().and_then(|o| o.join()) {
        Ok(g) => g,
        Err(e) => {
            erro!("midia", "SMTC indisponível: {}; mídia desativada", hr(&e));
            return;
        }
    };
    let (tx, rx) = channel::<Msg>();
    let mut tokens_gerente = (None, None);
    match gerente.CurrentSessionChanged(&avisar(&tx, Msg::Sessao)) {
        Ok(t) => tokens_gerente.0 = Some(t),
        Err(e) => aviso!("midia", "CurrentSessionChanged indisponível: {}", hr(&e)),
    }
    match gerente.SessionsChanged(&avisar(&tx, Msg::Sessao)) {
        Ok(t) => tokens_gerente.1 = Some(t),
        Err(e) => aviso!("midia", "SessionsChanged indisponível: {}", hr(&e)),
    }
    let mut ctx = Ctx {
        emitir: emitir.clone(),
        emitido: None,
        emitido_em: Instant::now(),
        gerente,
        sessao: None,
        tokens: None,
        chave_faixa: String::new(),
        capa: None,
        tentativas_capa: 0,
        tx,
        app: String::new(),
        smtc_tocando: false,
        app_registrado: String::new(),
        tokens_gerente,
        silencio_desde: None,
        sem_som: false,
        enumerador: None,
    };
    ctx.trocar_sessao();
    ctx.atualizar();
    let mut ult_sync = Instant::now();
    let mut ult_som = Instant::now();
    loop {
        // Enquanto toca: confere o som a cada 2 s e relê a sessão a cada 15 s, emitindo só se
        // `precisa_emitir` mandar; a UI interpola o progresso sozinha. Parada, dorme no canal.
        let espera = if ctx.smtc_tocando { INTERVALO_SOM } else { Duration::from_secs(3600) };
        match rx.recv_timeout(espera) {
            Ok(primeira) => {
                if !matches!(primeira, Msg::Sessao) {
                    std::thread::sleep(JUNTAR_EVENTOS); // junta rajadas de eventos
                }
                let (mut sessao, mut tudo) = (false, false);
                for m in std::iter::once(primeira).chain(rx.try_iter()) {
                    match m {
                        Msg::Sessao => sessao = true,
                        Msg::Atualizar => tudo = true,
                        Msg::Linha => {}
                    }
                }
                if sessao {
                    ctx.trocar_sessao();
                }
                if sessao || tudo {
                    ctx.atualizar();
                } else {
                    ctx.atualizar_linha();
                }
                ult_sync = Instant::now();
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        // Folga de 100 ms: o recv_timeout de 2 s pode acordar um pouco antes.
        if ctx.smtc_tocando && ult_som.elapsed() >= INTERVALO_SOM - Duration::from_millis(100) {
            ult_som = Instant::now();
            if ctx.verificar_som() || ult_sync.elapsed() >= INTERVALO_SYNC {
                ctx.atualizar();
                ult_sync = Instant::now();
            }
        }
    }
}

// ---- comandos ----

fn sessao_atual() -> Result<Sessao, String> {
    com_mta();
    let g = Gerente::RequestAsync().and_then(|o| o.join()).map_err(|e| format!("SMTC indisponível: {e}"))?;
    g.GetCurrentSession().map_err(|_| "nenhuma sessão de mídia".to_string())
}

/// Roda um comando na sessão atual; `f` pede a operação ao player e espera a resposta.
fn comando(f: impl FnOnce(&Sessao) -> WinResult<bool>) -> Result<(), String> {
    f(&sessao_atual()?).map(drop).map_err(|e| e.to_string())
}

pub fn tocar_pausar() -> Result<(), String> {
    comando(|s| s.TryTogglePlayPauseAsync()?.join())
}

pub fn proxima() -> Result<(), String> {
    comando(|s| s.TrySkipNextAsync()?.join())
}

pub fn anterior() -> Result<(), String> {
    comando(|s| s.TrySkipPreviousAsync()?.join())
}

/// Muda a posição da faixa. `posicao_ms` é relativa ao início da linha do tempo, como a UI vê.
pub fn buscar(posicao_ms: f64) -> Result<(), String> {
    if !posicao_ms.is_finite() || posicao_ms < 0.0 {
        return Err("posição inválida".into());
    }
    let s = sessao_atual()?;
    if !pode_buscar(s.GetPlaybackInfo().ok().as_ref()) {
        return Err("o player não aceita mudar a posição".into());
    }
    // A posição do SMTC é absoluta (StartTime + offset), em ticks de 100 ns.
    let ini = s.GetTimelineProperties().and_then(|t| t.StartTime()).map_or(0, |d| d.Duration);
    s.TryChangePlaybackPositionAsync(ini + (posicao_ms * 10_000.0) as i64)
        .and_then(|o| o.join())
        .map(drop)
        .map_err(|e| e.to_string())
}

/// Traz o app que está tocando para a frente (ver `apps::trazer_para_frente`).
pub fn abrir_player() -> Result<(), String> {
    let aumid = sessao_atual()?.SourceAppUserModelId().map_err(|e| e.to_string())?.to_string();
    crate::apps::trazer_para_frente(&aumid)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn conversoes_de_tempo() {
        // 1970-01-01 em ticks desde 1601.
        assert_eq!(datetime_para_ms(116_444_736_000_000_000), 0);
        assert_eq!(datetime_para_ms(116_444_736_000_000_000 + 15_000), 1);
        assert_eq!(timespan_para_ms(30_000_000), 3_000);
    }

    #[test]
    fn posicao_avanca_so_tocando_e_dentro_da_duracao() {
        // Linha do tempo de 10 s a 70 s, posição 40 s, atualizada há 5 s.
        let (agora, upd) = (1_000_000, 995_000);
        assert_eq!(posicao_e_duracao(10_000, 70_000, 40_000, Some(upd), agora, true), (35_000, 60_000));
        assert_eq!(posicao_e_duracao(10_000, 70_000, 40_000, Some(upd), agora, false), (30_000, 60_000));
        // Não passa do fim nem fica negativa.
        assert_eq!(posicao_e_duracao(0, 60_000, 59_000, Some(agora - 5_000), agora, true), (60_000, 60_000));
        assert_eq!(posicao_e_duracao(5_000, 60_000, 0, None, agora, true), (0, 55_000));
        // Atualização no futuro ou de mais de 24 h atrás é ignorada.
        assert_eq!(posicao_e_duracao(0, 60_000, 1_000, Some(agora + 10), agora, true), (1_000, 60_000));
        assert_eq!(posicao_e_duracao(0, 60_000, 1_000, Some(agora - 86_400_000), agora, true), (1_000, 60_000));
    }

    fn estado(tocando: bool, pos: i64, em: i64) -> Value {
        json!({
            "ativo": true, "tocando": tocando, "titulo": "t", "artista": "a", "album": "",
            "app": "Spotify", "capa": null, "posicaoMs": pos, "duracaoMs": 200_000, "atualizadoEm": em,
            "podeBuscar": true, "semSom": false
        })
    }

    #[test]
    fn emite_na_primeira_vez_e_em_mudanca_real() {
        let s = Duration::from_secs(1);
        let a = estado(true, 10_000, 1_000_000);
        assert!(precisa_emitir(None, &a, s));
        // Só o tempo andou como a UI extrapola: não emite.
        assert!(!precisa_emitir(Some(&a), &estado(true, 13_000, 1_003_000), s));
        // Pausou, faixa, capa, podeBuscar, semSom: emite.
        assert!(precisa_emitir(Some(&a), &estado(false, 13_000, 1_003_000), s));
        let mut b = estado(true, 13_000, 1_003_000);
        b["titulo"] = json!("outra");
        assert!(precisa_emitir(Some(&a), &b, s));
        let mut c = estado(true, 13_000, 1_003_000);
        c["capa"] = json!("http://beiral.localhost/capa/2");
        assert!(precisa_emitir(Some(&a), &c, s));
        let mut d = estado(true, 13_000, 1_003_000);
        d["semSom"] = json!(true);
        assert!(precisa_emitir(Some(&a), &d, s));
        let mut e = estado(true, 13_000, 1_003_000);
        e["podeBuscar"] = json!(false);
        assert!(precisa_emitir(Some(&a), &e, s));
        // Sem mídia repetida (o atualizadoEm muda a cada leitura) não reemite.
        assert!(!precisa_emitir(Some(&estado_vazio()), &estado_vazio(), Duration::from_secs(60)));
    }

    #[test]
    fn emite_em_salto_de_posicao() {
        let s = Duration::from_secs(1);
        let a = estado(true, 10_000, 1_000_000);
        // Busca para frente/trás tocando.
        assert!(precisa_emitir(Some(&a), &estado(true, 60_000, 1_003_000), s));
        assert!(precisa_emitir(Some(&a), &estado(true, 2_000, 1_003_000), s));
        // Deriva pequena (até 1,5 s) não conta.
        assert!(!precisa_emitir(Some(&a), &estado(true, 14_400, 1_003_000), s));
        // Pausada: a posição esperada é a mesma; mudar = busca com a mídia pausada.
        let p = estado(false, 10_000, 1_000_000);
        assert!(!precisa_emitir(Some(&p), &estado(false, 10_000, 1_030_000), Duration::from_secs(30)));
        assert!(precisa_emitir(Some(&p), &estado(false, 50_000, 1_030_000), s));
        // No fim da faixa a extrapolação para na duração.
        let fim = estado(true, 199_000, 1_000_000);
        assert!(!precisa_emitir(Some(&fim), &estado(true, 200_000, 1_010_000), s));
    }

    #[test]
    fn reforco_so_tocando_e_a_cada_15_s() {
        let a = estado(true, 10_000, 1_000_000);
        let b = estado(true, 24_000, 1_014_000);
        assert!(!precisa_emitir(Some(&a), &b, Duration::from_secs(14)));
        assert!(precisa_emitir(Some(&a), &b, REFORCO));
        let p = estado(false, 10_000, 1_000_000);
        assert!(!precisa_emitir(Some(&p), &estado(false, 10_000, 1_100_000), Duration::from_secs(100)));
    }

    #[test]
    fn sem_linha_do_tempo_zera() {
        assert_eq!(posicao_e_duracao(0, 0, 12_345, Some(0), 1_000, true), (0, 0));
    }

    #[test]
    fn detecta_tipo_da_capa() {
        assert_eq!(tipo_imagem(&[0x89, b'P', b'N', b'G', 0]), "image/png");
        assert_eq!(tipo_imagem(&[0xFF, 0xD8, 0xFF]), "image/jpeg");
        assert_eq!(tipo_imagem(b"GIF89a"), "image/gif");
        assert_eq!(tipo_imagem(b"RIFF\0\0\0\0WEBPVP8 "), "image/webp");
        assert_eq!(tipo_imagem(b"BM\0\0"), "image/bmp");
        assert_eq!(tipo_imagem(b"???"), "image/png");
    }

    #[test]
    fn serve_so_a_capa_atual() {
        let url = guardar_capa(b"GIF89a-teste".to_vec());
        let caminho = url.strip_prefix("http://beiral.localhost").expect("prefixo da URL");
        assert_eq!(servir_capa(caminho), (200, "image/gif", b"GIF89a-teste".to_vec()));
        assert_eq!(servir_capa("/capa/0").0, 404);
        assert_eq!(servir_capa("/outra").0, 404);
        CAPA.limpar();
        assert_eq!(servir_capa(caminho).0, 404);
    }
}
