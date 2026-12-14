//! Periféricos Bluetooth pareados e a bateria que eles informam ao Windows.
//!
//! Evento `perifericos` { itens: [{ id, nome, tipo: 'fone'|'controle'|'mouse'|'teclado'|'outro',
//! bateria: number|null, conectado }] }, só quando muda; `estado_inicial.perifericos`.
//!
//! Fonte: `Windows.Devices.Enumeration` (sem permissão extra, sem janela). Duas consultas de
//! `DeviceInformationKind::AssociationEndpoint` com AQS de dispositivos PAREADOS: Bluetooth clássico
//! (protocolo `e0cbf06c-...`) e Bluetooth LE (`bb7bb05e-...`). Propriedades pedidas:
//! `{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2` (DEVPKEY_Bluetooth_Battery, 0-100),
//! `System.Devices.Aep.IsConnected` e a classe do dispositivo
//! (`System.Devices.Aep.Bluetooth.Cod.Major/Minor`) para o tipo; sem classe, o tipo vem do nome.
//!
//! - Conexão/desconexão por evento: dois `DeviceWatcher` (clássico e LE) só acordam a thread.
//!   Ela agrupa rajadas (2 s), respeita 5 s entre leituras e relê tudo.
//! - Nível: o Windows não avisa mudança de bateria, então enquanto houver periférico conectado a
//!   thread relê a cada 10 min (`recv_timeout`); sem nenhum conectado dorme até um evento.
//! - Se o dispositivo não informa bateria ao Windows (muitos só informam por protocolo próprio do
//!   fabricante), `bateria` é `null` e o item aparece só como conectado/desconectado.
//!
//! Privacidade: nomes e endereços nunca vão ao log (só contagens e erros do sistema).

use crate::armazem;
use crate::registro::hr;
use crate::tipos::{Emissor, EmissorFixo, Guardado};
use crate::win::com_mta;
use serde_json::{json, Value};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use windows::core::{Interface, HSTRING};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind, DeviceWatcher};
use windows_collections::IIterable;
use windows::Foundation::{IPropertyValue, PropertyType, TypedEventHandler};

const REFRESCO_BATERIA: Duration = Duration::from_secs(10 * 60);
const AGRUPAR_EVENTOS: Duration = Duration::from_secs(2);
const INTERVALO_MINIMO: Duration = Duration::from_secs(5);
const MAX_ITENS: usize = 12;

const PROP_BATERIA: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";
const PROP_CONECTADO: &str = "System.Devices.Aep.IsConnected";
const PROP_COD_MAIOR: &str = "System.Devices.Aep.Bluetooth.Cod.Major";
const PROP_COD_MENOR: &str = "System.Devices.Aep.Bluetooth.Cod.Minor";
const FILTRO_CLASSICO: &str = "System.Devices.Aep.ProtocolId:=\"{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}\" AND System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#True";
const FILTRO_LE: &str = "System.Devices.Aep.ProtocolId:=\"{bb7bb05e-5972-42b5-94fc-76eaa7084d49}\" AND System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#True";

static ESTADO: Guardado<Value> = Guardado::novo();
static EMISSOR: EmissorFixo = EmissorFixo::novo();

#[derive(Clone, Debug, PartialEq, Eq)]
struct Periferico {
    id: String,
    nome: String,
    tipo: &'static str,
    bateria: Option<u8>,
    conectado: bool,
}

// ---- lógica pura ----

/// Tipo do periférico pela classe Bluetooth (Class of Device) ou, na falta dela, pelo nome.
/// `maior`/`menor` = campos "major device class" e "minor device class" (6 bits) do CoD.
fn tipo_de(maior: Option<i64>, menor: Option<i64>, nome: &str) -> &'static str {
    match (maior, menor) {
        // Áudio/vídeo: fones e headsets (1 wearable headset, 2 viva-voz, 6 fone de ouvido).
        (Some(4), Some(1 | 2 | 6)) => return "fone",
        // Periférico de entrada: bits 4-5 do menor dizem teclado/apontador; o resto, joystick/gamepad.
        (Some(5), Some(m)) => {
            return match (m >> 4) & 3 {
                1 | 3 => "teclado",
                2 => "mouse",
                _ => match m & 0xF {
                    1 | 2 => "controle",
                    _ => "outro",
                },
            };
        }
        _ => {}
    }
    let n = nome.to_lowercase();
    let tem = |ps: &[&str]| ps.iter().any(|p| n.contains(p));
    if tem(&["headphone", "headset", "earbuds", "earbud", "airpods", "buds", "fone", "wh-1000", "wf-1000", "jabra", "freebuds"]) {
        "fone"
    } else if tem(&["controller", "gamepad", "dualsense", "dualshock", "xbox", "controle", "joy-con", "pro controller"]) {
        "controle"
    } else if tem(&["mouse", "mx master", "mx anywhere", "trackpad"]) {
        "mouse"
    } else if tem(&["keyboard", "teclado", "mx keys", "k380"]) {
        "teclado"
    } else {
        "outro"
    }
}

/// Junta duplicatas (o mesmo aparelho aparece como clássico e como LE): por nome, sem diferenciar
/// maiúsculas; conectado se qualquer um estiver, bateria do primeiro que informa, tipo mais
/// específico. Conectados primeiro, depois por nome; no máximo `MAX_ITENS`.
fn consolidar(itens: Vec<Periferico>) -> Vec<Periferico> {
    let mut saida: Vec<Periferico> = Vec::new();
    for it in itens {
        if it.nome.trim().is_empty() {
            continue;
        }
        match saida.iter_mut().find(|s| s.nome.eq_ignore_ascii_case(&it.nome)) {
            Some(s) => {
                s.conectado |= it.conectado;
                if s.bateria.is_none() {
                    s.bateria = it.bateria;
                }
                if s.tipo == "outro" {
                    s.tipo = it.tipo;
                }
            }
            None => saida.push(it),
        }
    }
    // Quem está desconectado não informa nível (o valor guardado pelo Windows seria velho).
    for s in &mut saida {
        if !s.conectado {
            s.bateria = None;
        }
    }
    saida.sort_by(|a, b| b.conectado.cmp(&a.conectado).then_with(|| a.nome.to_lowercase().cmp(&b.nome.to_lowercase())));
    saida.truncate(MAX_ITENS);
    saida
}

fn montar_payload(itens: &[Periferico]) -> Value {
    let lista: Vec<Value> = itens
        .iter()
        .map(|p| json!({ "id": p.id, "nome": p.nome, "tipo": p.tipo, "bateria": p.bateria, "conectado": p.conectado }))
        .collect();
    let mut p = json!({});
    p["itens"] = Value::Array(lista);
    p
}

/// Há periférico conectado (então vale reler o nível a cada 10 min)?
fn algum_conectado(itens: &[Periferico]) -> bool {
    itens.iter().any(|p| p.conectado)
}

// ---- leitura pelo Windows.Devices.Enumeration ----

fn valor(d: &DeviceInformation, chave: &str) -> Option<windows::core::IInspectable> {
    d.Properties().ok()?.Lookup(&HSTRING::from(chave)).ok()
}

fn numero(v: &windows::core::IInspectable) -> Option<i64> {
    let pv = v.cast::<IPropertyValue>().ok()?;
    Some(match pv.Type().ok()? {
        PropertyType::UInt8 => i64::from(pv.GetUInt8().ok()?),
        PropertyType::Int16 => i64::from(pv.GetInt16().ok()?),
        PropertyType::UInt16 => i64::from(pv.GetUInt16().ok()?),
        PropertyType::Int32 => i64::from(pv.GetInt32().ok()?),
        PropertyType::UInt32 => i64::from(pv.GetUInt32().ok()?),
        PropertyType::Int64 => pv.GetInt64().ok()?,
        _ => return None,
    })
}

fn booleano(v: &windows::core::IInspectable) -> Option<bool> {
    v.cast::<IPropertyValue>().ok()?.GetBoolean().ok()
}

fn propriedades_pedidas() -> IIterable<HSTRING> {
    IIterable::<HSTRING>::from(vec![
        HSTRING::from(PROP_BATERIA),
        HSTRING::from(PROP_CONECTADO),
        HSTRING::from(PROP_COD_MAIOR),
        HSTRING::from(PROP_COD_MENOR),
    ])
}

fn ler_filtro(filtro: &str) -> windows::core::Result<Vec<Periferico>> {
    let pedidas = propriedades_pedidas();
    let colecao = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
        &HSTRING::from(filtro),
        &pedidas,
        DeviceInformationKind::AssociationEndpoint,
    )?
    .join()?;
    let mut itens = Vec::new();
    for d in colecao {
        let nome = d.Name().map(|n| n.to_string()).unwrap_or_default();
        let id = d.Id().map(|i| armazem::hash_estavel(&i.to_string())).unwrap_or_default();
        // O nível vem como byte 0-100; fora disso (ex. 255 = desconhecido) vira "não informa".
        let bateria = valor(&d, PROP_BATERIA).and_then(|v| numero(&v)).filter(|b| (0..=100).contains(b)).map(|b| b as u8);
        let conectado = valor(&d, PROP_CONECTADO).and_then(|v| booleano(&v)).unwrap_or(false);
        let maior = valor(&d, PROP_COD_MAIOR).and_then(|v| numero(&v));
        let menor = valor(&d, PROP_COD_MENOR).and_then(|v| numero(&v));
        itens.push(Periferico { id, tipo: tipo_de(maior, menor, &nome), nome, bateria, conectado });
    }
    Ok(itens)
}

/// Lê clássico e LE; uma das consultas falhar não esconde a outra.
fn ler_todos() -> Result<Vec<Periferico>, String> {
    let mut todos = Vec::new();
    let mut erros = Vec::new();
    for f in [FILTRO_CLASSICO, FILTRO_LE] {
        match ler_filtro(f) {
            Ok(mut v) => todos.append(&mut v),
            Err(e) => erros.push(hr(&e)),
        }
    }
    if erros.len() == 2 {
        return Err(erros.join("; "));
    }
    Ok(consolidar(todos))
}

/// Último estado (ou lido na hora, se a thread ainda não rodou).
pub fn estado_atual() -> Value {
    if let Some(v) = ESTADO.ler() {
        return v;
    }
    com_mta();
    match ler_todos() {
        Ok(itens) => {
            let v = montar_payload(&itens);
            ESTADO.guardar(v.clone());
            v
        }
        Err(e) => {
            aviso!("perifericos", "leitura dos periféricos falhou: {e}");
            montar_payload(&[])
        }
    }
}

// ---- observação ----

/// Vigia de conexão: só acorda a thread; para no Drop.
struct Vigia(DeviceWatcher);

impl Drop for Vigia {
    fn drop(&mut self) {
        let _ = self.0.Stop();
    }
}

fn criar_vigia(filtro: &str, tx: &Sender<()>) -> windows::core::Result<Vigia> {
    let w = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
        &HSTRING::from(filtro),
        &propriedades_pedidas(),
        DeviceInformationKind::AssociationEndpoint,
    )?;
    w.Added(&TypedEventHandler::new({
        let tx = tx.clone();
        move |_, _| {
            let _ = tx.send(());
            Ok(())
        }
    }))?;
    w.Updated(&TypedEventHandler::new({
        let tx = tx.clone();
        move |_, _| {
            let _ = tx.send(());
            Ok(())
        }
    }))?;
    w.Removed(&TypedEventHandler::new({
        let tx = tx.clone();
        move |_, _| {
            let _ = tx.send(());
            Ok(())
        }
    }))?;
    w.Start()?;
    Ok(Vigia(w))
}

pub fn iniciar(emitir: Emissor) {
    EMISSOR.definir(emitir);
    crate::registro::supervisionar("beiral-perifericos", executar);
}

fn executar() {
    com_mta();
    let (tx, rx) = channel::<()>();
    let mut _vigias: Vec<Vigia> = Vec::new();
    for f in [FILTRO_CLASSICO, FILTRO_LE] {
        match criar_vigia(f, &tx) {
            Ok(v) => _vigias.push(v),
            Err(e) => aviso!("perifericos", "sem aviso de conexão para um dos protocolos: {}", hr(&e)),
        }
    }
    let mut ultimo: Option<Value> = None;
    let mut ultima_leitura: Option<Instant> = None;
    loop {
        // No mínimo `INTERVALO_MINIMO` entre leituras, mesmo com avisos em rajada.
        if let Some(t) = ultima_leitura {
            let passou = t.elapsed();
            if passou < INTERVALO_MINIMO {
                std::thread::sleep(INTERVALO_MINIMO - passou);
            }
        }
        ultima_leitura = Some(Instant::now());
        let conectado = match ler_todos() {
            Ok(itens) => {
                let v = montar_payload(&itens);
                if ultimo.as_ref() != Some(&v) {
                    debug!("perifericos", "{} periféricos pareados", itens.len());
                    ESTADO.guardar(v.clone());
                    ultimo = Some(v.clone());
                    EMISSOR.emitir("perifericos", v);
                }
                algum_conectado(&itens)
            }
            Err(e) => {
                aviso!("perifericos", "leitura dos periféricos falhou: {e}");
                true // tenta de novo em 10 min
            }
        };
        // Dorme até um aviso de conexão (ou 10 min, se houver nível para reler).
        let r = if conectado {
            rx.recv_timeout(REFRESCO_BATERIA)
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match r {
            Ok(()) => {
                std::thread::sleep(AGRUPAR_EVENTOS);
                while rx.try_recv().is_ok() {}
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn p(nome: &str, tipo: &'static str, bateria: Option<u8>, conectado: bool) -> Periferico {
        Periferico { id: format!("id-{nome}"), nome: nome.into(), tipo, bateria, conectado }
    }

    #[test]
    fn tipo_pela_classe_bluetooth() {
        assert_eq!(tipo_de(Some(4), Some(1), "?"), "fone");
        assert_eq!(tipo_de(Some(4), Some(6), "?"), "fone");
        assert_eq!(tipo_de(Some(4), Some(5), "Caixa de som"), "outro", "alto-falante não é fone");
        assert_eq!(tipo_de(Some(5), Some(0x10), "?"), "teclado");
        assert_eq!(tipo_de(Some(5), Some(0x20), "?"), "mouse");
        assert_eq!(tipo_de(Some(5), Some(0x30), "?"), "teclado", "combo teclado+mouse");
        assert_eq!(tipo_de(Some(5), Some(0x02), "?"), "controle");
        assert_eq!(tipo_de(Some(5), Some(0x01), "?"), "controle");
        assert_eq!(tipo_de(Some(5), Some(0x00), "?"), "outro");
    }

    #[test]
    fn tipo_pelo_nome_sem_classe() {
        assert_eq!(tipo_de(None, None, "WH-1000XM5"), "fone");
        assert_eq!(tipo_de(None, None, "AirPods Pro"), "fone");
        assert_eq!(tipo_de(None, None, "Xbox Wireless Controller"), "controle");
        assert_eq!(tipo_de(None, None, "DualSense Wireless Controller"), "controle");
        assert_eq!(tipo_de(None, None, "Logitech MX Master 3"), "mouse");
        assert_eq!(tipo_de(None, None, "Teclado Bluetooth"), "teclado");
        assert_eq!(tipo_de(None, None, "Smart TV"), "outro");
        assert_eq!(tipo_de(Some(1), Some(3), "Meu Fone"), "fone", "classe desconhecida cai no nome");
    }

    #[test]
    fn consolida_duplicatas_e_ordena() {
        let r = consolidar(vec![
            p("Fone X", "outro", None, false),
            p("Mouse", "mouse", Some(40), true),
            p("fone x", "fone", Some(80), true),
            p("  ", "outro", None, true),
            p("Antigo", "teclado", Some(10), false),
        ]);
        let nomes: Vec<&str> = r.iter().map(|x| x.nome.as_str()).collect();
        assert_eq!(nomes, vec!["Fone X", "Mouse", "Antigo"], "conectados primeiro, depois por nome");
        assert_eq!(r[0].tipo, "fone");
        assert_eq!(r[0].bateria, Some(80));
        assert!(r[0].conectado);
        assert_eq!(r[2].bateria, None, "desconectado não mostra nível velho");
    }

    #[test]
    fn limita_a_quantidade() {
        let muitos: Vec<_> = (0..30).map(|i| p(&format!("D{i:02}"), "outro", None, true)).collect();
        assert_eq!(consolidar(muitos).len(), MAX_ITENS);
    }

    #[test]
    fn payload_no_formato_do_contrato() {
        let v = montar_payload(&[p("Fone", "fone", Some(80), true), p("Mouse", "mouse", None, false)]);
        assert_eq!(
            v,
            json!({ "itens": [
                { "id": "id-Fone", "nome": "Fone", "tipo": "fone", "bateria": 80, "conectado": true },
                { "id": "id-Mouse", "nome": "Mouse", "tipo": "mouse", "bateria": null, "conectado": false },
            ] })
        );
        assert_eq!(montar_payload(&[]), json!({ "itens": [] }));
    }

    #[test]
    fn so_relê_se_houver_conectado() {
        assert!(algum_conectado(&[p("a", "outro", None, false), p("b", "outro", None, true)]));
        assert!(!algum_conectado(&[p("a", "outro", None, false)]));
        assert!(!algum_conectado(&[]));
    }
}
