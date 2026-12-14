// render(): decide o estado, liga a camada dele, aplica as classes do #palco e acerta os relógios
// (equalizador, progresso, timer, relógio) para que nada rode fora da tela.
// Roda em todo evento; as escritas no DOM só acontecem quando o valor muda (dom.js) e cada pintar* só
// roda com a sua tela à mostra. A composição do Início é calculada uma vez aqui e passada adiante.
import { S, ESTADOS_ABAS, decidir, definirRender, indicadoresFechada, micMudo, sessoesAtivas } from './estado.js';
import { palco, VIEWS, setVar } from './dom.js';
import { atualizarAbas } from './abas.js';
import { pintarSistema } from './sistema.js';
import { podeBuscar, sincronizarProgresso, atualizarProgresso, ajustarProgresso } from './midia.js';
import { atualizarEq } from './eq.js';
import { pintarTimer, ajustarTimer } from './timer.js';
import { ajustarRelogio } from './relogio.js';
import { agendarArea, ajustarMemoria } from './area.js';
import { aplicarInicio } from './inicio.js';
import { pintarClaude } from './claude.js';
import { pintarSessoes, ajustarSessoes } from './sessoes.js';
import { consumirNaAbertura } from './momento.js';
import { conferirPrateleira } from './prateleira.js';
import { pintarNotas, pintarTarefasInicio } from './notas.js';
import { pintarAgenda, pintarReuniao, ajustarAgenda } from './agenda.js';
import { pintarConfig } from './config.js';
import { ajustarTeclado } from './teclado.js';

// Fechar (aberta -> fechada) usa um morph mais curto e sem mola; abrir usa a mola (css/ilha.css)
let tFecha = 0;
function marcarFechamento(est, ant) {
  const aberta = ESTADOS_ABAS.has(est), eraAberta = ESTADOS_ABAS.has(ant);
  if (aberta === eraAberta) return;
  clearTimeout(tFecha); tFecha = 0;
  palco.classList.toggle('fechando', !aberta);
  if (!aberta) tFecha = setTimeout(() => { tFecha = 0; palco.classList.remove('fechando'); }, 300);
}

function render() {
  consumirNaAbertura();   // a ilha abriu com uma espiada na tela: ela cede o lugar
  const est = decidir();
  const ant = S.atual;
  const mudou = est !== ant;
  S.atual = est;
  if (mudou) {
    marcarFechamento(est, ant);
    palco.dataset.estado = est;
    VIEWS[ant]?.classList.remove('on');
    VIEWS[est]?.classList.add('on');
  }

  const m = S.midia;
  const tocando = !!(m && m.ativo && m.tocando);
  const comDur = !!(m && m.ativo && m.duracaoMs > 0);
  const cam = !!S.priv.camera, mic = !!S.priv.microfone, mudo = micMudo();
  // Indicadores da ilha fechada: o que não é a atividade principal vira um ponto à direita (só fechada)
  const ind = ESTADOS_ABAS.has(est) ? [] : indicadoresFechada();
  const t = S.tmr;
  const pc = palco.classList;
  pc.toggle('tocando', tocando);
  pc.toggle('sem-dur', !comDur);
  pc.toggle('pode-buscar', podeBuscar(m));
  pc.toggle('oculta', S.tela);
  pc.toggle('cam', cam);
  pc.toggle('mic', mic);
  pc.toggle('mudo', mudo);
  pc.toggle('tem-priv', cam || mic || mudo);
  pc.toggle('x-tmr', ind.includes('tmr'));
  pc.toggle('x-mid', ind.includes('mid'));
  pc.toggle('x-cld', ind.includes('cld'));
  pc.toggle('x-cld-esp', ind.includes('cld') && sessoesAtivas().some((x) => x.estado === 'esperando'));
  pc.toggle('aviso', !!S.trans && S.trans.tipo === 'aviso');
  pc.toggle('tmr', !!t);
  pc.toggle('cron', !!t && t.tipo === 'cron');
  pc.toggle('tmr-pausa', !!t && t.pausado);
  pc.toggle('espiada', S.espiada && est === 'compacta');
  pc.toggle('cl-espiada', S.claudeEspiada && est === 'claude');
  pc.toggle('arrastando', S.arrastoArq && est === 'prateleira');
  setVar(palco, '--np', (cam ? 1 : 0) + (mic ? 1 : 0) + (mudo ? 1 : 0) + ind.length);
  const comp = aplicarInicio();
  const noInicio = est === 'inicio';

  // Telas abertas: só a que está à mostra é pintada (a Prateleira já é pintada na chegada do evento)
  atualizarAbas(est, ant, mudou);
  pintarClaude(est, comp);
  pintarSessoes(est, comp);
  if (noInicio && comp.dir === 'reuniao') pintarReuniao();
  if (noInicio && comp.dir === 'tarefas') pintarTarefasInicio();
  if (est === 'sistema') pintarSistema();
  else if (est === 'prateleira') { if (mudou) conferirPrateleira(); }
  else if (est === 'notas') pintarNotas();
  else if (est === 'agenda') pintarAgenda();
  else if (est === 'config') pintarConfig();
  ajustarTeclado(est);

  // Animações e relógios só com a ilha visível (nem em tela cheia nem com o documento escondido).
  // Fechada, o equalizador só anda na compacta (com timer a mídia vira um ponto); aberta, fica no widget de mídia
  // e o passo dele também leva a barra de progresso.
  const visivel = !S.tela && !document.hidden;
  const midiaNoInicio = noInicio && comp.esq === 'midia';
  if (mudou && midiaNoInicio) sincronizarProgresso();
  const camadaEq = !tocando || !visivel ? null : est === 'compacta' ? 'compacta' : midiaNoInicio ? 'inicio' : null;
  const eqLevaProgresso = atualizarEq(camadaEq, camadaEq === 'inicio' && comDur ? atualizarProgresso : null) && camadaEq === 'inicio';
  ajustarProgresso(eqLevaProgresso);
  pintarTimer();
  ajustarTimer(est, comp);
  ajustarRelogio(est, comp);
  ajustarSessoes(est, comp);
  ajustarAgenda(est, comp);
  agendarArea();
  ajustarMemoria();
}

definirRender(render);
