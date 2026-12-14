// Volume: dois alvos (geral e do app da mídia) com o mesmo mecanismo.
// Cada alvo tem o próprio estado, limitador de envio (~30/s) e janelas de proteção contra o eco
// dos nossos comandos. O slider da aba Mídia controla o app quando há sessão (`disponivel`);
// o da aba Sistema e as teclas de volume ficam no geral.
import { S, TEMPO } from './estado.js';
import { $$, setUso, setAtributo, setVar } from './dom.js';
import { comando } from './ponte.js';
import { t } from './i18n.js';
import { nomeApp } from './midia.js';
import { abrirTransiente } from './transiente.js';
import { aoSairSeFora } from './area.js';

const novoAlvo = (cmdNivel, cmdMudo, est) => ({ cmdNivel, cmdMudo, est, tVol: 0, ultEnvio: 0, ultUso: 0, pend: null, soltouEm: 0, arrasto: false });
const GERAL = novoAlvo('volume_definir', 'volume_alternar_mudo', S.vol);
const APPV = novoAlvo('app_volume_definir', 'app_volume_alternar_mudo', S.volApp);

// Um controle por .vol no HTML (data-dono = midia | geral)
const vols = $$('.vol').map((raiz) => ({
  raiz, dono: raiz.dataset.dono, vs: raiz.querySelector('.vs'), vb: raiz.querySelector('.vb'), uso: raiz.querySelector('.vb use'), rot: '',
}));
const alvoDe = (v) => (v.dono === 'midia' && S.volApp.disponivel ? APPV : GERAL);
const mexendo = (al) => al.arrasto || Date.now() - al.soltouEm < TEMPO.volIgnora;

function iconeVolume(nivel, mudo) {
  if (mudo) return '#i-vol-mudo';
  if (nivel <= 0) return '#i-vol-0';
  return nivel < 34 ? '#i-vol-1' : nivel < 67 ? '#i-vol-2' : '#i-vol-3';
}

function pintarVolume() {
  for (const v of vols) {
    const al = alvoDe(v), { nivel, mudo } = al.est;
    setVar(v.vs, '--p', nivel);
    setAtributo(v.vs, 'aria-valuenow', Math.round(nivel));
    v.raiz.classList.toggle('mudo', !!mudo);
    v.raiz.classList.toggle('app', al === APPV);
    setUso(v.uso, iconeVolume(nivel, mudo));
    const rot = al === APPV ? t('Volume do {0}', S.volApp.app || 'app') : t('Volume');
    if (rot !== v.rot) { v.rot = rot; v.vs.setAttribute('aria-label', rot); v.vs.title = rot; v.vb.title = rot; }
  }
}

// Envio limitado a ~30/s, sempre entregando o último valor
function enviarVolume(al, n) {
  al.pend = n;
  if (al.tVol) return;
  al.tVol = setTimeout(() => descarregarVolume(al), Math.max(0, TEMPO.volEnvio - (Date.now() - al.ultEnvio)));
}
function descarregarVolume(al) {
  al.tVol = 0;
  if (al.pend == null) return;
  const nivel = al.pend; al.pend = null;
  al.ultEnvio = al.ultUso = Date.now();
  comando(al.cmdNivel, { nivel });
}
function definirVolume(al, n) {
  n = Math.max(0, Math.min(100, Math.round(n)));
  al.est.nivel = n;
  if (n > 0) al.est.mudo = false;
  al.ultUso = Date.now();
  pintarVolume();
  enviarVolume(al, n);
}
function alternarMudo(al) {
  al.ultUso = Date.now();
  al.est.mudo = !al.est.mudo;
  pintarVolume();
  comando(al.cmdMudo);
}

// Clique no ícone de um dos controles (delegado pelo acoes.js)
export function alternarMudoDe(botao) {
  const v = vols.find((x) => x.raiz.contains(botao));
  if (v) alternarMudo(alvoDe(v));
}

// Arraste e roda do mouse no slider
for (const v of vols) {
  const nivelDe = (ev, r) => ((ev.clientX - r.left) / r.width) * 100;
  let rect = null, al = null;
  v.vs.addEventListener('pointerdown', (ev) => {
    if (ev.button !== 0) return;
    al = alvoDe(v);   // o alvo fica fixo durante o arraste, mesmo que a sessão do app mude
    rect = v.vs.getBoundingClientRect();
    al.arrasto = S.arrasto = true;
    v.vs.classList.add('arrasta');
    // Sem try, um ponteiro que não pode ser capturado deixaria S.arrasto preso (a ilha não recolheria).
    try { v.vs.setPointerCapture(ev.pointerId); } catch { /* ponteiro sintético (testes) */ }
    definirVolume(al, nivelDe(ev, rect));
    ev.preventDefault();
  });
  v.vs.addEventListener('pointermove', (ev) => { if (al && rect) definirVolume(al, nivelDe(ev, rect)); });
  const soltar = () => {
    if (!al) return;
    al.arrasto = S.arrasto = false; al.soltouEm = Date.now();
    al = null; rect = null;
    v.vs.classList.remove('arrasta');
    aoSairSeFora();
  };
  v.vs.addEventListener('pointerup', soltar);
  v.vs.addEventListener('pointercancel', soltar);
  v.raiz.addEventListener('wheel', (ev) => {
    ev.preventDefault();
    const a = alvoDe(v);
    a.soltouEm = Date.now();
    definirVolume(a, a.est.nivel + (ev.deltaY < 0 ? 5 : -5));
  }, { passive: false });
}

// Atualiza o estado do alvo com o que veio do Rust, exceto enquanto o usuário mexe (eco do nosso comando)
function aplicarAlvo(al, vl) {
  if (mexendo(al)) return;
  al.est.nivel = vl.nivel;
  al.est.mudo = !!vl.mudo;
}

// Estado inicial do volume geral (sem transiente)
export function aplicarVolume(vl) {
  aplicarAlvo(GERAL, vl);
  pintarVolume();
}

// Evento `volume`: teclas de volume viram transiente; o eco dos nossos comandos, não
export function aoVolume(vl) {
  const nosso = Date.now() - GERAL.ultUso < TEMPO.volSupTrans;
  aplicarVolume(vl);
  if (GERAL.arrasto || nosso) return;
  abrirTransiente('volume', iconeVolume(vl.nivel, vl.mudo), { nivel: vl.mudo ? 0 : vl.nivel });
}

// Evento `volume-app` (e estado inicial): nunca vira transiente (só o geral, das teclas, aparece como HUD)
export function aplicarVolumeApp(va) {
  if (!va) return;
  const e = S.volApp;
  e.disponivel = !!va.disponivel;
  e.app = nomeApp(va.app) || nomeApp(S.midia && S.midia.app);
  aplicarAlvo(APPV, va);
  pintarVolume();
}
