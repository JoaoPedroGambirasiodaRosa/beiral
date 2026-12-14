//! Volume do app que está tocando mídia (sessões de áudio de SAÍDA, `ISimpleAudioVolume`).
//!
//! O app vem do midia.rs (`definir_app`). As sessões casam por `sessoes_audio::sessao_casa_app`
//! (exe do processo dono -> `nome_app`), em todos os endpoints de render ativos. Tudo por evento
//! (`sessoes_audio::Observador`). Evento `volume-app`: `{ disponivel, app, nivel, mudo }`, só
//! quando muda.

use crate::registro::hr;
use crate::sessoes_audio::{enumerador, para_cada_sessao, sessao_casa_app, EventoSessoes, Observador};
use crate::tipos::{Emissor, Guardado};
use crate::win::{com_mta, Enviavel};
use serde_json::{json, Value};
use std::ops::ControlFlow;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Once};
use std::time::Duration;
use windows::core::{Interface, BOOL};
use windows::Win32::Media::Audio::{eRender, AudioSessionStateActive, IAudioSessionControl, ISimpleAudioVolume};

/// App atual (nome amigável); vazio = sem mídia.
static APP: Guardado<String> = Guardado::novo();
static ULTIMO: Guardado<Value> = Guardado::novo();
static CANAL: Guardado<Sender<Msg>> = Guardado::novo();

enum Msg {
    App,
    Sessoes(EventoSessoes),
}

fn app_atual() -> String {
    APP.ler().unwrap_or_default()
}

fn estado_vazio() -> Value {
    json!({ "disponivel": false, "app": "", "nivel": 0, "mudo": false })
}

/// Último estado emitido (ou vazio se a thread ainda não rodou).
pub fn estado_atual() -> Value {
    ULTIMO.ler().unwrap_or_else(estado_vazio)
}

/// Gancho do midia.rs: informa o app que está tocando ("" quando não há mídia).
pub fn definir_app(app: &str) {
    let mudou = APP.com(|g| {
        if g.as_deref().unwrap_or("") == app {
            return false;
        }
        *g = Some(app.to_string());
        true
    });
    if mudou {
        CANAL.com(|tx| {
            if let Some(tx) = tx {
                let _ = tx.send(Msg::App);
            }
        });
    }
}

// ---- leitura e escrita ----

/// A sessão é do app e tem volume próprio?
fn sessao_do_app(c: &IAudioSessionControl, app: &str) -> bool {
    sessao_casa_app(c, app) && c.cast::<ISimpleAudioVolume>().is_ok()
}

/// Volumes das sessões de saída do app em todos os endpoints de render ativos (varredura na hora).
fn volumes_do_app(app: &str) -> Vec<(IAudioSessionControl, ISimpleAudioVolume)> {
    let mut v = Vec::new();
    let Ok(e) = enumerador() else { return v };
    let _ = para_cada_sessao(&e, eRender, |c| {
        if sessao_casa_app(c, app) {
            if let Ok(s) = c.cast::<ISimpleAudioVolume>() {
                v.push((c.clone(), s));
            }
        }
        ControlFlow::Continue(())
    });
    v
}

/// Lê (ativa, volume, mudo) de uma sessão.
fn ler_sessao(c: &IAudioSessionControl, s: &ISimpleAudioVolume) -> (bool, f32, bool) {
    // SAFETY: consultas simples a interfaces COM válidas.
    unsafe {
        (
            c.GetState().is_ok_and(|st| st == AudioSessionStateActive),
            s.GetMasterVolume().unwrap_or(0.0),
            s.GetMute().is_ok_and(BOOL::as_bool),
        )
    }
}

/// Nível/mudo que representa o app: a primeira sessão ativa de maior volume (ou, sem ativas, a
/// de maior volume).
fn resumir(leituras: impl IntoIterator<Item = (bool, f32, bool)>) -> Option<(f32, bool)> {
    let mut melhor: Option<(bool, f32, bool)> = None;
    for (ativa, vol, mudo) in leituras {
        let melhor_que = match melhor {
            None => true,
            Some((a, v, _)) => (ativa && !a) || (ativa == a && vol > v),
        };
        if melhor_que {
            melhor = Some((ativa, vol, mudo));
        }
    }
    melhor.map(|(_, v, m)| (v, m))
}

fn montar_estado(app: &str, resumo: Option<(f32, bool)>) -> Value {
    match resumo {
        Some((v, mudo)) if !app.is_empty() => json!({
            "disponivel": true, "app": app, "nivel": (v.clamp(0.0, 1.0) * 100.0).round() as u32, "mudo": mudo
        }),
        _ => json!({ "disponivel": false, "app": app, "nivel": 0, "mudo": false }),
    }
}

/// Aplica o nível (0..100) em todas as sessões do app; nível > 0 tira o mudo.
pub fn definir_nivel(nivel: f64) -> Result<(), String> {
    if !nivel.is_finite() {
        return Err("nível inválido".into());
    }
    com_mta();
    let sessoes = volumes_do_app(&app_atual());
    if sessoes.is_empty() {
        return Err("sem sessão de áudio do app".into());
    }
    let n = (nivel.clamp(0.0, 100.0) / 100.0) as f32;
    for (_, s) in &sessoes {
        // SAFETY: contexto de evento nulo é permitido; `s` é uma interface válida.
        unsafe {
            let _ = s.SetMasterVolume(n, std::ptr::null());
            if n > 0.0 {
                let _ = s.SetMute(false, std::ptr::null());
            }
        }
    }
    Ok(())
}

/// Inverte o mudo (pelo estado resumido) em todas as sessões do app.
pub fn alternar_mudo() -> Result<(), String> {
    com_mta();
    let sessoes = volumes_do_app(&app_atual());
    let Some((_, mudo)) = resumir(sessoes.iter().map(|(c, s)| ler_sessao(c, s))) else {
        return Err("sem sessão de áudio do app".into());
    };
    for (_, s) in &sessoes {
        // SAFETY: contexto de evento nulo é permitido; `s` é uma interface válida.
        let _ = unsafe { s.SetMute(!mudo, std::ptr::null()) };
    }
    Ok(())
}

// ---- thread por eventos ----

/// Reassina as sessões do app (sem app, nenhuma sessão nem endpoint fica assinado).
fn reconfigurar(obs: &mut Observador, app: &str) {
    if app.is_empty() {
        obs.limpar();
    } else {
        obs.reconfigurar(|c| sessao_do_app(c, app));
    }
}

fn estado(obs: &Observador, app: &str) -> Value {
    let leituras = obs.sessoes().filter_map(|c| c.cast::<ISimpleAudioVolume>().ok().map(|s| ler_sessao(c, &s)));
    montar_estado(app, resumir(leituras))
}

fn publicar(emitir: &Emissor, v: &Value) {
    ULTIMO.guardar(v.clone());
    emitir("volume-app", v.clone());
}

fn executar(emitir: &Emissor) {
    com_mta();
    let (tx, rx) = channel::<Msg>();
    CANAL.guardar(tx.clone());
    let avisar = Arc::new(move |ev| {
        let _ = tx.send(Msg::Sessoes(ev));
    });
    let mut obs = match Observador::novo(eRender, true, avisar) {
        Ok(o) => o,
        Err(e) => {
            aviso!("volume_app", "eventos de áudio indisponíveis: {}; volume do app desativado", hr(&e));
            return;
        }
    };
    // O app pode ter sido definido antes de a thread subir.
    let mut app = app_atual();
    reconfigurar(&mut obs, &app);
    let mut ultimo = estado(&obs, &app);
    ULTIMO.guardar(ultimo.clone());
    if ultimo != estado_vazio() {
        emitir("volume-app", ultimo.clone());
    }
    // Dorme até chegar um evento.
    while let Ok(primeira) = rx.recv() {
        std::thread::sleep(Duration::from_millis(30)); // junta rajadas (arrastar o slider)
        let mut refazer = false;
        for m in std::iter::once(primeira).chain(rx.try_iter()) {
            match m {
                Msg::App | Msg::Sessoes(EventoSessoes::Reconfigurar) => refazer = true,
                Msg::Sessoes(EventoSessoes::Mudou) => {}
                Msg::Sessoes(EventoSessoes::Nova(Enviavel(c))) => {
                    if sessao_do_app(&c, &app) {
                        obs.assinar(c);
                    }
                }
                Msg::Sessoes(EventoSessoes::Desconectou(id)) => obs.esquecer(id),
            }
        }
        if refazer {
            app = app_atual();
            reconfigurar(&mut obs, &app);
        }
        let atual = estado(&obs, &app);
        if atual != ultimo {
            publicar(emitir, &atual);
            ultimo = atual;
        }
    }
}

pub fn iniciar(emitir: Emissor) {
    static UMA_VEZ: Once = Once::new();
    UMA_VEZ.call_once(|| crate::registro::supervisionar("beiral-volume-app", move || executar(&emitir)));
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn resumo_prefere_ativa_e_mais_alta() {
        assert_eq!(resumir([]), None);
        assert_eq!(resumir([(false, 0.9, true), (true, 0.2, false)]), Some((0.2, false)));
        assert_eq!(resumir([(true, 0.2, false), (true, 0.7, true), (false, 1.0, false)]), Some((0.7, true)));
        // Empate: fica a primeira.
        assert_eq!(resumir([(true, 0.5, false), (true, 0.5, true)]), Some((0.5, false)));
        assert_eq!(resumir([(false, 0.3, false), (false, 0.6, true)]), Some((0.6, true)));
    }

    #[test]
    fn estado_montado() {
        assert_eq!(
            montar_estado("Spotify", Some((0.456, false))),
            json!({ "disponivel": true, "app": "Spotify", "nivel": 46, "mudo": false })
        );
        assert_eq!(montar_estado("", Some((0.5, false))), estado_vazio());
        assert_eq!(
            montar_estado("Firefox", None),
            json!({ "disponivel": false, "app": "Firefox", "nivel": 0, "mudo": false })
        );
    }
}
