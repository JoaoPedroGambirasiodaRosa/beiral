// Espiadas de momento na ilha fechada: print guardado, periférico conectado, Claude terminou, microfone mudo.
// Uma pílula de uma linha (ícone ou miniatura + texto), 3–4 s, que nunca fica: some sozinha. Só aparece com a
// ilha fechada; se o usuário abrir a ilha (hover), ela cede o lugar e, se tiver `aba`, a ilha abre nela.
import { S, TEMPO, render } from './estado.js';
import { $, palco, VIEWS, setTexto, setUso, setAtributo, larguraEm } from './dom.js';

const el = { ic: $('.mo-ic'), uso: $('#mo-uso'), img: $('#mo-img'), tit: $('#mo-tit'), det: $('#mo-det') };
const CORES = ['verde', 'laranja', 'vermelho'];
let tMomento = 0;

el.img.addEventListener('error', () => el.ic.classList.remove('foto'));

// cls: '' (neutro) | verde | laranja | vermelho (cor do círculo do ícone); miniatura: URL ou null;
// aba: aba que a ilha abre se o usuário passar o mouse ou clicar; dur: ms até sumir
export function mostrarMomento({ icone, tit, det = '', cls = '', miniatura = null, aba = null, dur = TEMPO.momento }) {
  if (S.tela || S.hover) return;
  const v = VIEWS.momento;
  for (const c of CORES) v.classList.toggle(c, c === cls);
  setUso(el.uso, icone);
  if (miniatura) {
    if (el.img.getAttribute('src') !== miniatura) el.img.src = miniatura;
    el.ic.classList.add('foto');
  } else el.ic.classList.remove('foto');
  const detTxt = det ? ` · ${det}` : '';
  setTexto(el.tit, tit);
  setTexto(el.det, detTxt);
  setAtributo(v, 'aria-label', tit + detTxt);
  // Largura pelo texto (13.5 unidades de fonte, +2 de folga; o CSS limita)
  const em = (larguraEm(el.tit, tit) + larguraEm(el.det, detTxt)) * 13.5;
  palco.style.setProperty('--mo-tw', `calc(${(em + 2).toFixed(1)} * var(--ue))`);
  S.momento = { aba };
  clearTimeout(tMomento); tMomento = 0;
  if (!S.congelado) tMomento = setTimeout(fecharMomento, dur);
  render();
}

export function fecharMomento() {
  clearTimeout(tMomento); tMomento = 0;
  if (!S.momento) return;
  S.momento = null;
  render();
}

// Chamado pelo render quando a ilha abre com uma espiada na tela: a espiada some e, se pedia uma aba, a ilha
// abre nela (a escolha vale como as manuais, por 30 s depois de sair).
export function consumirNaAbertura() {
  if (!S.momento || !S.hover) return;
  const aba = S.momento.aba;
  clearTimeout(tMomento); tMomento = 0;
  S.momento = null;
  if (aba) { S.aba = aba; S.abaAte = Date.now() + TEMPO.abaLembra; }
}

// Clique na espiada: some e deixa a aba pedida escolhida; o hover (o mouse já está na zona) abre a ilha nela.
export function clicarMomento() {
  const m = S.momento;
  if (!m) return;
  if (m.aba) { S.aba = m.aba; S.abaAte = Date.now() + TEMPO.abaLembra; }
  fecharMomento();
}
