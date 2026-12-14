// Claude Code ao vivo: sessões (evento `claude-sessoes`). Aqui: o tempo da ilha fechada ("trabalhando"), o
// widget de sessões do Início e a espiada "Claude terminou". O pedido de permissão fica em claude.js.
// O tempo decorrido é atualizado 1x/min, alinhado à virada de minuto da sessão, só com ele à mostra.
import { S, TEMPO, sessoesTrabalhando, render } from './estado.js';
import { $, el as criar, icone, setTexto, sincronizarFilhos } from './dom.js';
import { mostrarMomento } from './momento.js';
import { t as tr } from './i18n.js';

const ui = { lista: $('#ss-lista'), t: $('#tb-t') };
const ESTADOS = { trabalhando: 'Trabalhando', esperando: 'Esperando', terminou: 'Terminou' };
const ORDEM = { esperando: 0, trabalhando: 1, terminou: 2 };
const MAX_LINHAS = 3;
let tTique = 0, alvoTique = 0, linhas = [];

function normalizar(c) {
  const l = Array.isArray(c) ? c : c && Array.isArray(c.sessoes) ? c.sessoes : [];
  return l.filter((x) => x && x.id != null && ESTADOS[x.estado]);
}

// Estado inicial: só guarda (sem espiada)
export function aplicarSessoes(c) { S.sessoes = normalizar(c); }

// Evento `claude-sessoes`: a lista inteira. Uma sessão que passou de trabalhando para terminou vira espiada.
export function aoClaudeSessoes(c) {
  const antes = new Map(S.sessoes.map((x) => [x.id, x.estado]));
  S.sessoes = normalizar(c);
  const fim = S.sessoes.find((x) => x.estado === 'terminou' && antes.get(x.id) === 'trabalhando');
  if (fim && S.cfg.claude) mostrarMomento({ icone: '#i-terminal', tit: tr('Claude terminou'), det: fim.projeto || '', cls: 'verde', dur: TEMPO.momento });
  render();
}

function duracao(ms) {
  const m = Math.floor(Math.max(0, ms) / 60000);
  if (m < 1) return '<1 min';
  if (m < 60) return `${m} min`;
  return m % 60 ? `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, '0')}` : `${Math.floor(m / 60)} h`;
}

function textoLinha(x, agora) {
  const t = agora - x.desde;
  if (x.estado === 'terminou') return t < 60000 ? tr('Terminou · agora') : tr('Terminou · há {0}', duracao(t));
  return `${tr(ESTADOS[x.estado])} · ${duracao(t)}`;
}

// As que o widget mostra: esperando primeiro, depois trabalhando, depois as que terminaram (mais recentes antes)
function linhasDoWidget() {
  return [...S.sessoes].sort((a, b) => ORDEM[a.estado] - ORDEM[b.estado] || b.desde - a.desde).slice(0, MAX_LINHAS);
}

function linha(x) {
  const r = criar('div', `ss-row ${x.estado}`);
  const ic = criar('span', 'ss-ic');
  ic.appendChild(icone('#i-terminal'));
  const txt = criar('div', 'ss-txt');
  const sp = criar('span');
  txt.append(criar('b', '', x.projeto || 'Claude Code'), sp);
  r.append(ic, txt);
  linhas.push({ sp, x });
  return r;
}

// Passo do render: textos só do que está à mostra
export function pintarSessoes(est, comp) {
  const agora = Date.now();
  if (est === 'trabalha') {
    const t = sessoesTrabalhando();
    if (t.length) setTexto(ui.t, duracao(agora - Math.min(...t.map((x) => x.desde))));
  } else if (est === 'inicio' && comp.dir === 'sessoes') {
    const its = linhasDoWidget();
    sincronizarFilhos(ui.lista, its.map((x) => `${x.id}|${x.estado}|${x.projeto}`).join('\n'), () => { linhas = []; return its.map(linha); });
    for (const l of linhas) setTexto(l.sp, textoLinha(l.x, agora));
  }
}

// Tique de 1x/min: acorda na próxima virada de minuto de alguma sessão à mostra e pede um render
export function ajustarSessoes(est, comp) {
  let rel = null;
  if (!S.tela && !document.hidden) {
    if (est === 'trabalha') rel = sessoesTrabalhando();
    else if (est === 'inicio' && comp.dir === 'sessoes') rel = linhasDoWidget().filter((x) => x.estado !== 'terminou' || Date.now() - x.desde < 3600000);
  }
  if (!rel || !rel.length) { clearTimeout(tTique); tTique = alvoTique = 0; return; }
  const agora = Date.now();
  const alvo = Math.min(...rel.map((x) => x.desde + (Math.floor((agora - x.desde) / 60000) + 1) * 60000)) + 50;
  if (tTique && alvo === alvoTique) return;
  clearTimeout(tTique);
  alvoTique = alvo;
  tTique = setTimeout(() => { tTique = alvoTique = 0; render(); }, Math.max(50, alvo - agora));
}
