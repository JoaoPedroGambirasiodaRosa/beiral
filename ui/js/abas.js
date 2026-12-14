// Abas da ilha aberta (Início, Sistema e as das ferramentas): botões, indicador deslizante, troca direcional
// e roda do mouse.
import { S, TEMPO, ESTADOS_ABAS, ORDEM_ABAS, abaAtual, abasVisiveis, tarefasPendentes, render } from './estado.js';
import { $, $$, palco, ilha, VIEWS, movimentoReduzido, setTexto, setVar } from './dom.js';

const nav = $('.abas');
const ind = $('.abas .ind');
const botoes = $$('.abas [data-aba]');
const selos = { prat: $('#selo-prat'), notas: $('#selo-notas') };

let abaPrev = null, barraVisivel = false, tTroca = 0;

export function escolherAba(aba) {
  if (!ESTADOS_ABAS.has(aba)) return;
  S.aba = aba;
  render();
}

function pintarAbas(aba, recemAberta) {
  const visiveis = abasVisiveis();
  // Selos: contador da Prateleira e ponto de Notas quando há tarefas pendentes
  const n = S.prat.itens.length;
  setTexto(selos.prat, n ? String(Math.min(n, 99)) : '');
  selos.prat.classList.toggle('on', n > 0);
  selos.notas.classList.toggle('on', tarefasPendentes().length > 0);
  for (const b of botoes) {
    b.classList.toggle('on', b.dataset.aba === aba);
    b.classList.toggle('fora', !visiveis.includes(b.dataset.aba));
  }
  // Indicador deslizante: ao abrir a ilha ele já nasce na aba certa (sem deslizar do lugar antigo); com a
  // ilha aberta, desliza. A transição e a posição nova entram na mesma recomputação de estilo, e o
  // navegador decide pela transição do estilo novo, então não é preciso forçar o layout entre as duas.
  const tr = recemAberta ? 'none' : '';
  if (ind.style.transition !== tr) ind.style.transition = tr;
  setVar(nav, '--ai', visiveis.indexOf(aba));
}

// Troca direcional: a camada que entra desliza ~14 px vindo do lado da aba destino e faz fade;
// a que sai faz o inverso, rápido. Só transform/opacity, uma vez por troca (WAAPI, sem rAF).
function deslizarAbas(ant, nov, dir) {
  const A = VIEWS[ant], N = VIEWS[nov];
  if (!A || !N || !N.animate) return;
  palco.classList.add('troca');
  clearTimeout(tTroca);
  tTroca = setTimeout(() => { tTroca = 0; palco.classList.remove('troca'); }, 300);
  const dx = movimentoReduzido.matches ? 0 : 14 * dir;
  N.animate([{ opacity: 0, transform: `translateX(${dx}px)` }, { opacity: 1, transform: 'translateX(0)' }],
            { duration: dx ? 240 : 160, easing: 'cubic-bezier(0.25, 0.8, 0.3, 1)' });
  A.animate([{ opacity: 1, transform: 'translateX(0)' }, { opacity: 0, transform: `translateX(${-dx * 0.8}px)` }],
            { duration: dx ? 140 : 100, easing: 'ease-in' });
}

// Passo do render: barra de abas e, se a aba mudou com a ilha aberta, a troca direcional
export function atualizarAbas(est, ant, mudou) {
  const comAbas = ESTADOS_ABAS.has(est);
  palco.classList.toggle('com-abas', comAbas);
  const abaCur = comAbas ? abaAtual() : null;
  if (mudou && comAbas && abaPrev && abaCur !== abaPrev && ESTADOS_ABAS.has(ant) && !S.tela) {
    deslizarAbas(ant, est, ORDEM_ABAS.indexOf(abaCur) > ORDEM_ABAS.indexOf(abaPrev) ? 1 : -1);
  }
  abaPrev = abaCur;
  if (comAbas) pintarAbas(abaCur, !barraVisivel);
  barraVisivel = comAbas;
}

// Roda do mouse sobre a ilha aberta troca de aba (sobre o volume, continua mudando o volume)
let rodaAte = 0;
ilha.addEventListener('wheel', (ev) => {
  if (!ESTADOS_ABAS.has(S.atual) || ev.target.closest('.vol')) return;
  // Áreas roláveis (lista da agenda, grade da prateleira, notas) rolam em vez de trocar de aba
  const rol = ev.target.closest('.rolavel');
  if (rol && rol.scrollHeight > rol.clientHeight + 1) return;
  ev.preventDefault();
  const agora = Date.now();
  if (agora < rodaAte || Math.abs(ev.deltaY) < 1) return;
  rodaAte = agora + TEMPO.abaRoda;
  const abas = abasVisiveis();
  const i = abas.indexOf(abaAtual());
  const j = Math.max(0, Math.min(abas.length - 1, i + (ev.deltaY > 0 ? 1 : -1)));
  if (j !== i) escolherAba(abas[j]);
}, { passive: false });
