//! Registro (log) do Beiral, com custo ~zero para quem registra.
//!
//! Quem chama só formata a mensagem e faz `try_send` num canal limitado (cheio = descarta e
//! conta). Uma thread escritora única grava em `%LOCALAPPDATA%\<identificador>\logs\beiral.log` com buffer
//! (flush a cada ~2 s, imediato em ERRO e ao encerrar), gira o arquivo a 1 MB (`beiral.1.log`,
//! `beiral.2.log`) e junta repetições iguais de ERRO/AVISO/DEBUG em 10 s numa linha
//! "(repetido N vezes)". INFO (ciclo de vida, já raro) é sempre gravado, para manter a ordem
//! dos estados. Parada, a thread dorme no canal sem acordar.
//!
//! Uso: `info!("midia", "sessão trocou para {}", app)`; também `erro!`, `aviso!` e `debug!`
//! (este só com `BEIRAL_DEBUG=1`). Linha: `AAAA-MM-DD HH:MM:SS.mmm NIVEL origem mensagem`.
//! Privacidade: nunca registrar título/artista/álbum, nome de rede ou nada digitado.
//!
//! Também aqui: o gancho de pânico e `supervisionar` (threads de serviço que reiniciam sozinhas).

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io::{BufWriter, Write};
use std::panic::{catch_unwind, AssertUnwindSafe, PanicHookInfo};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Mutex, Once, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::GetLocalTime;

// ---- macros (definidas antes de qualquer uso; valem no crate todo por `#[macro_use]` em lib.rs) ----

/// `erro!("origem", "formato", args...)`: falha que precisa de atenção (força o flush).
macro_rules! erro {
    ($origem:expr, $($arg:tt)+) => {
        $crate::registro::registrar($crate::registro::Nivel::Erro, $origem, ::std::format!($($arg)+))
    };
}

/// `aviso!("origem", ...)`: falha recuperável (ex. COM/WinRT que tenta de novo depois).
macro_rules! aviso {
    ($origem:expr, $($arg:tt)+) => {
        $crate::registro::registrar($crate::registro::Nivel::Aviso, $origem, ::std::format!($($arg)+))
    };
}

/// `info!("origem", ...)`: eventos de ciclo de vida (poucos; nada por segundo). Nunca agrupado.
macro_rules! info {
    ($origem:expr, $($arg:tt)+) => {
        $crate::registro::registrar($crate::registro::Nivel::Info, $origem, ::std::format!($($arg)+))
    };
}

/// `debug!("origem", ...)`: só formata e grava com `BEIRAL_DEBUG=1` (em build de debug, ecoa no stderr).
macro_rules! debug {
    ($origem:expr, $($arg:tt)+) => {
        if $crate::registro::debug_ligado() {
            $crate::registro::registrar($crate::registro::Nivel::Debug, $origem, ::std::format!($($arg)+))
        }
    };
}

// ---- constantes ----

const CAPACIDADE_CANAL: usize = 1024;
const LIMITE_ARQUIVO: u64 = 1024 * 1024;
const MAX_CARACTERES: usize = 500;
const INTERVALO_FLUSH: Duration = Duration::from_secs(2);
const JANELA_REPETICAO: Duration = Duration::from_secs(10);
const MAX_CHAVES_REPETICAO: usize = 256;
const ESPERA_DESCARGA: Duration = Duration::from_secs(1);
const NOME_THREAD: &str = "beiral-registro";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Nivel {
    Erro,
    Aviso,
    Info,
    Debug,
}

impl Nivel {
    /// Rótulo com largura fixa (5) para as colunas alinharem.
    fn rotulo(self) -> &'static str {
        match self {
            Nivel::Erro => "ERRO ",
            Nivel::Aviso => "AVISO",
            Nivel::Info => "INFO ",
            Nivel::Debug => "DEBUG",
        }
    }
}

enum Cmd {
    Linha { nivel: Nivel, origem: String, msg: String, hora: SYSTEMTIME },
    /// Grava tudo o que está no buffer e responde (pânico, encerramento).
    Descarregar(SyncSender<()>),
}

static CANAL: OnceLock<SyncSender<Cmd>> = OnceLock::new();
static DESCARTADAS: AtomicU64 = AtomicU64::new(0);
static ENCERRADO: AtomicBool = AtomicBool::new(false);

/// `BEIRAL_DEBUG=1` definido? (lido uma vez só)
fn debug_ativo() -> bool {
    static ATIVO: OnceLock<bool> = OnceLock::new();
    *ATIVO.get_or_init(|| std::env::var("BEIRAL_DEBUG").is_ok_and(|v| v.trim() == "1"))
}

/// O `debug!` precisa formatar a mensagem? (arquivo com BEIRAL_DEBUG=1 ou eco no build de debug)
#[inline]
pub(crate) fn debug_ligado() -> bool {
    cfg!(debug_assertions) || debug_ativo()
}

/// Pasta dos logs: `%LOCALAPPDATA%\<identificador>\logs`.
pub(crate) fn pasta() -> Option<PathBuf> {
    crate::armazem::pasta_dados().map(|d| d.join("logs"))
}

fn hora_local() -> SYSTEMTIME {
    // SAFETY: GetLocalTime só devolve uma estrutura preenchida.
    unsafe { GetLocalTime() }
}

/// Erro do Windows com o HRESULT: `0x80070005 Acesso negado.`
pub(crate) fn hr(e: &windows::core::Error) -> String {
    format!("0x{:08X} {}", e.code().0 as u32, e.message().trim())
}

/// Liga o log (uma tentativa só; se a pasta/arquivo falhar, o app segue sem log) e o gancho de
/// pânico. Primeira linha: `INFO app iniciada vX.Y.Z exe=<caminho> pid=<n>`.
pub(crate) fn iniciar() {
    static UMA_VEZ: Once = Once::new();
    UMA_VEZ.call_once(|| {
        instalar_gancho_panico();
        let Some(escritor) = pasta().and_then(|d| Escritor::abrir(&d, LIMITE_ARQUIVO)) else { return };
        let (tx, rx) = sync_channel(CAPACIDADE_CANAL);
        let criada = std::thread::Builder::new()
            .name(NOME_THREAD.into())
            .spawn(move || laco_escritor(Estado::novo(escritor), rx));
        if criada.is_err() || CANAL.set(tx).is_err() {
            return;
        }
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string())
            .unwrap_or_default();
        info!("app", "iniciada v{} exe={} pid={}", env!("CARGO_PKG_VERSION"), exe, std::process::id());
    });
}

/// Registra "encerrada" e grava o buffer (espera no máximo ~1 s). Pode ser chamada mais de uma vez.
pub(crate) fn encerrar() {
    if !ENCERRADO.swap(true, Ordering::AcqRel) {
        info!("app", "encerrada");
    }
    descarregar();
}

/// Núcleo das macros. Não bloqueia: com o canal cheio a mensagem é descartada e contada.
pub(crate) fn registrar(nivel: Nivel, origem: &str, msg: String) {
    let canal = CANAL.get();
    // Sem log (exemplos, antes de `iniciar`) ou em build de debug: stderr.
    if cfg!(debug_assertions) || canal.is_none() {
        eprintln!("{} {origem} {msg}", nivel.rotulo());
    }
    let Some(tx) = canal else { return };
    if nivel == Nivel::Debug && !debug_ativo() {
        return;
    }
    let cmd = Cmd::Linha { nivel, origem: origem.to_string(), msg: sanear(msg), hora: hora_local() };
    if let Err(TrySendError::Full(_)) = tx.try_send(cmd) {
        DESCARTADAS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Envia insistindo um pouco se o canal estiver cheio (só para pânico e encerramento).
fn enviar_com_espera(tx: &SyncSender<Cmd>, mut cmd: Cmd) -> bool {
    let limite = Instant::now() + Duration::from_millis(200);
    loop {
        match tx.try_send(cmd) {
            Ok(()) => return true,
            Err(TrySendError::Disconnected(_)) => return false,
            Err(TrySendError::Full(c)) => {
                if Instant::now() >= limite {
                    return false;
                }
                cmd = c;
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

/// Pede à escritora que grave tudo e espera a confirmação (no máximo ~1 s).
fn descarregar() -> bool {
    let Some(tx) = CANAL.get() else { return false };
    if std::thread::current().name() == Some(NOME_THREAD) {
        return false; // a própria escritora não pode esperar por si mesma
    }
    let (ack_tx, ack_rx) = sync_channel(1);
    enviar_com_espera(tx, Cmd::Descarregar(ack_tx)) && ack_rx.recv_timeout(ESPERA_DESCARGA).is_ok()
}

/// Até `MAX_CARACTERES`, sem quebras de linha (viram ⏎) nem outros caracteres de controle.
fn sanear(msg: String) -> String {
    if msg.len() <= MAX_CARACTERES && !msg.contains(|c: char| c.is_control()) {
        return msg;
    }
    let mut s = String::with_capacity(msg.len().min(MAX_CARACTERES * 2));
    let mut cs = msg.chars().peekable();
    let mut n = 0;
    while let Some(c) = cs.next() {
        if n == MAX_CARACTERES {
            s.push('…');
            break;
        }
        match c {
            '\r' => {
                if cs.peek() == Some(&'\n') {
                    cs.next();
                }
                s.push('⏎');
            }
            '\n' => s.push('⏎'),
            c if c.is_control() => s.push(' '),
            c => s.push(c),
        }
        n += 1;
    }
    s
}

fn formatar(hora: &SYSTEMTIME, nivel: Nivel, origem: &str, msg: &str) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} {} {} {}\r\n",
        hora.wYear,
        hora.wMonth,
        hora.wDay,
        hora.wHour,
        hora.wMinute,
        hora.wSecond,
        hora.wMilliseconds,
        nivel.rotulo(),
        origem,
        msg
    )
}

// ---- arquivo com rotação ----

struct Escritor {
    dir: PathBuf,
    saida: Option<BufWriter<File>>,
    tamanho: u64,
    limite: u64,
    /// Desde quando há bytes no buffer ainda não gravados.
    pendente_desde: Option<Instant>,
}

fn abrir_arquivo(dir: &Path) -> std::io::Result<(BufWriter<File>, u64)> {
    let f = OpenOptions::new().create(true).append(true).open(dir.join("beiral.log"))?;
    let tamanho = f.metadata().map(|m| m.len()).unwrap_or(0);
    Ok((BufWriter::with_capacity(16 * 1024, f), tamanho))
}

/// beiral.1.log -> beiral.2.log (o antigo .2 some), beiral.log -> beiral.1.log.
fn girar_arquivos(dir: &Path) -> std::io::Result<()> {
    let (atual, um, dois) = (dir.join("beiral.log"), dir.join("beiral.1.log"), dir.join("beiral.2.log"));
    if um.exists() {
        let _ = fs::remove_file(&dois);
        fs::rename(&um, &dois)?;
    }
    fs::rename(&atual, &um)
}

impl Escritor {
    fn abrir(dir: &Path, limite: u64) -> Option<Self> {
        fs::create_dir_all(dir).ok()?;
        let atual = dir.join("beiral.log");
        if fs::metadata(&atual).is_ok_and(|m| m.len() >= limite) {
            let _ = girar_arquivos(dir);
        }
        let (saida, tamanho) = abrir_arquivo(dir).ok()?;
        Some(Escritor { dir: dir.to_path_buf(), saida: Some(saida), tamanho, limite, pendente_desde: None })
    }

    fn escrever(&mut self, linha: &str) {
        let n = linha.len() as u64;
        if self.tamanho > 0 && self.tamanho + n > self.limite {
            self.girar();
        }
        if let Some(s) = self.saida.as_mut() {
            if s.write_all(linha.as_bytes()).is_ok() {
                self.tamanho += n;
                self.pendente_desde.get_or_insert_with(Instant::now);
            }
        }
    }

    fn girar(&mut self) {
        if let Some(mut s) = self.saida.take() {
            let _ = s.flush();
        } // o arquivo fecha aqui, antes de renomear
        let _ = girar_arquivos(&self.dir);
        if let Ok((s, t)) = abrir_arquivo(&self.dir) {
            self.saida = Some(s);
            // Se o renomear falhou (arquivo preso), só tenta de novo depois de mais um limite.
            self.tamanho = if t >= self.limite { 0 } else { t };
        }
    }

    fn descarregar(&mut self) {
        if let Some(s) = self.saida.as_mut() {
            let _ = s.flush();
        }
        self.pendente_desde = None;
    }
}

// ---- repetições ----

struct Repeticao {
    nivel: Nivel,
    origem: String,
    msg: String,
    desde: Instant,
    vezes: u32,
}

fn chave(origem: &str, msg: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    origem.hash(&mut h);
    msg.hash(&mut h);
    h.finish()
}

/// Estado da escritora: arquivo + repetições recentes.
struct Estado {
    esc: Escritor,
    rep: HashMap<u64, Repeticao>,
}

impl Estado {
    fn novo(esc: Escritor) -> Self {
        Estado { esc, rep: HashMap::new() }
    }

    /// Grava a linha, a menos que seja repetição (ERRO/AVISO/DEBUG) dentro da janela.
    /// Devolve true se gravou ERRO.
    fn linha(&mut self, nivel: Nivel, origem: String, msg: String, hora: &SYSTEMTIME, agora: Instant) -> bool {
        if nivel == Nivel::Info {
            // Estados (tela cheia, monitor...) alternam: agrupar perderia a ordem.
            self.esc.escrever(&formatar(hora, nivel, &origem, &msg));
            return false;
        }
        let k = chave(&origem, &msg);
        if let Some(r) = self.rep.get_mut(&k) {
            if agora.duration_since(r.desde) < JANELA_REPETICAO && r.origem == origem && r.msg == msg {
                r.vezes += 1;
                return false;
            }
        }
        self.esc.escrever(&formatar(hora, nivel, &origem, &msg));
        if self.rep.len() >= MAX_CHAVES_REPETICAO {
            self.vencer(agora, true);
        }
        self.rep.insert(k, Repeticao { nivel, origem, msg, desde: agora, vezes: 0 });
        nivel == Nivel::Erro
    }

    /// Fecha as janelas vencidas (ou todas, com `tudo`), gravando "(repetido N vezes)".
    /// Devolve true se gravou algum resumo de ERRO.
    fn vencer(&mut self, agora: Instant, tudo: bool) -> bool {
        let mut houve_erro = false;
        let mut hora = None;
        let esc = &mut self.esc;
        self.rep.retain(|_, r| {
            if !tudo && agora.duration_since(r.desde) < JANELA_REPETICAO {
                return true;
            }
            if r.vezes > 0 {
                let h = *hora.get_or_insert_with(hora_local);
                let texto = format!("(repetido {} vezes) {}", r.vezes, r.msg);
                esc.escrever(&formatar(&h, r.nivel, &r.origem, &texto));
                houve_erro |= r.nivel == Nivel::Erro;
            }
            false
        });
        houve_erro
    }

    /// Próximo instante em que a thread precisa acordar sozinha (flush ou resumo de repetição).
    fn proximo_prazo(&self) -> Option<Instant> {
        let flush = self.esc.pendente_desde.map(|t| t + INTERVALO_FLUSH);
        let rep = self.rep.values().filter(|r| r.vezes > 0).map(|r| r.desde + JANELA_REPETICAO).min();
        match (flush, rep) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn registrar_descartadas(&mut self) {
        let n = DESCARTADAS.swap(0, Ordering::Relaxed);
        if n > 0 {
            let msg = format!("{n} mensagens descartadas (canal do log cheio)");
            self.esc.escrever(&formatar(&hora_local(), Nivel::Aviso, "registro", &msg));
        }
    }
}

fn laco_escritor(mut est: Estado, rx: Receiver<Cmd>) {
    loop {
        // Sem nada pendente, dorme no canal sem prazo (zero acordadas paradas).
        let cmd = match est.proximo_prazo() {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(p) => rx.recv_timeout(p.saturating_duration_since(Instant::now())),
        };
        let agora = Instant::now();
        est.registrar_descartadas();
        let mut forcar = est.vencer(agora, false);
        match cmd {
            Ok(Cmd::Linha { nivel, origem, msg, hora }) => forcar |= est.linha(nivel, origem, msg, &hora, agora),
            Ok(Cmd::Descarregar(ack)) => {
                est.esc.descarregar();
                let _ = ack.send(());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                est.vencer(agora, true);
                est.esc.descarregar();
                return;
            }
        }
        let vencido = est.esc.pendente_desde.is_some_and(|t| agora.duration_since(t) >= INTERVALO_FLUSH);
        if forcar || vencido {
            est.esc.descarregar();
        }
    }
}

// ---- pânico ----

fn instalar_gancho_panico() {
    let anterior = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        ao_panico(info);
        // Em build de debug o gancho padrão ainda imprime a mensagem e o backtrace no console.
        if cfg!(debug_assertions) {
            anterior(info);
        }
    }));
}

fn ao_panico(info: &PanicHookInfo) {
    let thread = std::thread::current();
    let nome = thread.name().unwrap_or("sem nome");
    let p = info.payload();
    let msg = p
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| p.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("(sem mensagem)");
    let local = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_else(|| "?".into());
    let texto = sanear(format!("thread '{nome}' entrou em pânico em {local}: {msg}"));
    if cfg!(debug_assertions) || CANAL.get().is_none() {
        eprintln!("ERRO  panico {texto}");
    }
    if let Some(tx) = CANAL.get() {
        let cmd = Cmd::Linha { nivel: Nivel::Erro, origem: "panico".into(), msg: texto, hora: hora_local() };
        if enviar_com_espera(tx, cmd) {
            descarregar(); // síncrono: o processo pode abortar logo depois
        }
    }
}

// ---- supervisão das threads de serviço ----

const ESPERAS_REINICIO: [Duration; 3] = [Duration::from_secs(1), Duration::from_secs(5), Duration::from_secs(30)];
const MAX_REINICIOS: usize = 5;
const JANELA_REINICIOS: Duration = Duration::from_secs(600);

/// Roda `f` numa thread chamada `nome`. Se `f` voltar normalmente (ex. recurso ausente), a thread
/// termina. Se morrer por pânico (já registrado pelo gancho), registra ERRO e reinicia após 1 s,
/// 5 s e depois 30 s; mais de 5 reinícios em 10 min = desiste e registra.
pub(crate) fn supervisionar<F>(nome: &'static str, f: F)
where
    F: Fn() + Send + 'static,
{
    let r = std::thread::Builder::new().name(nome.into()).spawn(move || {
        let mut reinicios: Vec<Instant> = Vec::new();
        while catch_unwind(AssertUnwindSafe(&f)).is_err() {
            let agora = Instant::now();
            reinicios.retain(|t| agora.duration_since(*t) < JANELA_REINICIOS);
            if reinicios.len() >= MAX_REINICIOS {
                erro!("supervisor", "{nome} morreu {} vezes em 10 min; desisti de reiniciar", MAX_REINICIOS + 1);
                return;
            }
            let espera = ESPERAS_REINICIO[reinicios.len().min(ESPERAS_REINICIO.len() - 1)];
            reinicios.push(agora);
            erro!(
                "supervisor",
                "{nome} morreu por pânico; reinício {}/{} em {} s",
                reinicios.len(),
                MAX_REINICIOS,
                espera.as_secs()
            );
            std::thread::sleep(espera);
        }
    });
    if let Err(e) = r {
        erro!("supervisor", "não foi possível criar a thread {nome}: {e}");
    }
}

// ---- mensagens vindas da interface ----

const LIMITE_UI_POR_MINUTO: u32 = 20;

struct CotaUi {
    inicio: Option<Instant>,
    aceitas: u32,
    descartadas: u32,
}

static COTA_UI: Mutex<CotaUi> = Mutex::new(CotaUi { inicio: None, aceitas: 0, descartadas: 0 });

/// Comando `registrar_log`: só erro/aviso/info, origem vira `ui.<origem>`, até 20 por minuto.
pub(crate) fn registrar_da_ui(nivel: &str, origem: &str, mensagem: String) -> Result<(), String> {
    let nivel = match nivel.trim().to_ascii_lowercase().as_str() {
        "erro" => Nivel::Erro,
        "aviso" => Nivel::Aviso,
        "info" => Nivel::Info,
        _ => return Err("nível inválido (use erro, aviso ou info)".into()),
    };
    {
        let mut c = COTA_UI.lock().unwrap_or_else(|e| e.into_inner());
        let agora = Instant::now();
        if c.inicio.is_none_or(|t| agora.duration_since(t) >= Duration::from_secs(60)) {
            if c.descartadas > 0 {
                aviso!("ui", "{} mensagens da interface descartadas (limite {LIMITE_UI_POR_MINUTO}/min)", c.descartadas);
            }
            *c = CotaUi { inicio: Some(agora), aceitas: 0, descartadas: 0 };
        }
        if c.aceitas >= LIMITE_UI_POR_MINUTO {
            c.descartadas += 1;
            return Ok(());
        }
        c.aceitas += 1;
    }
    registrar(nivel, &origem_da_ui(origem), mensagem);
    Ok(())
}

/// Origem vinda da interface: só `[a-z0-9._-]`, até 32 caracteres, prefixada com `ui.`.
fn origem_da_ui(origem: &str) -> String {
    let limpa: String = origem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(32)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if limpa.is_empty() {
        "ui".to_string()
    } else {
        format!("ui.{limpa}")
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn pasta_temp(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("beiral-teste-{nome}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn sanear_trunca_e_tira_quebras() {
        assert_eq!(sanear("a\r\nb\nc\td".into()), "a⏎b⏎c d");
        let longa = "x".repeat(MAX_CARACTERES + 50);
        let s = sanear(longa);
        assert_eq!(s.chars().count(), MAX_CARACTERES + 1);
        assert!(s.ends_with('…'));
        assert_eq!(sanear("curta".into()), "curta");
    }

    #[test]
    fn formato_da_linha() {
        let h = SYSTEMTIME { wYear: 2026, wMonth: 11, wDay: 3, wHour: 4, wMinute: 5, wSecond: 6, wMilliseconds: 7, wDayOfWeek: 0 };
        assert_eq!(formatar(&h, Nivel::Info, "app", "oi"), "2026-11-03 04:05:06.007 INFO  app oi\r\n");
        assert_eq!(formatar(&h, Nivel::Aviso, "a", "b"), "2026-11-03 04:05:06.007 AVISO a b\r\n");
    }

    #[test]
    fn rotacao_mantem_dois_antigos() {
        let d = pasta_temp("rotacao");
        let mut e = Escritor::abrir(&d, 100).expect("abrir");
        let linha = format!("{}\r\n", "y".repeat(38)); // 40 bytes: 2 por arquivo
        for _ in 0..9 {
            e.escrever(&linha);
        }
        e.descarregar();
        let tam = |n: &str| fs::metadata(d.join(n)).map(|m| m.len()).unwrap_or(0);
        assert_eq!(tam("beiral.log"), 40);
        assert_eq!(tam("beiral.1.log"), 80);
        assert_eq!(tam("beiral.2.log"), 80);
        assert!(!d.join("ilha.3.log").exists());
        drop(e);
        // Ao abrir com o arquivo já no limite, gira antes de escrever.
        fs::write(d.join("beiral.log"), "z".repeat(100)).expect("escrever");
        let e = Escritor::abrir(&d, 100).expect("reabrir");
        assert_eq!(e.tamanho, 0);
        assert_eq!(tam("beiral.1.log"), 100);
        drop(e);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn supervisao_reinicia_apos_panico() {
        use std::sync::atomic::AtomicU32;
        use std::sync::Arc;
        let rodadas = Arc::new(AtomicU32::new(0));
        let (tx, rx) = sync_channel::<()>(1);
        let r = rodadas.clone();
        supervisionar("teste-supervisao", move || {
            if r.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("pânico de teste");
            }
            let _ = tx.send(());
        });
        // 1ª rodada entra em pânico; a 2ª vem depois da espera de 1 s e termina normalmente.
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
        assert_eq!(rodadas.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn repeticao_vira_resumo() {
        let d = pasta_temp("repeticao");
        let mut est = Estado::novo(Escritor::abrir(&d, LIMITE_ARQUIVO).expect("abrir"));
        let h = hora_local();
        let t0 = Instant::now();
        for i in 0..5 {
            est.linha(Nivel::Aviso, "midia".into(), "falhou".into(), &h, t0 + Duration::from_millis(i * 100));
        }
        est.linha(Nivel::Aviso, "midia".into(), "outra".into(), &h, t0);
        assert!(est.proximo_prazo().is_some());
        est.vencer(t0 + JANELA_REPETICAO + Duration::from_millis(1), false);
        est.esc.descarregar();
        let texto = fs::read_to_string(d.join("beiral.log")).expect("ler");
        assert_eq!(texto.matches("AVISO midia falhou").count(), 1);
        assert!(texto.contains("AVISO midia (repetido 4 vezes) falhou"));
        assert_eq!(texto.lines().count(), 3);
        assert!(est.rep.is_empty());
        drop(est);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn info_nunca_agrupa() {
        let d = pasta_temp("info");
        let mut est = Estado::novo(Escritor::abrir(&d, LIMITE_ARQUIVO).expect("abrir"));
        let h = hora_local();
        let t0 = Instant::now();
        // Duas entradas/saídas de tela cheia em menos de 10 s: as quatro linhas, na ordem.
        for (i, msg) in ["oculta", "visível", "oculta", "visível"].into_iter().enumerate() {
            est.linha(Nivel::Info, "janela".into(), msg.into(), &h, t0 + Duration::from_millis(i as u64 * 500));
        }
        assert!(est.rep.is_empty());
        assert!(est.proximo_prazo().is_some(), "só o flush pendente");
        est.vencer(t0 + JANELA_REPETICAO * 2, true);
        est.esc.descarregar();
        let texto = fs::read_to_string(d.join("beiral.log")).expect("ler");
        let msgs: Vec<&str> = texto.lines().map(|l| l.rsplit(' ').next().unwrap_or("")).collect();
        assert_eq!(msgs, ["oculta", "visível", "oculta", "visível"]);
        assert!(!texto.contains("repetido"));
        drop(est);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn erro_agrupado_forca_flush() {
        let d = pasta_temp("erro");
        let mut est = Estado::novo(Escritor::abrir(&d, LIMITE_ARQUIVO).expect("abrir"));
        let h = hora_local();
        let t0 = Instant::now();
        assert!(est.linha(Nivel::Erro, "a".into(), "x".into(), &h, t0));
        assert!(!est.linha(Nivel::Erro, "a".into(), "x".into(), &h, t0), "repetição não grava");
        assert!(est.vencer(t0 + JANELA_REPETICAO, false), "resumo de ERRO pede flush");
        drop(est);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn sanear_multibyte_e_controle() {
        // Trunca por caractere, não por byte (não corta um "ã" ao meio).
        let longa = "ã".repeat(MAX_CARACTERES + 1);
        let s = sanear(longa);
        assert_eq!(s.chars().count(), MAX_CARACTERES + 1);
        assert!(s.starts_with("ãã") && s.ends_with('…'));
        assert_eq!(sanear("a\u{7}b\rc".into()), "a b⏎c");
    }

    #[test]
    fn origem_da_ui_saneada() {
        assert_eq!(origem_da_ui("App.JS"), "ui.app.js");
        assert_eq!(origem_da_ui("x y/z\n"), "ui.xyz");
        assert_eq!(origem_da_ui("ç!"), "ui");
        assert_eq!(origem_da_ui(&"a".repeat(50)), format!("ui.{}", "a".repeat(32)));
    }

    #[test]
    fn hr_formata_hresult() {
        let e = windows::core::Error::new(windows::core::HRESULT(0x8007_0005_u32 as i32), "  negado  ");
        assert_eq!(hr(&e), "0x80070005 negado");
    }
}
