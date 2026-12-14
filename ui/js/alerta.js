// Alerta: bateria, carregador e fim do timer (pílula com ícone em círculo colorido, por alguns segundos).
import { S, render } from './estado.js';
import { $, palco, VIEWS, setTexto, setUso, larguraEm } from './dom.js';

const el = { icone: $('#al-icone'), tit: $('#al-tit'), det: $('#al-det'), circulo: $('.al-ic') };
const CLASSES = ['fraca', 'critica', 'carga', 'off', 'tmr', 'claude', 'reuniao'];
let tAlerta = 0, aoClicar = null;

// cls: uma de CLASSES (cor do círculo); dur: ms até fechar sozinho
// aoClicar (opcional): chamado quando o usuário clica no alerta (além de fechá-lo)
export function mostrarAlerta({ icone, tit, det, cls, dur, aoClicar: cb = null }) {
  aoClicar = cb;
  VIEWS.alerta.classList.remove(...CLASSES);
  VIEWS.alerta.classList.add(cls);
  S.alerta = { cls };
  setUso(el.icone, icone);
  setTexto(el.tit, tit);
  setTexto(el.det, det);
  // Novo alerta sobre outro: reinicia a animação para repetir o pop do ícone
  if (S.atual === 'alerta') { el.circulo.style.animation = 'none'; void el.circulo.offsetWidth; el.circulo.style.animation = ''; }
  // Largura pelo texto mais largo (título 15 e detalhe 13.5 unidades; +8 de folga)
  const emAl = Math.max(larguraEm(el.tit, tit) * 15, larguraEm(el.det, det) * 13.5);
  palco.style.setProperty('--al-tw', `calc(${(emAl + 8).toFixed(1)} * var(--ue))`);
  clearTimeout(tAlerta); tAlerta = 0;
  if (!S.congelado) tAlerta = setTimeout(fecharAlerta, dur);
  render();
}

export function clicarAlerta() {
  const f = aoClicar;
  fecharAlerta();
  if (f) f();
}

export function fecharAlerta() {
  clearTimeout(tAlerta); tAlerta = 0;
  aoClicar = null;
  if (!S.alerta) return;
  S.alerta = null;
  render();
}
