// Mídia: textos (título rolando, artista, app), capa, barra de progresso com busca e o evento `midia`.
import { S, B, TEMPO, render, composicaoInicio } from './estado.js';
import { $, palco, VIEWS, setTexto, setVar } from './dom.js';
import { t, aoTrocarIdioma } from './i18n.js';
import { comando } from './ponte.js';
import { setCapa } from './capa.js';
import { aoSairSeFora } from './area.js';

const el = {
  cTitulo: $('#c-titulo'),
  eTitulo: $('#e-titulo'),
  eArtista: $('#e-artista'),
  eApp: $('#e-app'),
  pos: $('#t-pos'),
  dur: $('#t-dur'),
  fill: $('#p-fill'),
  pb: $('#pb'),
};

// Esconde nome de app vazio ou com cara de ID (ex. 308046B0AF4A39CB)
export function nomeApp(a) {
  a = (a || '').trim();
  return !a || /^[0-9a-f]{12,}$/i.test(a) || /^[0-9a-f-]{24,}$/i.test(a) ? '' : a;
}

function fmt(ms) {
  const s = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}

// ---------- Título: largura da espiada e rolagem no widget de mídia ----------
function ajustarMarquee(box) {
  const sp = box.firstElementChild;
  // Compacta: a largura da pílula acompanha o título (o CSS limita entre mínimo e máximo)
  if (box.parentElement === VIEWS.compacta) setVar(palco, '--tit-w', `${Math.ceil(sp.offsetWidth)}px`);
  const sobra = Math.ceil(sp.offsetWidth - box.clientWidth);
  const rola = sobra > 1;
  box.classList.toggle('rola', rola);
  if (rola) {
    setVar(box, '--dx', `${-(sobra + 10)}px`);
    setVar(box, '--dur', `${Math.max(6, sobra / 20 + 4).toFixed(1)}s`);
  }
}

// Depois de mudar a escala ou de a fonte carregar, ou quando o widget de mídia entra no Início, as medidas
// dos títulos (e da barra de progresso) mudam
export function reajustarMarquees() {
  ajustarMarquee(el.cTitulo.parentElement);
  ajustarMarquee(el.eTitulo.parentElement);
  larguraBarra = el.pb.clientWidth;
}

function preencherMidia() {
  const m = S.midia;
  if (!m || !m.ativo) return;
  const titulo = m.titulo || t('Sem título');
  const t1 = setTexto(el.cTitulo, titulo);
  const t2 = setTexto(el.eTitulo, titulo);
  setTexto(el.eArtista, m.artista || m.album || '');
  setTexto(el.eApp, nomeApp(m.app));
  if (m.duracaoMs > 0) setTexto(el.dur, fmt(m.duracaoMs));
  setCapa(m.capa || null);
  if (t1) ajustarMarquee(el.cTitulo.parentElement);
  if (t2) ajustarMarquee(el.eTitulo.parentElement);
}

// ---------- Progresso local ----------
// O Rust manda `midia` só em mudança real e num reforço a cada ~15 s; a posição vem como posicaoMs +
// atualizadoEm e a UI extrapola entre eventos. Nada aqui depende da frequência dos eventos.
// O widget de mídia está na tela (Início aberto com a mídia como principal)
export function midiaAberta() { return S.atual === 'inicio' && composicaoInicio().esq === 'midia'; }

export function podeBuscar(m) { return !!(m && m.ativo && m.podeBuscar && m.duracaoMs > 0); }

function posAtual(m) {
  let p = m.posicaoMs || 0;
  if (m.tocando) p += Math.max(0, Date.now() - (m.atualizadoEm || Date.now()));
  return m.duracaoMs > 0 ? Math.min(p, m.duracaoMs) : p;
}

// Largura da barra em px CSS, medida junto com os títulos (reajustarMarquees já força o layout); o
// preenchimento anda em passos de 1 pixel físico, então só é reescrito quando avança um pixel.
let larguraBarra = 0;
function pxFisicos() {
  if (!larguraBarra) larguraBarra = el.pb.clientWidth;   // 0 enquanto a barra está escondida (sem duração)
  return larguraBarra * devicePixelRatio;
}

let ultSeg = -1, ultFill = '';
// Também é o passo do equalizador no widget aberto (render.js): progresso e barras no mesmo quadro
export function atualizarProgresso() {
  const m = S.midia;
  if (!m || !m.ativo || !(m.duracaoMs > 0)) return;   // sem duração a barra nem aparece
  const p = B.ativo ? B.ms : posAtual(m);   // durante o arraste, a posição é a do dedo
  const px = pxFisicos();
  const f = px > 0 ? Math.round((p / m.duracaoMs) * px) / px : p / m.duracaoMs;
  const fill = `scaleX(${f.toFixed(4)})`;
  if (fill !== ultFill) { ultFill = fill; el.fill.style.transform = fill; }
  const s = Math.floor(p / 1000);
  if (s !== ultSeg) { ultSeg = s; el.pos.textContent = fmt(p); }
}

export function sincronizarProgresso() {
  ultSeg = -1;
  atualizarProgresso();
}

// Só anda com o widget de mídia aberto, tocando, com duração e visível. Com o equalizador andando no widget,
// quem move o progresso é o passo dele (acoplado); sem equalizador ("reduzir movimento"), um passo próprio
// quando a barra avança ~1 pixel físico ou o segundo do tempo vira, o que vier primeiro (nada de rAF).
let tProg = 0, acoplado = false;
function proximoPasso(m) {
  const ateSegundo = 1000 - (posAtual(m) % 1000) + 5;
  return Math.max(33, Math.min(m.duracaoMs / (pxFisicos() || 1), ateSegundo));
}
function passoProgresso() {
  tProg = 0;
  atualizarProgresso();
  ajustarProgresso();
}
// ac: o render informa se o equalizador do widget está levando o progresso
export function ajustarProgresso(ac = acoplado) {
  acoplado = ac;
  const m = S.midia;
  const quer = !acoplado && midiaAberta() && !!(m && m.ativo && m.tocando && m.duracaoMs > 0) && !S.tela && !document.hidden;
  if (quer && !tProg) tProg = setTimeout(passoProgresso, proximoPasso(m));
  else if (!quer && tProg) { clearTimeout(tProg); tProg = 0; }
}

// Arrastar/clicar na barra: mostra a posição ao vivo e só pede ao player ao soltar
{
  let rect = null;
  const msDe = (ev) => Math.max(0, Math.min(1, (ev.clientX - rect.left) / rect.width)) * S.midia.duracaoMs;
  const fim = (confirmar) => {
    if (!B.ativo) return;
    B.ativo = false; rect = null;
    el.pb.classList.remove('arrasta');
    if (confirmar && podeBuscar(S.midia)) {
      const posicaoMs = Math.round(B.ms);
      S.midia = { ...S.midia, posicaoMs, atualizadoEm: Date.now() };
      B.ate = Date.now() + TEMPO.buscaIgnora;
      comando('midia_buscar', { posicaoMs });
    }
    sincronizarProgresso();
    aoSairSeFora();
  };
  el.pb.addEventListener('pointerdown', (ev) => {
    if (ev.button !== 0 || !podeBuscar(S.midia)) return;
    rect = el.pb.getBoundingClientRect();
    B.ativo = true;
    B.ms = msDe(ev);
    el.pb.classList.add('arrasta');
    try { el.pb.setPointerCapture(ev.pointerId); } catch { /* ponteiro sintético (testes) */ }
    sincronizarProgresso();
    ev.preventDefault();
  });
  el.pb.addEventListener('pointermove', (ev) => { if (B.ativo) { B.ms = msDe(ev); atualizarProgresso(); } });
  el.pb.addEventListener('pointerup', () => fim(true));
  el.pb.addEventListener('pointercancel', () => fim(false));
}

// ---------- Espiada: com a ilha fechada, a troca de faixa mostra o título por alguns segundos ----------
let chaveFaixa = '', tEspiada = 0;
function espiar(m) {
  const k = m && m.ativo ? `${m.titulo}|${m.artista}` : '';
  if (k === chaveFaixa) return;
  chaveFaixa = k;
  if (!k || !m.tocando) return;
  S.espiada = true;
  clearTimeout(tEspiada);
  tEspiada = setTimeout(() => { tEspiada = 0; S.espiada = false; render(); }, TEMPO.espiada);
}

// ---------- Evento `midia` ----------
let tPausa = 0;
export function aoMidia(m) {
  // Logo após soltar a barra de progresso o player ainda pode mandar a posição antiga: mantém a nossa.
  const ant = S.midia;
  if (m && ant && Date.now() < B.ate && m.titulo === ant.titulo && Math.abs(posAtual(m) - posAtual(ant)) > 1500) {
    m = { ...m, posicaoMs: ant.posicaoMs, atualizadoEm: ant.atualizadoEm };
  }
  S.midia = m;
  if (m && m.ativo && m.semSom) {
    // O app diz "tocando" mas não sai som há vários segundos: sessão travada, some na hora.
    clearTimeout(tPausa); tPausa = 0;
    S.esquecida = true;
  } else if (!m || !m.ativo || m.tocando) {
    clearTimeout(tPausa); tPausa = 0;
    S.esquecida = false;
  } else if (!tPausa && !S.esquecida) {
    // Pausada: depois de 30 s conta como sem mídia (volta para a ociosa)
    tPausa = setTimeout(() => { tPausa = 0; S.esquecida = true; render(); }, TEMPO.pausaMax);
  }
  preencherMidia();
  espiar(m);
  if (midiaAberta()) sincronizarProgresso();
  render();
}

aoTrocarIdioma(preencherMidia);
