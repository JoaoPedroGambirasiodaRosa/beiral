# Arquitetura

O Rust observa o Windows e emite eventos; a interface decide o que mostrar. Dentro do código, "ilha" é a gaveta na tela e "prateleira" é a bandeja de arquivos.

| Pasta | Conteúdo |
|---|---|
| `src-tauri/src/` | Um módulo por assunto. Cada um explica no topo o que observa e o que emite. |
| `ui/js/` | Módulos ES, sem empacotador. `estado.js` decide o estado visual e `render.js` desenha. |
| `ui/css/` | Um arquivo por tela. Medidas em unidades (`--u`), tamanhos por estado em `base.css` e `ilha.css`. |
| `ui/mock.js` | Simula o Rust no navegador. Só carrega fora do Tauri. |
| `ferramentas/` | Teste, capturas de tela e publicação. |

## Da observação à tela

1. Cada módulo do Rust sobe uma thread supervisionada (`registro::supervisionar`), que reinicia sozinha se entrar em pânico.
2. Quando algo muda, ele emite um evento com o estado completo do assunto: `midia`, `volume`, `volume-app`, `brilho`, `privacidade`, `bateria`, `aviso`, `prateleira`, `agenda`, `claude`, `claude-sessoes`, `audio-dispositivos`, `perifericos`, `monitor`, `tela-cheia` e `config`.
3. `main.js` registra os ouvintes e só depois pede `estado_inicial`, para não perder nada no arranque.
4. `decidir()` escolhe um estado: transiente, alerta, aberta, espiada, atividade principal ou ociosa, nessa ordem.

Os comandos que a interface chama estão em `lib.rs`.

## Configurações

`config.rs` guarda os interruptores em `config.json`. Para criar um: acrescente a opção em `OPCOES`, consulte com `config::ligada`, ponha o padrão em `S.cfg` (`estado.js`) e a linha no `index.html`.

## Idiomas

O texto em português é a própria chave: `t('Sem internet')` na interface, com o inglês em `textos-en.js`, e `tr("pt", "en")` no Rust. `node ferramentas/conferir-textos.mjs` acusa o que faltar.

## Regras de desempenho

A janela transparente é desenhada por software, então cada quadro custa CPU.

- Nada de animação infinita, `backdrop-filter`, nem sombra ou filtro animados.
- Só `transform` e `opacity`, e só durante mudanças.
- Nada de consulta periódica quando o Windows oferece um evento.

## Privacidade no log

O log nunca recebe título de mídia, nome de arquivo, nome de rede, link da agenda nem nada digitado.
