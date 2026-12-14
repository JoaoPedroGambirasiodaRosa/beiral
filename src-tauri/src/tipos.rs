//! Tipos compartilhados entre os módulos.

use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// Função que envia um evento (nome, payload) para a interface.
/// Não depende do Tauri, para que cada módulo possa ser testado isolado.
pub type Emissor = std::sync::Arc<dyn Fn(&'static str, serde_json::Value) + Send + Sync>;

/// Emissor guardado num `static`, para módulos que emitem de vários lugares (comandos, callbacks,
/// threads auxiliares). Antes de `definir`, `emitir` não faz nada (testes, exemplos).
pub(crate) struct EmissorFixo(OnceLock<Emissor>);

impl EmissorFixo {
    pub(crate) const fn novo() -> Self {
        EmissorFixo(OnceLock::new())
    }

    /// Guarda o emissor; só o primeiro vale. Devolve false se já havia um.
    pub(crate) fn definir(&self, e: Emissor) -> bool {
        self.0.set(e).is_ok()
    }

    pub(crate) fn emitir(&self, nome: &'static str, payload: serde_json::Value) {
        if let Some(e) = self.0.get() {
            e(nome, payload);
        }
    }
}

/// Agora, em ms desde a época Unix (o `atualizadoEm`/`desde` dos payloads).
pub(crate) fn agora_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Último valor de um módulo (para `estado_inicial` e afins), guardado num `static`.
///
/// Tolerante a envenenamento: se uma thread entrar em pânico segurando o lock, o valor continua
/// legível e gravável (a supervisão reinicia a thread e o estado não pode ficar preso).
pub(crate) struct Guardado<T>(Mutex<Option<T>>);

impl<T> Guardado<T> {
    pub(crate) const fn novo() -> Self {
        Guardado(Mutex::new(None))
    }

    fn trava(&self) -> MutexGuard<'_, Option<T>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn guardar(&self, v: T) {
        *self.trava() = Some(v);
    }

    pub(crate) fn limpar(&self) {
        *self.trava() = None;
    }

    /// Acesso direto ao valor com o lock seguro (sem clonar); `f` deve ser curta.
    pub(crate) fn com<R>(&self, f: impl FnOnce(&mut Option<T>) -> R) -> R {
        f(&mut self.trava())
    }
}

impl<T: Clone> Guardado<T> {
    pub(crate) fn ler(&self) -> Option<T> {
        self.trava().clone()
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn guardado_sobrevive_a_envenenamento() {
        static G: Guardado<u32> = Guardado::novo();
        assert_eq!(G.ler(), None);
        G.guardar(7);
        let r = std::panic::catch_unwind(|| G.com(|_| panic!("pânico de teste com o lock seguro")));
        assert!(r.is_err());
        assert_eq!(G.ler(), Some(7));
        G.limpar();
        assert_eq!(G.ler(), None);
    }
}
