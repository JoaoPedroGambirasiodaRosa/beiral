# Ferramentas

1. `.\ferramentas\testar.ps1` compila e roda a versão em desenvolvimento no lugar da instalada.
2. `.\ferramentas\publicar.ps1 [-Versao X.Y.Z] [-Notas notas.md]` só publica se tudo passar:
   - git limpo; com `-Versao`, atualiza e commita a versão nos arquivos;
   - JavaScript válido, traduções completas, testes do Rust e compilação sem avisos;
   - teste de fumaça: processo vivo, log sem `ERRO` e CPU média de até 3% de um núcleo;
   - instala nesta máquina, cria a tag `vX.Y.Z`, envia e publica a release com o instalador e o `.sha256`.

Para voltar uma versão, rode o instalador da release anterior.

| Script | Uso |
|---|---|
| `fotos-ui.ps1` | Captura a interface com dados de mentira. `-Idioma en` para inglês. |
| `conferir-textos.mjs` | Acusa texto sem tradução. |
| `licencas.mjs` | Regera `LICENCAS-DE-TERCEIROS.txt` a partir das dependências. |
| `claude-hook.js` | Hook do Claude Code; vai junto no instalador. |

Os `.ps1` aceitam `-WhatIf` (menos o `fotos-ui.ps1`): mostra o que fariam, sem fazer.
