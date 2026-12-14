// Notas livres e tarefas. Carrega com notas_ler() ao iniciar e salva com notas_salvar agrupado (1 s).
import { S, TEMPO, render, tarefasPendentes } from './estado.js';
import { $, setTexto, sincronizarFilhos, el, icone } from './dom.js';
import { invoke, comando, registrarLog, textoDe } from './ponte.js';
import { t as tr } from './i18n.js';

const ui = { area: $('#nt-area'), lista: $('#nt-lista'), nova: $('#nt-nova'), ta: $('#ta-lista'), taMais: $('#ta-mais') };
let tSalva = 0, seq = 0;
// Versão das tarefas: sobe a cada mudança e serve de chave para as listas (sem remontar uma string com
// todas as tarefas a cada render)
let versao = 0;

export async function carregarNotas() {
  try {
    const d = await invoke('notas_ler');
    if (d) {
      S.notas = {
        texto: typeof d.texto === 'string' ? d.texto : '',
        tarefas: Array.isArray(d.tarefas) ? d.tarefas.map((t) => ({ id: String(t.id), texto: String(t.texto || ''), feita: !!t.feita })) : [],
      };
      versao++;
    }
  } catch (e) { registrarLog('aviso', `notas_ler falhou: ${textoDe(e)}`); }
  render();
}

function salvarJa() {
  clearTimeout(tSalva); tSalva = 0;
  comando('notas_salvar', { dados: { texto: S.notas.texto, tarefas: S.notas.tarefas } });
}
function agendarSalvar() {
  clearTimeout(tSalva);
  tSalva = setTimeout(salvarJa, TEMPO.notasSalva);
}
// Tarefas mudaram: nova versão, salvar (agrupado) e redesenhar
function tarefasMudaram() {
  versao++;
  agendarSalvar();
  render();
}

// Ao sair do campo o que falta salvar vai na hora
const salvarPendente = () => { if (tSalva) salvarJa(); };
ui.area.addEventListener('blur', salvarPendente);
ui.nova.addEventListener('blur', salvarPendente);

ui.area.addEventListener('input', () => { S.notas.texto = ui.area.value; agendarSalvar(); });

ui.nova.addEventListener('keydown', (ev) => {
  if (ev.key !== 'Enter' || ev.isComposing) return;
  const texto = ui.nova.value.replace(/\s+/g, ' ').trim();
  if (!texto) return;
  ui.nova.value = '';
  S.notas.tarefas.push({ id: `t${Date.now().toString(36)}${(seq++).toString(36)}`, texto, feita: false });
  tarefasMudaram();
  ui.lista.scrollTop = ui.lista.scrollHeight;
});

function alternar(id) {
  const t = S.notas.tarefas.find((x) => x.id === id);
  if (!t) return;
  t.feita = !t.feita;
  tarefasMudaram();
}
function remover(id) {
  S.notas.tarefas = S.notas.tarefas.filter((x) => x.id !== id);
  tarefasMudaram();
}

export const acoesNotas = {
  'nt-feita': (b) => alternar(b.closest('[data-id]').dataset.id),
  'nt-remover': (b) => remover(b.closest('[data-id]').dataset.id),
  'ta-feita': (b) => alternar(b.dataset.id),
};

function linha(t) {
  const r = el('div', 'nt-tar' + (t.feita ? ' feita' : ''));
  r.dataset.id = t.id;
  const ck = el('button', 'b ck'); ck.dataset.acao = 'nt-feita'; ck.setAttribute('aria-label', tr(t.feita ? 'Desmarcar' : 'Marcar como feita'));
  ck.appendChild(icone('#i-check'));
  const x = el('button', 'b nt-x'); x.dataset.acao = 'nt-remover'; x.setAttribute('aria-label', tr('Remover tarefa'));
  x.appendChild(icone('#i-x'));
  r.append(ck, el('span', 'nt-tx', t.texto), x);
  return r;
}

// Aba Notas (só na tela). A caixa de texto só é reescrita quando difere do que está guardado.
export function pintarNotas() {
  if (document.activeElement !== ui.area && ui.area.value !== S.notas.texto) ui.area.value = S.notas.texto;
  sincronizarFilhos(ui.lista, versao, () => S.notas.tarefas.map(linha));
}

// Widget de tarefas do Início (só quando é o widget de contexto): até 3 pendentes
export function pintarTarefasInicio() {
  if (ui.ta._chave === versao) return;
  const pend = tarefasPendentes();
  const vis = pend.slice(0, 3);
  setTexto(ui.taMais, pend.length > vis.length ? `+${pend.length - vis.length}` : '');
  sincronizarFilhos(ui.ta, versao, () => vis.map((t) => {
    const b = el('button', 'b ta-item');
    b.dataset.acao = 'ta-feita'; b.dataset.id = t.id; b.title = tr('Marcar como feita');
    b.append(el('i', 'ta-ck'), el('span', '', t.texto));
    return b;
  }));
}
