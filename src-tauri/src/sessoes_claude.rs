//! Sessões do Claude Code ao vivo: máquina de estados pura + estado global com um temporizador
//! que dorme até a próxima poda (sem polling). Alimentada pelos hooks (`claude.rs`, pedidos
//! `status`) e pela fila de pedidos de permissão.
//!
//! Evento `claude-sessoes` { sessoes: [{ id, projeto, estado, desde }] }, só quando muda;
//! `estado` = `trabalhando` | `esperando` | `terminou`; `desde` em epoch ms (início do estado atual).
//!
//! Regras:
//! - `UserPromptSubmit` → trabalhando (cria a sessão se não existir).
//! - `SessionStart` NÃO cria sessão: uma sessão ociosa não interessa e criar "terminou" dispararia
//!   a espiada "Claude terminou" sem o Claude ter feito nada. Se a sessão já existe (retomada,
//!   compactação no meio do trabalho), só atualiza o projeto.
//! - esperando = há pedido de permissão pendente na fila da ilha OU chegou `Notification` de
//!   espera (`permission_prompt`/`elicitation_dialog`) com a sessão trabalhando. Sai de esperando
//!   quando o pedido da ilha é resolvido (respondido, ou o usuário respondeu no terminal e o hook
//!   desistiu) ou no `Stop`. Notificação de ociosidade (`idle_prompt`) não muda o estado.
//! - `Stop` → terminou (cria se não existir); some 10 min depois. `SessionEnd` remove na hora.
//! - Sessão sem nenhum evento há 8 h (Claude morto sem SessionEnd) some. Máximo de 20 sessões.
//!
//! Privacidade: só o nome da pasta do projeto; nada vai ao log.

use crate::tipos::{agora_ms, Emissor, EmissorFixo};
use serde_json::{json, Value};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

/// Quanto tempo uma sessão `terminou` fica visível.
const VISIVEL_TERMINOU_MS: i64 = 10 * 60 * 1000;
/// Sessão sem eventos por tanto tempo é considerada morta.
const SILENCIO_MAXIMO_MS: i64 = 8 * 60 * 60 * 1000;
const MAX_SESSOES: usize = 20;
const ESPERA_MAXIMA: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Estado {
    Trabalhando,
    Esperando,
    Terminou,
}

impl Estado {
    fn nome(self) -> &'static str {
        match self {
            Estado::Trabalhando => "trabalhando",
            Estado::Esperando => "esperando",
            Estado::Terminou => "terminou",
        }
    }
}

/// O que acontece com uma sessão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Evento {
    /// `SessionStart`.
    Iniciou,
    /// `UserPromptSubmit`.
    Prompt,
    /// `Notification`; `espera` = é um pedido de atenção (não ociosidade).
    Notificacao { espera: bool },
    /// `Stop`.
    Parou,
    /// `SessionEnd`.
    Encerrou,
    /// Entrou um pedido de permissão na fila da ilha.
    PedidoNovo,
    /// Um pedido de permissão saiu da fila (respondido, expirado ou desistido).
    PedidoResolvido,
}

struct Sessao {
    id: String,
    projeto: String,
    base: Estado,
    /// Notificação de espera ainda não resolvida.
    notif: bool,
    /// Pedidos de permissão pendentes na fila da ilha.
    pendentes: u32,
    desde: i64,
    ultimo_evento: i64,
}

impl Sessao {
    fn estado(&self) -> Estado {
        if self.pendentes > 0 || self.notif {
            Estado::Esperando
        } else {
            self.base
        }
    }
}

#[derive(Default)]
pub struct Sessoes {
    lista: Vec<Sessao>,
}

#[derive(PartialEq)]
struct Vista(String, String, Estado, i64);

impl Sessoes {
    fn vista(&self) -> Vec<Vista> {
        self.lista.iter().map(|s| Vista(s.id.clone(), s.projeto.clone(), s.estado(), s.desde)).collect()
    }

    fn achar_ou_criar(&mut self, id: &str, projeto: &str, agora: i64) -> &mut Sessao {
        if let Some(i) = self.lista.iter().position(|s| s.id == id) {
            let s = &mut self.lista[i];
            if !projeto.is_empty() {
                s.projeto = projeto.to_string();
            }
            return s;
        }
        if self.lista.len() >= MAX_SESSOES {
            // Descarta a mais silenciosa.
            if let Some(i) = self.lista.iter().enumerate().min_by_key(|(_, s)| s.ultimo_evento).map(|(i, _)| i) {
                self.lista.remove(i);
            }
        }
        self.lista.push(Sessao {
            id: id.to_string(),
            projeto: projeto.to_string(),
            base: Estado::Trabalhando,
            notif: false,
            pendentes: 0,
            desde: agora,
            ultimo_evento: agora,
        });
        let n = self.lista.len();
        &mut self.lista[n - 1]
    }

    /// Aplica o evento. Devolve se algo visível mudou (lista, projeto, estado ou `desde`).
    pub fn aplicar(&mut self, id: &str, projeto: &str, ev: Evento, agora: i64) -> bool {
        let antes = self.vista();
        match ev {
            Evento::Encerrou => self.lista.retain(|s| s.id != id),
            Evento::Iniciou => {
                if let Some(s) = self.lista.iter_mut().find(|s| s.id == id) {
                    if !projeto.is_empty() {
                        s.projeto = projeto.to_string();
                    }
                    s.ultimo_evento = agora;
                }
            }
            Evento::Notificacao { espera } => {
                if espera {
                    let existe = self.lista.iter().any(|s| s.id == id);
                    let s = self.achar_ou_criar(id, projeto, agora);
                    // Terminou + notificação = ociosidade/aviso depois do fim: não volta a esperar.
                    if s.base == Estado::Trabalhando || !existe {
                        s.notif = true;
                    }
                    s.ultimo_evento = agora;
                } else if let Some(s) = self.lista.iter_mut().find(|s| s.id == id) {
                    s.ultimo_evento = agora;
                }
            }
            Evento::Prompt => {
                let s = self.achar_ou_criar(id, projeto, agora);
                s.base = Estado::Trabalhando;
                s.notif = false;
                s.ultimo_evento = agora;
            }
            Evento::Parou => {
                let s = self.achar_ou_criar(id, projeto, agora);
                s.base = Estado::Terminou;
                s.notif = false;
                s.pendentes = 0;
                s.ultimo_evento = agora;
            }
            Evento::PedidoNovo => {
                let s = self.achar_ou_criar(id, projeto, agora);
                s.pendentes += 1;
                s.ultimo_evento = agora;
            }
            Evento::PedidoResolvido => {
                if let Some(s) = self.lista.iter_mut().find(|s| s.id == id) {
                    s.pendentes = s.pendentes.saturating_sub(1);
                    if s.pendentes == 0 {
                        s.notif = false;
                    }
                    s.ultimo_evento = agora;
                }
            }
        }
        // `desde` acompanha o estado efetivo (o que a interface vê).
        for s in &mut self.lista {
            if let Some(v) = antes.iter().find(|v| v.0 == s.id) {
                if v.2 != s.estado() {
                    s.desde = agora;
                }
            }
        }
        self.vista() != antes
    }

    /// Instante da próxima poda (sessão `terminou` há 10 min ou silêncio de 8 h).
    pub fn proximo_prazo(&self) -> Option<i64> {
        self.lista.iter().map(prazo).min()
    }

    /// Remove o que venceu em `agora`. Devolve se algo saiu.
    pub fn podar(&mut self, agora: i64) -> bool {
        let n = self.lista.len();
        self.lista.retain(|s| prazo(s) > agora);
        self.lista.len() != n
    }

    pub fn payload(&self) -> Value {
        let sessoes: Vec<Value> = self
            .lista
            .iter()
            .map(|s| json!({ "id": s.id, "projeto": s.projeto, "estado": s.estado().nome(), "desde": s.desde }))
            .collect();
        let mut p = json!({});
        p["sessoes"] = Value::Array(sessoes);
        p
    }
}

fn prazo(s: &Sessao) -> i64 {
    let silencio = s.ultimo_evento + SILENCIO_MAXIMO_MS;
    if s.estado() == Estado::Terminou {
        silencio.min(s.desde + VISIVEL_TERMINOU_MS)
    } else {
        silencio
    }
}

/// `Notification` pede atenção do usuário (e não é só "Claude está esperando você há 60 s")?
/// `tipo` = `notification_type` do hook (pode vir vazio em versões antigas).
pub fn notificacao_e_espera(tipo: &str, mensagem: &str) -> bool {
    match tipo {
        "permission_prompt" | "elicitation_dialog" => true,
        "" => !mensagem.to_lowercase().contains("waiting for your input"),
        _ => false,
    }
}

/// Evento de sessão a partir do `hook_event_name` (e dados da notificação).
pub fn evento_de(nome: &str, tipo_notif: &str, mensagem: &str) -> Option<Evento> {
    match nome {
        "SessionStart" => Some(Evento::Iniciou),
        "UserPromptSubmit" => Some(Evento::Prompt),
        "Stop" => Some(Evento::Parou),
        "SessionEnd" => Some(Evento::Encerrou),
        "Notification" => Some(Evento::Notificacao { espera: notificacao_e_espera(tipo_notif, mensagem) }),
        _ => None,
    }
}

// ---- estado global ----

static SESSOES: Mutex<Option<Sessoes>> = Mutex::new(None);
static EMISSOR: EmissorFixo = EmissorFixo::novo();
static ACORDAR: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

fn com<R>(f: impl FnOnce(&mut Sessoes) -> R) -> R {
    let mut g = SESSOES.lock().unwrap_or_else(PoisonError::into_inner);
    f(g.get_or_insert_with(Sessoes::default))
}

pub fn estado_atual() -> Value {
    com(|s| s.payload())
}

/// Aplica um evento à sessão `id`; emite `claude-sessoes` se algo mudou e acorda a poda.
pub fn aplicar(id: &str, projeto: &str, ev: Evento) {
    let (mudou, payload) = com(|s| {
        let m = s.aplicar(id, projeto, ev, agora_ms());
        (m, m.then(|| s.payload()))
    });
    if let Some(p) = payload {
        EMISSOR.emitir("claude-sessoes", p);
    }
    if mudou || ev == Evento::Iniciou {
        ACORDAR.1.notify_all();
    }
}

/// Sobe o temporizador de poda (dorme até o próximo prazo ou até uma mudança).
pub fn iniciar(emitir: Emissor) {
    EMISSOR.definir(emitir);
    crate::registro::supervisionar("claude-sessoes", temporizador);
}

fn temporizador() {
    loop {
        let (mudou, payload, espera) = com(|s| {
            let agora = agora_ms();
            let m = s.podar(agora);
            let espera = s.proximo_prazo().map(|p| Duration::from_millis((p - agora).max(1) as u64));
            (m, m.then(|| s.payload()), espera)
        });
        if mudou {
            if let Some(p) = payload {
                EMISSOR.emitir("claude-sessoes", p);
            }
        }
        let g = ACORDAR.0.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = ACORDAR.1.wait_timeout(g, espera.map_or(ESPERA_MAXIMA, |e| e.min(ESPERA_MAXIMA)));
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn estado(s: &Sessoes, id: &str) -> Option<&'static str> {
        s.lista.iter().find(|x| x.id == id).map(|x| x.estado().nome())
    }

    #[test]
    fn prompt_cria_trabalhando_e_stop_termina() {
        let mut s = Sessoes::default();
        assert!(s.aplicar("a", "ilha", Evento::Prompt, 100));
        assert_eq!(estado(&s, "a"), Some("trabalhando"));
        assert!(!s.aplicar("a", "ilha", Evento::Prompt, 150), "repetir o mesmo estado não muda nada visível");
        assert!(s.aplicar("a", "ilha", Evento::Parou, 200));
        assert_eq!(estado(&s, "a"), Some("terminou"));
        assert_eq!(s.lista[0].desde, 200);
        // Novo prompt volta a trabalhar e reinicia o relógio.
        assert!(s.aplicar("a", "ilha", Evento::Prompt, 300));
        assert_eq!((estado(&s, "a"), s.lista[0].desde), (Some("trabalhando"), 300));
    }

    #[test]
    fn session_start_nao_cria_mas_atualiza_projeto() {
        let mut s = Sessoes::default();
        assert!(!s.aplicar("a", "ilha", Evento::Iniciou, 1));
        assert!(s.lista.is_empty());
        s.aplicar("a", "velho", Evento::Prompt, 2);
        assert!(s.aplicar("a", "novo", Evento::Iniciou, 3));
        assert_eq!(s.lista[0].projeto, "novo");
        assert_eq!(estado(&s, "a"), Some("trabalhando"));
    }

    #[test]
    fn session_end_remove() {
        let mut s = Sessoes::default();
        s.aplicar("a", "p", Evento::Prompt, 1);
        s.aplicar("b", "q", Evento::Prompt, 1);
        assert!(s.aplicar("a", "p", Evento::Encerrou, 2));
        assert_eq!(estado(&s, "a"), None);
        assert_eq!(estado(&s, "b"), Some("trabalhando"));
        assert!(!s.aplicar("a", "p", Evento::Encerrou, 3));
    }

    #[test]
    fn notificacao_de_espera_so_vale_trabalhando() {
        let mut s = Sessoes::default();
        s.aplicar("a", "p", Evento::Prompt, 1);
        assert!(s.aplicar("a", "p", Evento::Notificacao { espera: true }, 5));
        assert_eq!((estado(&s, "a"), s.lista[0].desde), (Some("esperando"), 5));
        // Ociosidade não muda.
        assert!(!s.aplicar("a", "p", Evento::Notificacao { espera: false }, 6));
        // Stop encerra a espera.
        s.aplicar("a", "p", Evento::Parou, 7);
        assert_eq!(estado(&s, "a"), Some("terminou"));
        // Notificação de espera depois do fim não reabre a espera.
        assert!(!s.aplicar("a", "p", Evento::Notificacao { espera: true }, 8));
        assert_eq!(estado(&s, "a"), Some("terminou"));
    }

    #[test]
    fn pedido_pendente_vira_esperando_e_resolvido_volta() {
        let mut s = Sessoes::default();
        s.aplicar("a", "p", Evento::Prompt, 1);
        assert!(s.aplicar("a", "p", Evento::PedidoNovo, 2));
        assert_eq!(estado(&s, "a"), Some("esperando"));
        s.aplicar("a", "p", Evento::PedidoNovo, 3);
        assert!(!s.aplicar("a", "p", Evento::PedidoResolvido, 4), "ainda há um pendente");
        assert_eq!(estado(&s, "a"), Some("esperando"));
        assert!(s.aplicar("a", "p", Evento::PedidoResolvido, 5));
        assert_eq!((estado(&s, "a"), s.lista[0].desde), (Some("trabalhando"), 5));
        // Resolver sem pendente não quebra.
        assert!(!s.aplicar("a", "p", Evento::PedidoResolvido, 6));
    }

    #[test]
    fn resolver_pedido_limpa_a_notificacao_de_espera() {
        let mut s = Sessoes::default();
        s.aplicar("a", "p", Evento::Prompt, 1);
        s.aplicar("a", "p", Evento::PedidoNovo, 2);
        s.aplicar("a", "p", Evento::Notificacao { espera: true }, 3);
        assert!(s.aplicar("a", "p", Evento::PedidoResolvido, 4));
        assert_eq!(estado(&s, "a"), Some("trabalhando"));
    }

    #[test]
    fn pedido_sem_sessao_cria_esperando() {
        let mut s = Sessoes::default();
        assert!(s.aplicar("x", "proj", Evento::PedidoNovo, 10));
        assert_eq!(estado(&s, "x"), Some("esperando"));
    }

    #[test]
    fn poda_terminou_apos_10_min_e_silencio_apos_8_h() {
        let mut s = Sessoes::default();
        s.aplicar("a", "p", Evento::Prompt, 0);
        s.aplicar("a", "p", Evento::Parou, 1_000);
        s.aplicar("b", "q", Evento::Prompt, 0);
        assert_eq!(s.proximo_prazo(), Some(1_000 + VISIVEL_TERMINOU_MS));
        assert!(!s.podar(1_000 + VISIVEL_TERMINOU_MS - 1));
        assert!(s.podar(1_000 + VISIVEL_TERMINOU_MS));
        assert_eq!(estado(&s, "a"), None);
        assert_eq!(s.proximo_prazo(), Some(SILENCIO_MAXIMO_MS));
        assert!(s.podar(SILENCIO_MAXIMO_MS));
        assert!(s.lista.is_empty());
        assert_eq!(s.proximo_prazo(), None);
    }

    #[test]
    fn limite_de_sessoes_descarta_a_mais_silenciosa() {
        let mut s = Sessoes::default();
        for i in 0..MAX_SESSOES {
            s.aplicar(&format!("s{i}"), "p", Evento::Prompt, i as i64);
        }
        s.aplicar("nova", "p", Evento::Prompt, 1_000);
        assert_eq!(s.lista.len(), MAX_SESSOES);
        assert_eq!(estado(&s, "s0"), None);
        assert_eq!(estado(&s, "nova"), Some("trabalhando"));
    }

    #[test]
    fn classifica_notificacoes_e_eventos() {
        assert!(notificacao_e_espera("permission_prompt", ""));
        assert!(notificacao_e_espera("elicitation_dialog", ""));
        assert!(!notificacao_e_espera("idle_prompt", "Claude is waiting for your input"));
        assert!(!notificacao_e_espera("auth_success", ""));
        assert!(!notificacao_e_espera("", "Claude is waiting for your input"));
        assert!(notificacao_e_espera("", "Claude needs your permission to use Bash"));
        assert_eq!(evento_de("UserPromptSubmit", "", ""), Some(Evento::Prompt));
        assert_eq!(evento_de("Stop", "", ""), Some(Evento::Parou));
        assert_eq!(evento_de("SessionEnd", "", ""), Some(Evento::Encerrou));
        assert_eq!(evento_de("SessionStart", "", ""), Some(Evento::Iniciou));
        assert_eq!(evento_de("Notification", "permission_prompt", ""), Some(Evento::Notificacao { espera: true }));
        assert_eq!(evento_de("PreToolUse", "", ""), None);
    }

    #[test]
    fn payload_tem_o_formato_do_contrato() {
        let mut s = Sessoes::default();
        s.aplicar("a", "ilha", Evento::Prompt, 42);
        assert_eq!(s.payload(), json!({ "sessoes": [{ "id": "a", "projeto": "ilha", "estado": "trabalhando", "desde": 42 }] }));
    }
}
