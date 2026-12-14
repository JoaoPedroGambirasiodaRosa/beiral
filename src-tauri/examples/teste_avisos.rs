//! Uso: cargo run --example teste_avisos [segundos]   (padrão 60)
//! Imprime os eventos `aviso` (Caps Lock, modo avião, rede). Não emite nada no arranque.
use beiral_lib::{avisos, Emissor};
use std::sync::Arc;

fn main() {
    let segs: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(60);
    let emissor: Emissor = Arc::new(|nome, payload| println!("{nome} {payload}"));
    avisos::iniciar(emissor);
    std::thread::sleep(std::time::Duration::from_secs(segs));
}
