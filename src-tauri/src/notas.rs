//! Notas e tarefas: `notas_ler()` e `notas_salvar(dados)` sobre `%LOCALAPPDATA%\<identificador>\notas.json`
//! (escrita atômica). Nada do conteúdo vai ao log.

use crate::armazem;
use serde::{Deserialize, Serialize};

const ARQUIVO: &str = "notas.json";
/// Tamanho máximo do JSON salvo.
const LIMITE_BYTES: usize = 200 * 1024;
const MAX_TAREFAS: usize = 500;
const MAX_TEXTO_TAREFA: usize = 1000;
const MAX_ID: usize = 64;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Tarefa {
    pub id: String,
    pub texto: String,
    pub feita: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Notas {
    #[serde(default)]
    pub texto: String,
    #[serde(default)]
    pub tarefas: Vec<Tarefa>,
}

/// Confere formato e limites; devolve o JSON a gravar.
pub fn validar(n: &Notas) -> Result<String, String> {
    if n.tarefas.len() > MAX_TAREFAS {
        return Err(format!("tarefas demais (máximo {MAX_TAREFAS})"));
    }
    for (i, t) in n.tarefas.iter().enumerate() {
        if t.id.is_empty() || t.id.chars().count() > MAX_ID {
            return Err("identificador de tarefa inválido".into());
        }
        if t.texto.chars().count() > MAX_TEXTO_TAREFA {
            return Err(format!("tarefa grande demais (máximo {MAX_TEXTO_TAREFA} caracteres)"));
        }
        if n.tarefas[..i].iter().any(|o| o.id == t.id) {
            return Err("identificador de tarefa repetido".into());
        }
    }
    let json = serde_json::to_string(n).map_err(|e| format!("notas inválidas: {e}"))?;
    if json.len() > LIMITE_BYTES {
        return Err("notas grandes demais (máximo 200 KB)".into());
    }
    Ok(json)
}

/// Notas gravadas (vazias se o arquivo não existe ou está ilegível).
pub fn ler() -> Notas {
    armazem::ler_texto(ARQUIVO)
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn salvar(n: &Notas) -> Result<(), String> {
    let json = validar(n)?;
    armazem::escrever_atomico(ARQUIVO, json.as_bytes())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn tarefa(id: &str, texto: &str) -> Tarefa {
        Tarefa { id: id.into(), texto: texto.into(), feita: false }
    }

    #[test]
    fn aceita_notas_validas() {
        let n = Notas { texto: "olá".into(), tarefas: vec![tarefa("a", "x"), tarefa("b", "y")] };
        let json = validar(&n).expect("válida");
        assert_eq!(serde_json::from_str::<Notas>(&json).ok(), Some(n));
    }

    #[test]
    fn rejeita_limites() {
        let grande = Notas { texto: "a".repeat(LIMITE_BYTES + 1), tarefas: vec![] };
        assert!(validar(&grande).is_err());
        assert!(validar(&Notas { texto: String::new(), tarefas: vec![tarefa("", "x")] }).is_err());
        assert!(validar(&Notas { texto: String::new(), tarefas: vec![tarefa("a", "x"), tarefa("a", "y")] }).is_err());
        let longa = tarefa("a", &"z".repeat(MAX_TEXTO_TAREFA + 1));
        assert!(validar(&Notas { texto: String::new(), tarefas: vec![longa] }).is_err());
        let muitas: Vec<Tarefa> = (0..=MAX_TAREFAS).map(|i| tarefa(&i.to_string(), "t")).collect();
        assert!(validar(&Notas { texto: String::new(), tarefas: muitas }).is_err());
    }

    #[test]
    fn campos_ausentes_viram_vazios() {
        let n: Notas = serde_json::from_str("{}").expect("vazio");
        assert_eq!(n, Notas::default());
    }
}
