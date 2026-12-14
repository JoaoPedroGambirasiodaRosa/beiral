// Agenda: lista dos próximos eventos (aba), reunião do Início e alerta "Reunião em 5 min".
// Sem polling: um setTimeout para o próximo instante em que algo muda e, só com a ilha visível, um
// tique por minuto para o "em 25 min".
import { S, TEMPO, reuniaoDoMomento, render } from './estado.js';
import { $, palco, setTexto, sincronizarFilhos, el, icone, setAtributo } from './dom.js';
import { invoke, comando, registrarLog, textoDe } from './ponte.js';
import { mostrarAlerta } from './alerta.js';
import { t as tr, local, hora } from './i18n.js';

const ui = {
  lista: $('#ag-lista'), config: $('#ag-config'), cfgErro: $('#ag-cfg-erro'), colar: $('#ag-colar'), sair: $('#ag-sair'),
  rot: $('#ru-rot'), tit: $('#ru-tit'), quando: $('#ru-quando'), local: $('#ru-local'), entrar: $('#ru-entrar'),
};
const MIN = 60000, DIA = 86400000;
const avisados = new Set();
let tProx = 0, tMin = 0, erroColar = '', colando = false, tSair = 0;
let versao = 0;   // sobe a cada evento `agenda` (chave da lista da aba)

export function aplicarAgenda(a) {
  S.agenda = {
    configurada: !!(a && a.configurada),
    eventos: Array.isArray(a && a.eventos) ? a.eventos.filter((e) => e && e.id != null) : [],
    erro: (a && a.erro) || null,
  };
  if (S.agenda.configurada) erroColar = '';
  versao++;
  programar();
}

export function aoAgenda(a) {
  aplicarAgenda(a);
  render();
}

// ---------- Horários ----------
const inicioDoDia = (ms) => { const d = new Date(ms); return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime(); };

function rotuloDia(ms, agora) {
  const dif = Math.round((inicioDoDia(ms) - inicioDoDia(agora)) / DIA);
  if (dif === 0) return tr('Hoje');
  if (dif === 1) return tr('Amanhã');
  const s = new Intl.DateTimeFormat(local(), { weekday: 'long', day: 'numeric' }).format(new Date(ms));
  return s.charAt(0).toUpperCase() + s.slice(1);
}

function quando(e, agora) {
  if (e.inicio <= agora) return tr('agora');
  const min = Math.ceil((e.inicio - agora) / MIN);
  return min < 60 ? tr('em {0} min', min) : hora(e.inicio);
}

const localCurto = (s) => String(s || '').split(/[,\n]/)[0].trim();

// ---------- Alertas e instantes de mudança (sem polling) ----------
function programar() {
  clearTimeout(tProx); tProx = 0;
  const agora = Date.now();
  let prox = Infinity;
  for (const e of S.agenda.eventos) {
    if (e.diaInteiro || e.fim <= agora) continue;
    const aviso = e.inicio - TEMPO.reuniaoAntes;
    if (!avisados.has(e.id) && e.inicio > agora) {
      if (aviso <= agora) { avisados.add(e.id); setTimeout(() => alertar(e), 0); }   // já dentro dos 5 min
      else prox = Math.min(prox, aviso);
    }
    for (const t of [e.inicio - TEMPO.reuniaoJanela, e.inicio, e.fim]) if (t > agora) prox = Math.min(prox, t);
  }
  if (prox === Infinity) return;
  tProx = setTimeout(() => { tProx = 0; programar(); render(); }, Math.min(prox - agora + 50, 2 ** 31 - 1));
}

function alertar(e) {
  if (!S.cfg.agenda) return;
  const abre = e.link ? () => comando('agenda_abrir_link', { id: e.id }) : null;
  const min = Math.max(1, Math.round((e.inicio - Date.now()) / MIN));
  mostrarAlerta({
    icone: '#i-agenda', tit: tr('Reunião em {0} min', Math.min(min, 5)), det: e.titulo || tr('Reunião'),
    cls: 'reuniao', dur: TEMPO.alertaReuniao, aoClicar: abre,
  });
}

// ---------- Widget de reunião do Início ----------
export function pintarReuniao() {
  const agora = Date.now();
  const e = reuniaoDoMomento(agora);
  if (!e) return;
  setTexto(ui.rot, e.inicio <= agora ? tr('Em andamento') : tr('Próxima reunião'));
  setTexto(ui.tit, e.titulo || tr('Sem título'));
  setTexto(ui.quando, quando(e, agora));
  ui.quando.classList.toggle('agora', e.inicio <= agora);
  setTexto(ui.local, localCurto(e.local));
  ui.entrar.classList.toggle('fora', !e.link);
  setAtributo(ui.entrar, 'data-id', e.id);
}

// ---------- Aba Agenda ----------
function linhaEvento(e, agora) {
  if (e.diaInteiro) {
    const f = el('div', 'ag-faixa');
    f.append(icone('#i-agenda'), el('b', '', e.titulo || tr('Sem título')), el('span', '', tr('Dia inteiro')));
    return f;
  }
  const r = el('div', 'ag-ev' + (e.inicio <= agora ? ' agora' : ''));
  const t = el('div', 'ag-hora');
  t.append(el('b', '', e.inicio <= agora ? tr('Agora') : hora(e.inicio)), el('span', '', tr('até {0}', hora(e.fim))));
  const m = el('div', 'ag-info');
  m.appendChild(el('b', '', e.titulo || tr('Sem título')));
  const loc = localCurto(e.local);
  if (loc) m.appendChild(el('span', '', loc));
  r.append(t, m);
  if (e.link) {
    const b = el('button', 'b bm-cheio peq', tr('Entrar'));
    b.dataset.acao = 'ag-entrar'; b.dataset.id = e.id;
    r.appendChild(b);
  }
  return r;
}

export function pintarAgenda() {
  const a = S.agenda, agora = Date.now();
  palco.classList.toggle('ag-sem-config', !a.configurada);
  setTexto(ui.cfgErro, erroColar);
  ui.colar.classList.toggle('ocupado', colando);
  if (!a.configurada) return;
  setTexto(ui.sair, tSair ? tr('Desconectar?') : tr('Desconectar'));
  // Chave = versão da agenda + minuto atual ("agora" e o dia mudam com o tempo); a lista só é filtrada,
  // ordenada e montada quando a chave muda
  sincronizarFilhos(ui.lista, `${versao}#${Math.floor(agora / MIN)}`, () => {
    const evs = a.eventos.filter((e) => e.fim > agora).sort((x, y) => (x.diaInteiro === y.diaInteiro ? x.inicio - y.inicio : x.diaInteiro ? -1 : 1));
    const nos = [];
    if (a.erro) nos.push(el('div', 'ag-erro', a.erro));
    if (!evs.length) nos.push(el('div', 'ag-nada', tr('Nenhum compromisso nos próximos dias.')));
    let grupo = null, dia = '';
    for (const e of evs) {
      const d = rotuloDia(e.diaInteiro ? Math.max(e.inicio, agora) : e.inicio, agora);
      if (d !== dia) {
        dia = d;
        grupo = el('div', 'ag-grupo');
        grupo.appendChild(el('div', 'ag-dia', d));
        nos.push(grupo);
      }
      grupo.appendChild(linhaEvento(e, agora));
    }
    return nos;
  });
}

// ---------- Ações ----------
async function colarLink() {
  if (colando) return;
  colando = true; erroColar = '';
  pintarAgenda();
  try {
    await invoke('agenda_colar_link');
  } catch (e) {
    erroColar = (textoDe(e) || tr('Não foi possível ler o link.')).slice(0, 140);
    registrarLog('aviso', 'agenda_colar_link recusou o link');
  }
  colando = false;
  render();
}

// Desconectar pede um segundo clique: o link secreto teria de ser copiado de novo
function desconectar() {
  const confirmado = !!tSair;
  clearTimeout(tSair); tSair = 0;
  if (confirmado) comando('agenda_desconectar');
  else tSair = setTimeout(() => { tSair = 0; render(); }, TEMPO.agendaConfirma);
  render();
}

export const acoesAgenda = {
  'ag-sair': desconectar,
  'ag-colar': colarLink,
  'ag-atualizar': () => comando('agenda_atualizar'),
  'ag-entrar': (b) => comando('agenda_abrir_link', { id: b.dataset.id }),
};

// Tique de 1 minuto, só enquanto a reunião do Início ou a aba Agenda estão na tela (comp = composição
// do Início deste render)
function tiqueMinuto() { tMin = 0; render(); }
export function ajustarAgenda(est, comp) {
  const quer = !S.tela && !document.hidden && (est === 'agenda' || (est === 'inicio' && comp.dir === 'reuniao'));
  if (quer && !tMin) {
    const d = new Date();
    tMin = setTimeout(tiqueMinuto, 60000 - (d.getSeconds() * 1000 + d.getMilliseconds()) + 50);
  } else if (!quer && tMin) { clearTimeout(tMin); tMin = 0; }
}
