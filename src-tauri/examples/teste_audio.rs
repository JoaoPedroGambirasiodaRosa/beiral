//! Uso: cargo run --example teste_audio [segundos]  (padrão 60)
//! Também exercita definir_nivel (com o nível atual) e alternar_mudo (liga e desliga).
use beiral_lib::audio;
use std::sync::Arc;
use std::time::Duration;

fn main() {
    let segs: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(60);
    let emissor: beiral_lib::Emissor = Arc::new(|nome, payload| {
        let s: String = payload.to_string().chars().take(400).collect();
        println!("{nome} {s}");
    });
    audio::iniciar(emissor);
    let atual = audio::estado_atual();
    println!("estado_atual: {atual}");
    std::thread::sleep(Duration::from_millis(500));
    let nivel = atual["nivel"].as_f64().unwrap_or(30.0);
    println!("definir_nivel({nivel}): {:?}", audio::definir_nivel(nivel));
    println!("alternar_mudo: {:?}", audio::alternar_mudo());
    std::thread::sleep(Duration::from_millis(500));
    println!("alternar_mudo: {:?}", audio::alternar_mudo());
    std::thread::sleep(Duration::from_secs(segs));
}
