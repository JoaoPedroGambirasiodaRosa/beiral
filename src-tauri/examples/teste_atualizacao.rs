//! Consulta a API de versões do GitHub como o app faz e mostra o resultado.
fn main() {
    for repo in ["JoaoPedroGambirasiodaRosa/beiral", "tauri-apps/tauri"] {
        println!("{repo}: {:?}", beiral_lib::consultar_versao(repo));
    }
}
