// Cliques na ilha: um único ouvinte delegado; cada elemento clicável tem data-acao.
import { ilha } from './dom.js';
import { comando } from './ponte.js';
import { escolherAba } from './abas.js';
import { alternarMudoDe } from './volume.js';
import { tmrIniciarTimer, tmrIniciarCron, tmrAlternarPausa, tmrMaisUm, tmrParar } from './timer.js';
import { clicarAlerta } from './alerta.js';
import { acoesPrateleira } from './prateleira.js';
import { acoesNotas } from './notas.js';
import { acoesAgenda } from './agenda.js';
import { responder } from './claude.js';
import { acoesAudio } from './audio-disp.js';
import { clicarMomento } from './momento.js';
import { acoesConfig } from './config.js';

const ACOES = {
  tocar: () => comando('midia_tocar_pausar'),
  ant: () => comando('midia_anterior'),
  prox: () => comando('midia_proxima'),
  player: () => comando('midia_abrir_player'),
  mudo: alternarMudoDe,
  'tmr-ini': (b) => tmrIniciarTimer(Number(b.dataset.min) * 60000),
  cron: () => tmrIniciarCron(),
  'tmr-pausa': tmrAlternarPausa,
  'tmr-mais': tmrMaisUm,
  'tmr-parar': tmrParar,
  alerta: clicarAlerta,
  'cl-permitir': () => responder('permitir'),
  'cl-negar': () => responder('negar'),
  'cl-terminal': () => responder('terminal'),
  ...acoesPrateleira,
  ...acoesNotas,
  ...acoesAgenda,
  ...acoesAudio,
  ...acoesConfig,
  momento: clicarMomento,
  aba: (b) => escolherAba(b.dataset.aba),
};

// O alvo mais interno com data-acao vence: a capa abre o player; o resto da pílula compacta toca/pausa.
ilha.addEventListener('click', (ev) => {
  const b = ev.target.closest('[data-acao]');
  const f = b && ACOES[b.dataset.acao];
  if (f) f(b);
});
