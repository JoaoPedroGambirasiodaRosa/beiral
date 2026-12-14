//! Agenda: baixa um calendário ICS secreto (Google Agenda ou Outlook), expande as recorrências
//! (crate `rrule`) e emite `agenda` com os eventos de agora até 7 dias.
//!
//! O link fica em `%LOCALAPPDATA%\<identificador>\config.json` (chave `agendaIcs`) e entra pelo botão
//! "Colar link" (lê a área de transferência). Atualiza ao iniciar e a cada 15 min.
//! Privacidade: o link, os títulos e o conteúdo dos eventos nunca vão ao log nem a mensagens de erro.

use crate::armazem;
use crate::config::{self, tr, Opcao};
use crate::registro::hr;
use crate::tipos::{agora_ms, Emissor, EmissorFixo, Guardado};
use crate::win::com_mta;
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use rrule::RRuleSet;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use windows::core::HSTRING;
use windows::Foundation::Uri;
use windows::Web::Http::HttpClient;
use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

const CHAVE_LINK: &str = "agendaIcs";
const INTERVALO: Duration = Duration::from_secs(15 * 60);
/// Janela de eventos: de agora até 7 dias.
const JANELA_MS: i64 = 7 * 24 * 3600 * 1000;
const MAX_EVENTOS: usize = 300;
/// Teto de ocorrências expandidas por série.
const MAX_OCORRENCIAS: u16 = 400;
const CF_UNICODETEXT: u32 = 13;

static ESTADO: Guardado<Value> = Guardado::novo();
static EMISSOR: EmissorFixo = EmissorFixo::novo();
/// Serializa as atualizações (thread periódica e comandos).
static ATUALIZANDO: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq)]
pub struct Evento {
    pub id: String,
    pub titulo: String,
    pub inicio: i64,
    pub fim: i64,
    pub dia_inteiro: bool,
    pub local: String,
    pub link: Option<String>,
}

impl Evento {
    fn json(&self) -> Value {
        json!({
            "id": self.id, "titulo": self.titulo, "inicio": self.inicio, "fim": self.fim,
            "diaInteiro": self.dia_inteiro, "local": self.local, "link": self.link,
        })
    }
}

// ---- ICS: linhas ----

/// Desdobra as linhas (continuação começa com espaço ou tab) e separa em (nome, parâmetros, valor).
type LinhaIcs = (String, Vec<(String, String)>, String);

fn linhas_ics(texto: &str) -> Vec<LinhaIcs> {
    let mut logicas: Vec<String> = Vec::new();
    for l in texto.lines() {
        if let Some(cont) = l.strip_prefix([' ', '\t']) {
            if let Some(ultima) = logicas.last_mut() {
                ultima.push_str(cont);
                continue;
            }
        }
        logicas.push(l.to_string());
    }
    logicas
        .into_iter()
        .filter_map(|l| {
            // O ':' que separa o valor é o primeiro fora de aspas.
            let mut aspas = false;
            let pos = l.char_indices().find_map(|(i, c)| {
                if c == '"' {
                    aspas = !aspas;
                }
                (c == ':' && !aspas).then_some(i)
            })?;
            let (esq, valor) = (&l[..pos], &l[pos + 1..]);
            let mut partes = esq.split(';');
            let nome = partes.next()?.trim().to_ascii_uppercase();
            let params = partes
                .filter_map(|p| {
                    let (k, v) = p.split_once('=')?;
                    Some((k.trim().to_ascii_uppercase(), v.trim().trim_matches('"').to_string()))
                })
                .collect();
            Some((nome, params, valor.to_string()))
        })
        .collect()
}

/// Texto ICS: `\n`, `\,`, `\;` e `\\`.
fn desescapar(s: &str) -> String {
    let mut saida = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            saida.push(c);
            continue;
        }
        match it.next() {
            Some('n' | 'N') => saida.push('\n'),
            Some(o) => saida.push(o),
            None => {}
        }
    }
    saida
}

// ---- ICS: datas ----

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fuso {
    Utc,
    Zona(chrono_tz::Tz),
    Local,
}

#[derive(Clone, Copy, Debug)]
struct Quando {
    naive: NaiveDateTime,
    dia_inteiro: bool,
    fuso: Fuso,
}

impl Quando {
    fn ms(&self) -> Option<i64> {
        match self.fuso {
            Fuso::Utc => Some(self.naive.and_utc().timestamp_millis()),
            Fuso::Zona(z) => z.from_local_datetime(&self.naive).earliest().map(|d| d.timestamp_millis()),
            Fuso::Local => Local.from_local_datetime(&self.naive).earliest().map(|d| d.timestamp_millis()),
        }
    }
}

/// Nomes de fuso do Windows (Outlook) que o `chrono-tz` não conhece.
fn fuso_do_windows(nome: &str) -> Option<chrono_tz::Tz> {
    let iana = match nome {
        "E. South America Standard Time" => "America/Sao_Paulo",
        "Central Brazilian Standard Time" => "America/Cuiaba",
        "Bahia Standard Time" => "America/Bahia",
        "Argentina Standard Time" => "America/Argentina/Buenos_Aires",
        "SA Pacific Standard Time" => "America/Bogota",
        "Pacific SA Standard Time" => "America/Santiago",
        "Pacific Standard Time" => "America/Los_Angeles",
        "Mountain Standard Time" => "America/Denver",
        "Central Standard Time" => "America/Chicago",
        "Eastern Standard Time" => "America/New_York",
        "GMT Standard Time" => "Europe/London",
        "W. Europe Standard Time" => "Europe/Berlin",
        "Romance Standard Time" => "Europe/Paris",
        "Central Europe Standard Time" => "Europe/Budapest",
        "India Standard Time" => "Asia/Kolkata",
        "China Standard Time" => "Asia/Shanghai",
        "Tokyo Standard Time" => "Asia/Tokyo",
        "UTC" => "UTC",
        _ => return None,
    };
    chrono_tz::Tz::from_str(iana).ok()
}

fn parse_quando(valor: &str, params: &[(String, String)]) -> Option<Quando> {
    let valor = valor.trim();
    let param = |k: &str| params.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    if valor.len() == 8 || param("VALUE") == Some("DATE") {
        let d = NaiveDate::parse_from_str(valor.get(..8)?, "%Y%m%d").ok()?;
        return Some(Quando { naive: d.and_hms_opt(0, 0, 0)?, dia_inteiro: true, fuso: Fuso::Local });
    }
    let (sem_z, utc) = valor.strip_suffix(['Z', 'z']).map_or((valor, false), |v| (v, true));
    let naive = NaiveDateTime::parse_from_str(sem_z, "%Y%m%dT%H%M%S").ok()?;
    let fuso = if utc {
        Fuso::Utc
    } else if let Some(tzid) = param("TZID") {
        chrono_tz::Tz::from_str(tzid).ok().or_else(|| fuso_do_windows(tzid)).map_or(Fuso::Local, Fuso::Zona)
    } else {
        Fuso::Local
    };
    Some(Quando { naive, dia_inteiro: false, fuso })
}

/// Duração ICS simples (`PT1H30M`, `P1D`, `P1W`); `None` se não entender.
fn parse_duracao(s: &str) -> Option<i64> {
    let s = s.trim().trim_start_matches('+');
    let s = s.strip_prefix('P')?;
    let (mut total, mut num, mut tempo) = (0i64, String::new(), false);
    for c in s.chars() {
        match c {
            'T' => tempo = true,
            '0'..='9' => num.push(c),
            _ => {
                let n: i64 = num.parse().ok()?;
                num.clear();
                total += match (c, tempo) {
                    ('W', _) => n * 7 * 86_400,
                    ('D', _) => n * 86_400,
                    ('H', true) => n * 3600,
                    ('M', true) => n * 60,
                    ('S', true) => n,
                    _ => return None,
                };
            }
        }
    }
    Some(total * 1000)
}

// ---- link de reunião ----

fn host_de_reuniao(host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    let termina = |d: &str| h == d || h.ends_with(&format!(".{d}"));
    h == "meet.google.com" || termina("zoom.us") || termina("zoomgov.com") || h == "teams.microsoft.com"
        || h == "teams.live.com" || termina("webex.com")
}

/// Primeira URL de Meet/Zoom/Teams/Webex nos textos (na ordem dada).
pub fn extrair_link(textos: &[&str]) -> Option<String> {
    for t in textos {
        let t = desescapar(t);
        let mut resto = t.as_str();
        while let Some(i) = resto.find("http") {
            let candidato = &resto[i..];
            let fim = candidato
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | ')' | ']' | '\\'))
                .unwrap_or(candidato.len());
            let url = candidato[..fim].trim_end_matches(['.', ',', ';']);
            if let Some(sem) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) {
                let host = sem.split(['/', '?', ':', '#']).next().unwrap_or("");
                if host_de_reuniao(host) {
                    return Some(url.to_string());
                }
            }
            resto = &candidato[4..];
        }
    }
    None
}

// ---- eventos ----

#[derive(Default)]
struct Bruto {
    uid: String,
    inicio: Option<Quando>,
    fim: Option<Quando>,
    duracao_ms: Option<i64>,
    titulo: String,
    local: String,
    descricao: String,
    url: String,
    rrule: Option<String>,
    exdates: Vec<Quando>,
    recorrencia_id: Option<Quando>,
    cancelado: bool,
}

fn extrair_brutos(texto: &str) -> Vec<Bruto> {
    let mut saida = Vec::new();
    let mut atual: Option<Bruto> = None;
    let mut alarme = false;
    for (nome, params, valor) in linhas_ics(texto) {
        match (nome.as_str(), atual.as_mut()) {
            ("BEGIN", _) if valor == "VEVENT" => atual = Some(Bruto::default()),
            ("BEGIN", Some(_)) if valor == "VALARM" => alarme = true,
            ("END", Some(_)) if valor == "VALARM" => alarme = false,
            ("END", _) if valor == "VEVENT" => saida.extend(atual.take()),
            (_, Some(b)) if !alarme => match nome.as_str() {
                "UID" => b.uid = valor,
                "DTSTART" => b.inicio = parse_quando(&valor, &params),
                "DTEND" => b.fim = parse_quando(&valor, &params),
                "DURATION" => b.duracao_ms = parse_duracao(&valor),
                "SUMMARY" => b.titulo = desescapar(&valor),
                "LOCATION" => b.local = desescapar(&valor),
                "DESCRIPTION" => b.descricao = valor,
                "URL" => b.url = valor,
                "RRULE" => b.rrule = Some(valor),
                "EXDATE" => b.exdates.extend(valor.split(',').filter_map(|v| parse_quando(v, &params))),
                "RECURRENCE-ID" => b.recorrencia_id = parse_quando(&valor, &params),
                "STATUS" => b.cancelado = valor.trim().eq_ignore_ascii_case("CANCELLED"),
                _ => {}
            },
            _ => {}
        }
    }
    saida
}

fn formato(d: &NaiveDateTime) -> String {
    d.format("%Y%m%dT%H%M%S").to_string()
}

/// Texto no formato que o `rrule` entende: DTSTART + RRULE + EXDATE na mesma representação do início.
fn texto_rrule(inicio: &Quando, regra: &str, exdates_ms: &[i64]) -> Option<String> {
    // UNTIL só com data: vira o fim do dia.
    let regra: String = regra
        .split(';')
        .map(|p| match p.strip_prefix("UNTIL=") {
            Some(v) if !v.contains('T') && !v.contains('t') => format!("UNTIL={v}T235959"),
            _ => p.to_string(),
        })
        .collect::<Vec<_>>()
        .join(";");
    let mut s = String::new();
    let ex_naive = |ms: i64| -> Option<NaiveDateTime> {
        let utc = DateTime::<Utc>::from_timestamp_millis(ms)?;
        Some(match inicio.fuso {
            Fuso::Utc => utc.naive_utc(),
            Fuso::Zona(z) => utc.with_timezone(&z).naive_local(),
            Fuso::Local => utc.with_timezone(&Local).naive_local(),
        })
    };
    match inicio.fuso {
        Fuso::Utc => s.push_str(&format!("DTSTART:{}Z\n", formato(&inicio.naive))),
        Fuso::Zona(z) => s.push_str(&format!("DTSTART;TZID={}:{}\n", z.name(), formato(&inicio.naive))),
        Fuso::Local => s.push_str(&format!("DTSTART:{}\n", formato(&inicio.naive))),
    }
    s.push_str(&format!("RRULE:{regra}\n"));
    for ms in exdates_ms {
        let n = formato(&ex_naive(*ms)?);
        match inicio.fuso {
            Fuso::Utc => s.push_str(&format!("EXDATE:{n}Z\n")),
            Fuso::Zona(z) => s.push_str(&format!("EXDATE;TZID={}:{n}\n", z.name())),
            Fuso::Local => s.push_str(&format!("EXDATE:{n}\n")),
        }
    }
    Some(s)
}

/// Eventos entre `agora_ms` e `agora_ms + 7 dias` (os em andamento entram), por início.
pub fn calcular(ics: &str, agora_ms: i64) -> Vec<Evento> {
    let brutos = extrair_brutos(ics);
    let limite = agora_ms + JANELA_MS;
    // Ocorrências de série substituídas por um evento próprio (RECURRENCE-ID).
    let mut trocadas: HashMap<&str, HashSet<i64>> = HashMap::new();
    for b in &brutos {
        if let Some(ms) = b.recorrencia_id.and_then(|q| q.ms()) {
            trocadas.entry(b.uid.as_str()).or_default().insert(ms);
        }
    }
    let mut eventos: Vec<Evento> = Vec::new();
    for b in brutos.iter().filter(|b| !b.cancelado) {
        let Some(inicio) = b.inicio else { continue };
        let Some(ini_ms) = inicio.ms() else { continue };
        let dur_ms = match (b.fim.and_then(|f| f.ms()), b.duracao_ms) {
            (Some(f), _) if f >= ini_ms => f - ini_ms,
            (_, Some(d)) => d,
            _ if inicio.dia_inteiro => 86_400_000,
            _ => 0,
        };
        let link = extrair_link(&[&b.local, &b.descricao, &b.url]);
        let mut criar = |ini: i64| {
            if ini >= limite || ini + dur_ms <= agora_ms && !(dur_ms == 0 && ini >= agora_ms) {
                return;
            }
            eventos.push(Evento {
                id: armazem::hash_estavel(&format!("{}|{ini}", b.uid)),
                titulo: if b.titulo.trim().is_empty() { tr("(sem título)", "(untitled)").into() } else { b.titulo.clone() },
                inicio: ini,
                fim: ini + dur_ms,
                dia_inteiro: inicio.dia_inteiro,
                local: b.local.clone(),
                link: link.clone(),
            });
        };
        match &b.rrule {
            None => criar(ini_ms),
            Some(regra) => {
                let ex: Vec<i64> = b.exdates.iter().filter_map(Quando::ms).collect();
                let Some(texto) = texto_rrule(&inicio, regra, &ex) else { continue };
                let Ok(conjunto) = texto.parse::<RRuleSet>() else { continue };
                let de = rrule::Tz::UTC.timestamp_millis_opt(agora_ms - dur_ms).single();
                let ate = rrule::Tz::UTC.timestamp_millis_opt(limite).single();
                let (Some(de), Some(ate)) = (de, ate) else { continue };
                let substituidas = trocadas.get(b.uid.as_str());
                for d in conjunto.after(de).before(ate).all(MAX_OCORRENCIAS).dates {
                    let ms = d.timestamp_millis();
                    if substituidas.is_some_and(|s| s.contains(&ms)) {
                        continue;
                    }
                    criar(ms);
                }
            }
        }
    }
    eventos.sort_by(|a, b| a.inicio.cmp(&b.inicio).then_with(|| a.id.cmp(&b.id)));
    eventos.dedup_by(|a, b| a.id == b.id);
    eventos.truncate(MAX_EVENTOS);
    eventos
}

// ---- configuração (link secreto) ----

fn ler_link() -> Option<String> {
    config::ler().get(CHAVE_LINK).and_then(Value::as_str).map(str::to_string).filter(|s| !s.is_empty())
}

fn gravar_link(link: &str) -> Result<(), String> {
    config::gravar(CHAVE_LINK, Some(Value::String(link.to_string())))
}

/// Valida o texto copiado: só `https://` (ou `webcal://`, convertido) que pareça um link ICS.
pub fn validar_link(texto: &str) -> Result<String, String> {
    let t = texto.trim();
    if t.is_empty() {
        return Err(tr("A área de transferência está vazia. Copie o endereço secreto do calendário (formato iCal/ICS) e tente de novo.", "The clipboard is empty. Copy the calendar's secret address (iCal/ICS format) and try again.").into());
    }
    let t = if t.len() >= 9 && t[..9].eq_ignore_ascii_case("webcal://") {
        format!("https://{}", &t[9..])
    } else {
        t.to_string()
    };
    if t.len() > 2000 || t.chars().any(char::is_whitespace) || !t.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://")) {
        return Err(tr("O texto copiado não é um link https. Copie o endereço secreto do calendário (formato iCal/ICS).", "The copied text is not an https link. Copy the calendar's secret address (iCal/ICS format).").into());
    }
    let minusculo = t.to_ascii_lowercase();
    if !(minusculo.contains(".ics") || minusculo.contains("ical") || minusculo.contains("calendar")) {
        return Err(tr("O link copiado não parece ser de um calendário ICS. Use o endereço secreto em formato iCal.", "The copied link does not look like an ICS calendar. Use the secret address in iCal format.").into());
    }
    Ok(t)
}

// ---- área de transferência ----

fn ler_area_de_transferencia() -> Result<String, String> {
    let mut aberta = false;
    for _ in 0..5 {
        // SAFETY: abre a área de transferência para esta thread; fechada abaixo.
        if unsafe { OpenClipboard(None) }.is_ok() {
            aberta = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    if !aberta {
        return Err(tr("Não consegui ler a área de transferência (outro programa está usando). Tente de novo.", "Could not read the clipboard (another program is using it). Try again.").into());
    }
    let r = (|| {
        // SAFETY: área de transferência aberta por esta thread.
        let h: HANDLE = unsafe { GetClipboardData(CF_UNICODETEXT) }.map_err(|_| tr("A área de transferência não tem texto.", "The clipboard has no text.").to_string())?;
        let mem = HGLOBAL(h.0);
        // SAFETY: `mem` pertence à área de transferência; travado só enquanto lemos e destravado depois.
        unsafe {
            let ptr = GlobalLock(mem).cast::<u16>();
            if ptr.is_null() {
                return Err(tr("Não consegui ler a área de transferência.", "Could not read the clipboard.").to_string());
            }
            let max = GlobalSize(mem) / 2;
            let mut n = 0;
            while n < max && *ptr.add(n) != 0 {
                n += 1;
            }
            let texto = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, n));
            let _ = GlobalUnlock(mem);
            Ok(texto)
        }
    })();
    // SAFETY: fecha a área aberta acima.
    let _ = unsafe { CloseClipboard() };
    r
}

// ---- rede e estado ----

fn baixar(link: &str) -> Result<String, String> {
    com_mta();
    let falha = |e: windows::core::Error| format!("{} ({})", tr("Não consegui baixar a agenda. Confira a internet ou conecte de novo.", "Could not download the calendar. Check your connection or reconnect it."), hr(&e));
    let cliente = HttpClient::new().map_err(falha)?;
    let uri = Uri::CreateUri(&HSTRING::from(link)).map_err(|_| tr("O link da agenda é inválido. Cole o link de novo.", "The calendar link is invalid. Reconnect it.").to_string())?;
    let texto = cliente.GetStringAsync(&uri).map_err(falha)?.join().map_err(falha)?;
    Ok(texto.to_string())
}

/// Guarda o estado e emite `agenda` { configurada, eventos, erro }.
fn publicar(configurada: bool, eventos: Vec<Value>, erro: Option<&str>) {
    let mut p = json!({ "configurada": configurada, "erro": erro });
    p["eventos"] = Value::Array(eventos); // sem passar pelo json! (que serializaria uma cópia)
    ESTADO.guardar(p.clone());
    EMISSOR.emitir("agenda", p);
}

/// Baixa e republica a agenda. Em falha mantém os eventos anteriores e informa o erro.
pub fn atualizar() -> Result<(), String> {
    let _serie = ATUALIZANDO.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(link) = ler_link() else {
        publicar(false, Vec::new(), None);
        return Ok(());
    };
    match baixar(&link) {
        Ok(ics) => {
            let eventos = calcular(&ics, agora_ms());
            info!("agenda", "agenda atualizada: {} eventos nos próximos 7 dias", eventos.len());
            publicar(true, eventos.iter().map(Evento::json).collect(), None);
            Ok(())
        }
        Err(msg) => {
            aviso!("agenda", "falha ao atualizar a agenda");
            // Mantém os eventos anteriores.
            let anteriores = ESTADO.com(|v| v.as_ref().and_then(|v| v["eventos"].as_array().cloned())).unwrap_or_default();
            publicar(true, anteriores, Some(&msg));
            Err(msg)
        }
    }
}

/// Comando `agenda_colar_link`: pega o link da área de transferência, salva e atualiza.
pub fn colar_link() -> Result<(), String> {
    let link = validar_link(&ler_area_de_transferencia()?)?;
    gravar_link(&link).map_err(|_| tr("Não consegui salvar o link da agenda.", "Could not save the calendar link.").to_string())?;
    info!("agenda", "link da agenda configurado");
    atualizar()
}

/// Comando `agenda_desconectar`: esquece o link e os eventos.
pub fn desconectar() -> Result<(), String> {
    config::gravar(CHAVE_LINK, None)?;
    info!("agenda", "link da agenda removido");
    atualizar()
}

/// Atualiza fora da thread de quem chama (a opção acabou de ser ligada).
pub(crate) fn atualizar_em_segundo_plano() {
    let _ = std::thread::Builder::new().name("beiral-agenda-agora".into()).spawn(atualizar);
}

/// Comando `agenda_abrir_link(id)`: abre o link da reunião no navegador padrão.
pub fn abrir_link(id: &str) -> Result<(), String> {
    let link = ESTADO
        .com(|v| {
            let eventos = v.as_ref()?["eventos"].as_array()?;
            eventos.iter().find(|e| e["id"] == id)?["link"].as_str().map(str::to_string)
        })
        .ok_or(tr("Esse evento não tem link de reunião.", "This event has no meeting link."))?;
    if !link.starts_with("https://") && !link.starts_with("http://") {
        return Err(tr("Link inválido.", "Invalid link.").into());
    }
    armazem::abrir_com_shell(&link)
}

/// Estado atual (para `estado_inicial`).
pub fn estado_atual() -> Value {
    ESTADO.ler().unwrap_or_else(|| json!({ "configurada": ler_link().is_some(), "eventos": [], "erro": null }))
}

/// Sobe a thread que atualiza ao iniciar e a cada 15 min (dorme entre as rodadas).
pub fn iniciar(emitir: Emissor) {
    EMISSOR.definir(emitir);
    crate::registro::supervisionar("beiral-agenda", || loop {
        if config::ligada(Opcao::Agenda) {
            let _ = atualizar(); // o erro já foi publicado no estado
        }
        std::thread::sleep(INTERVALO);
    });
}

#[cfg(test)]
mod testes {
    use super::*;

    fn ms(s: &str) -> i64 {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").expect("data").and_utc().timestamp_millis()
    }

    fn ics(corpo: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{corpo}END:VCALENDAR\r\n")
    }

    // Domingo 15/11/2026 12:00 UTC.
    fn agora() -> i64 {
        ms("2026-11-15 12:00")
    }

    #[test]
    fn evento_simples_utc_e_desdobramento() {
        let texto = ics("BEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261116T130000Z\r\nDTEND:20261116T140000Z\r\nSUMMARY:Reuni\r\n ão de \\,teste\r\nEND:VEVENT\r\n");
        let e = calcular(&texto, agora());
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].titulo, "Reunião de ,teste");
        assert_eq!(e[0].inicio, ms("2026-11-16 13:00"));
        assert_eq!(e[0].fim, ms("2026-11-16 14:00"));
        assert!(!e[0].dia_inteiro);
    }

    #[test]
    fn fuso_tzid_e_windows() {
        // São Paulo = UTC-3 (sem horário de verão desde 2019).
        let texto = ics("BEGIN:VEVENT\r\nUID:a\r\nDTSTART;TZID=America/Sao_Paulo:20261116T100000\r\nDTEND;TZID=America/Sao_Paulo:20261116T110000\r\nSUMMARY:x\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:b\r\nDTSTART;TZID=E. South America Standard Time:20261117T100000\r\nDURATION:PT30M\r\nSUMMARY:y\r\nEND:VEVENT\r\n");
        let e = calcular(&texto, agora());
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].inicio, ms("2026-11-16 13:00"));
        assert_eq!(e[1].inicio, ms("2026-11-17 13:00"));
        assert_eq!(e[1].fim - e[1].inicio, 30 * 60 * 1000);
    }

    #[test]
    fn dia_inteiro() {
        let texto = ics("BEGIN:VEVENT\r\nUID:d\r\nDTSTART;VALUE=DATE:20261118\r\nDTEND;VALUE=DATE:20261119\r\nSUMMARY:Feriado\r\nEND:VEVENT\r\n");
        let e = calcular(&texto, agora());
        assert_eq!(e.len(), 1);
        assert!(e[0].dia_inteiro);
        assert_eq!(e[0].fim - e[0].inicio, 24 * 3600 * 1000);
    }

    #[test]
    fn fora_da_janela_e_passado_nao_entram() {
        let texto = ics("BEGIN:VEVENT\r\nUID:p\r\nDTSTART:20261110T100000Z\r\nDTEND:20261110T110000Z\r\nSUMMARY:p\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:f\r\nDTSTART:20261201T100000Z\r\nDTEND:20261201T110000Z\r\nSUMMARY:f\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:g\r\nDTSTART:20261115T110000Z\r\nDTEND:20261115T130000Z\r\nSUMMARY:em andamento\r\nEND:VEVENT\r\n");
        let e = calcular(&texto, agora());
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].titulo, "em andamento");
    }

    #[test]
    fn recorrencia_com_exdate_e_substituicao() {
        let texto = ics(concat!(
            "BEGIN:VEVENT\r\nUID:s\r\nDTSTART:20261101T100000Z\r\nDTEND:20261101T103000Z\r\nRRULE:FREQ=DAILY;UNTIL=20261231T000000Z\r\nEXDATE:20261117T100000Z\r\nSUMMARY:Daily\r\nEND:VEVENT\r\n",
            "BEGIN:VEVENT\r\nUID:s\r\nRECURRENCE-ID:20261118T100000Z\r\nDTSTART:20261118T150000Z\r\nDTEND:20261118T153000Z\r\nSUMMARY:Daily movida\r\nEND:VEVENT\r\n",
            "BEGIN:VEVENT\r\nUID:s\r\nRECURRENCE-ID:20261119T100000Z\r\nDTSTART:20261119T100000Z\r\nSTATUS:CANCELLED\r\nSUMMARY:Daily cancelada\r\nEND:VEVENT\r\n",
        ));
        let e = calcular(&texto, agora());
        let inicios: Vec<i64> = e.iter().map(|x| x.inicio).collect();
        assert!(inicios.contains(&ms("2026-11-16 10:00")));
        assert!(!inicios.contains(&ms("2026-11-17 10:00")), "EXDATE");
        assert!(!inicios.contains(&ms("2026-11-18 10:00")), "substituída");
        assert!(inicios.contains(&ms("2026-11-18 15:00")), "a versão movida");
        assert!(!inicios.contains(&ms("2026-11-19 10:00")), "cancelada");
        assert!(inicios.contains(&ms("2026-11-20 10:00")));
        assert!(inicios.windows(2).all(|w| w[0] <= w[1]), "ordenado por início");
    }

    #[test]
    fn recorrencia_semanal_com_fuso() {
        // Toda segunda às 09:00 de São Paulo = 12:00 UTC.
        let texto = ics("BEGIN:VEVENT\r\nUID:w\r\nDTSTART;TZID=America/Sao_Paulo:20260105T090000\r\nDTEND;TZID=America/Sao_Paulo:20260105T093000\r\nRRULE:FREQ=WEEKLY;BYDAY=MO\r\nSUMMARY:Semanal\r\nEND:VEVENT\r\n");
        let e = calcular(&texto, agora());
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].inicio, ms("2026-11-16 12:00"));
    }

    #[test]
    fn link_de_reuniao() {
        let d = "Entre pelo Google Meet\\nhttps://meet.google.com/abc-defg-hij\\n\\nOu: https://exemplo.com/x";
        assert_eq!(extrair_link(&["", d]).as_deref(), Some("https://meet.google.com/abc-defg-hij"));
        assert_eq!(
            extrair_link(&["<a href=\"https://us02web.zoom.us/j/123?pwd=abc\">Zoom</a>"]).as_deref(),
            Some("https://us02web.zoom.us/j/123?pwd=abc")
        );
        assert_eq!(
            extrair_link(&["https://teams.microsoft.com/l/meetup-join/xyz."]).as_deref(),
            Some("https://teams.microsoft.com/l/meetup-join/xyz")
        );
        assert_eq!(extrair_link(&["https://empresa.webex.com/meet/fulano"]).as_deref(), Some("https://empresa.webex.com/meet/fulano"));
        assert_eq!(extrair_link(&["https://nao-e-zoom.us.evil.com/j/1", "sem link"]), None);
        assert_eq!(extrair_link(&["https://exemplo.com/zoom.us"]), None);
    }

    #[test]
    fn evento_leva_o_link_da_descricao() {
        let texto = ics("BEGIN:VEVENT\r\nUID:l\r\nDTSTART:20261116T130000Z\r\nDTEND:20261116T140000Z\r\nSUMMARY:x\r\nDESCRIPTION:Entre: https://meet.google.com/aaa-bbb-ccc\\nfim\r\nEND:VEVENT\r\n");
        assert_eq!(calcular(&texto, agora())[0].link.as_deref(), Some("https://meet.google.com/aaa-bbb-ccc"));
    }

    #[test]
    fn valida_link_colado() {
        assert!(validar_link("https://calendar.google.com/calendar/ical/x%40gmail.com/private-abc/basic.ics").is_ok());
        assert_eq!(
            validar_link("webcal://outlook.live.com/owa/calendar/abc/reachcalendar.ics").as_deref(),
            Ok("https://outlook.live.com/owa/calendar/abc/reachcalendar.ics")
        );
        assert!(validar_link("").is_err());
        assert!(validar_link("http://exemplo.com/a.ics").is_err(), "só https");
        assert!(validar_link("https://exemplo.com/pagina").is_err(), "não parece ICS");
        assert!(validar_link("olá mundo https://x.com/a.ics").is_err());
    }

    #[test]
    fn duracoes() {
        assert_eq!(parse_duracao("PT1H30M"), Some(5_400_000));
        assert_eq!(parse_duracao("P1D"), Some(86_400_000));
        assert_eq!(parse_duracao("lixo"), None);
    }
}
