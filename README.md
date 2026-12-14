# <img src="src-tauri/icons/64x64.png" width="32" align="top" alt=""> Beiral

Ilha dinâmica para Windows, feita em Rust. Uma gaveta no topo da tela que abre quando você passa o mouse. [English](README.en.md)

**[Baixar a última versão](https://github.com/JoaoPedroGambirasiodaRosa/beiral/releases/latest)** · Windows 11 de 64 bits · português e inglês

| ![Início](docs/imagens/pt/inicio-midia.png) | ![Bandeja](docs/imagens/pt/prateleira.png) |
|---|---|
| ![Sistema](docs/imagens/pt/sistema-audio.png) | ![Configurações](docs/imagens/pt/config.png) |

## O que tem

- **Início**: mídia com volume do app que está tocando, relógio, timer e cronômetro
- **Bandeja**: guarda arquivos para arrastar depois; prints e downloads entram sozinhos
- **Notas** e tarefas
- **Agenda**: Google Agenda ou Outlook, por link ICS
- **Sistema**: saída de áudio, microfone, rede, bateria, periféricos Bluetooth, câmera e microfone em uso
- **Claude Code** (opcional): [pedidos de permissão na ilha](docs/CLAUDE-CODE.md)

Cada módulo pode ser desligado na engrenagem. A ilha some quando há algo em tela cheia.

## Instalar

Baixe o `setup.exe` e abra; não precisa de administrador. Ele não tem assinatura digital, então o Windows pode avisar: clique em **Mais informações** e em **Executar assim mesmo**. O `.sha256` serve para conferir o download.

## Privacidade

Sem conta e sem telemetria. Os dados ficam em `%LOCALAPPDATA%\io.github.joaopedrogambirasiodarosa.beiral`. O app só usa a internet para baixar a sua agenda, se você a conectar, e para ver uma vez por dia se há versão nova (dá para desligar).

Prints que só existem na área de transferência viram um PNG temporário, apagado em até 1 hora. Para evitar isso, desligue **Guardar prints na bandeja**.

## Compilar

Com [Rust](https://rustup.rs), MSVC Build Tools e Node.js, dentro de `src-tauri`: `cargo run --release` para o app ou `npx @tauri-apps/cli@2.13.1 build` para o instalador. Veja também a [arquitetura](docs/ARQUITETURA.md).

## Licença

[MIT](LICENSE) · [bibliotecas de terceiros](LICENCAS-DE-TERCEIROS.txt)
