//! Aviso de versão nova: uma vez por dia consulta a última versão publicada no GitHub. Só avisa;
//! quem baixa e instala é o usuário. Nenhum dado é enviado além do pedido em si (agente "Beiral/x.y.z").

use crate::config::{self, Opcao};
use crate::registro::hr;
use crate::tipos::Guardado;
use crate::win::com_mta;
use serde_json::Value;
use std::time::Duration;
use windows::core::HSTRING;
use windows::Foundation::Uri;
use windows::Web::Http::HttpClient;

const REPOSITORIO: &str = "JoaoPedroGambirasiodaRosa/beiral";
const PAGINA: &str = "https://github.com/JoaoPedroGambirasiodaRosa/beiral/releases/latest";
const PRIMEIRA: Duration = Duration::from_secs(45);
const INTERVALO: Duration = Duration::from_secs(24 * 3600);
/// Depois de uma falha (PC recém-ligado e ainda sem rede, por exemplo).
const NOVA_TENTATIVA: Duration = Duration::from_secs(3600);

/// Versão publicada mais nova que a atual, se houver.
static NOVA: Guardado<String> = Guardado::novo();

pub(crate) fn versao_nova() -> Option<String> {
    NOVA.ler()
}

/// "v1.2.3" ou "1.2.3" -> (1, 2, 3); qualquer outra forma (ex. pré-lançamento) é ignorada.
fn ler_versao(s: &str) -> Option<(u32, u32, u32)> {
    let mut p = s.trim().trim_start_matches('v').split('.').map(|n| n.parse::<u32>().ok());
    let v = (p.next()??, p.next()??, p.next()??);
    p.next().is_none().then_some(v)
}

fn mais_nova(publicada: &str, atual: &str) -> bool {
    matches!((ler_versao(publicada), ler_versao(atual)), (Some(p), Some(a)) if p > a)
}

/// JSON da última versão publicada de `repositorio` ("dono/nome").
fn baixar(repositorio: &str) -> windows::core::Result<String> {
    com_mta();
    let cliente = HttpClient::new()?;
    // A API do GitHub recusa pedidos sem agente.
    let agente = HSTRING::from(concat!("Beiral/", env!("CARGO_PKG_VERSION")));
    cliente.DefaultRequestHeaders()?.UserAgent()?.TryParseAdd(&agente)?;
    let texto = cliente.GetStringAsync(&Uri::CreateUri(&HSTRING::from(format!("https://api.github.com/repos/{repositorio}/releases/latest")))?)?.join()?;
    Ok(texto.to_string())
}

/// Devolve `false` se a consulta falhou.
fn procurar() -> bool {
    if !config::ligada(Opcao::Atualizacoes) {
        return true;
    }
    let json = match baixar(REPOSITORIO) {
        Ok(t) => t,
        Err(e) => {
            info!("atualizacao", "não foi possível consultar a última versão: {}", hr(&e));
            return false;
        }
    };
    let Ok(v) = serde_json::from_str::<Value>(&json) else { return false };
    let tag = v["tag_name"].as_str().unwrap_or("").trim_start_matches('v');
    if mais_nova(tag, env!("CARGO_PKG_VERSION")) && NOVA.ler().as_deref() != Some(tag) {
        info!("atualizacao", "versão nova disponível: {tag}");
        NOVA.guardar(tag.to_string());
        config::emitir();
    }
    true
}

/// Tag da última versão publicada (para `examples/teste_atualizacao.rs`).
pub fn consultar_versao(repositorio: &str) -> Result<String, String> {
    let json = baixar(repositorio).map_err(|e| hr(&e))?;
    let v: Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    Ok(v["tag_name"].as_str().unwrap_or("").to_string())
}

/// Consulta fora da thread de quem chama (o usuário acabou de ligar a opção).
pub(crate) fn procurar_em_segundo_plano() {
    let _ = std::thread::Builder::new().name("beiral-atualizacao-agora".into()).spawn(procurar);
}

/// Comando `atualizacao_abrir`: abre a página de download no navegador.
pub(crate) fn abrir_pagina() -> Result<(), String> {
    crate::armazem::abrir_com_shell(PAGINA)
}

pub(crate) fn iniciar() {
    crate::registro::supervisionar("beiral-atualizacao", || {
        std::thread::sleep(PRIMEIRA);
        loop {
            std::thread::sleep(if procurar() { INTERVALO } else { NOVA_TENTATIVA });
        }
    });
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn compara_versoes_por_numero() {
        assert!(mais_nova("v1.10.0", "1.9.9"));
        assert!(mais_nova("2.0.0", "1.99.99"));
        assert!(!mais_nova("1.0.0", "1.0.0"));
        assert!(!mais_nova("0.9.0", "1.0.0"));
    }

    #[test]
    fn ignora_tag_fora_do_padrao() {
        for t in ["", "v1", "1.2", "1.2.3.4", "1.2.3-beta", "ultima"] {
            assert_eq!(ler_versao(t), None, "{t:?}");
        }
    }
}
