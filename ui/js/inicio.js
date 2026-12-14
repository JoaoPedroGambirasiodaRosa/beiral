// Início dinâmico: liga até dois widgets (o principal à esquerda, o de contexto à direita) e marca a
// composição no #palco, que define a largura e a altura da ilha aberta (css/inicio.css).
// A composição é aplicada a cada render, mesmo com a ilha fechada, para o Início já estar medido
// (título, larguras) quando abrir.
import { composicaoInicio } from './estado.js';
import { palco, WIDGETS } from './dom.js';
import { reajustarMarquees } from './midia.js';

let chave = '';

export function aplicarInicio() {
  const c = composicaoInicio();
  const k = `${c.esq}|${c.dir}|${c.largo}`;
  if (k === chave) return c;
  chave = k;
  for (const nome in WIDGETS) {
    WIDGETS[nome].classList.toggle('esq', nome === c.esq);
    WIDGETS[nome].classList.toggle('dir', nome === c.dir);
  }
  const pc = palco.classList;
  pc.toggle('inicio-2', !!c.dir || !!c.largo);
  pc.toggle('inicio-midia', c.esq === 'midia');
  pc.toggle('inicio-tmr', c.dir === 'timer');
  pc.toggle('inicio-ctx', c.dir === 'reuniao' || c.dir === 'tarefas' || c.dir === 'sessoes');
  pc.toggle('inicio-claude', c.esq === 'claude');
  // O widget de mídia acabou de aparecer: a largura do título só pode ser medida agora
  if (c.esq === 'midia') reajustarMarquees();
  return c;
}
