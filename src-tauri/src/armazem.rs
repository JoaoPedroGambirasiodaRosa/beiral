//! Arquivos de dados do Beiral em `%LOCALAPPDATA%\<identificador>` (prateleira, notas, config) e utilitários
//! pequenos compartilhados pelos módulos novos: escrita atômica, hash estável e "abrir com o shell".
//! Nunca registra conteúdo no log.

use std::path::{Path, PathBuf};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// O `identifier` do tauri.conf.json: a mesma pasta do WebView2, que o desinstalador sabe apagar.
const IDENTIFICADOR: &str = "io.github.joaopedrogambirasiodarosa.beiral";

/// Pasta de dados: `%LOCALAPPDATA%\<identificador>`.
pub(crate) fn pasta_dados() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(IDENTIFICADOR))
}

/// Lê o arquivo de dados `nome` como texto; `None` se não existe ou não dá para ler.
pub(crate) fn ler_texto(nome: &str) -> Option<String> {
    std::fs::read_to_string(pasta_dados()?.join(nome)).ok()
}

/// Grava `bytes` em `dir/nome` de forma atômica: temporário na mesma pasta + rename.
pub(crate) fn escrever_atomico_em(dir: &Path, nome: &str, bytes: &[u8]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("não foi possível criar a pasta de dados: {e}"))?;
    let tmp = dir.join(format!("{nome}.tmp"));
    std::fs::write(&tmp, bytes).map_err(|e| format!("não foi possível gravar {nome}: {e}"))?;
    std::fs::rename(&tmp, dir.join(nome)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("não foi possível substituir {nome}: {e}")
    })
}

/// Grava o arquivo de dados `nome` em `%LOCALAPPDATA%\<identificador>` de forma atômica.
pub(crate) fn escrever_atomico(nome: &str, bytes: &[u8]) -> Result<(), String> {
    let dir = pasta_dados().ok_or("LOCALAPPDATA não definida")?;
    escrever_atomico_em(&dir, nome, bytes)
}

/// Hash FNV-1a de 64 bits (estável entre execuções, ao contrário do hasher padrão), em hex.
pub(crate) fn hash_estavel(texto: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in texto.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Abre um caminho ou URL com o programa padrão (ShellExecute "open").
pub(crate) fn abrir_com_shell(alvo: &str) -> Result<(), String> {
    let alvo = HSTRING::from(alvo);
    // SAFETY: `alvo` vive durante a chamada; os demais parâmetros são nulos ou literais.
    let r = unsafe { ShellExecuteW(None, w!("open"), &alvo, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    // Valores <= 32 indicam erro (contrato do ShellExecute).
    if r.0 as usize > 32 {
        Ok(())
    } else {
        Err("o Windows não conseguiu abrir o item".into())
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn identificador_igual_ao_do_tauri() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).expect("json");
        assert_eq!(conf["identifier"], IDENTIFICADOR);
    }

    #[test]
    fn hash_e_estavel() {
        assert_eq!(hash_estavel("a"), hash_estavel("a"));
        assert_ne!(hash_estavel("a"), hash_estavel("b"));
        assert_eq!(hash_estavel("").len(), 16);
    }

    #[test]
    fn escrita_atomica_substitui() {
        let dir = std::env::temp_dir().join(format!("beiral-teste-armazem-{}", std::process::id()));
        escrever_atomico_em(&dir, "x.json", b"um").expect("grava");
        escrever_atomico_em(&dir, "x.json", b"dois").expect("regrava");
        assert_eq!(std::fs::read_to_string(dir.join("x.json")).ok().as_deref(), Some("dois"));
        assert!(!dir.join("x.json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
