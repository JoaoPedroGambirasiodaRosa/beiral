//! Aprovar pedidos de permissão do Claude Code pela ilha.
//!
//! Servidor em pipe nomeado `\\.\pipe\beiral-claude` (DACL só do usuário atual, clientes remotos
//! rejeitados). Protocolo: uma linha JSON de pedido, uma linha JSON de resposta. O cliente é
//! `ferramentas/claude-hook.js`, usado como comando dos hooks `PermissionRequest`, `Notification`,
//! `SessionStart`, `UserPromptSubmit`, `Stop` e `SessionEnd`.
//!
//! - `{tipo:"permissao", sessao, cwd, ferramenta, resumo}`: entra na fila (evento `claude`) e a
//!   conexão fica bloqueada até a resposta `{decisao:"permitir"|"negar"|null}` ou 30 s. Com a ilha
//!   oculta por tela cheia responde `null` na hora; se o cliente sumir, sai da fila.
//! - `{tipo:"status", sessao, cwd, evento, mensagem?, tipoNotificacao?}`: atualiza as sessões ao vivo
//!   (`sessoes_claude.rs`, evento `claude-sessoes`) e responde `{}` na hora. `Notification` de espera
//!   (permissão/pergunta) também emite `claude-aviso`; a de ociosidade só conta para o estado.
//! - `{tipo:"notificacao", sessao, cwd, mensagem}` (formato antigo): emite `claude-aviso` e responde `{}`.
//!
//! Privacidade: comando, caminho, resumo e mensagem nunca vão ao log (só contagens e erros).

use crate::registro::hr;
use crate::sessoes_claude::{self, Evento};
use crate::tipos::{agora_ms, Emissor, EmissorFixo};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, INVALID_HANDLE_VALUE};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::Storage::FileSystem::{FlushFileBuffers, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PeekNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const NOME_PIPE: &str = r"\\.\pipe\beiral-claude";
/// Tempo máximo que um pedido espera pela resposta do usuário.
const ESPERA_MAXIMA: Duration = Duration::from_secs(30);
/// Prazo para o cliente mandar a linha do pedido depois de conectar.
const PRAZO_LEITURA: Duration = Duration::from_secs(5);
const MAX_LINHA: usize = 64 * 1024;
const MAX_CONEXOES: usize = 16;
const MAX_FILA: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decisao {
    Permitir,
    Negar,
}

#[derive(Debug, PartialEq)]
pub enum Pedido {
    Permissao { sessao: String, projeto: String, ferramenta: String, resumo: String },
    Notificacao { projeto: String, mensagem: String },
    Status { sessao: String, projeto: String, evento: String, mensagem: String, tipo_notificacao: String },
}

struct Entrada {
    id: String,
    /// Chave da sessão em `sessoes_claude` (id da sessão do Claude, ou o projeto se vier vazio).
    sessao: String,
    projeto: String,
    ferramenta: String,
    resumo: String,
    desde: i64,
    resposta: Sender<Option<Decisao>>,
}

static FILA: Mutex<Vec<Entrada>> = Mutex::new(Vec::new());
static PROXIMO_ID: AtomicU64 = AtomicU64::new(1);
static EMISSOR: EmissorFixo = EmissorFixo::novo();
static CONEXOES: AtomicUsize = AtomicUsize::new(0);
static PRIMEIRA_INSTANCIA: AtomicBool = AtomicBool::new(true);

fn fila() -> std::sync::MutexGuard<'static, Vec<Entrada>> {
    FILA.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---- protocolo (puro) ----

fn truncar(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

/// Nome da pasta do `cwd` (aceita `\` e `/`); "Claude" se não der para tirar.
pub fn projeto_de(cwd: &str) -> String {
    let nome = cwd.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("").trim();
    if nome.is_empty() || nome.ends_with(':') {
        "Claude".into()
    } else {
        truncar(nome, 60)
    }
}

/// Chave da sessão: o id que o Claude Code informa (limitado); sem id, o nome do projeto.
fn chave_da_sessao(sessao: &str, projeto: &str) -> String {
    let s = sessao.trim();
    if s.is_empty() {
        projeto.to_string()
    } else {
        truncar(s, 64)
    }
}

/// Lê a linha de pedido do hook.
pub fn ler_pedido(linha: &str) -> Result<Pedido, String> {
    let v: Value = serde_json::from_str(linha.trim()).map_err(|_| "linha não é JSON".to_string())?;
    let texto = |k: &str, max: usize| truncar(v[k].as_str().unwrap_or(""), max);
    let projeto = projeto_de(v["cwd"].as_str().unwrap_or(""));
    match v["tipo"].as_str() {
        Some("permissao") => Ok(Pedido::Permissao {
            sessao: chave_da_sessao(v["sessao"].as_str().unwrap_or(""), &projeto),
            projeto,
            ferramenta: texto("ferramenta", 60),
            resumo: texto("resumo", 500),
        }),
        Some("status") => Ok(Pedido::Status {
            sessao: chave_da_sessao(v["sessao"].as_str().unwrap_or(""), &projeto),
            projeto,
            evento: texto("evento", 40),
            mensagem: texto("mensagem", 500),
            tipo_notificacao: texto("tipoNotificacao", 40),
        }),
        Some("notificacao") => Ok(Pedido::Notificacao { projeto, mensagem: texto("mensagem", 500) }),
        _ => Err("tipo de pedido desconhecido".into()),
    }
}

/// Linha de resposta ao hook.
pub fn montar_resposta(d: Option<Decisao>) -> String {
    let decisao = match d {
        Some(Decisao::Permitir) => json!("permitir"),
        Some(Decisao::Negar) => json!("negar"),
        None => Value::Null,
    };
    format!("{}\n", json!({ "decisao": decisao }))
}

// ---- fila ----

fn payload_fila() -> Value {
    let pedidos: Vec<Value> = fila()
        .iter()
        .map(|e| json!({ "id": e.id, "projeto": e.projeto, "ferramenta": e.ferramenta, "resumo": e.resumo, "desde": e.desde }))
        .collect();
    let mut p = json!({});
    p["pedidos"] = Value::Array(pedidos); // sem passar pelo json! (que serializaria uma cópia)
    p
}

/// Estado atual da fila (para `estado_inicial`).
pub fn estado_atual() -> Value {
    payload_fila()
}

fn emitir_fila() {
    EMISSOR.emitir("claude", payload_fila());
}

/// Põe um pedido na fila; devolve o id e o canal da resposta. `None` se a fila está cheia.
fn enfileirar(sessao: String, projeto: String, ferramenta: String, resumo: String) -> Option<(String, Receiver<Option<Decisao>>)> {
    let (tx, rx) = channel();
    let id = format!("c{}", PROXIMO_ID.fetch_add(1, Ordering::Relaxed));
    {
        let mut f = fila();
        if f.len() >= MAX_FILA {
            return None;
        }
        f.push(Entrada { id: id.clone(), sessao: sessao.clone(), projeto: projeto.clone(), ferramenta, resumo, desde: agora_ms(), resposta: tx });
    }
    sessoes_claude::aplicar(&sessao, &projeto, Evento::PedidoNovo);
    emitir_fila();
    Some((id, rx))
}

/// Tira da fila (sem responder). Devolve se estava lá.
fn retirar(id: &str) -> bool {
    let entrada = {
        let mut f = fila();
        f.iter().position(|e| e.id == id).map(|i| f.remove(i))
    };
    let tirou = entrada.is_some();
    if let Some(e) = entrada {
        sessoes_claude::aplicar(&e.sessao, &e.projeto, Evento::PedidoResolvido);
        emitir_fila();
    }
    tirou
}

/// Responde a um pedido da fila (`None` = liberar para o terminal).
fn responder(id: &str, d: Option<Decisao>) -> Result<(), String> {
    let entrada = {
        let mut f = fila();
        f.iter().position(|e| e.id == id).map(|i| f.remove(i))
    };
    let e = entrada.ok_or("esse pedido não existe mais")?;
    let _ = e.resposta.send(d);
    sessoes_claude::aplicar(&e.sessao, &e.projeto, Evento::PedidoResolvido);
    emitir_fila();
    Ok(())
}

/// Devolve ao terminal tudo o que está na fila (a integração foi desligada).
pub(crate) fn liberar_todos() {
    let ids: Vec<String> = fila().iter().map(|e| e.id.clone()).collect();
    for id in ids {
        let _ = responder(&id, None);
    }
}

/// Comando `claude_responder(id, decisao)`: 'permitir', 'negar' ou 'terminal'.
pub fn claude_responder(id: &Value, decisao: &str) -> Result<(), String> {
    let id = match id {
        Value::String(s) => s.clone(),
        Value::Number(n) => format!("c{n}"),
        _ => return Err("id inválido".into()),
    };
    let d = match decisao {
        "permitir" => Some(Decisao::Permitir),
        "negar" => Some(Decisao::Negar),
        "terminal" => None,
        _ => return Err("decisão inválida (use permitir, negar ou terminal)".into()),
    };
    responder(&id, d)
}

// ---- pipe ----

/// Ponta servidora de uma instância do pipe; desconecta e fecha ao sair de escopo.
struct Pipe(HANDLE);

// SAFETY: o handle é um identificador do kernel, usado por uma thread de cada vez.
unsafe impl Send for Pipe {}

impl Drop for Pipe {
    fn drop(&mut self) {
        // SAFETY: handle criado em `criar` e fechado só aqui.
        unsafe {
            let _ = DisconnectNamedPipe(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

impl Pipe {
    fn criar(sa: &SECURITY_ATTRIBUTES) -> Result<Pipe, String> {
        let mut abertura = PIPE_ACCESS_DUPLEX;
        // A primeira instância do processo exige ser a primeira do sistema (ninguém se antecipa ao nome).
        if PRIMEIRA_INSTANCIA.load(Ordering::Acquire) {
            abertura |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        let nome = HSTRING::from(NOME_PIPE);
        // SAFETY: `nome` e `sa` valem durante a chamada; o descritor de segurança em `sa` é copiado pelo sistema.
        let h = unsafe {
            CreateNamedPipeW(
                &nome,
                abertura,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                (MAX_CONEXOES + 2) as u32,
                4096,
                4096,
                0,
                Some(sa),
            )
        };
        if h == INVALID_HANDLE_VALUE || h.is_invalid() {
            return Err(format!("CreateNamedPipeW: {}", hr(&windows::core::Error::from_thread())));
        }
        PRIMEIRA_INSTANCIA.store(false, Ordering::Release);
        Ok(Pipe(h))
    }

    /// Espera um cliente. Bloqueia.
    fn conectar(&self) -> bool {
        // SAFETY: handle válido de pipe criado em modo síncrono (sem OVERLAPPED).
        match unsafe { ConnectNamedPipe(self.0, None) } {
            Ok(()) => true,
            // O cliente já tinha conectado entre o CreateNamedPipe e o ConnectNamedPipe.
            Err(e) => e.code() == ERROR_PIPE_CONNECTED.to_hresult(),
        }
    }

    /// Bytes prontos para ler; `Err` = o cliente desconectou.
    fn disponivel(&self) -> Result<u32, ()> {
        let mut n = 0u32;
        // SAFETY: só consulta; `n` é uma variável local.
        unsafe { PeekNamedPipe(self.0, None, 0, None, Some(&mut n), None) }.map(|()| n).map_err(|_| ())
    }

    fn ler(&self, buf: &mut [u8]) -> Option<usize> {
        let mut lidos = 0u32;
        // SAFETY: `buf` é válido para a chamada; só lemos quando há bytes disponíveis (não bloqueia).
        unsafe { ReadFile(self.0, Some(buf), Some(&mut lidos), None) }.ok()?;
        Some(lidos as usize)
    }

    fn escrever(&self, bytes: &[u8]) -> bool {
        let mut escritos = 0u32;
        // SAFETY: `bytes` é válido para a chamada.
        let ok = unsafe { WriteFile(self.0, Some(bytes), Some(&mut escritos), None) }.is_ok();
        // Sem isto o Disconnect (no Drop) pode descartar a resposta antes de o cliente lê-la.
        // SAFETY: handle válido; espera o cliente consumir os bytes (ele está esperando a resposta).
        ok && unsafe { FlushFileBuffers(self.0) }.is_ok()
    }

    /// Lê uma linha (até `\n`) em até `PRAZO_LEITURA`; sem polling longo: o hook manda de imediato.
    fn ler_linha(&self) -> Option<String> {
        let inicio = Instant::now();
        let mut acumulado: Vec<u8> = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = self.disponivel().ok()?;
            if n > 0 {
                let max = (n as usize).min(buf.len());
                let lidos = self.ler(&mut buf[..max])?;
                acumulado.extend_from_slice(&buf[..lidos]);
                if let Some(p) = acumulado.iter().position(|&b| b == b'\n') {
                    acumulado.truncate(p);
                    return String::from_utf8(acumulado).ok();
                }
                if acumulado.len() > MAX_LINHA {
                    return None;
                }
            } else if inicio.elapsed() >= PRAZO_LEITURA {
                return None;
            } else {
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    }
}

/// Descritor de segurança (SDDL) só para o usuário atual; liberado ao sair de escopo.
struct Seguranca {
    descritor: PSECURITY_DESCRIPTOR,
}

// SAFETY: o descritor é memória própria, só lida pelo sistema durante CreateNamedPipeW.
unsafe impl Send for Seguranca {}

impl Drop for Seguranca {
    fn drop(&mut self) {
        // SAFETY: memória alocada pelo Windows (LocalAlloc) em ConvertStringSecurityDescriptor...
        unsafe { LocalFree(Some(HLOCAL(self.descritor.0))) };
    }
}

impl Seguranca {
    fn do_usuario_atual() -> Result<Seguranca, String> {
        let sid = sid_do_usuario()?;
        let sddl = HSTRING::from(format!("D:P(A;;GA;;;{sid})"));
        let mut descritor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: `sddl` vive durante a chamada; `descritor` recebe memória que o Drop libera.
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&sddl, SDDL_REVISION_1, &mut descritor, None) }
            .map_err(|e| format!("SDDL: {}", hr(&e)))?;
        Ok(Seguranca { descritor })
    }

    fn atributos(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.descritor.0,
            bInheritHandle: false.into(),
        }
    }
}

/// SID do usuário do processo, em texto (`S-1-5-21-...`).
fn sid_do_usuario() -> Result<String, String> {
    let mut token = HANDLE::default();
    // SAFETY: `token` é local; fechado abaixo.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.map_err(|e| format!("token: {}", hr(&e)))?;
    let r = (|| {
        let mut tam = 0u32;
        // SAFETY: primeira chamada só para saber o tamanho (falha de propósito com buffer nulo).
        let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut tam) };
        if tam == 0 || tam > 4096 {
            return Err("tamanho do TOKEN_USER inesperado".to_string());
        }
        let mut buf = vec![0u64; (tam as usize).div_ceil(8)]; // alinhado a 8 bytes
        // SAFETY: `buf` tem pelo menos `tam` bytes.
        unsafe { GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr().cast()), tam, &mut tam) }
            .map_err(|e| format!("GetTokenInformation: {}", hr(&e)))?;
        // SAFETY: o buffer acima foi preenchido com um TOKEN_USER e está alinhado.
        let usuario = unsafe { &*(buf.as_ptr().cast::<TOKEN_USER>()) };
        let mut texto = PWSTR::null();
        // SAFETY: o SID aponta para dentro de `buf`; `texto` recebe memória que liberamos com LocalFree.
        unsafe { ConvertSidToStringSidW(usuario.User.Sid, &mut texto) }.map_err(|e| format!("SID: {}", hr(&e)))?;
        // SAFETY: `texto` é uma string terminada em nulo devolvida pelo Windows.
        let s = unsafe { texto.to_string() }.map_err(|e| e.to_string());
        // SAFETY: memória do Windows, liberada uma vez.
        unsafe { LocalFree(Some(HLOCAL(texto.0.cast()))) };
        s
    })();
    // SAFETY: handle aberto acima.
    let _ = unsafe { CloseHandle(token) };
    r
}

// ---- servidor ----

fn atender(pipe: Pipe) {
    let Some(linha) = pipe.ler_linha() else {
        debug!("claude", "conexão sem pedido válido");
        return;
    };
    if !crate::config::ligada(crate::config::Opcao::Claude) {
        pipe.escrever(montar_resposta(None).as_bytes());
        return;
    }
    match ler_pedido(&linha) {
        Err(e) => debug!("claude", "pedido rejeitado: {e}"),
        Ok(Pedido::Notificacao { projeto, mensagem }) => {
            if !crate::janela::tela_cheia() {
                EMISSOR.emitir("claude-aviso", json!({ "projeto": projeto, "mensagem": mensagem }));
            }
            pipe.escrever(b"{}\n");
        }
        Ok(Pedido::Status { sessao, projeto, evento, mensagem, tipo_notificacao }) => {
            if let Some(ev) = sessoes_claude::evento_de(&evento, &tipo_notificacao, &mensagem) {
                sessoes_claude::aplicar(&sessao, &projeto, ev);
                if ev == (Evento::Notificacao { espera: true }) && !crate::janela::tela_cheia() {
                    EMISSOR.emitir("claude-aviso", json!({ "projeto": projeto, "mensagem": mensagem }));
                }
            }
            pipe.escrever(b"{}\n");
        }
        Ok(Pedido::Permissao { sessao, projeto, ferramenta, resumo }) => {
            // O usuário está jogando (ilha oculta): o Claude mostra o pedido normal no terminal.
            if crate::janela::tela_cheia() {
                pipe.escrever(montar_resposta(None).as_bytes());
                return;
            }
            let Some((id, rx)) = enfileirar(sessao, projeto, ferramenta, resumo) else {
                pipe.escrever(montar_resposta(None).as_bytes());
                return;
            };
            let inicio = Instant::now();
            let decisao = loop {
                match rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(d) => break d,
                    Err(RecvTimeoutError::Disconnected) => break None,
                    Err(RecvTimeoutError::Timeout) => {
                        if inicio.elapsed() >= ESPERA_MAXIMA {
                            break None;
                        }
                        if pipe.disponivel().is_err() {
                            // O hook desistiu (ex. o usuário respondeu no terminal): sai da fila.
                            retirar(&id);
                            return;
                        }
                    }
                }
            };
            retirar(&id);
            pipe.escrever(montar_resposta(decisao).as_bytes());
        }
    }
}

fn servidor() {
    let seguranca = match Seguranca::do_usuario_atual() {
        Ok(s) => s,
        Err(e) => {
            erro!("claude", "servidor do pipe desligado: {e}");
            return;
        }
    };
    let sa = seguranca.atributos();
    let mut proxima = None;
    for tentativa in 0..6 {
        match Pipe::criar(&sa) {
            Ok(p) => {
                proxima = Some(p);
                break;
            }
            Err(e) => {
                aviso!("claude", "não foi possível criar o pipe ({e}); tentativa {}/6", tentativa + 1);
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    }
    let Some(mut atual) = proxima else {
        erro!("claude", "pipe indisponível; aprovação pelo Claude Code desligada");
        return;
    };
    info!("claude", "pipe pronto");
    loop {
        if !atual.conectar() {
            // Falha ao esperar: refaz a instância depois de uma pausa, sem laço quente.
            std::thread::sleep(Duration::from_secs(1));
            match Pipe::criar(&sa) {
                Ok(p) => atual = p,
                Err(e) => {
                    aviso!("claude", "pipe: {e}");
                    std::thread::sleep(Duration::from_secs(5));
                }
            }
            continue;
        }
        // A próxima instância nasce antes de atender esta: o pipe nunca fica sem ouvinte.
        let proximo = Pipe::criar(&sa);
        let conectado = std::mem::replace(
            &mut atual,
            match proximo {
                Ok(p) => p,
                Err(e) => {
                    aviso!("claude", "pipe: {e}");
                    std::thread::sleep(Duration::from_secs(1));
                    match Pipe::criar(&sa) {
                        Ok(p) => p,
                        Err(_) => return, // a supervisão não reinicia saída normal; o log já tem o motivo
                    }
                }
            },
        );
        if CONEXOES.fetch_add(1, Ordering::AcqRel) >= MAX_CONEXOES {
            CONEXOES.fetch_sub(1, Ordering::AcqRel);
            continue; // `conectado` cai e desconecta o cliente (o hook segue pelo terminal)
        }
        let r = std::thread::Builder::new().name("claude-conexao".into()).spawn(move || {
            atender(conectado);
            CONEXOES.fetch_sub(1, Ordering::AcqRel);
        });
        if let Err(e) = r {
            CONEXOES.fetch_sub(1, Ordering::AcqRel);
            aviso!("claude", "não foi possível criar a thread da conexão: {e}");
        }
    }
}

/// Sobe o servidor do pipe numa thread supervisionada.
pub fn iniciar(emitir: Emissor) {
    EMISSOR.definir(emitir.clone());
    sessoes_claude::iniciar(emitir);
    crate::registro::supervisionar("claude-pipe", servidor);
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn projeto_vem_da_ultima_pasta() {
        assert_eq!(projeto_de(r"C:\Codigo\app"), "app");
        assert_eq!(projeto_de("C:/Codigo/loja/"), "loja");
        assert_eq!(projeto_de(r"C:\"), "Claude");
        assert_eq!(projeto_de(""), "Claude");
    }

    #[test]
    fn le_pedido_de_permissao() {
        let l = r#"{"tipo":"permissao","sessao":"s1","cwd":"C:\\Codigo\\app","ferramenta":"Bash","resumo":"npm test"}"#;
        assert_eq!(
            ler_pedido(l),
            Ok(Pedido::Permissao { sessao: "s1".into(), projeto: "app".into(), ferramenta: "Bash".into(), resumo: "npm test".into() })
        );
    }

    #[test]
    fn le_notificacao_e_rejeita_lixo() {
        let l = r#"{"tipo":"notificacao","cwd":"/x/y","mensagem":"oi"}"#;
        assert_eq!(ler_pedido(l), Ok(Pedido::Notificacao { projeto: "y".into(), mensagem: "oi".into() }));
        assert!(ler_pedido("não é json").is_err());
        assert!(ler_pedido(r#"{"tipo":"outra"}"#).is_err());
    }

    #[test]
    fn le_status_do_hook() {
        let l = r#"{"tipo":"status","sessao":"abc","cwd":"C:/Codigo/app","evento":"Notification","mensagem":"precisa de permissão","tipoNotificacao":"permission_prompt"}"#;
        assert_eq!(
            ler_pedido(l),
            Ok(Pedido::Status {
                sessao: "abc".into(),
                projeto: "app".into(),
                evento: "Notification".into(),
                mensagem: "precisa de permissão".into(),
                tipo_notificacao: "permission_prompt".into(),
            })
        );
        // Sem id de sessão a chave é o projeto; campos ausentes ficam vazios.
        assert_eq!(
            ler_pedido(r#"{"tipo":"status","cwd":"/x/y","evento":"Stop"}"#),
            Ok(Pedido::Status {
                sessao: "y".into(),
                projeto: "y".into(),
                evento: "Stop".into(),
                mensagem: String::new(),
                tipo_notificacao: String::new(),
            })
        );
        assert_eq!(chave_da_sessao(&"z".repeat(200), "p").chars().count(), 64);
    }

    #[test]
    fn resumo_longo_e_truncado() {
        let l = format!(r#"{{"tipo":"permissao","resumo":"{}"}}"#, "a".repeat(2000));
        match ler_pedido(&l) {
            Ok(Pedido::Permissao { resumo, .. }) => assert_eq!(resumo.chars().count(), 500),
            outro => panic!("inesperado: {outro:?}"),
        }
    }

    #[test]
    fn respostas_em_uma_linha() {
        assert_eq!(montar_resposta(Some(Decisao::Permitir)), "{\"decisao\":\"permitir\"}\n");
        assert_eq!(montar_resposta(Some(Decisao::Negar)), "{\"decisao\":\"negar\"}\n");
        assert_eq!(montar_resposta(None), "{\"decisao\":null}\n");
    }

    #[test]
    fn fila_responde_e_remove() {
        let (id, rx) = enfileirar("sx".into(), "p".into(), "Bash".into(), "ls".into()).expect("cabe");
        assert!(payload_fila()["pedidos"].as_array().is_some_and(|a| a.iter().any(|p| p["id"] == id.as_str())));
        assert!(claude_responder(&json!(id), "negar").is_ok());
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)), Ok(Some(Decisao::Negar)));
        assert!(!retirar(&id), "já saiu da fila");
        assert!(claude_responder(&json!(id), "permitir").is_err());
        assert!(claude_responder(&json!("x"), "talvez").is_err());
    }

    #[test]
    fn terminal_libera_com_nulo() {
        let (id, rx) = enfileirar("sy".into(), "p".into(), "Edit".into(), "a.rs".into()).expect("cabe");
        assert!(claude_responder(&json!(id), "terminal").is_ok());
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)), Ok(None));
    }

    #[test]
    fn sid_e_descritor_do_usuario() {
        let sid = sid_do_usuario().expect("sid");
        assert!(sid.starts_with("S-1-"));
        assert!(Seguranca::do_usuario_atual().is_ok());
    }
}
