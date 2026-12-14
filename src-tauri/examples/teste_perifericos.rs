//! Uso: cargo run --example teste_perifericos
//! Lê (sem alterar nada) os periféricos Bluetooth pareados e os dispositivos de áudio.
use beiral_lib::{dispositivos_audio, perifericos};

fn main() {
    println!("perifericos: {}", perifericos::estado_atual());
    println!("audio-dispositivos: {}", dispositivos_audio::estado_atual());
}
