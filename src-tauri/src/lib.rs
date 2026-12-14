//! Beiral: ilha dinâmica para Windows.
//!
//! Cada módulo de observação expõe `iniciar(Emissor)` (sobe sua thread supervisionada e volta
//! logo) e `estado_atual()`; os públicos podem ser testados isolados pelos `examples/`.
//! Os internos (`win`, `apps`, `sessoes_audio`, `armazem`, `arrasto`, `janela`, `bandeja`, `registro`) são utilitários
//! ou dependem do Tauri.

// Primeiro e separado dos demais: as macros de log (erro!, aviso!, info!, debug!) valem nos módulos abaixo.
#[macro_use]
mod registro;

mod apps;
mod armazem;
mod arrasto;
mod atualizacao;
mod bandeja;
mod capturas;
mod config;
mod janela;
mod sessoes_audio;
mod sessoes_claude;
mod win;

pub mod agenda;
pub mod audio;
pub mod avisos;
pub mod bateria;
pub mod brilho;
pub mod claude;
pub mod dispositivos_audio;
pub mod midia;
pub mod notas;
pub mod perifericos;
pub mod prateleira;
pub mod privacidade;
pub mod tipos;
pub mod volume_app;

pub use atualizacao::consultar_versao;
pub use tipos::Emissor;

use std::sync::Arc;
use tauri::{Emitter, Manager};

// Comandos que esperam o player ou varrem sessões de áudio rodam fora da thread principal
// (`async`), para não travar o laço de eventos da janela.

#[tauri::command(async)]
fn midia_tocar_pausar() -> Result<(), String> {
    midia::tocar_pausar()
}

#[tauri::command(async)]
fn midia_proxima() -> Result<(), String> {
    midia::proxima()
}

#[tauri::command(async)]
fn midia_anterior() -> Result<(), String> {
    midia::anterior()
}

#[tauri::command(async)]
fn midia_buscar(posicao_ms: f64) -> Result<(), String> {
    midia::buscar(posicao_ms)
}

#[tauri::command(async)]
fn midia_abrir_player() -> Result<(), String> {
    midia::abrir_player()
}

// Síncronos de propósito: o slider manda vários seguidos e a ordem precisa ser mantida.
#[tauri::command]
fn volume_definir(nivel: f64) -> Result<(), String> {
    audio::definir_nivel(nivel)
}

#[tauri::command]
fn volume_alternar_mudo() -> Result<(), String> {
    audio::alternar_mudo()
}

#[tauri::command(async)]
fn app_volume_definir(nivel: f64) -> Result<(), String> {
    volume_app::definir_nivel(nivel)
}

#[tauri::command(async)]
fn app_volume_alternar_mudo() -> Result<(), String> {
    volume_app::alternar_mudo()
}

// ---- prateleira de arquivos ----

#[tauri::command(async)]
fn prateleira_remover(id: String) {
    prateleira::remover(&id);
}

#[tauri::command(async)]
fn prateleira_limpar() {
    prateleira::limpar();
}

#[tauri::command(async)]
fn prateleira_abrir(id: String) -> Result<(), String> {
    prateleira::abrir(&id)
}

#[tauri::command(async)]
fn prateleira_mostrar(id: String) -> Result<(), String> {
    prateleira::mostrar(&id)
}

#[tauri::command(async)]
fn prateleira_conferir() {
    prateleira::conferir();
}

/// Arrastar PARA FORA: o DoDragDrop nativo roda na thread principal; o comando volta logo.
#[tauri::command(async)]
fn prateleira_arrastar(janela: tauri::WebviewWindow, ids: Vec<String>) -> Result<(), String> {
    prateleira::arrastar(&janela, &ids)
}

// ---- notas e tarefas ----

#[tauri::command(async)]
fn notas_ler() -> notas::Notas {
    notas::ler()
}

#[tauri::command(async)]
fn notas_salvar(dados: notas::Notas) -> Result<(), String> {
    notas::salvar(&dados)
}

// ---- modo teclado ----

/// Chamado pela UI só depois de um clique num campo de texto (ativo) e quando o campo perde o foco
/// ou sai da ilha (inativo). Chamadas repetidas são inofensivas.
#[tauri::command(async)]
fn janela_teclado(ativo: bool) -> Result<(), String> {
    janela::definir_teclado(ativo)
}

// ---- memória do WebView2 ----

/// Chamado pela UI ao fechar (baixa) e ao abrir (normal) a ilha: meta de uso de memória do
/// WebView2 (`ICoreWebView2_19::MemoryUsageTargetLevel`). Síncrono de propósito: chamadas
/// seguidas (fechar e abrir rápido) são aplicadas na ordem. Repetições são ignoradas.
#[tauri::command]
fn janela_memoria(baixa: bool) -> Result<(), String> {
    janela::definir_memoria(baixa)
}

// ---- Claude Code ----

#[tauri::command]
fn claude_responder(id: serde_json::Value, decisao: String) -> Result<(), String> {
    claude::claude_responder(&id, &decisao)
}

// ---- dispositivos de áudio ----

/// Troca a saída padrão do Windows (console, multimídia e comunicações).
#[tauri::command(async)]
fn audio_definir_saida(id: String) -> Result<(), String> {
    dispositivos_audio::definir_saida(&id)
}

/// Liga/desliga o mudo do microfone padrão do sistema.
#[tauri::command(async)]
fn microfone_alternar_mudo() -> Result<(), String> {
    dispositivos_audio::microfone_alternar_mudo()
}

// ---- agenda ----

#[tauri::command(async)]
fn agenda_colar_link() -> Result<(), String> {
    agenda::colar_link()
}

#[tauri::command(async)]
fn agenda_atualizar() -> Result<(), String> {
    agenda::atualizar()
}

#[tauri::command(async)]
fn agenda_abrir_link(id: String) -> Result<(), String> {
    agenda::abrir_link(&id)
}

#[tauri::command(async)]
fn agenda_desconectar() -> Result<(), String> {
    agenda::desconectar()
}

// ---- configurações e versão nova ----

#[tauri::command(async)]
fn config_definir(chave: String, valor: serde_json::Value) -> Result<(), String> {
    config::definir(&chave, &valor)
}

#[tauri::command(async)]
fn atualizacao_abrir() -> Result<(), String> {
    atualizacao::abrir_pagina()
}

/// Log vindo da interface: nível erro|aviso|info; origem vira `ui.<origem>`; limitado e truncado.
#[tauri::command]
fn registrar_log(nivel: String, origem: String, mensagem: String) -> Result<(), String> {
    registro::registrar_da_ui(&nivel, &origem, mensagem)
}

/// Área (px lógicos relativos à janela) onde a janela recebe o mouse.
#[tauri::command]
fn definir_area_interativa(x: f64, y: f64, largura: f64, altura: f64) {
    janela::definir_area(x, y, largura, altura);
}

#[tauri::command]
fn estado_inicial() -> serde_json::Value {
    serde_json::json!({
        "config": config::estado_atual(),
        "midia": midia::estado_atual(),
        "volume": audio::estado_atual(),
        "privacidade": privacidade::estado_atual(),
        "bateria": bateria::estado_atual(),
        "monitor": janela::monitor_atual(),
        "telaCheia": janela::tela_cheia_atual(),
        "avisos": avisos::estado_atual(),
        "volumeApp": volume_app::estado_atual(),
        "prateleira": prateleira::estado_atual(),
        "claude": claude::estado_atual(),
        "claudeSessoes": sessoes_claude::estado_atual(),
        "audioDispositivos": dispositivos_audio::estado_atual(),
        "perifericos": perifericos::estado_atual(),
        "agenda": agenda::estado_atual(),
    })
}

/// Resposta do protocolo `beiral`: capa do álbum (http://beiral.localhost/capa/<id>) ou miniatura da
/// prateleira (http://beiral.localhost/miniatura/<id>), sem base64 no IPC.
fn resposta_protocolo(caminho: &str) -> tauri::http::Response<Vec<u8>> {
    let (status, tipo, corpo, cache) = if caminho.starts_with("/miniatura/") {
        let (s, t, c) = prateleira::servir_miniatura(caminho);
        (s, t, c, if s == 200 { "no-cache" } else { "no-store" })
    } else {
        let (s, t, c) = midia::servir_capa(caminho);
        (s, t, c, if s == 200 { "max-age=31536000, immutable" } else { "no-store" })
    };
    tauri::http::Response::builder()
        .status(status)
        .header("Content-Type", tipo)
        .header("Access-Control-Allow-Origin", "*")
        .header("Cache-Control", cache)
        .body(corpo)
        .unwrap_or_default()
}

pub fn run() {
    registro::iniciar();
    if !bandeja::instancia_unica() {
        info!("app", "outra instância já está aberta; esta vai sair");
        registro::encerrar();
        return;
    }
    config::carregar();
    let app = tauri::Builder::default()
        .register_asynchronous_uri_scheme_protocol("beiral", |_ctx, pedido, resposta| {
            resposta.respond(resposta_protocolo(pedido.uri().path()));
        })
        .invoke_handler(tauri::generate_handler![
            midia_tocar_pausar,
            midia_proxima,
            midia_anterior,
            midia_buscar,
            midia_abrir_player,
            definir_area_interativa,
            estado_inicial,
            volume_definir,
            volume_alternar_mudo,
            app_volume_definir,
            app_volume_alternar_mudo,
            registrar_log,
            prateleira_remover,
            prateleira_limpar,
            prateleira_abrir,
            prateleira_mostrar,
            prateleira_conferir,
            prateleira_arrastar,
            notas_ler,
            notas_salvar,
            janela_teclado,
            janela_memoria,
            claude_responder,
            audio_definir_saida,
            microfone_alternar_mudo,
            agenda_colar_link,
            agenda_atualizar,
            agenda_abrir_link,
            agenda_desconectar,
            config_definir,
            atualizacao_abrir
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            let emissor: Emissor = Arc::new(move |nome, payload| {
                if let Err(e) = handle.emit(nome, payload) {
                    aviso!("app", "falha ao emitir o evento '{nome}': {e}");
                }
            });
            config::iniciar(emissor.clone());
            match app.get_webview_window("ilha") {
                Some(w) => {
                    w.on_window_event(|e| {
                        if let tauri::WindowEvent::DragDrop(d) = e {
                            prateleira::ao_arrasto(d);
                        }
                    });
                    janela::iniciar(w, emissor.clone());
                }
                None => erro!("app", "janela 'ilha' não encontrada no tauri.conf.json"),
            }
            midia::iniciar(emissor.clone());
            audio::iniciar(emissor.clone());
            volume_app::iniciar(emissor.clone());
            brilho::iniciar(emissor.clone());
            avisos::iniciar(emissor.clone());
            privacidade::iniciar(emissor.clone());
            prateleira::iniciar(emissor.clone());
            capturas::iniciar();
            claude::iniciar(emissor.clone());
            agenda::iniciar(emissor.clone());
            dispositivos_audio::iniciar(emissor.clone());
            perifericos::iniciar(emissor.clone());
            let emissor_bandeja = emissor.clone();
            bateria::iniciar(emissor);
            atualizacao::iniciar();
            if let Err(e) = bandeja::criar(app, emissor_bandeja) {
                erro!("bandeja", "não foi possível criar o ícone da bandeja: {e}");
            }
            Ok(())
        })
        .build(tauri::generate_context!());
    match app {
        // Exit chega no "Sair" da bandeja e em qualquer outro fim pelo laço de eventos.
        Ok(app) => app.run(|_, evento| {
            if let tauri::RunEvent::Exit = evento {
                registro::encerrar();
            }
        }),
        Err(e) => erro!("app", "falha ao iniciar o Tauri: {e}"),
    }
    registro::encerrar();
}
