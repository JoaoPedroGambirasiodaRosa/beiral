// Relógio do Início: só roda enquanto visível e acorda no começo de cada minuto (sem tique por segundo).
// Os formatadores são criados a cada tique (1/min) de propósito: assim pegam troca de fuso horário.
import { S } from './estado.js';
import { $, setTexto } from './dom.js';
import { local, hora, aoTrocarIdioma } from './i18n.js';

const el = { hora: $('#relogio-hora'), dia: $('#relogio-dia'), data: $('#relogio-data') };
let tClock = 0;

function tickRelogio() {
  const d = new Date();
  setTexto(el.hora, hora(d));
  const dia = new Intl.DateTimeFormat(local(), { weekday: 'long' }).format(d);
  setTexto(el.dia, dia.charAt(0).toUpperCase() + dia.slice(1));
  setTexto(el.data, new Intl.DateTimeFormat(local(), { day: 'numeric', month: 'long' }).format(d));
  tClock = setTimeout(tickRelogio, 60000 - (d.getSeconds() * 1000 + d.getMilliseconds()) + 50);
}

// Passo do render (comp = composição do Início deste render)
export function ajustarRelogio(est, comp) {
  const quer = est === 'inicio' && (comp.esq === 'relogio' || comp.dir === 'relogio') && !S.tela && !document.hidden;
  if (quer && !tClock) tickRelogio();
  else if (!quer && tClock) { clearTimeout(tClock); tClock = 0; }
}

// O próximo render refaz dia e data no idioma novo
aoTrocarIdioma(() => { clearTimeout(tClock); tClock = 0; });
