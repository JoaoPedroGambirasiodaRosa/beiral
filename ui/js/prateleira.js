// Bandeja de arquivos (código interno: prateleira): referências guardadas pelo Rust. Aqui só desenho a grade,
// trato cliques e começo o arrasto para fora (pointerdown + movimento > 4 px; o arrasto nativo é do Rust).
// Itens automáticos (origem captura/download) ganham um selo e, no hover, quanto falta para saírem.
import { S, TEMPO, render } from './estado.js';
import { $, palco, setTexto, sincronizarFilhos, el, icone } from './dom.js';
import { comando } from './ponte.js';
import { aoSair, limparHover } from './area.js';
import { mostrarMomento } from './momento.js';
import { t, local, aoTrocarIdioma } from './i18n.js';

const ui = { grade: $('#pr-grade'), cont: $('#pr-cont') };
const LIMIAR = 4;
let suprimeAte = 0;

function itens() { return (S.prat && S.prat.itens) || []; }

export function aplicarPrateleira(p) {
  S.prat = { itens: Array.isArray(p && p.itens) ? p.itens : [] };
  pintarPrateleira();
}

// Pinta já na chegada do evento (com a ilha fechada): ao abrir a aba nada é reconstruído e as
// miniaturas já carregaram, então a abertura não atrasa nem "pipoca".
export function aoPrateleira(p) {
  aplicarPrateleira(p);
  if (novo) tentarNovo();
  render();
}

// Evento `prateleira-novo { id, origem }`: item automático chegou. Espiada de 4 s com a miniatura; o item
// costuma chegar no evento `prateleira` junto ou logo depois, então espera um pouco por ele.
const ORIGENS = {
  captura: { icone: '#i-captura', tit: 'Print guardado', selo: 'Captura de tela' },
  download: { icone: '#i-download', tit: 'Download guardado', selo: 'Download' },
};
let novo = null, tNovo = 0;

export function aoPrateleiraNovo(n) {
  if (!n || !ORIGENS[n.origem]) return;   // manual (arrastado por você) não precisa de aviso
  novo = n;
  clearTimeout(tNovo);
  tNovo = setTimeout(() => tentarNovo(true), TEMPO.bandejaEspera);
  tentarNovo();
}

function tentarNovo(desistir = false) {
  if (!novo) return;
  const it = itens().find((i) => String(i.id) === String(novo.id));
  if (!it && !desistir) return;
  const o = ORIGENS[novo.origem];
  const origem = novo.origem;
  novo = null; clearTimeout(tNovo); tNovo = 0;
  mostrarMomento({
    icone: o.icone, tit: t(o.tit), det: it && origem === 'download' ? aparar(it.nome) : '',
    miniatura: it && it.existe && it.miniatura ? it.miniatura : null, aba: 'prateleira',
  });
}

// Nome curto para a espiada (o CSS ainda reticencia se passar da largura máxima)
function aparar(nome) {
  nome = String(nome || '');
  return nome.length > 24 ? `${nome.slice(0, 22)}…` : nome;
}

// Quanto falta para o item automático sair da bandeja
function textoSai(expiraEm) {
  const min = Math.ceil((expiraEm - Date.now()) / 60000);
  if (min <= 1) return t('sai em instantes');
  if (min < 60) return t('sai em {0} min', min);
  const h = Math.floor(min / 60), r = min % 60;
  if (h >= 3) return t('sai em {0} h', h + (r ? 1 : 0));
  return r ? t('sai em {0} h {1} min', h, r) : t('sai em {0} h', h);
}

// Evento `arrasto-arquivo`: entrou abre a ilha na Prateleira como área de soltar; saiu volta ao normal;
// soltou fica na Prateleira (os itens novos chegam pelo evento `prateleira`).
export function aoArrasto(a) {
  const fase = a && a.fase;
  if (fase === 'entrou') {
    S.arrastoArq = true;
    limparHover();
    S.aba = 'prateleira';
    S.hover = true;
  } else if (fase === 'saiu') {
    S.arrastoArq = false;
    aoSair();
  } else if (fase === 'soltou') {
    S.arrastoArq = false;
  } else return;
  render();
}

export function conferirPrateleira() { comando('prateleira_conferir'); }

function tamanho(b) {
  if (!(b >= 0)) return '';
  if (b < 1024) return `${b} B`;
  if (b < 1048576) return `${Math.round(b / 1024)} KB`;
  const num = (v, casas) => v.toLocaleString(local(), { minimumFractionDigits: casas, maximumFractionDigits: casas });
  if (b < 1073741824) return `${num(b / 1048576, b < 10485760 ? 1 : 0)} MB`;
  return `${num(b / 1073741824, 1)} GB`;
}

function meta(it) {
  if (!it.existe) return t('Não encontrado');
  if (it.pasta) return t('Pasta');
  return [it.ext ? String(it.ext).replace(/^\./, '').toUpperCase() : '', tamanho(it.tamanho)].filter(Boolean).join(' · ');
}

function botao(acao, id, rotulo, ic) {
  const b = el('button', 'b pr-bt');
  b.dataset.acao = acao; b.dataset.id = id; b.setAttribute('aria-label', rotulo); b.title = rotulo;
  b.appendChild(icone(ic));
  return b;
}

function cartao(it) {
  const auto = !!ORIGENS[it.origem];
  const c = el('div', 'pr-card' + (it.existe ? '' : ' falta') + (auto && it.expiraEm ? ' auto' : ''));
  c.dataset.acao = 'pr-abrir'; c.dataset.id = it.id;
  const mini = el('div', 'pr-mini');
  mini.appendChild(icone(it.pasta ? '#i-pasta' : '#i-arquivo'));
  if (it.miniatura && it.existe) {
    const img = el('img');
    img.alt = ''; img.draggable = false;
    img.addEventListener('error', () => img.remove());
    img.src = it.miniatura;
    mini.appendChild(img);
  }
  const txt = el('div', 'pr-txt');
  txt.append(el('b', '', it.nome || ''), el('span', 'pr-meta', meta(it)));
  if (auto && it.expiraEm) { const sai = el('span', 'pr-sai', textoSai(it.expiraEm)); sai.dataset.expira = it.expiraEm; txt.appendChild(sai); }
  const ac = el('div', 'pr-acoes');
  ac.append(botao('pr-mostrar', it.id, t('Mostrar na pasta'), '#i-pasta'), botao('pr-remover', it.id, t('Remover da bandeja'), '#i-x'));
  c.append(mini, txt, ac);
  if (auto) {
    const selo = el('i', `pr-selo ${it.origem}`);
    selo.title = t(ORIGENS[it.origem].selo);
    selo.appendChild(icone(ORIGENS[it.origem].icone));
    c.appendChild(selo);
  }
  return c;
}

// Escreve só o que mudou (chave). Só na chegada do evento ou do estado inicial: os itens não mudam entre eles
function pintarPrateleira() {
  const its = itens();
  palco.classList.toggle('prat-vazia', !its.length);
  setTexto(ui.cont, its.length ? t(its.length === 1 ? '{0} item' : '{0} itens', its.length) : '');
  const chave = its.map((i) => `${i.id}|${i.nome}|${i.existe}|${i.miniatura || ''}|${i.tamanho}|${i.origem || ''}|${i.expiraEm || ''}`).join('\n');
  sincronizarFilhos(ui.grade, chave, () => its.map(cartao));
}

// O tempo que falta só envelhece com a bandeja aberta: reescreve quando o mouse entra no cartão
ui.grade.addEventListener('pointerover', (ev) => {
  const sai = ev.target.closest('.pr-card.auto')?.querySelector('.pr-sai');
  if (sai) setTexto(sai, textoSai(Number(sai.dataset.expira)));
});

// ---------- Ações ----------
export const acoesPrateleira = {
  'pr-abrir': (b) => {
    if (Date.now() < suprimeAte) return;
    const it = itens().find((i) => String(i.id) === b.dataset.id);
    if (it && it.existe) comando('prateleira_abrir', { id: b.dataset.id });
    else conferirPrateleira();
  },
  'pr-mostrar': (b) => comando('prateleira_mostrar', { id: b.dataset.id }),
  'pr-remover': (b) => comando('prateleira_remover', { id: b.dataset.id }),
  'pr-limpar': () => comando('prateleira_limpar'),
};

// ---------- Arrastar para fora ----------
let gesto = null;
ui.grade.addEventListener('pointerdown', (ev) => {
  if (ev.button !== 0 || ev.target.closest('.pr-acoes')) return;
  const c = ev.target.closest('.pr-card');
  if (!c) return;
  gesto = { id: c.dataset.id, x: ev.clientX, y: ev.clientY };
  window.addEventListener('pointermove', mover);
  window.addEventListener('pointerup', soltar);
  window.addEventListener('pointercancel', soltar);
});

function soltar() {
  gesto = null;
  window.removeEventListener('pointermove', mover);
  window.removeEventListener('pointerup', soltar);
  window.removeEventListener('pointercancel', soltar);
}

function mover(ev) {
  if (!gesto) return;
  if (Math.hypot(ev.clientX - gesto.x, ev.clientY - gesto.y) <= LIMIAR) return;
  const id = gesto.id;
  const it = itens().find((i) => String(i.id) === id);
  soltar();
  suprimeAte = Date.now() + 500;   // o clique que sobrar do arrasto não abre o arquivo
  if (it && it.existe) comando('prateleira_arrastar', { ids: [id] });
}

aoTrocarIdioma(pintarPrateleira);
