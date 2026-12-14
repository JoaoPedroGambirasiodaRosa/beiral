//! Capturas de tela e downloads entram sozinhos na prateleira (origem `captura` e `download`).
//!
//! Tudo por evento, sem varredura periódica:
//! - `ReadDirectoryChangesW` (síncrono, uma thread supervisionada por pasta) na pasta de capturas
//!   de tela do usuário (`FOLDERID_Screenshots`; se o Windows não souber, `Imagens\Capturas de
//!   Tela`) e em Downloads (`FOLDERID_Downloads`). Só nomes (criou/renomeou/apagou).
//! - Arquivo novo só entra depois de estável: não é temporário (`.crdownload`, `.part`, `.tmp`,
//!   `.download`...), nenhum outro processo o mantém aberto e o tamanho não mudou em ~1 s. A
//!   verificação roda numa thread curta por arquivo (1 consulta por segundo, só enquanto pendente).
//!   A sonda abre com acesso DELETE e compartilhamento total, então nunca bloqueia quem escreve.
//! - Print só na área de transferência: janela só de mensagens com `AddClipboardFormatListener`.
//!   Quando aparece imagem (PNG ou CF_DIB), espera 2,2 s; se NÃO chegou arquivo novo na pasta de
//!   capturas de tela nessa janela, salva um PNG em `%LOCALAPPDATA%\<identificador>\capturas` e adiciona com
//!   origem `captura` (marcado como "da ilha", apagado quando o item sai).
//!
//! Privacidade: nomes, caminhos e conteúdo nunca vão ao log (só contagens e erros do sistema).

use crate::config::{self, Opcao};
use crate::prateleira::{self, Origem};
use crate::registro::hr;
use crate::win::com_mta;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_LOCK_VIOLATION, ERROR_PATH_NOT_FOUND, ERROR_SHARING_VIOLATION, HANDLE, HWND,
    LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, RemoveClipboardFormatListener,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5};
use windows::Win32::UI::Shell::{
    SHGetKnownFolderPath, FOLDERID_Downloads, FOLDERID_Pictures, FOLDERID_Screenshots, KF_FLAG_DONT_VERIFY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, RegisterClassW, TranslateMessage,
    HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLIPBOARDUPDATE, WNDCLASSW,
};

/// Ação de `FILE_NOTIFY_INFORMATION`.
const ACAO_CRIOU: u32 = 1;
const ACAO_APAGOU: u32 = 2;
const ACAO_RENOMEOU_DE: u32 = 4;
const ACAO_RENOMEOU_PARA: u32 = 5;

/// Prazo de uma imagem na área de transferência esperar o arquivo da Ferramenta de Captura.
const ESPERA_AREA: Duration = Duration::from_millis(2200);
/// O arquivo novo na pasta de capturas "explica" a imagem da área de transferência por esse tempo.
const JANELA_ARQUIVO_MS: i64 = 2000;
/// Desiste de um arquivo que não estabiliza depois disso (download direto muito longo).
const ESPERA_ESTAVEL_MAXIMA: Duration = Duration::from_secs(20 * 60);
const MAX_VERIFICACOES: usize = 8;
/// Teto de bytes aceitos da área de transferência (imagem enorme não vira PNG).
const MAX_BYTES_IMAGEM: usize = 256 * 1024 * 1024;
const MAX_PIXELS: u64 = 60_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pasta {
    CapturasDeTela,
    Downloads,
}

impl Pasta {
    fn origem(self) -> Origem {
        match self {
            Pasta::CapturasDeTela => Origem::Captura,
            Pasta::Downloads => Origem::Download,
        }
    }

    fn opcao(self) -> Opcao {
        match self {
            Pasta::CapturasDeTela => Opcao::Capturas,
            Pasta::Downloads => Opcao::Downloads,
        }
    }
}

// ---- lógica pura ----

/// Extensões de arquivo ainda em escrita (ou lixo de download) que nunca entram.
const TEMPORARIAS: [&str; 8] = ["crdownload", "part", "tmp", "download", "partial", "opdownload", "temp", "filepart"];
const IMAGENS: [&str; 6] = ["png", "jpg", "jpeg", "bmp", "gif", "webp"];

/// O arquivo `nome` (só o nome, sem pasta) deve ser ignorado? Temporários de download, ocultos
/// por convenção, arquivos do sistema e, na pasta de capturas, tudo que não é imagem.
fn deve_ignorar(nome: &str, pasta: Pasta) -> bool {
    let n = nome.trim();
    if n.is_empty() || n.starts_with('.') || n.starts_with("~$") || n.ends_with('~') {
        return true;
    }
    let baixo = n.to_lowercase();
    if baixo == "desktop.ini" || baixo == "thumbs.db" {
        return true;
    }
    let ext = Path::new(&baixo).extension().and_then(|e| e.to_str()).unwrap_or("").to_string();
    if TEMPORARIAS.contains(&ext.as_str()) {
        return true;
    }
    pasta == Pasta::CapturasDeTela && !IMAGENS.contains(&ext.as_str())
}

/// Um item de `FILE_NOTIFY_INFORMATION`: (ação, nome relativo à pasta).
fn analisar_buffer(buf: &[u8]) -> Vec<(u32, String)> {
    let ler_u32 = |p: usize| buf.get(p..p + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let mut saida = Vec::new();
    let mut pos = 0usize;
    while let (Some(proximo), Some(acao), Some(bytes_nome)) = (ler_u32(pos), ler_u32(pos + 4), ler_u32(pos + 8)) {
        let ini = pos + 12;
        let fim = ini + bytes_nome as usize;
        if bytes_nome % 2 != 0 || fim > buf.len() {
            break;
        }
        let unidades: Vec<u16> = buf[ini..fim].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        saida.push((acao, String::from_utf16_lossy(&unidades)));
        if proximo == 0 {
            break;
        }
        pos += proximo as usize;
    }
    saida
}

/// Um arquivo de captura apareceu na pasta há pouco o bastante para "explicar" a imagem da área
/// de transferência detectada em `evento_ms`? (`ultimo_arquivo_ms` = 0 se nunca.)
fn arquivo_explica_a_imagem(ultimo_arquivo_ms: i64, evento_ms: i64) -> bool {
    ultimo_arquivo_ms > 0 && ultimo_arquivo_ms >= evento_ms - JANELA_ARQUIVO_MS
}

/// DIB (BITMAPINFOHEADER/V4/V5 seguido dos pixels, como vem da área de transferência) -> RGBA.
/// Aceita 24 e 32 bpp sem paleta (BI_RGB ou BI_BITFIELDS com máscaras BGRA padrão).
fn dib_para_rgba(dib: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let u32_em = |p: usize| dib.get(p..p + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let tam_cab = u32_em(0)? as usize;
    if tam_cab < 40 || tam_cab > dib.len() {
        return None;
    }
    let largura = u32_em(4)? as i32;
    let altura_bruta = u32_em(8)? as i32;
    let bits = dib.get(14..16).map(|b| u16::from_le_bytes([b[0], b[1]]))?;
    let compressao = u32_em(16)?;
    let cores_usadas = u32_em(32)? as usize;
    if largura <= 0 || altura_bruta == 0 || !(bits == 24 || bits == 32) || !(compressao == 0 || compressao == 3) {
        return None;
    }
    let (l, a) = (largura as u32, altura_bruta.unsigned_abs());
    if u64::from(l) * u64::from(a) > MAX_PIXELS {
        return None;
    }
    let de_baixo_para_cima = altura_bruta > 0;
    // Máscaras: no cabeçalho de 40 bytes vêm logo depois (12 bytes); nos V4/V5 já estão no cabeçalho.
    let mascaras = if compressao == 3 && tam_cab == 40 { 12 } else { 0 };
    let inicio = tam_cab + mascaras + cores_usadas * 4;
    let bytes_px = usize::from(bits / 8);
    let linha = (l as usize * bytes_px).div_ceil(4) * 4;
    let total = linha.checked_mul(a as usize)?;
    let px = dib.get(inicio..inicio.checked_add(total)?)?;
    let mut bgra = Vec::with_capacity(l as usize * a as usize * 4);
    for y in 0..a as usize {
        let origem_y = if de_baixo_para_cima { a as usize - 1 - y } else { y };
        let linha_px = &px[origem_y * linha..origem_y * linha + l as usize * bytes_px];
        for p in linha_px.chunks_exact(bytes_px) {
            bgra.extend_from_slice(&[p[0], p[1], p[2], if bytes_px == 4 { p[3] } else { 255 }]);
        }
    }
    Some((l, a, prateleira::bgra_para_rgba(bgra)))
}

/// Nome do PNG salvo pela ilha: `captura-AAAAMMDD-HHMMSS.png` (hora local), com sufixo se repetir.
fn nome_do_png(agora: chrono::DateTime<chrono::Local>, existe: impl Fn(&str) -> bool) -> String {
    let base = format!("captura-{}", agora.format("%Y%m%d-%H%M%S"));
    let mut nome = format!("{base}.png");
    let mut n = 2;
    while existe(&nome) {
        nome = format!("{base}-{n}.png");
        n += 1;
    }
    nome
}

fn hash_bytes(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for x in b {
        h ^= u64::from(*x);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

// ---- pastas conhecidas ----

fn pasta_conhecida(id: &windows::core::GUID) -> Option<PathBuf> {
    // SAFETY: `id` válido durante a chamada; o shell devolve uma string que liberamos abaixo.
    let p = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None) }.ok()?;
    // SAFETY: `p` é uma string terminada em nulo devolvida pelo shell.
    let s = unsafe { p.to_string() }.ok();
    // SAFETY: memória do alocador COM, liberada uma única vez.
    unsafe { windows::Win32::System::Com::CoTaskMemFree(Some(p.0.cast_const().cast())) };
    s.filter(|s| !s.is_empty()).map(PathBuf::from)
}

/// Pasta de capturas de tela do usuário; cria se ainda não existir (o Windows cria no primeiro
/// print, e sem a pasta não há como observar por evento).
fn pasta_de_capturas_de_tela() -> Option<PathBuf> {
    let p = pasta_conhecida(&FOLDERID_Screenshots)
        .or_else(|| pasta_conhecida(&FOLDERID_Pictures).map(|i| i.join("Capturas de Tela")))?;
    if !p.exists() && std::fs::create_dir_all(&p).is_err() {
        return None;
    }
    Some(p)
}

fn pasta_de_downloads() -> Option<PathBuf> {
    pasta_conhecida(&FOLDERID_Downloads).filter(|p| p.is_dir())
}

// ---- observação de pastas ----

/// Handle de diretório fechado no Drop.
struct DirAberto(HANDLE);

impl Drop for DirAberto {
    fn drop(&mut self) {
        // SAFETY: handle aberto em `abrir_diretorio` e fechado só aqui.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn abrir_diretorio(p: &Path) -> windows::core::Result<DirAberto> {
    let nome = HSTRING::from(p.as_os_str());
    // SAFETY: `nome` vive durante a chamada; FILE_FLAG_BACKUP_SEMANTICS é exigido para abrir diretório.
    let h = unsafe {
        CreateFileW(
            &nome,
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }?;
    Ok(DirAberto(h))
}

/// Observa a pasta para sempre (a thread vive até o fim do processo). Se a pasta some ou a leitura
/// falha, tenta de novo a cada 30 s (só enquanto falha).
fn observar(pasta: Pasta, caminho: PathBuf) {
    // Buffer alinhado a 4 bytes (FILE_NOTIFY_INFORMATION tem campos u32).
    let mut buf = vec![0u32; 16 * 1024];
    loop {
        let dir = match abrir_diretorio(&caminho) {
            Ok(d) => d,
            Err(e) => {
                aviso!("capturas", "não foi possível observar {pasta:?}: {}", hr(&e));
                std::thread::sleep(Duration::from_secs(30));
                continue;
            }
        };
        loop {
            let mut bytes = 0u32;
            // SAFETY: `buf` tem 64 KB e vive durante a chamada; chamada síncrona (sem OVERLAPPED).
            let r = unsafe {
                ReadDirectoryChangesW(
                    dir.0,
                    buf.as_mut_ptr().cast(),
                    (buf.len() * 4) as u32,
                    false,
                    FILE_NOTIFY_CHANGE_FILE_NAME,
                    Some(&mut bytes),
                    None,
                    None,
                )
            };
            if let Err(e) = r {
                aviso!("capturas", "leitura de {pasta:?} falhou: {}; tentando de novo", hr(&e));
                break;
            }
            if bytes == 0 {
                continue; // estouro do buffer: eventos perdidos; segue
            }
            // SAFETY: o Windows escreveu `bytes` bytes no início de `buf`.
            let escrito = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), (bytes as usize).min(buf.len() * 4)) };
            tratar_eventos(pasta, &caminho, analisar_buffer(escrito));
        }
        drop(dir);
        std::thread::sleep(Duration::from_secs(30));
    }
}

fn agora_ms() -> i64 {
    crate::tipos::agora_ms()
}

/// Instante (ms) do último arquivo novo na pasta de capturas de tela.
static ULTIMO_ARQUIVO_CAPTURA: AtomicI64 = AtomicI64::new(0);
/// Caminhos em verificação de estabilidade (não repete).
static PENDENTES: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static VERIFICANDO: AtomicUsize = AtomicUsize::new(0);

fn tratar_eventos(pasta: Pasta, dir: &Path, eventos: Vec<(u32, String)>) {
    let mut sumiu = false;
    for (acao, nome) in eventos {
        match acao {
            ACAO_CRIOU | ACAO_RENOMEOU_PARA => {
                if deve_ignorar(&nome, pasta) {
                    continue;
                }
                if pasta == Pasta::CapturasDeTela {
                    ULTIMO_ARQUIVO_CAPTURA.store(agora_ms(), Ordering::Release);
                }
                if config::ligada(pasta.opcao()) {
                    candidatar(pasta, dir.join(&nome));
                }
            }
            // Arquivo saiu da pasta (apagado, movido, ou renomeado para outro nome): a prateleira
            // reconfere `existe` (o que inicia a contagem de 10 min do item sumido).
            ACAO_APAGOU | ACAO_RENOMEOU_DE if !deve_ignorar(&nome, pasta) => sumiu = true,
            _ => {}
        }
    }
    if sumiu {
        prateleira::conferir();
    }
}

fn candidatar(pasta: Pasta, caminho: PathBuf) {
    let chave = caminho.to_string_lossy().to_lowercase();
    {
        let mut g = PENDENTES.lock().unwrap_or_else(PoisonError::into_inner);
        if !g.get_or_insert_with(HashSet::new).insert(chave.clone()) {
            return; // já em verificação
        }
    }
    if VERIFICANDO.fetch_add(1, Ordering::AcqRel) >= MAX_VERIFICACOES {
        VERIFICANDO.fetch_sub(1, Ordering::AcqRel);
        PENDENTES.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(HashSet::new).remove(&chave);
        return;
    }
    let r = std::thread::Builder::new().name("capturas-estavel".into()).spawn(move || {
        if esperar_estavel(&caminho) && !caminho.is_dir() {
            prateleira::adicionar_automatico(caminho.to_string_lossy().into_owned(), pasta.origem(), false);
        }
        VERIFICANDO.fetch_sub(1, Ordering::AcqRel);
        PENDENTES.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(HashSet::new).remove(&chave);
    });
    if let Err(e) = r {
        VERIFICANDO.fetch_sub(1, Ordering::AcqRel);
        aviso!("capturas", "não foi possível criar a thread de verificação: {e}");
    }
}

/// O arquivo está em uso por outro processo (sem compartilhar DELETE)? `Some(false)` = livre,
/// `None` = o arquivo não existe mais. A sonda não bloqueia ninguém (compartilhamento total).
fn em_uso(caminho: &Path) -> Option<bool> {
    let nome = HSTRING::from(caminho.as_os_str());
    const DELETE: u32 = 0x0001_0000;
    // SAFETY: `nome` vive durante a chamada.
    let r = unsafe {
        CreateFileW(&nome, DELETE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, Default::default(), None)
    };
    match r {
        Ok(h) => {
            // SAFETY: handle aberto acima.
            let _ = unsafe { CloseHandle(h) };
            Some(false)
        }
        Err(e) => {
            let c = e.code();
            if c == ERROR_SHARING_VIOLATION.to_hresult() || c == ERROR_LOCK_VIOLATION.to_hresult() {
                Some(true)
            } else if c == ERROR_FILE_NOT_FOUND.to_hresult() || c == ERROR_PATH_NOT_FOUND.to_hresult() {
                None
            } else {
                Some(false) // sem permissão de DELETE (somente leitura etc.): vale só o tamanho
            }
        }
    }
}

/// Espera o arquivo ficar estável: livre e com o mesmo tamanho em duas leituras 1 s distantes.
/// `false` se sumiu ou não estabilizou em `ESPERA_ESTAVEL_MAXIMA`.
fn esperar_estavel(caminho: &Path) -> bool {
    let inicio = Instant::now();
    let mut ultimo: Option<u64> = None;
    while inicio.elapsed() < ESPERA_ESTAVEL_MAXIMA {
        match em_uso(caminho) {
            None => return false,
            Some(true) => ultimo = None,
            Some(false) => {
                let Ok(meta) = std::fs::metadata(caminho) else { return false };
                if ultimo == Some(meta.len()) {
                    return true;
                }
                ultimo = Some(meta.len());
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    false
}

// ---- área de transferência ----

static AREA_PENDENTE: AtomicBool = AtomicBool::new(false);
static ULTIMO_HASH_AREA: Mutex<u64> = Mutex::new(0);

/// Há imagem na área de transferência (PNG registrado ou DIB)?
fn ha_imagem_na_area() -> bool {
    // SAFETY: consultas simples, sem abrir a área de transferência.
    unsafe {
        let png = RegisterClipboardFormatW(w!("PNG"));
        (png != 0 && IsClipboardFormatAvailable(png).is_ok())
            || IsClipboardFormatAvailable(u32::from(CF_DIB.0)).is_ok()
            || IsClipboardFormatAvailable(u32::from(CF_DIBV5.0)).is_ok()
    }
}

/// Copia os bytes de um formato da área de transferência (ela precisa estar aberta).
fn copiar_formato(formato: u32) -> Option<Vec<u8>> {
    // SAFETY: a área de transferência está aberta pelo chamador; o HGLOBAL só vale até o Close.
    unsafe {
        let h = GetClipboardData(formato).ok()?;
        let mem = windows::Win32::Foundation::HGLOBAL(h.0);
        let tam = GlobalSize(mem);
        if tam == 0 || tam > MAX_BYTES_IMAGEM {
            return None;
        }
        let p = GlobalLock(mem);
        if p.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(p.cast::<u8>(), tam).to_vec();
        let _ = GlobalUnlock(mem);
        Some(v)
    }
}

/// Lê a imagem da área de transferência como PNG. Preferência: PNG nativo (mantém o alfa); depois
/// DIB. Tenta abrir a área algumas vezes (outro app pode estar com ela).
fn ler_imagem_da_area() -> Option<Vec<u8>> {
    for _ in 0..5 {
        // SAFETY: abre sem janela dona (vale para leitura); fechada abaixo na mesma thread.
        if unsafe { OpenClipboard(None) }.is_ok() {
            let r = (|| {
                // SAFETY: consultas simples com a área aberta.
                let png = unsafe { RegisterClipboardFormatW(w!("PNG")) };
                if png != 0 {
                    if let Some(b) = copiar_formato(png) {
                        if b.starts_with(&[0x89, b'P', b'N', b'G']) {
                            return Some(b);
                        }
                    }
                }
                let dib = copiar_formato(u32::from(CF_DIBV5.0)).or_else(|| copiar_formato(u32::from(CF_DIB.0)))?;
                let (l, a, rgba) = dib_para_rgba(&dib)?;
                prateleira::codificar_png(&rgba, l, a).ok()
            })();
            // SAFETY: fecha a área aberta acima.
            let _ = unsafe { CloseClipboard() };
            return r;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

/// Trata uma imagem que apareceu na área de transferência em `evento_ms`.
fn tratar_imagem_da_area(evento_ms: i64) {
    std::thread::sleep(ESPERA_AREA);
    AREA_PENDENTE.store(false, Ordering::Release);
    if arquivo_explica_a_imagem(ULTIMO_ARQUIVO_CAPTURA.load(Ordering::Acquire), evento_ms) {
        return; // a Ferramenta de Captura salvou arquivo: ele já entra pela pasta
    }
    let Some(png) = ler_imagem_da_area() else { return };
    let h = hash_bytes(&png);
    {
        let mut ultimo = ULTIMO_HASH_AREA.lock().unwrap_or_else(PoisonError::into_inner);
        if *ultimo == h {
            return; // a mesma imagem de novo
        }
        *ultimo = h;
    }
    let Some(pasta) = prateleira::pasta_capturas() else { return };
    if let Err(e) = std::fs::create_dir_all(&pasta) {
        aviso!("capturas", "não foi possível criar a pasta de capturas da ilha: {e}");
        return;
    }
    let nome = nome_do_png(chrono::Local::now(), |n| pasta.join(n).exists());
    let destino = pasta.join(&nome);
    if let Err(e) = std::fs::write(&destino, &png) {
        aviso!("capturas", "não foi possível salvar a captura da área de transferência: {e}");
        return;
    }
    info!("capturas", "imagem da área de transferência salva ({} KB)", png.len() / 1024);
    if !prateleira::adicionar_automatico(destino.to_string_lossy().into_owned(), Origem::Captura, true) {
        let _ = std::fs::remove_file(&destino);
    }
}

/// Janela só de mensagens: recebe `WM_CLIPBOARDUPDATE`.
unsafe extern "system" fn proc_janela(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_CLIPBOARDUPDATE {
        if config::ligada(Opcao::Capturas) && ha_imagem_na_area() && !AREA_PENDENTE.swap(true, Ordering::AcqRel) {
            let evento_ms = agora_ms();
            let r = std::thread::Builder::new().name("capturas-area".into()).spawn(move || tratar_imagem_da_area(evento_ms));
            if let Err(e) = r {
                AREA_PENDENTE.store(false, Ordering::Release);
                aviso!("capturas", "não foi possível criar a thread da área de transferência: {e}");
            }
        }
        return LRESULT(0);
    }
    // SAFETY: repassa a mensagem não tratada ao tratamento padrão, com os mesmos argumentos.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// Cria a janela de mensagens e bombeia mensagens até o fim do processo.
fn escutar_area() {
    com_mta();
    // SAFETY: obtém o módulo do próprio processo.
    let Ok(modulo) = (unsafe { GetModuleHandleW(None) }) else {
        aviso!("capturas", "sem módulo para a janela de mensagens; área de transferência desligada");
        return;
    };
    let classe = w!("BeiralAreaDeTransferencia");
    let wc = WNDCLASSW { lpfnWndProc: Some(proc_janela), hInstance: modulo.into(), lpszClassName: classe, ..Default::default() };
    // SAFETY: `wc` válido durante a chamada; registrar a mesma classe duas vezes (reinício) falha sem dano.
    unsafe { RegisterClassW(&wc) };
    // SAFETY: janela só de mensagens (pai HWND_MESSAGE), sem tamanho nem estilo.
    let janela = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            classe,
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(modulo.into()),
            None,
        )
    } {
        Ok(j) => j,
        Err(e) => {
            aviso!("capturas", "janela de mensagens falhou: {}; área de transferência desligada", hr(&e));
            return;
        }
    };
    // SAFETY: `janela` é nossa e vive até o DestroyWindow abaixo.
    if let Err(e) = unsafe { AddClipboardFormatListener(janela) } {
        aviso!("capturas", "AddClipboardFormatListener falhou: {}", hr(&e));
        // SAFETY: destrói a janela criada acima.
        let _ = unsafe { DestroyWindow(janela) };
        return;
    }
    let mut msg = MSG::default();
    // SAFETY: laço de mensagens padrão da thread dona da janela; bloqueia até chegar mensagem.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = RemoveClipboardFormatListener(janela);
        let _ = DestroyWindow(janela);
    }
}

// ---- início ----

/// Sobe a observação das pastas e da área de transferência (threads supervisionadas).
pub fn iniciar() {
    if let Some(p) = pasta_de_capturas_de_tela() {
        crate::registro::supervisionar("capturas-tela", move || observar(Pasta::CapturasDeTela, p.clone()));
    } else {
        aviso!("capturas", "pasta de capturas de tela indisponível; prints por arquivo desligados");
    }
    if let Some(p) = pasta_de_downloads() {
        crate::registro::supervisionar("capturas-downloads", move || observar(Pasta::Downloads, p.clone()));
    } else {
        aviso!("capturas", "pasta Downloads indisponível; downloads desligados");
    }
    crate::registro::supervisionar("capturas-area", escutar_area);
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn ignora_temporarios_de_download() {
        for n in [
            "video.mp4.crdownload",
            "ISO.PART",
            "x.tmp",
            "a.download",
            "b.partial",
            "c.opdownload",
            ".hidden",
            "~$doc.docx",
            "desktop.ini",
            "Thumbs.db",
            "",
        ] {
            assert!(deve_ignorar(n, Pasta::Downloads), "{n:?}");
        }
        for n in ["relatorio.pdf", "setup.exe", "foto.jpg", "arquivo.zip", "semextensao", "livro.epub"] {
            assert!(!deve_ignorar(n, Pasta::Downloads), "{n:?}");
        }
    }

    #[test]
    fn pasta_de_capturas_so_aceita_imagem() {
        assert!(!deve_ignorar("Captura de tela 2026.png", Pasta::CapturasDeTela));
        assert!(!deve_ignorar("a.JPG", Pasta::CapturasDeTela));
        assert!(deve_ignorar("gravacao.mp4", Pasta::CapturasDeTela));
        assert!(deve_ignorar("a.png.tmp", Pasta::CapturasDeTela));
        assert!(deve_ignorar("semextensao", Pasta::CapturasDeTela));
    }

    fn entrada(acao: u32, nome: &str, ultimo: bool) -> Vec<u8> {
        let u: Vec<u8> = nome.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let tam = (12 + u.len()).next_multiple_of(4);
        let mut v = Vec::new();
        v.extend_from_slice(&(if ultimo { 0u32 } else { tam as u32 }).to_le_bytes());
        v.extend_from_slice(&acao.to_le_bytes());
        v.extend_from_slice(&(u.len() as u32).to_le_bytes());
        v.extend_from_slice(&u);
        v.resize(tam, 0);
        v
    }

    #[test]
    fn analisa_buffer_do_windows() {
        let mut b = entrada(ACAO_RENOMEOU_DE, "a.crdownload", false);
        b.extend(entrada(ACAO_RENOMEOU_PARA, "relatório.pdf", false));
        b.extend(entrada(ACAO_CRIOU, "x.png", true));
        assert_eq!(
            analisar_buffer(&b),
            vec![
                (ACAO_RENOMEOU_DE, "a.crdownload".to_string()),
                (ACAO_RENOMEOU_PARA, "relatório.pdf".to_string()),
                (ACAO_CRIOU, "x.png".to_string()),
            ]
        );
        assert!(analisar_buffer(&[]).is_empty());
        // Buffer cortado no meio do nome: ignora a entrada quebrada sem entrar em pânico.
        let mut cortado = entrada(ACAO_CRIOU, "longo.png", true);
        cortado.truncate(16);
        assert!(analisar_buffer(&cortado).is_empty());
    }

    #[test]
    fn imagem_da_area_so_vira_captura_sem_arquivo_recente() {
        let t = 100_000;
        assert!(!arquivo_explica_a_imagem(0, t), "nunca houve arquivo");
        assert!(arquivo_explica_a_imagem(t - 1_000, t), "arquivo 1 s antes");
        assert!(arquivo_explica_a_imagem(t + 500, t), "arquivo depois da imagem");
        assert!(arquivo_explica_a_imagem(t - JANELA_ARQUIVO_MS, t), "no limite");
        assert!(!arquivo_explica_a_imagem(t - JANELA_ARQUIVO_MS - 1, t), "arquivo antigo não explica");
    }

    fn cabecalho_dib(l: i32, a: i32, bits: u16, compressao: u32) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&40u32.to_le_bytes());
        v.extend_from_slice(&l.to_le_bytes());
        v.extend_from_slice(&a.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&bits.to_le_bytes());
        v.extend_from_slice(&compressao.to_le_bytes());
        v.extend_from_slice(&[0u8; 20]); // tamanho da imagem, resolução, cores
        v
    }

    #[test]
    fn dib_24_bits_de_baixo_para_cima() {
        // 2x2, 24 bpp, linhas de 8 bytes (6 de pixel + 2 de preenchimento), de baixo para cima.
        let mut d = cabecalho_dib(2, 2, 24, 0);
        d.extend_from_slice(&[10, 20, 30, 40, 50, 60, 0, 0]); // linha de baixo: (B,G,R)
        d.extend_from_slice(&[1, 2, 3, 4, 5, 6, 0, 0]); // linha de cima
        let (l, a, rgba) = dib_para_rgba(&d).expect("converte");
        assert_eq!((l, a), (2, 2));
        assert_eq!(&rgba[..8], &[3, 2, 1, 255, 6, 5, 4, 255], "linha de cima primeiro, RGBA");
        assert_eq!(&rgba[8..], &[30, 20, 10, 255, 60, 50, 40, 255]);
    }

    #[test]
    fn dib_32_bits_com_mascaras_e_de_cima_para_baixo() {
        let mut d = cabecalho_dib(1, -2, 32, 3);
        d.extend_from_slice(&[0u8; 12]); // máscaras (BI_BITFIELDS no cabeçalho de 40 bytes)
        d.extend_from_slice(&[1, 2, 3, 200]); // primeira linha (topo)
        d.extend_from_slice(&[4, 5, 6, 100]);
        let (l, a, rgba) = dib_para_rgba(&d).expect("converte");
        assert_eq!((l, a), (1, 2));
        assert_eq!(rgba, vec![3, 2, 1, 200, 6, 5, 4, 100]);
    }

    #[test]
    fn dib_invalido_ou_grande_demais_e_recusado() {
        assert!(dib_para_rgba(&[]).is_none());
        assert!(dib_para_rgba(&cabecalho_dib(2, 2, 8, 0)).is_none(), "paleta não suportada");
        assert!(dib_para_rgba(&cabecalho_dib(2, 2, 24, 0)).is_none(), "sem pixels");
        assert!(dib_para_rgba(&cabecalho_dib(100_000, 100_000, 24, 0)).is_none(), "pixels demais");
    }

    #[test]
    fn nome_do_png_nao_repete() {
        use chrono::TimeZone;
        let t = chrono::Local.with_ymd_and_hms(2026, 11, 15, 9, 5, 3).single().expect("data válida");
        assert_eq!(nome_do_png(t, |_| false), "captura-20261115-090503.png");
        assert_eq!(nome_do_png(t, |n| n == "captura-20261115-090503.png"), "captura-20261115-090503-2.png");
        assert_eq!(
            nome_do_png(t, |n| n.ends_with("503.png") || n.ends_with("503-2.png")),
            "captura-20261115-090503-3.png"
        );
    }

    #[test]
    fn arquivo_estavel_e_arquivo_sumido() {
        let dir = std::env::temp_dir().join(format!("beiral-teste-capturas-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let arq = dir.join("pronto.txt");
        std::fs::write(&arq, b"abc").expect("grava");
        assert_eq!(em_uso(&arq), Some(false));
        assert!(esperar_estavel(&arq));
        let sumido = dir.join("nao-existe.txt");
        assert_eq!(em_uso(&sumido), None);
        assert!(!esperar_estavel(&sumido));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hash_distingue_conteudos() {
        assert_eq!(hash_bytes(b"a"), hash_bytes(b"a"));
        assert_ne!(hash_bytes(b"a"), hash_bytes(b"b"));
    }
}
