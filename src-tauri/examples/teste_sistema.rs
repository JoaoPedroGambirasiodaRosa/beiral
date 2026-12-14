//! Uso: cargo run --example teste_sistema [segundos]   (padrão 60)
//! Imprime os eventos `privacidade` e `bateria` (módulos privacidade.rs e bateria.rs).
use beiral_lib::{bateria, privacidade, Emissor};
use std::sync::Arc;

fn main() {
    let segs: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(60);
    let emissor: Emissor = Arc::new(|nome, payload| println!("{nome} {payload}"));
    println!("estado_atual privacidade {}", privacidade::estado_atual());
    println!("estado_atual bateria {}", bateria::estado_atual());
    privacidade::iniciar(emissor.clone());
    bateria::iniciar(emissor);
    std::thread::sleep(std::time::Duration::from_secs(segs));
}
