//! Configurações do usuário (`config.json` na pasta de dados) e idioma da interface.
//!
//! Cada opção é um interruptor com valor padrão; chaves desconhecidas do arquivo são preservadas
//! (o link da agenda mora no mesmo arquivo e nunca entra no payload nem no log).

use crate::armazem;
use crate::tipos::{Emissor, EmissorFixo};
use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use windows::Win32::Globalization::GetUserDefaultUILanguage;

const ARQUIVO: &str = "config.json";
const CHAVE_IDIOMA: &str = "idioma";
const CHAVE_INICIAR: &str = "iniciarComWindows";

/// Opções de ligar/desligar. A ordem é a de `OPCOES`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Opcao {
    /// Prints entram sozinhos na bandeja.
    Capturas,
    /// Downloads entram sozinhos na bandeja.
    Downloads,
    /// Pedidos e sessões do Claude Code (pipe local).
    Claude,
    /// Conexão e bateria de periféricos Bluetooth.
    Perifericos,
    /// Pílulas de Caps Lock, rede e modo avião.
    Avisos,
    Notas,
    Agenda,
    /// Consulta diária ao GitHub por uma versão nova.
    Atualizacoes,
}

const OPCOES: [(Opcao, &str); 8] = [
    (Opcao::Capturas, "capturas"),
    (Opcao::Downloads, "downloads"),
    (Opcao::Claude, "claude"),
    (Opcao::Perifericos, "perifericos"),
    (Opcao::Avisos, "avisos"),
    (Opcao::Notas, "notas"),
    (Opcao::Agenda, "agenda"),
    (Opcao::Atualizacoes, "atualizacoes"),
];

/// Interruptores em memória (todos ligados por padrão), na ordem de `OPCOES`.
static LIGADAS: [AtomicBool; OPCOES.len()] = [const { AtomicBool::new(true) }; OPCOES.len()];
/// "auto", "pt" ou "en".
static IDIOMA: Mutex<&'static str> = Mutex::new("auto");
static INGLES: AtomicBool = AtomicBool::new(false);
static EMISSOR: EmissorFixo = EmissorFixo::novo();
/// Serializa ler-alterar-gravar do arquivo.
static ARQUIVO_EM_USO: Mutex<()> = Mutex::new(());

pub(crate) fn ligada(o: Opcao) -> bool {
    OPCOES.iter().position(|(x, _)| *x == o).is_none_or(|i| LIGADAS[i].load(Ordering::Relaxed))
}

/// Texto visível ao usuário no idioma atual.
pub(crate) fn tr(pt: &'static str, en: &'static str) -> &'static str {
    if INGLES.load(Ordering::Relaxed) { en } else { pt }
}

// ---- arquivo ----

pub(crate) fn ler() -> Map<String, Value> {
    armazem::ler_texto(ARQUIVO)
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| if let Value::Object(m) = v { Some(m) } else { None })
        .unwrap_or_default()
}

/// Grava uma chave (ou a remove, com `None`) sem mexer nas outras.
pub(crate) fn gravar(chave: &str, valor: Option<Value>) -> Result<(), String> {
    let _serie = ARQUIVO_EM_USO.lock().unwrap_or_else(PoisonError::into_inner);
    let mut c = ler();
    match valor {
        Some(v) => c.insert(chave.into(), v),
        None => c.remove(chave),
    };
    let json = serde_json::to_string_pretty(&Value::Object(c)).map_err(|e| e.to_string())?;
    armazem::escrever_atomico(ARQUIVO, json.as_bytes())
}

// ---- idioma ----

fn idioma_valido(s: &str) -> Option<&'static str> {
    ["auto", "pt", "en"].into_iter().find(|i| *i == s)
}

/// O idioma de exibição do Windows é português? (idioma primário 0x16 do LANGID)
fn windows_em_portugues() -> bool {
    // SAFETY: consulta sem parâmetros.
    (unsafe { GetUserDefaultUILanguage() } & 0x3ff) == 0x16
}

fn usar_idioma(i: &'static str) {
    *IDIOMA.lock().unwrap_or_else(PoisonError::into_inner) = i;
    let ingles = match i {
        "pt" => false,
        "en" => true,
        _ => !windows_em_portugues(),
    };
    INGLES.store(ingles, Ordering::Relaxed);
}

// ---- estado e comandos ----

/// Payload do evento `config` e de `estado_inicial.config`.
pub(crate) fn estado_atual() -> Value {
    let mut p = json!({
        "idioma": *IDIOMA.lock().unwrap_or_else(PoisonError::into_inner),
        "idiomaEfetivo": tr("pt", "en"),
        "iniciarComWindows": crate::bandeja::iniciar_com_windows_ativo(),
        "versao": env!("CARGO_PKG_VERSION"),
        "versaoNova": crate::atualizacao::versao_nova(),
    });
    for (i, (_, nome)) in OPCOES.iter().enumerate() {
        p[*nome] = Value::Bool(LIGADAS[i].load(Ordering::Relaxed));
    }
    p
}

pub(crate) fn emitir() {
    EMISSOR.emitir("config", estado_atual());
}

/// Comando `config_definir(chave, valor)`.
pub(crate) fn definir(chave: &str, valor: &Value) -> Result<(), String> {
    if chave == CHAVE_IDIOMA {
        let i = valor.as_str().and_then(idioma_valido).ok_or("idioma inválido")?;
        gravar(CHAVE_IDIOMA, Some(json!(i)))?;
        usar_idioma(i);
        crate::bandeja::atualizar_menu();
        emitir();
        return Ok(());
    }
    let ligar = valor.as_bool().ok_or("valor inválido")?;
    if chave == CHAVE_INICIAR {
        crate::bandeja::definir_iniciar_com_windows(ligar);
        crate::bandeja::atualizar_menu();
        emitir();
        return Ok(());
    }
    let i = OPCOES.iter().position(|(_, n)| *n == chave).ok_or("opção desconhecida")?;
    gravar(chave, Some(Value::Bool(ligar)))?;
    LIGADAS[i].store(ligar, Ordering::Relaxed);
    info!("config", "{chave}: {}", if ligar { "ligado" } else { "desligado" });
    match OPCOES[i].0 {
        Opcao::Claude if !ligar => crate::claude::liberar_todos(),
        Opcao::Agenda if ligar => crate::agenda::atualizar_em_segundo_plano(),
        Opcao::Atualizacoes if ligar => crate::atualizacao::procurar_em_segundo_plano(),
        _ => {}
    }
    emitir();
    Ok(())
}

/// Carrega o arquivo. Chamado antes de tudo que consulta opções ou textos.
pub(crate) fn carregar() {
    let c = ler();
    for (i, (_, nome)) in OPCOES.iter().enumerate() {
        if let Some(v) = c.get(*nome).and_then(Value::as_bool) {
            LIGADAS[i].store(v, Ordering::Relaxed);
        }
    }
    usar_idioma(c.get(CHAVE_IDIOMA).and_then(Value::as_str).and_then(idioma_valido).unwrap_or("auto"));
}

pub(crate) fn iniciar(emitir: Emissor) {
    EMISSOR.definir(emitir);
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn opcoes_sem_nome_repetido_e_ligadas_por_padrao() {
        for (i, (o, nome)) in OPCOES.iter().enumerate() {
            assert!(ligada(*o), "{nome}");
            assert!(OPCOES[i + 1..].iter().all(|(_, n)| n != nome));
            assert!(*nome != CHAVE_IDIOMA && *nome != CHAVE_INICIAR);
        }
    }

    #[test]
    fn valores_invalidos_sao_recusados_sem_gravar() {
        assert!(definir("idioma", &json!("xx")).is_err());
        assert!(definir("idioma", &json!(true)).is_err());
        assert!(definir("capturas", &json!("sim")).is_err());
        assert!(definir("agendaIcs", &json!(true)).is_err(), "o link da agenda não passa por aqui");
    }

    #[test]
    fn idiomas_aceitos() {
        assert_eq!(idioma_valido("en"), Some("en"));
        assert_eq!(idioma_valido("EN"), None);
    }
}
