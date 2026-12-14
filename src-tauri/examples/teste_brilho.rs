use beiral_lib::brilho;
use std::sync::Arc;
use std::time::Duration;

fn main() {
    let emissor: beiral_lib::Emissor = Arc::new(|nome, payload| {
        let s: String = payload.to_string().chars().take(400).collect();
        println!("{nome} {s}");
    });
    brilho::iniciar(emissor);
    let atual: String = brilho::estado_atual().to_string().chars().take(300).collect();
    println!("estado_atual: {atual}");
    std::thread::sleep(Duration::from_secs(60));
}
