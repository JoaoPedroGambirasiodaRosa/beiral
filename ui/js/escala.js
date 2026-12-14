// Escala (--e e --g) e troca de monitor.
import { S, TEMPO, ESCALA, render } from './estado.js';
import { palco } from './dom.js';
import { reajustarMarquees } from './midia.js';
import { limparHover } from './area.js';

let escalaAtual = 0, tMon = 0;

// Tamanho fixo em qualquer monitor: --e e --g valem o mesmo. O parâmetro fica para
// a chamada do evento `monitor` (a escala do Windows já vem resolvida em px lógicos).
export function aplicarEscala(_mon) {
  const e = ESCALA, g = ESCALA;
  if (e === escalaAtual) return;
  escalaAtual = e;
  const st = document.documentElement.style;
  st.setProperty('--e', e.toFixed(3));
  st.setProperty('--g', g.toFixed(3));
  reajustarMarquees();
}

// Evento `monitor`: a ilha some na hora (sem transição) e reaparece com fade no monitor novo
export function aoMonitor(mon) {
  aplicarEscala(mon);
  limparHover(); S.hover = false;
  palco.classList.add('trocando');
  void palco.offsetWidth;   // aplica o "sumido" antes de agendar a volta
  clearTimeout(tMon);
  tMon = setTimeout(() => { tMon = 0; palco.classList.remove('trocando'); }, TEMPO.trocaMonitor);
  render();
}
