// Periféricos Bluetooth (evento `perifericos`): fichas na aba Sistema, espiada "Fone conectado · 80%" quando um
// passa a conectado e alerta quando a bateria de um conectado cai para 15% ou menos (uma vez por descida).
import { S, TEMPO, render } from './estado.js';
import { $, el, icone, sincronizarFilhos } from './dom.js';
import { mostrarMomento } from './momento.js';
import { mostrarAlerta } from './alerta.js';
import { t } from './i18n.js';

const ui = { fichas: $('#pf-fichas') };
const ROTULO = { fone: 'Fone', controle: 'Controle', mouse: 'Mouse', teclado: 'Teclado', outro: 'Dispositivo' };
const ICONE = { fone: '#i-fone', controle: '#i-controle', mouse: '#i-mouse', teclado: '#i-teclado', outro: '#i-bluetooth' };
const MAX_FICHAS = 4;
let baixos = new Set();   // ids já avisados na descida atual
let baseado = false;      // a primeira lista (inicial ou evento) é só a base: sem espiada nem alerta

function normalizar(p) {
  const l = Array.isArray(p) ? p : p && Array.isArray(p.itens) ? p.itens : [];
  return {
    itens: l.filter((x) => x && x.id != null).map((x) => ({
      id: x.id, nome: String(x.nome || ''), tipo: ROTULO[x.tipo] ? x.tipo : 'outro',
      bateria: typeof x.bateria === 'number' ? Math.max(0, Math.min(100, Math.round(x.bateria))) : null,
      conectado: !!x.conectado,
    })),
  };
}

const baixa = (i) => i.conectado && i.bateria != null && i.bateria <= TEMPO.bateriaPeriferico;

export function aplicarPerifericos(p) {
  S.perifs = normalizar(p);
  baixos = new Set(S.perifs.itens.filter(baixa).map((i) => i.id));
  baseado = true;
}

export function aoPerifericos(p) {
  const antes = new Map(S.perifs.itens.map((i) => [i.id, i]));
  if (!baseado || !S.cfg.perifericos) { aplicarPerifericos(p); render(); return; }
  S.perifs = normalizar(p);
  for (const i of S.perifs.itens) {
    const a = antes.get(i.id);
    if (i.conectado && !(a && a.conectado)) {
      mostrarMomento({ icone: ICONE[i.tipo], tit: t(`${ROTULO[i.tipo]} conectado`), det: i.bateria != null ? `${i.bateria}%` : i.nome });
    }
    if (baixa(i)) {
      if (!baixos.has(i.id)) {
        baixos.add(i.id);
        mostrarAlerta({ icone: ICONE[i.tipo], tit: t(`${ROTULO[i.tipo]} com bateria baixa`), det: `${i.nome} · ${i.bateria}%`, cls: i.bateria <= 10 ? 'critica' : 'fraca', dur: TEMPO.alerta });
      }
    } else if (i.bateria != null && i.bateria > TEMPO.bateriaPeriferico) baixos.delete(i.id);
  }
  render();
}

function ficha(i) {
  const f = el('span', `pf${baixa(i) ? ' baixa' : ''}`);
  f.title = i.nome;
  f.setAttribute('aria-label', i.bateria != null ? t('{0}, bateria {1}%', i.nome, i.bateria) : i.nome);
  f.appendChild(icone(ICONE[i.tipo]));
  if (i.bateria != null) f.appendChild(el('span', '', `${i.bateria}%`));
  return f;
}

// Passo do render, só com a aba Sistema à mostra: fichas dos conectados (a linha some sem nenhum)
export function pintarPerifericos() {
  const its = S.perifs.itens.filter((i) => i.conectado && S.cfg.perifericos).slice(0, MAX_FICHAS);
  ui.fichas.classList.toggle('fora', !its.length);
  sincronizarFilhos(ui.fichas, its.map((i) => `${i.id}|${i.tipo}|${i.bateria}|${i.nome}`).join('\n'), () => its.map(ficha));
}
