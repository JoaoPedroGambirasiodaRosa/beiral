//! Arrastar arquivos PARA FORA da ilha com o OLE do próprio Windows (sem crate de terceiros):
//! objeto de dados do shell para os caminhos (o mesmo que o Explorer usa: CF_HDROP, lista de
//! itens do shell etc.), imagem de arrasto padrão do shell e `SHDoDragDrop` na thread da janela.
//! Devolve o efeito que o destino informou (copiar, mover, atalho ou nada).
//! Privacidade: caminhos nunca vão ao log.

use crate::registro::hr;
use std::ptr::null_mut;
use windows::core::{implement, BOOL, HRESULT, HSTRING};
use windows::Win32::Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, HWND, S_OK};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, IBindCtx, IDataObject, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Ole::{
    IDropSource, IDropSource_Impl, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    IDragSourceHelper, SHCreateShellItemArrayFromIDLists, SHDoDragDrop, SHParseDisplayName, BHID_DataObject,
    CLSID_DragDropHelper,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};

/// Bandeja literal: só se oferece COPIAR. O original nunca muda de lugar;
/// depois de um drop aceito fora da ilha, quem tira o item da prateleira é `prateleira.rs`.
const PERMITIDOS: DROPEFFECT = DROPEFFECT_COPY;

/// O que o destino fez com os arquivos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Efeito {
    /// Cancelado (Esc, soltou onde não aceita) ou o destino não informou nada.
    Nenhum,
    Copiou,
    Moveu,
    Atalho,
}

impl Efeito {
    /// Interpreta o DROPEFFECT devolvido (mover tem precedência se vier combinado).
    pub(crate) fn de(e: DROPEFFECT) -> Self {
        if e.0 & DROPEFFECT_MOVE.0 != 0 {
            Efeito::Moveu
        } else if e.0 & DROPEFFECT_COPY.0 != 0 {
            Efeito::Copiou
        } else if e.0 & DROPEFFECT_LINK.0 != 0 {
            Efeito::Atalho
        } else {
            Efeito::Nenhum
        }
    }
}

/// Lista de identificadores do shell (PIDL) de um caminho; liberada no Drop.
pub(crate) struct Pidl(*mut ITEMIDLIST);

impl Pidl {
    pub(crate) fn de(caminho: &str) -> windows::core::Result<Pidl> {
        let nome = HSTRING::from(caminho);
        let mut p: *mut ITEMIDLIST = null_mut();
        // SAFETY: `nome` vive durante a chamada; `p` recebe memória que o Drop libera.
        unsafe { SHParseDisplayName(&nome, None::<&IBindCtx>, &mut p, 0, None)? };
        Ok(Pidl(p))
    }

    pub(crate) fn ptr(&self) -> *const ITEMIDLIST {
        self.0
    }
}

impl Drop for Pidl {
    fn drop(&mut self) {
        // SAFETY: memória alocada pelo shell com o alocador do COM, liberada uma única vez.
        unsafe { CoTaskMemFree(Some(self.0.cast_const().cast())) };
    }
}

/// Fonte do arrasto: solta ao largar o botão principal, cancela com Esc; cursores padrão.
#[implement(IDropSource)]
struct Origem;

impl IDropSource_Impl for Origem_Impl {
    fn QueryContinueDrag(&self, esc: BOOL, teclas: MODIFIERKEYS_FLAGS) -> HRESULT {
        if esc.as_bool() {
            DRAGDROP_S_CANCEL
        } else if teclas.0 & MK_LBUTTON.0 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// O botão principal do mouse ainda está apertado? (o arrasto só começa se estiver; senão o
/// DoDragDrop soltaria na hora onde o cursor estiver). Considera botões trocados.
pub(crate) fn botao_principal_apertado() -> bool {
    // SAFETY: consultas simples, sem efeito colateral.
    unsafe {
        let vk = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
        GetAsyncKeyState(i32::from(vk.0)) < 0
    }
}

/// Objeto de dados do shell para os caminhos (todos precisam existir).
fn objeto_de_dados(caminhos: &[&str]) -> windows::core::Result<IDataObject> {
    let pidls = caminhos.iter().map(|c| Pidl::de(c)).collect::<windows::core::Result<Vec<_>>>()?;
    let ptrs: Vec<*const ITEMIDLIST> = pidls.iter().map(Pidl::ptr).collect();
    // SAFETY: os PIDLs vivem (em `pidls`) durante as duas chamadas; o array copia o que precisa.
    unsafe {
        let itens = SHCreateShellItemArrayFromIDLists(&ptrs)?;
        itens.BindToHandler(None::<&IBindCtx>, &BHID_DataObject)
    }
}

/// Arrasta os arquivos para fora. Precisa rodar na thread da janela (OLE já iniciado pelo tao);
/// bloqueia (laço modal do OLE) até soltar ou cancelar e devolve o efeito informado pelo destino.
pub(crate) fn arrastar_arquivos(hwnd: HWND, caminhos: &[&str]) -> Result<Efeito, String> {
    let dados = objeto_de_dados(caminhos).map_err(|e| format!("objeto de dados do shell: {}", hr(&e)))?;
    // Imagem padrão do shell (miniaturas empilhadas, como no Explorer). Opcional: sem ela o
    // arrasto funciona com o cursor normal.
    // SAFETY: criação padrão de objeto COM; `dados` vive durante a chamada.
    if let Ok(ajudante) = unsafe { CoCreateInstance::<_, IDragSourceHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) } {
        // SAFETY: janela nula = imagem padrão a partir do objeto de dados; ponto nulo é aceito.
        if let Err(e) = unsafe { ajudante.InitializeFromWindow(None, None, &dados) } {
            debug!("arrasto", "sem imagem de arrasto: {}", hr(&e));
        }
    }
    let origem: IDropSource = Origem.into();
    // SAFETY: objetos COM válidos durante a chamada; roda na thread da janela, com OLE iniciado.
    let efeito = unsafe { SHDoDragDrop(Some(hwnd), &dados, &origem, PERMITIDOS) }
        .map_err(|e| format!("SHDoDragDrop: {}", hr(&e)))?;
    Ok(Efeito::de(efeito))
}

#[cfg(test)]
mod testes {
    use super::*;
    use windows::Win32::System::Ole::DROPEFFECT_NONE;

    #[test]
    fn efeito_do_drop() {
        assert_eq!(Efeito::de(DROPEFFECT_NONE), Efeito::Nenhum);
        assert_eq!(Efeito::de(DROPEFFECT_COPY), Efeito::Copiou);
        assert_eq!(Efeito::de(DROPEFFECT_MOVE), Efeito::Moveu);
        assert_eq!(Efeito::de(DROPEFFECT_LINK), Efeito::Atalho);
        assert_eq!(Efeito::de(DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0)), Efeito::Moveu);
        // Bit de rolagem sozinho não é efeito.
        assert_eq!(Efeito::de(DROPEFFECT(0x8000_0000)), Efeito::Nenhum);
    }

    #[test]
    fn pidl_de_caminho_existente_e_ausente() {
        crate::win::com_mta();
        let tmp = std::env::temp_dir();
        assert!(Pidl::de(&tmp.to_string_lossy()).is_ok());
        assert!(Pidl::de(r"Z:\nao\existe\mesmo.txt").is_err());
    }

    #[test]
    fn objeto_de_dados_de_arquivo() {
        crate::win::com_mta();
        let arq = std::env::temp_dir().join(format!("beiral-teste-arrasto-{}.txt", std::process::id()));
        std::fs::write(&arq, b"x").expect("grava");
        let r = objeto_de_dados(&[&arq.to_string_lossy()]);
        let _ = std::fs::remove_file(&arq);
        assert!(r.is_ok());
    }
}
