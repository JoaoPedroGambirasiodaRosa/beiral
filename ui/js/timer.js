// Timer e cronômetro (só UI; horários absolutos, sem acumular erro).
// timer: `fim` (epoch) enquanto roda, `restanteMs` quando pausado.
// cronômetro: `ref` (epoch de "tempo zero") enquanto roda, `acumMs` quando pausado.
import { S, TEMPO, render } from './estado.js';
import { $, $$, palco, setTexto, setUso } from './dom.js';
import { TEM_TAURI, registrarLog, textoDe } from './ponte.js';
import { mostrarAlerta } from './alerta.js';
import { t as tr, aoTrocarIdioma } from './i18n.js';

const el = {
  pilula: $('#tp-txt'),
  tempo: $('#tx-tempo'),
  rotulo: $('#tx-rot'),
  pausa: $('#tx-pausa'),
  icones: $$('.tc-ic'),
};

let tTick = 0, tFim = 0, hhAtual = 0, tmrChave = '';

aoTrocarIdioma(() => { tmrChave = ''; });

function tmrTempo(t = S.tmr, agora = Date.now()) {
  if (t.tipo === 'timer') return t.pausado ? t.restanteMs : Math.max(0, t.fim - agora);
  return t.pausado ? t.acumMs : Math.max(0, agora - t.ref);
}

function fmtTmr(seg) {
  const h = Math.floor(seg / 3600), m = Math.floor((seg % 3600) / 60), s = seg % 60;
  const dois = (n) => String(n).padStart(2, '0');
  return h > 0 ? `${h}:${dois(m)}:${dois(s)}` : `${dois(m)}:${dois(s)}`;
}

export function tmrIniciarTimer(durMs, restanteMs = durMs) {
  S.tmr = { tipo: 'timer', durMs, fim: Date.now() + restanteMs, pausado: false, restanteMs };
  tmrMudou();
}

export function tmrIniciarCron(acumMs = 0) {
  S.tmr = { tipo: 'cron', ref: Date.now() - acumMs, pausado: false, acumMs };
  tmrMudou();
}

export function tmrAlternarPausa() {
  const t = S.tmr;
  if (!t) return;
  const agora = Date.now();
  if (!t.pausado) {
    const v = tmrTempo(t, agora);
    if (t.tipo === 'timer') t.restanteMs = v; else t.acumMs = v;
    t.pausado = true;
  } else {
    if (t.tipo === 'timer') t.fim = agora + t.restanteMs; else t.ref = agora - t.acumMs;
    t.pausado = false;
  }
  tmrMudou();
}

export function tmrMaisUm() {
  const t = S.tmr;
  if (!t || t.tipo !== 'timer') return;
  if (t.pausado) t.restanteMs += 60000; else t.fim += 60000;
  t.durMs += 60000;
  tmrMudou();
}

export function tmrParar() {
  S.tmr = null;
  tmrMudou();
}

// Reagenda o fim (um único setTimeout, que roda mesmo com a ilha oculta: é o alarme) e redesenha
function tmrMudou() {
  tmrChave = '';
  clearTimeout(tFim); tFim = 0;
  const t = S.tmr;
  if (t && t.tipo === 'timer' && !t.pausado) tFim = setTimeout(tmrFim, tmrTempo(t) + 5);
  render();
}

// forcar: só para testes (encerra na hora)
export function tmrFim(forcar) {
  tFim = 0;
  const t = S.tmr;
  if (!t || t.tipo !== 'timer') return;
  if (!forcar && (t.pausado || tmrTempo(t) > 50)) { tmrMudou(); return; }   // adiado (+1 min) ou pausado
  const min = Math.round(t.durMs / 60000);
  S.tmr = null;
  tocarSom();
  mostrarAlerta({ icone: '#i-timer', tit: tr('Timer concluído'), det: `${min} min`, cls: 'tmr', dur: TEMPO.alertaTimer });
}

// Texto: 1x/s alinhado ao segundo, só enquanto o tempo está visível e andando.
function tmrTexto() {
  const t = S.tmr;
  if (!t) return;
  const v = tmrTempo(t);
  const seg = t.tipo === 'timer' ? Math.ceil(v / 1000) : Math.floor(v / 1000);
  const hh = seg >= 3600 ? 1 : 0;
  if (hh !== hhAtual) { hhAtual = hh; palco.style.setProperty('--hh', hh); }
  const txt = fmtTmr(seg);
  setTexto(el.pilula, txt); setTexto(el.tempo, txt);
}

function tmrTick() {
  tTick = 0;
  tmrTexto();
  const v = tmrTempo();
  const falta = S.tmr.tipo === 'timer' ? (v % 1000 || 1000) : 1000 - (v % 1000);
  tTick = setTimeout(tmrTick, falta + 15);
}

// Passo do render: liga/desliga o tique conforme o tempo está na tela (pílula do timer ou o widget do
// Início; comp = composição do Início deste render)
export function ajustarTimer(est, comp) {
  const t = S.tmr;
  const naTela = est === 'timer' || (est === 'inicio' && comp.dir === 'timer');
  const visivel = !!t && naTela && !S.tela && !document.hidden;
  if (visivel) tmrTexto();
  const quer = visivel && !t.pausado;
  if (quer && !tTick) tmrTick();
  else if (!quer && tTick) { clearTimeout(tTick); tTick = 0; }
  if (!t && hhAtual) { hhAtual = 0; palco.style.removeProperty('--hh'); }
}

// Ícones/rótulos só mudam quando o timer muda de tipo, de pausa ou de duração
export function pintarTimer() {
  const t = S.tmr;
  if (!t) return;
  const min = Math.round((t.durMs || 0) / 60000);
  const chave = `${t.tipo}|${t.pausado}|${min}`;
  if (chave === tmrChave) return;
  tmrChave = chave;
  const icone = t.tipo === 'cron' ? '#i-cron' : '#i-timer';
  for (const u of el.icones) setUso(u, icone);
  setUso(el.pausa, t.pausado ? '#i-play' : '#i-pause');
  setTexto(el.rotulo, t.tipo === 'cron' ? tr('Cronômetro') : tr('Timer · {0} min', min));
}

// Dois tons curtos e suaves (~0,6 s). O contexto só existe durante o som, para não manter o áudio aberto.
function tocarSom() {
  if (!TEM_TAURI) { console.log('[beiral] som do timer (omitido fora do Tauri)'); return; }
  try {
    const ctx = new AudioContext();
    const t0 = ctx.currentTime + 0.04;
    [[880, 0], [1318.5, 0.3]].forEach(([freq, atraso]) => {
      const osc = ctx.createOscillator(), g = ctx.createGain();
      osc.type = 'sine';
      osc.frequency.value = freq;
      const ini = t0 + atraso;
      g.gain.setValueAtTime(0.0001, ini);
      g.gain.linearRampToValueAtTime(0.14, ini + 0.02);
      g.gain.exponentialRampToValueAtTime(0.0001, ini + 0.3);
      osc.connect(g).connect(ctx.destination);
      osc.start(ini);
      osc.stop(ini + 0.32);
    });
    if (ctx.state === 'suspended') ctx.resume();
    setTimeout(() => ctx.close(), 1200);
  } catch (e) { registrarLog('aviso', `som do timer falhou: ${textoDe(e)}`); }
}
