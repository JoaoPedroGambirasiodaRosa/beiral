//! Prateleira de arquivos: guarda REFERÊNCIAS (caminhos) a arquivos e pastas, não cópias.
//! Persistida em `%LOCALAPPDATA%\<identificador>\prateleira.json` (escrita atômica), no máximo 30 itens, sem
//! repetir caminho (o mais antigo sai). O item mais novo fica primeiro.
//!
//! Cada item tem `origem` (`manual` = arrastado, `captura` = print, `download`) e `expiraEm`
//! (epoch ms, `null` = fica até remover). Itens automáticos vêm de `capturas.rs`. Um único
//! temporizador dorme até o próximo vencimento (sem polling): vencido ou com arquivo sumido há
//! 10 min, o item sai. PNG salvo pela ilha (`propria`) é apagado quando o item sai, por qualquer
//! motivo, e só se estiver na pasta de capturas da ilha.
//!
//! Eventos: `prateleira` { itens: [{ id, nome, ext, tamanho, existe, pasta, miniatura, origem,
//! expiraEm }] }, `prateleira-novo` { id, origem } (entrou item automático) e `arrasto-arquivo`
//! { fase: 'entrou'|'saiu'|'soltou', quantos }. As miniaturas (PNG ~96 px, pelo
//! `IShellItemImageFactory`) são geradas fora da thread principal, ficam em memória e saem pelo
//! protocolo `ilha` em `/miniatura/<id>`. Privacidade: nomes e caminhos nunca vão ao log.

use crate::armazem;
use crate::arrasto::{self, Efeito, Pidl};
use crate::registro::hr;
use crate::tipos::{agora_ms, Emissor, EmissorFixo};
use crate::win::com_mta;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;
use tauri::{DragDropEvent, WebviewWindow};
use windows::core::HSTRING;
use windows::Win32::Foundation::{HWND, SIZE};
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SHOpenFolderAndSelectItems, SIIGBF_RESIZETOFIT,
};

const ARQUIVO: &str = "prateleira.json";
/// Máximo de itens guardados (o mais antigo sai).
const LIMITE_ITENS: usize = 30;
/// Lado máximo da miniatura, em px.
const LADO_MINIATURA: i32 = 96;
/// Validade por origem.
const VALIDADE_CAPTURA_MS: i64 = 60 * 60 * 1000;
const VALIDADE_INSTALADOR_MS: i64 = 2 * 60 * 60 * 1000;
const VALIDADE_DOWNLOAD_MS: i64 = 24 * 60 * 60 * 1000;
/// Item cujo arquivo sumiu sai depois disso.
const VALIDADE_SUMIDO_MS: i64 = 10 * 60 * 1000;
/// PNG da ilha que acabou de ser arrastado: o destino pode ainda estar copiando; apaga depois.
const ATRASO_APAGAR_ARRASTADO: Duration = Duration::from_secs(45);
/// Teto da espera do temporizador sem vencimento pendente.
const ESPERA_MAXIMA: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origem {
    Manual,
    Captura,
    Download,
}

impl Origem {
    pub fn nome(self) -> &'static str {
        match self {
            Origem::Manual => "manual",
            Origem::Captura => "captura",
            Origem::Download => "download",
        }
    }

    fn de(nome: &str) -> Origem {
        match nome {
            "captura" => Origem::Captura,
            "download" => Origem::Download,
            _ => Origem::Manual,
        }
    }
}

/// Item da prateleira (a referência e o que decide quando ele sai).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub caminho: String,
    pub origem: Origem,
    /// Epoch ms em que o item sai sozinho; `None` = fica até remover.
    pub expira_em: Option<i64>,
    /// PNG salvo pela própria ilha (captura só da área de transferência): apagado junto.
    pub propria: bool,
    /// Quando se percebeu que o arquivo não existe mais (só em memória).
    sumiu_desde: Option<i64>,
}

impl Item {
    pub fn manual(caminho: String) -> Item {
        Item { caminho, origem: Origem::Manual, expira_em: None, propria: false, sumiu_desde: None }
    }
}

enum Miniatura {
    /// Geração em andamento (ou na fila).
    Pendente,
    /// O shell não devolveu imagem; não tenta de novo nesta execução.
    Falhou,
    Pronta(Arc<Vec<u8>>),
}

/// Itens guardados, do mais novo para o mais antigo.
static ITENS: Mutex<Vec<Item>> = Mutex::new(Vec::new());
static MINIATURAS: Mutex<Option<HashMap<String, Miniatura>>> = Mutex::new(None);
static EMISSOR: EmissorFixo = EmissorFixo::novo();
/// Arrasto PARA FORA em andamento: os eventos de drop da nossa própria janela são ignorados.
static ARRASTANDO: AtomicBool = AtomicBool::new(false);
/// Durante o arrasto para fora, o usuário soltou sobre a própria ilha (o item fica).
static SOLTOU_NA_ILHA: AtomicBool = AtomicBool::new(false);
/// Acorda o temporizador de vencimentos quando a lista muda.
static ACORDAR: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

fn itens() -> std::sync::MutexGuard<'static, Vec<Item>> {
    ITENS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn com_miniaturas<R>(f: impl FnOnce(&mut HashMap<String, Miniatura>) -> R) -> R {
    let mut g = MINIATURAS.lock().unwrap_or_else(PoisonError::into_inner);
    f(g.get_or_insert_with(HashMap::new))
}

// ---- lógica pura ----

/// Identificador estável do item (hash do caminho sem diferenciar maiúsculas, como o Windows).
pub fn id_de(caminho: &str) -> String {
    armazem::hash_estavel(&caminho.to_lowercase())
}

/// Quando um item automático sai: captura 1 h; download .exe/.msi/.zip/.rar/.7z 2 h; outro
/// download 24 h; manual nunca. `ext` em qualquer caixa, com ou sem o ponto.
pub fn expiracao(origem: Origem, ext: &str, agora: i64) -> Option<i64> {
    match origem {
        Origem::Manual => None,
        Origem::Captura => Some(agora + VALIDADE_CAPTURA_MS),
        Origem::Download => {
            let e = ext.trim_start_matches('.').to_lowercase();
            let longo = matches!(e.as_str(), "exe" | "msi" | "zip" | "rar" | "7z");
            Some(agora + if longo { VALIDADE_INSTALADOR_MS } else { VALIDADE_DOWNLOAD_MS })
        }
    }
}

/// Instante em que o item deve sair: o menor entre a validade e "sumiu há 10 min".
fn vencimento(i: &Item) -> Option<i64> {
    let sumido = i.sumiu_desde.map(|t| t + VALIDADE_SUMIDO_MS);
    match (i.expira_em, sumido) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Próximo vencimento da lista (para o temporizador dormir até lá).
fn proximo_vencimento(lista: &[Item]) -> Option<i64> {
    lista.iter().filter_map(vencimento).min()
}

/// Atualiza `sumiu_desde` de cada item com o que o disco disse (`existe[i]`, mesma ordem da lista).
/// Devolve se algum vencimento mudou.
fn marcar_sumidos(lista: &mut [Item], existe: &[bool], agora: i64) -> bool {
    let mut mudou = false;
    for (it, ex) in lista.iter_mut().zip(existe) {
        let novo = if *ex { None } else { it.sumiu_desde.or(Some(agora)) };
        if novo != it.sumiu_desde {
            it.sumiu_desde = novo;
            mudou = true;
        }
    }
    mudou
}

/// Tira da lista os itens vencidos em `agora` e devolve-os.
fn tirar_vencidos(lista: &mut Vec<Item>, agora: i64) -> Vec<Item> {
    let (fora, dentro): (Vec<Item>, Vec<Item>) =
        std::mem::take(lista).into_iter().partition(|i| vencimento(i).is_some_and(|v| v <= agora));
    *lista = dentro;
    fora
}

/// Tira da lista os itens cujo id está em `ids` e devolve-os.
fn tirar_por_ids(lista: &mut Vec<Item>, ids: &[String]) -> Vec<Item> {
    let (fora, dentro): (Vec<Item>, Vec<Item>) =
        std::mem::take(lista).into_iter().partition(|i| ids.contains(&id_de(&i.caminho)));
    *lista = dentro;
    fora
}

/// Põe os `novos` itens na frente da lista, sem repetir caminho (o repetido não muda de lugar) e
/// respeitando o limite (o mais antigo sai). Devolve se algo mudou e os itens que saíram.
pub fn adicionar(lista: &mut Vec<Item>, novos: impl IntoIterator<Item = Item>) -> (bool, Vec<Item>) {
    let mut mudou = false;
    // Ids calculados uma vez (cada `id_de` aloca), na mesma ordem da lista.
    let mut ids: Vec<String> = lista.iter().map(|i| id_de(&i.caminho)).collect();
    for n in novos {
        if n.caminho.trim().is_empty() {
            continue;
        }
        let id = id_de(&n.caminho);
        if ids.contains(&id) {
            continue;
        }
        lista.insert(0, n);
        ids.insert(0, id);
        mudou = true;
    }
    let sobras = if lista.len() > LIMITE_ITENS { lista.split_off(LIMITE_ITENS) } else { Vec::new() };
    (mudou, sobras)
}

/// Dados de um item para a interface (sem a miniatura, que depende do estado em memória).
pub fn descrever(item: &Item) -> Value {
    let caminho = item.caminho.as_str();
    let p = Path::new(caminho);
    let meta = std::fs::metadata(p).ok();
    let pasta = meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
    let nome = p
        .file_name()
        .map_or_else(|| caminho.to_string(), |n| n.to_string_lossy().into_owned());
    let ext = if pasta {
        String::new()
    } else {
        p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
    };
    json!({
        "id": id_de(caminho),
        "nome": nome,
        "ext": ext,
        "tamanho": if pasta { 0 } else { meta.as_ref().map_or(0, std::fs::Metadata::len) },
        "existe": meta.is_some(),
        "pasta": pasta,
        "origem": item.origem.nome(),
        "expiraEm": item.expira_em,
    })
}

/// Lê o arquivo. Formato novo: `{ itens: [{ caminho, origem, expiraEm, propria }] }`; o antigo
/// (`{ caminhos: [...] }`) vira itens manuais.
fn ler_arquivo(texto: &str) -> Vec<Item> {
    let v: Value = serde_json::from_str(texto).unwrap_or(Value::Null);
    let mut lista: Vec<Item> = Vec::new();
    let ja = |lista: &[Item], c: &str| lista.iter().any(|i| i.caminho == c);
    if let Some(novos) = v["itens"].as_array() {
        for o in novos.iter().take(LIMITE_ITENS) {
            let Some(c) = o["caminho"].as_str() else { continue };
            if ja(&lista, c) {
                continue;
            }
            let origem = Origem::de(o["origem"].as_str().unwrap_or("manual"));
            let expira_em = if origem == Origem::Manual { None } else { o["expiraEm"].as_i64() };
            let propria = origem == Origem::Captura && o["propria"].as_bool() == Some(true);
            lista.push(Item { caminho: c.to_string(), origem, expira_em, propria, sumiu_desde: None });
        }
    } else if let Some(antigos) = v["caminhos"].as_array() {
        // Mantém a ordem do arquivo (já é do mais novo para o mais antigo).
        for c in antigos.iter().filter_map(Value::as_str).take(LIMITE_ITENS) {
            if !ja(&lista, c) {
                lista.push(Item::manual(c.to_string()));
            }
        }
    }
    lista
}

fn montar_arquivo(lista: &[Item]) -> Value {
    let itens: Vec<Value> = lista
        .iter()
        .map(|i| json!({ "caminho": i.caminho, "origem": i.origem.nome(), "expiraEm": i.expira_em, "propria": i.propria }))
        .collect();
    json!({ "itens": itens })
}

/// O caminho é um arquivo direto da pasta `pasta` (sem diferenciar maiúsculas)?
fn na_pasta(caminho: &str, pasta: &Path) -> bool {
    let p = Path::new(caminho);
    let (Some(pai), Some(_)) = (p.parent(), p.file_name()) else { return false };
    let norm = |x: &Path| x.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
    norm(pai) == norm(pasta)
}

// ---- estado, persistência e eventos ----

fn salvar(lista: &[Item]) {
    let json = montar_arquivo(lista).to_string();
    if let Err(e) = armazem::escrever_atomico(ARQUIVO, json.as_bytes()) {
        aviso!("prateleira", "falha ao gravar a prateleira: {e}");
    }
}

/// Pasta onde a ilha salva os PNGs de captura (`%LOCALAPPDATA%\<identificador>\capturas`).
pub fn pasta_capturas() -> Option<PathBuf> {
    armazem::pasta_dados().map(|d| d.join("capturas"))
}

/// Apaga os PNGs da ilha dentre os itens que saíram, se estiverem na pasta dela. Silencioso no log.
fn apagar_proprias(saiu: &[Item]) {
    let Some(pasta) = pasta_capturas() else { return };
    for it in saiu.iter().filter(|i| i.propria) {
        if na_pasta(&it.caminho, &pasta) {
            let _ = std::fs::remove_file(&it.caminho);
        }
    }
}

fn acordar_temporizador() {
    ACORDAR.1.notify_all();
}

fn payload(iniciar_miniaturas: bool) -> Value {
    let lista = itens().clone();
    // Metadados do disco fora de qualquer lock; o mapa de miniaturas é travado uma vez só.
    let mut descritos: Vec<Value> = lista.iter().map(descrever).collect();
    // O que o disco disse alimenta a regra "arquivo sumido sai em 10 min".
    let existem: Vec<bool> = descritos.iter().map(|v| v["existe"].as_bool() == Some(true)).collect();
    let mudou_venc = {
        let mut l = itens();
        // A lista pode ter mudado entre a cópia e agora: só aplica se ainda é a mesma.
        if l.len() == lista.len() && l.iter().zip(&lista).all(|(a, b)| a.caminho == b.caminho) {
            marcar_sumidos(&mut l, &existem, agora_ms())
        } else {
            false
        }
    };
    if mudou_venc {
        acordar_temporizador();
    }
    let mut a_gerar: Vec<(String, String)> = Vec::new();
    com_miniaturas(|m| {
        for (v, i) in descritos.iter_mut().zip(&lista) {
            let id = v["id"].as_str().unwrap_or_default().to_string();
            let url = match m.get(&id) {
                Some(Miniatura::Pronta(_)) => Some(format!("http://beiral.localhost/miniatura/{id}")),
                Some(_) => None,
                None => {
                    if iniciar_miniaturas && v["existe"].as_bool() == Some(true) {
                        m.insert(id.clone(), Miniatura::Pendente);
                        a_gerar.push((id, i.caminho.clone()));
                    }
                    None
                }
            };
            v["miniatura"] = url.map_or(Value::Null, Value::String);
        }
    });
    if !a_gerar.is_empty() {
        gerar_em_segundo_plano(a_gerar);
    }
    let mut p = json!({});
    p["itens"] = Value::Array(descritos); // sem passar pelo json! (que serializaria uma cópia)
    p
}

/// Estado atual (para `estado_inicial`); não dispara geração de miniaturas.
pub fn estado_atual() -> Value {
    payload(false)
}

fn emitir() {
    EMISSOR.emitir("prateleira", payload(true));
}

/// Carrega a prateleira do disco, limpa PNGs órfãos, sobe o temporizador de vencimentos e emite
/// o estado inicial.
pub fn iniciar(emitir_evento: Emissor) {
    let mut lista = armazem::ler_texto(ARQUIVO).map(|t| ler_arquivo(&t)).unwrap_or_default();
    info!("prateleira", "{} itens carregados", lista.len());
    // O que venceu com a ilha fechada sai já.
    let vencidos = tirar_vencidos(&mut lista, agora_ms());
    apagar_proprias(&vencidos);
    limpar_orfaos(&lista);
    if !vencidos.is_empty() {
        salvar(&lista);
    }
    *itens() = lista;
    EMISSOR.definir(emitir_evento);
    crate::registro::supervisionar("prateleira-validade", temporizador);
    emitir();
}

/// Apaga PNGs da pasta de capturas da ilha que nenhum item referencia (sobras de uma execução
/// anterior). Só mexe nessa pasta.
fn limpar_orfaos(lista: &[Item]) {
    let Some(pasta) = pasta_capturas() else { return };
    let Ok(entradas) = std::fs::read_dir(&pasta) else { return };
    for e in entradas.flatten() {
        let caminho = e.path();
        if caminho.extension().is_none_or(|x| !x.eq_ignore_ascii_case("png")) {
            continue;
        }
        let s = caminho.to_string_lossy();
        if !lista.iter().any(|i| i.caminho.eq_ignore_ascii_case(&s)) {
            let _ = std::fs::remove_file(&caminho);
        }
    }
}

/// Thread única de validade: dorme até o próximo vencimento (ou até a lista mudar) e tira o que
/// venceu. Sem vencimento pendente, dorme até a próxima mudança.
fn temporizador() {
    loop {
        let (venceu, espera) = {
            let mut l = itens();
            let agora = agora_ms();
            let fora = tirar_vencidos(&mut l, agora);
            let espera = proximo_vencimento(&l).map(|v| Duration::from_millis((v - agora).max(1) as u64));
            let copia = (!fora.is_empty()).then(|| l.clone());
            (copia.map(|c| (fora, c)), espera)
        };
        if let Some((fora, copia)) = venceu {
            apagar_proprias(&fora);
            esquecer_miniaturas(&fora.iter().map(|i| id_de(&i.caminho)).collect::<Vec<_>>());
            salvar(&copia);
            emitir();
        }
        let g = ACORDAR.0.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = ACORDAR.1.wait_timeout(g, espera.map_or(ESPERA_MAXIMA, |e| e.min(ESPERA_MAXIMA)));
    }
}

fn caminho_do_item(id: &str) -> Option<String> {
    itens().iter().find(|i| id_de(&i.caminho) == id).map(|i| i.caminho.clone())
}

fn esquecer_miniaturas(ids: &[String]) {
    com_miniaturas(|m| {
        for id in ids {
            m.remove(id);
        }
    });
}

// ---- comandos ----

pub fn adicionar_caminhos(novos: Vec<String>) {
    adicionar_itens(novos.into_iter().map(Item::manual).collect());
}

fn adicionar_itens(novos: Vec<Item>) {
    let (mudou, sobras, copia) = {
        let mut l = itens();
        let (mudou, sobras) = adicionar(&mut l, novos);
        (mudou, sobras, l.clone())
    };
    apagar_proprias(&sobras);
    esquecer_miniaturas(&sobras.iter().map(|i| id_de(&i.caminho)).collect::<Vec<_>>());
    if mudou {
        salvar(&copia);
        acordar_temporizador();
        emitir();
    }
}

/// Entrada de item automático (captura ou download). `propria` = PNG salvo pela ilha. Não repete
/// caminho já guardado. Emite `prateleira` e depois `prateleira-novo`. Devolve se entrou.
pub fn adicionar_automatico(caminho: String, origem: Origem, propria: bool) -> bool {
    let ext = Path::new(&caminho).extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let id = id_de(&caminho);
    if itens().iter().any(|i| id_de(&i.caminho) == id) {
        return false;
    }
    let novo = Item {
        caminho,
        origem,
        expira_em: expiracao(origem, &ext, agora_ms()),
        propria: propria && origem == Origem::Captura,
        sumiu_desde: None,
    };
    adicionar_itens(vec![novo]);
    let entrou = itens().iter().any(|i| id_de(&i.caminho) == id);
    if entrou {
        EMISSOR.emitir("prateleira-novo", json!({ "id": id, "origem": origem.nome() }));
    }
    entrou
}

pub fn remover(id: &str) {
    remover_varios(&[id.to_string()]);
}

/// Tira os itens `ids`; apaga os PNGs da ilha dentre eles.
fn remover_varios(ids: &[String]) {
    let (saiu, copia) = {
        let mut l = itens();
        (tirar_por_ids(&mut l, ids), l.clone())
    };
    if saiu.is_empty() {
        return;
    }
    apagar_proprias(&saiu);
    esquecer_miniaturas(ids);
    salvar(&copia);
    acordar_temporizador();
    emitir();
}

pub fn limpar() {
    let saiu = std::mem::take(&mut *itens());
    if !saiu.is_empty() {
        apagar_proprias(&saiu);
        com_miniaturas(HashMap::clear);
        salvar(&[]);
        acordar_temporizador();
        emitir();
    }
}

/// Reconfere `existe` de todos os itens e emite.
pub fn conferir() {
    emitir();
}

pub fn abrir(id: &str) -> Result<(), String> {
    let c = caminho_do_item(id).ok_or("item não está mais na prateleira")?;
    if !Path::new(&c).exists() {
        return Err("o arquivo não existe mais".into());
    }
    armazem::abrir_com_shell(&c)
}

/// Abre o Explorer com o item selecionado.
pub fn mostrar(id: &str) -> Result<(), String> {
    let c = caminho_do_item(id).ok_or("item não está mais na prateleira")?;
    if !Path::new(&c).exists() {
        return Err("o arquivo não existe mais".into());
    }
    com_mta();
    let pidl = Pidl::de(&c).map_err(|e| format!("não foi possível localizar o item ({})", hr(&e)))?;
    // SAFETY: `pidl` é válido enquanto a variável vive (liberado no Drop, depois da chamada).
    unsafe { SHOpenFolderAndSelectItems(pidl.ptr(), None, 0) }.map_err(|e| format!("o Explorer não abriu ({})", hr(&e)))
}

// ---- arrastar para dentro (eventos de drop da janela) ----

fn emitir_arrasto(fase: &str, quantos: usize) {
    EMISSOR.emitir("arrasto-arquivo", json!({ "fase": fase, "quantos": quantos }));
}

/// Eventos de arrastar-e-soltar da janela do Tauri.
pub fn ao_arrasto(evento: &DragDropEvent) {
    if ARRASTANDO.load(Ordering::Relaxed) {
        // Arrasto nosso passando pela nossa janela: soltar aqui = o item fica onde está.
        if matches!(evento, DragDropEvent::Drop { .. }) {
            SOLTOU_NA_ILHA.store(true, Ordering::Release);
        }
        return;
    }
    match evento {
        DragDropEvent::Enter { paths, .. } => emitir_arrasto("entrou", paths.len()),
        DragDropEvent::Leave => emitir_arrasto("saiu", 0),
        DragDropEvent::Drop { paths, .. } => {
            emitir_arrasto("soltou", paths.len());
            adicionar_caminhos(paths.iter().map(|p| p.to_string_lossy().into_owned()).collect());
        }
        _ => {}
    }
}

// ---- arrastar para fora (OLE nativo, ver `arrasto.rs`) ----

/// Bandeja literal: só se oferece COPIAR (o original nunca muda de lugar).
/// Depois de um drop aceito FORA da ilha o item sai ("foi pego"); cancelado ou solto sobre a
/// própria ilha, fica.
fn sai_da_prateleira(efeito: Efeito, soltou_na_ilha: bool) -> bool {
    efeito != Efeito::Nenhum && !soltou_na_ilha
}

/// Arrastar PARA FORA: o DoDragDrop roda na thread da janela; o comando volta logo.
pub fn arrastar(janela: &WebviewWindow, ids: &[String]) -> Result<(), String> {
    let pares: Vec<(String, String)> = {
        let l = itens();
        ids.iter().filter_map(|id| l.iter().find(|i| id_de(&i.caminho) == *id).map(|i| (id.clone(), i.caminho.clone()))).collect()
    };
    // Conferência no disco fora do lock.
    let pares: Vec<(String, String)> = pares.into_iter().filter(|(_, c)| Path::new(c).exists()).collect();
    if pares.is_empty() {
        return Err("nenhum dos itens existe mais".into());
    }
    // HWND não é Send: vai como número (a janela vive até o fim do processo).
    let hwnd = janela.hwnd().map_err(|e| format!("janela indisponível: {e}"))?.0 as isize;
    if ARRASTANDO.swap(true, Ordering::AcqRel) {
        return Err("já há um arrasto em andamento".into());
    }
    SOLTOU_NA_ILHA.store(false, Ordering::Release);
    let r = janela.run_on_main_thread(move || {
        // Botão já solto (o pedido chegou tarde): não começa, senão soltaria onde o cursor estiver.
        let efeito = if arrasto::botao_principal_apertado() {
            let caminhos: Vec<&str> = pares.iter().map(|(_, c)| c.as_str()).collect();
            arrasto::arrastar_arquivos(HWND(hwnd as *mut _), &caminhos)
        } else {
            Ok(Efeito::Nenhum)
        };
        let na_ilha = SOLTOU_NA_ILHA.swap(false, Ordering::AcqRel);
        ARRASTANDO.store(false, Ordering::Release);
        match efeito {
            Ok(e) => depois_do_arrasto(pares, e, na_ilha),
            Err(e) => aviso!("prateleira", "arrasto para fora falhou: {e}"),
        }
    });
    if let Err(e) = r {
        ARRASTANDO.store(false, Ordering::Release);
        return Err(format!("não foi possível iniciar o arrasto: {e}"));
    }
    Ok(())
}

/// Aplica o resultado do arrasto fora da thread da janela (disco e JSON). O item sai na hora; o
/// PNG da ilha só é apagado depois de `ATRASO_APAGAR_ARRASTADO`, porque o destino (Explorer, app)
/// pode ainda estar lendo o arquivo para copiar.
fn depois_do_arrasto(pares: Vec<(String, String)>, efeito: Efeito, na_ilha: bool) {
    debug!("prateleira", "arrasto para fora terminou: {efeito:?}, na ilha: {na_ilha}");
    if !sai_da_prateleira(efeito, na_ilha) {
        return;
    }
    let r = std::thread::Builder::new().name("prateleira-arrasto".into()).spawn(move || {
        let ids: Vec<String> = pares.into_iter().map(|(id, _)| id).collect();
        // Retira da lista sem apagar o PNG agora.
        let (saiu, copia) = {
            let mut l = itens();
            (tirar_por_ids(&mut l, &ids), l.clone())
        };
        if saiu.is_empty() {
            return;
        }
        esquecer_miniaturas(&ids);
        salvar(&copia);
        acordar_temporizador();
        emitir();
        if saiu.iter().any(|i| i.propria) {
            std::thread::sleep(ATRASO_APAGAR_ARRASTADO);
            apagar_proprias(&saiu);
        }
    });
    if let Err(e) = r {
        aviso!("prateleira", "não foi possível criar a thread do arrasto: {e}");
    }
}

// ---- miniaturas ----

/// Serve `/miniatura/<id>` para o protocolo `ilha`: (status, tipo, corpo).
pub fn servir_miniatura(caminho: &str) -> (u16, &'static str, Vec<u8>) {
    let achada = caminho
        .strip_prefix("/miniatura/")
        .and_then(|id| com_miniaturas(|m| if let Some(Miniatura::Pronta(b)) = m.get(id) { Some(Arc::clone(b)) } else { None }));
    match achada {
        Some(b) => (200, "image/png", (*b).clone()),
        None => (404, "text/plain", Vec::new()),
    }
}

fn gerar_em_segundo_plano(pendentes: Vec<(String, String)>) {
    let r = std::thread::Builder::new().name("prateleira-miniaturas".into()).spawn(move || {
        // Várias miniaturas seguidas (arranque, soltar vários arquivos) viram poucos eventos: emite
        // no máximo a cada `JUNTAR` e sempre ao terminar a fila.
        const JUNTAR: Duration = Duration::from_millis(250);
        let mut ult_emissao: Option<std::time::Instant> = None;
        let mut pendente = false;
        for (id, caminho) in pendentes {
            let png = gerar_png(&caminho);
            // O item pode ter saído da prateleira enquanto geramos.
            let ainda = com_miniaturas(|m| {
                if !m.contains_key(&id) {
                    return false;
                }
                match png {
                    Ok(b) => m.insert(id.clone(), Miniatura::Pronta(Arc::new(b))),
                    Err(e) => {
                        debug!("prateleira", "sem miniatura: {e}");
                        m.insert(id.clone(), Miniatura::Falhou)
                    }
                };
                true
            });
            pendente |= ainda;
            if pendente && ult_emissao.is_none_or(|t| t.elapsed() >= JUNTAR) {
                EMISSOR.emitir("prateleira", payload(false));
                ult_emissao = Some(std::time::Instant::now());
                pendente = false;
            }
        }
        if pendente {
            EMISSOR.emitir("prateleira", payload(false));
        }
    });
    if let Err(e) = r {
        aviso!("prateleira", "não foi possível criar a thread de miniaturas: {e}");
    }
}

pub(crate) fn codificar_png(rgba: &[u8], largura: u32, altura: u32) -> Result<Vec<u8>, String> {
    let mut saida = Vec::new();
    let mut enc = png::Encoder::new(&mut saida, largura, altura);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(|e| e.to_string())?;
    w.write_image_data(rgba).map_err(|e| e.to_string())?;
    w.finish().map_err(|e| e.to_string())?;
    Ok(saida)
}

/// BGRA (com a linha de cima primeiro) -> RGBA. Se o bitmap não traz alfa (tudo zero), fica opaco.
pub(crate) fn bgra_para_rgba(mut px: Vec<u8>) -> Vec<u8> {
    let sem_alfa = px.as_chunks::<4>().0.iter().all(|p| p[3] == 0);
    for p in px.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        if sem_alfa {
            p[3] = 255;
        }
    }
    px
}

fn gerar_png(caminho: &str) -> Result<Vec<u8>, String> {
    com_mta();
    let nome = HSTRING::from(caminho);
    // SAFETY: `nome` vive durante a chamada; o shell devolve a interface pedida.
    let fabrica: IShellItemImageFactory =
        unsafe { SHCreateItemFromParsingName(&nome, None) }.map_err(|e| format!("item do shell: {}", hr(&e)))?;
    // SAFETY: chamada COM simples sobre a interface acima.
    let bmp = unsafe { fabrica.GetImage(SIZE { cx: LADO_MINIATURA, cy: LADO_MINIATURA }, SIIGBF_RESIZETOFIT) }
        .map_err(|e| format!("GetImage: {}", hr(&e)))?;
    let resultado = bitmap_para_png(bmp);
    // SAFETY: HBITMAP devolvido por GetImage e ainda não liberado; passa a ser deletado só aqui.
    let _ = unsafe { DeleteObject(HGDIOBJ(bmp.0)) };
    resultado
}

fn bitmap_para_png(bmp: windows::Win32::Graphics::Gdi::HBITMAP) -> Result<Vec<u8>, String> {
    let mut info = BITMAP::default();
    // SAFETY: `info` tem o tamanho informado; `bmp` é um HBITMAP válido.
    let n = unsafe { GetObjectW(HGDIOBJ(bmp.0), size_of::<BITMAP>() as i32, Some((&mut info as *mut BITMAP).cast())) };
    if n == 0 || info.bmWidth <= 0 || info.bmHeight <= 0 || info.bmWidth > 1024 || info.bmHeight > 1024 {
        return Err("bitmap inválido".into());
    }
    let (l, a) = (info.bmWidth as u32, info.bmHeight as u32);
    let mut cab = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: l as i32,
            biHeight: -(a as i32), // negativo = linha de cima primeiro
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut buf = vec![0u8; (l * a * 4) as usize];
    // SAFETY: DC da tela obtido e devolvido nesta função; `buf` tem l*a*4 bytes, o que o GetDIBits escreve.
    let linhas = unsafe {
        let dc = GetDC(None);
        let r = GetDIBits(dc, bmp, 0, a, Some(buf.as_mut_ptr().cast()), &mut cab, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        r
    };
    if linhas == 0 {
        return Err("GetDIBits falhou".into());
    }
    codificar_png(&bgra_para_rgba(buf), l, a)
}

#[cfg(test)]
mod testes {
    use super::*;

    fn s(x: &str) -> String {
        x.to_string()
    }

    fn m(c: &str) -> Item {
        Item::manual(s(c))
    }

    fn auto(c: &str, origem: Origem, expira: i64) -> Item {
        Item { caminho: s(c), origem, expira_em: Some(expira), propria: false, sumiu_desde: None }
    }

    fn caminhos(l: &[Item]) -> Vec<String> {
        l.iter().map(|i| i.caminho.clone()).collect()
    }

    #[test]
    fn id_ignora_maiusculas_e_e_estavel() {
        assert_eq!(id_de(r"C:\Pasta\Foto.PNG"), id_de(r"c:\pasta\foto.png"));
        assert_ne!(id_de(r"C:\a"), id_de(r"C:\b"));
    }

    #[test]
    fn adicionar_sem_duplicar_e_mais_novo_primeiro() {
        let mut l = Vec::new();
        let (mudou, _) = adicionar(&mut l, [m(r"C:\a.txt"), m(r"C:\b.txt")]);
        assert!(mudou);
        assert_eq!(caminhos(&l), vec![s(r"C:\b.txt"), s(r"C:\a.txt")]);
        let (mudou, _) = adicionar(&mut l, [m(r"c:\A.TXT"), m("  ")]);
        assert!(!mudou, "repetido (outra caixa) e vazio não entram");
        assert_eq!(l.len(), 2);
    }

    #[test]
    fn limite_de_30_derruba_o_mais_antigo() {
        let mut l = Vec::new();
        let todos: Vec<Item> = (0..35).map(|i| m(&format!(r"C:\f{i}.txt"))).collect();
        let (_, sobras) = adicionar(&mut l, todos);
        assert_eq!(l.len(), LIMITE_ITENS);
        assert_eq!(sobras.len(), 5);
        assert_eq!(l[0].caminho, r"C:\f34.txt");
        assert!(sobras.iter().any(|i| i.caminho == r"C:\f0.txt"));
    }

    #[test]
    fn descreve_arquivo_pasta_e_ausente() {
        let dir = std::env::temp_dir().join(format!("beiral-teste-prateleira-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let arq = dir.join("Relatorio.PDF");
        std::fs::write(&arq, b"12345").expect("grava");
        let v = descrever(&auto(&arq.to_string_lossy(), Origem::Download, 99));
        assert_eq!(v["nome"], "Relatorio.PDF");
        assert_eq!(v["ext"], "pdf");
        assert_eq!(v["tamanho"], 5);
        assert_eq!(v["existe"], true);
        assert_eq!(v["pasta"], false);
        assert_eq!(v["origem"], "download");
        assert_eq!(v["expiraEm"], 99);
        let p = descrever(&m(&dir.to_string_lossy()));
        assert_eq!(p["pasta"], true);
        assert_eq!(p["tamanho"], 0);
        assert_eq!(p["ext"], "");
        assert_eq!(p["origem"], "manual");
        assert!(p["expiraEm"].is_null());
        let _ = std::fs::remove_dir_all(&dir);
        let f = descrever(&m(&arq.to_string_lossy()));
        assert_eq!(f["existe"], false);
        assert_eq!(f["tamanho"], 0);
    }

    #[test]
    fn arquivo_corrompido_vira_prateleira_vazia() {
        assert!(ler_arquivo("isto não é json").is_empty());
        assert!(ler_arquivo("{}").is_empty());
    }

    #[test]
    fn formato_antigo_migra_para_manual() {
        let v = ler_arquivo(r#"{"caminhos":["C:\\a","C:\\a",3,"C:\\b"]}"#);
        assert_eq!(caminhos(&v), vec![s(r"C:\a"), s(r"C:\b")]);
        assert!(v.iter().all(|i| i.origem == Origem::Manual && i.expira_em.is_none() && !i.propria));
    }

    #[test]
    fn formato_novo_ida_e_volta() {
        let mut propria = auto(r"C:\x\cap.png", Origem::Captura, 5000);
        propria.propria = true;
        let lista = vec![propria, auto(r"C:\d\a.zip", Origem::Download, 7000), m(r"C:\m.txt")];
        let texto = montar_arquivo(&lista).to_string();
        assert_eq!(ler_arquivo(&texto), lista);
        // Manual nunca expira, mesmo se o arquivo disser outra coisa; "propria" só vale para captura.
        let v = ler_arquivo(r#"{"itens":[{"caminho":"C:\\a","origem":"manual","expiraEm":5,"propria":true},{"caminho":"C:\\b","origem":"download","propria":true}]}"#);
        assert_eq!(v[0].expira_em, None);
        assert!(!v[0].propria && !v[1].propria);
    }

    #[test]
    fn regras_de_expiracao() {
        let t = 1_000;
        assert_eq!(expiracao(Origem::Manual, "pdf", t), None);
        assert_eq!(expiracao(Origem::Captura, "png", t), Some(t + 3_600_000));
        for e in ["exe", "MSI", ".zip", "rar", "7z"] {
            assert_eq!(expiracao(Origem::Download, e, t), Some(t + 7_200_000), "{e}");
        }
        for e in ["pdf", "png", "", "iso"] {
            assert_eq!(expiracao(Origem::Download, e, t), Some(t + 86_400_000), "{e}");
        }
    }

    #[test]
    fn vencimento_considera_validade_e_arquivo_sumido() {
        let mut i = auto(r"C:\a", Origem::Download, 10_000_000);
        assert_eq!(vencimento(&i), Some(10_000_000));
        i.sumiu_desde = Some(1_000_000);
        assert_eq!(vencimento(&i), Some(1_000_000 + VALIDADE_SUMIDO_MS), "sumido antes da validade");
        i.sumiu_desde = Some(9_900_000);
        assert_eq!(vencimento(&i), Some(10_000_000), "validade antes de 10 min de sumido");
        // Manual presente nunca vence; manual sumido vence em 10 min.
        let mut man = m(r"C:\m");
        assert_eq!(vencimento(&man), None);
        man.sumiu_desde = Some(500);
        assert_eq!(vencimento(&man), Some(500 + VALIDADE_SUMIDO_MS));
    }

    #[test]
    fn proximo_vencimento_e_vencidos() {
        let mut lista = vec![auto(r"C:\a", Origem::Captura, 300), m(r"C:\m"), auto(r"C:\b", Origem::Download, 100)];
        assert_eq!(proximo_vencimento(&lista), Some(100));
        assert_eq!(proximo_vencimento(&[m(r"C:\m")]), None);
        let fora = tirar_vencidos(&mut lista, 200);
        assert_eq!(caminhos(&fora), vec![s(r"C:\b")]);
        assert_eq!(caminhos(&lista), vec![s(r"C:\a"), s(r"C:\m")]);
        assert!(tirar_vencidos(&mut lista, 299).is_empty());
        assert_eq!(tirar_vencidos(&mut lista, 300).len(), 1, "no instante exato já venceu");
    }

    #[test]
    fn marca_e_desmarca_sumidos() {
        let mut lista = vec![m(r"C:\a"), m(r"C:\b")];
        assert!(marcar_sumidos(&mut lista, &[true, false], 1_000));
        assert_eq!(lista[0].sumiu_desde, None);
        assert_eq!(lista[1].sumiu_desde, Some(1_000));
        // Continua sumido: a data da primeira detecção é mantida.
        assert!(!marcar_sumidos(&mut lista, &[true, false], 5_000));
        assert_eq!(lista[1].sumiu_desde, Some(1_000));
        // Voltou: limpa.
        assert!(marcar_sumidos(&mut lista, &[true, true], 6_000));
        assert_eq!(lista[1].sumiu_desde, None);
    }

    #[test]
    fn so_apaga_na_pasta_de_capturas() {
        let pasta = Path::new(r"C:\Users\x\AppData\Local\Beiral\capturas");
        assert!(na_pasta(r"C:\Users\x\AppData\Local\Beiral\capturas\captura-1.png", pasta));
        assert!(na_pasta(r"c:\users\X\appdata\local\beiral\CAPTURAS\a.png", pasta));
        assert!(!na_pasta(r"C:\Users\x\Downloads\a.png", pasta));
        assert!(!na_pasta(r"C:\Users\x\AppData\Local\Beiral\capturas\sub\a.png", pasta));
        assert!(!na_pasta(r"C:\Users\x\AppData\Local\Beiral\capturas", pasta));
        assert!(!na_pasta(r"C:\Users\x\AppData\Local\Beiral\capturas\..\prateleira.json", pasta));
    }

    #[test]
    fn bgra_vira_rgba() {
        assert_eq!(bgra_para_rgba(vec![1, 2, 3, 4]), vec![3, 2, 1, 4]);
        assert_eq!(bgra_para_rgba(vec![1, 2, 3, 0]), vec![3, 2, 1, 255], "sem alfa fica opaco");
    }

    #[test]
    fn bandeja_literal_so_sai_se_pego_fora_da_ilha() {
        // Drop aceito fora da ilha: sai.
        assert!(sai_da_prateleira(Efeito::Copiou, false));
        // Cancelado: fica.
        assert!(!sai_da_prateleira(Efeito::Nenhum, false));
        // Solto sobre a própria ilha: fica, mesmo com efeito aceito.
        assert!(!sai_da_prateleira(Efeito::Copiou, true));
        assert!(!sai_da_prateleira(Efeito::Nenhum, true));
    }

    #[test]
    fn miniatura_ausente_da_404() {
        assert_eq!(servir_miniatura("/miniatura/inexistente").0, 404);
        assert_eq!(servir_miniatura("/capa/1").0, 404);
    }
}
