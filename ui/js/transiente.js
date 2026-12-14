// Transiente: volume, brilho e avisos do sistema (mesma pílula, por 2 s).
// Com `texto` é um aviso (ícone + texto); sem ele, ícone + barra de nível.
import { S, TEMPO, render } from './estado.js';
import { $, palco, VIEWS, setTexto, setUso, larguraEm } from './dom.js';

const el = { icone: $('#tr-icone'), fill: $('#tr-fill'), pct: $('#tr-pct'), txt: $('#tr-txt') };
let tTrans = 0;

export function abrirTransiente(tipo, icone, { nivel = 0, texto = null, off = false } = {}) {
  S.trans = { tipo };
  setUso(el.icone, icone);
  const v = VIEWS.transiente;
  v.classList.toggle('aviso', texto !== null);
  v.classList.toggle('off', off);
  if (texto !== null) {
    setTexto(el.txt, texto);
    // Largura do aviso pelo texto (13.5 = tamanho da fonte em unidades; +2 de folga)
    palco.style.setProperty('--av-tw', `calc(${(larguraEm(el.txt, texto) * 13.5 + 2).toFixed(1)} * var(--ue))`);
  } else {
    el.fill.style.transform = `scaleX(${Math.max(0, Math.min(1, nivel / 100))})`;
    setTexto(el.pct, String(Math.round(nivel)));
  }
  clearTimeout(tTrans); tTrans = 0;
  if (!S.congelado) tTrans = setTimeout(() => { tTrans = 0; S.trans = null; render(); }, TEMPO.transiente);
  render();
}
