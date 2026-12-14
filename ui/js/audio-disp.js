// Áudio do sistema na aba Sistema: lista de saídas (a atual marcada; clicar troca o padrão do Windows) e o
// botão do microfone (mudo do endpoint de captura). Evento `audio-dispositivos`; microfone mudo vira um
// indicador vermelho fixo na ilha fechada (render.js, classe `mudo`) e uma espiada curta quando muda.
import { S, TEMPO, render } from './estado.js';
import { $, setTexto, setUso, setAtributo, sincronizarFilhos, el, icone } from './dom.js';
import { comando } from './ponte.js';
import { mostrarMomento } from './momento.js';
import { t } from './i18n.js';

const ui = { lista: $('#sd-lista'), mic: $('#sd-mic'), micIc: $('#sd-mic-ic'), micT: $('#sd-mic-t') };
const MAX_SAIDAS = 4;

function normalizar(a) {
  return {
    saidas: Array.isArray(a && a.saidas) ? a.saidas.filter((x) => x && x.id != null).map((x) => ({ id: x.id, nome: String(x.nome || ''), padrao: !!x.padrao })) : [],
    microfoneMudo: !!(a && a.microfoneMudo),
    temMicrofone: !!(a && a.temMicrofone),
  };
}

// Estado inicial: só guarda (sem espiada)
export function aplicarAudio(a) { S.audio = normalizar(a); }

// Evento `audio-dispositivos`: guarda; mudança do mudo do microfone (por tecla, Windows ou outro app) vira espiada
export function aoAudio(a) {
  const ant = S.audio;
  S.audio = normalizar(a);
  const mudo = S.audio.microfoneMudo;
  if (S.audio.temMicrofone && ant.temMicrofone && ant.microfoneMudo !== mudo) {
    mostrarMomento({ icone: mudo ? '#i-mic-off' : '#i-mic', tit: mudo ? t('Microfone mudo') : t('Microfone ativo'), cls: mudo ? 'vermelho' : '', dur: TEMPO.momentoCurto });
  }
  render();
}

// No máximo 4 saídas; se a atual estiver além da quarta, ela entra no lugar da quarta
function saidasVisiveis() {
  const l = S.audio.saidas;
  if (l.length <= MAX_SAIDAS) return l;
  const v = l.slice(0, MAX_SAIDAS);
  const p = l.findIndex((x) => x.padrao);
  if (p >= MAX_SAIDAS) v[MAX_SAIDAS - 1] = l[p];
  return v;
}

const ehFone = (nome) => /fone|head|buds|airpods|pods|bluetooth/i.test(nome);

function linha(s) {
  const b = el('button', `b sd-item${s.padrao ? ' atual' : ''}`);
  b.dataset.acao = 'saida'; b.dataset.id = String(s.id);
  b.setAttribute('role', 'option'); b.setAttribute('aria-selected', String(s.padrao));
  b.title = s.nome;
  b.append(icone(ehFone(s.nome) ? '#i-fone' : '#i-vol-2', 'sd-ic'), el('span', 'sd-nome', s.nome), icone('#i-check', 'sd-ok'));
  return b;
}

// Passo do render, só com a aba Sistema à mostra
export function pintarAudio() {
  const its = saidasVisiveis();
  sincronizarFilhos(ui.lista, its.map((s) => `${s.id}|${s.nome}|${s.padrao}`).join('\n'), () => (
    its.length ? its.map(linha) : [el('div', 'sd-nada', t('Nenhuma saída'))]
  ));
  const tem = S.audio.temMicrofone, mudo = S.audio.microfoneMudo;
  ui.mic.classList.toggle('fora', !tem);
  ui.mic.classList.toggle('mudo', tem && mudo);
  setUso(ui.micIc, mudo ? '#i-mic-off' : '#i-mic');
  setTexto(ui.micT, mudo ? t('Mic mudo') : t('Mic ativo'));
  setAtributo(ui.mic, 'aria-pressed', mudo);
  setAtributo(ui.mic, 'aria-label', mudo ? t('Microfone mudo: ativar') : t('Microfone ativo: silenciar'));
}

// ---------- Ações (otimistas: a ilha já mostra; se o comando falhar, volta) ----------
export const acoesAudio = {
  saida: (b) => {
    const s = S.audio.saidas.find((x) => String(x.id) === b.dataset.id);
    if (!s || s.padrao) return;
    const antes = S.audio;
    S.audio = { ...antes, saidas: antes.saidas.map((x) => ({ ...x, padrao: x === s })) };
    render();
    comando('audio_definir_saida', { id: s.id }, () => { S.audio = antes; render(); });
  },
  'mic-mudo': () => {
    if (!S.audio.temMicrofone) return;
    const antes = S.audio;
    S.audio = { ...antes, microfoneMudo: !antes.microfoneMudo };
    render();
    comando('microfone_alternar_mudo', undefined, () => { S.audio = antes; render(); });
  },
};
