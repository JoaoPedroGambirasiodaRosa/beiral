// Sistema: aba Sistema (rede, energia, fichas; áudio e periféricos em módulos próprios), avisos (Caps Lock, avião, rede), bateria e privacidade.
import { S, TEMPO, render } from './estado.js';
import { $, setTexto, setUso } from './dom.js';
import { abrirTransiente } from './transiente.js';
import { mostrarAlerta } from './alerta.js';
import { pintarAudio } from './audio-disp.js';
import { pintarPerifericos } from './perifericos.js';
import { t } from './i18n.js';

const el = {
  rede: $('#sc-rede'), redeIc: $('#sc-rede-ic'), redeRot: $('#sc-rede-rot'), redeVal: $('#sc-rede-val'),
  en: $('#sc-en'), enIc: $('#sc-en-ic'), enRot: $('#sc-en-rot'), enVal: $('#sc-en-val'),
  cam: $('#ch-cam'), camT: $('#ch-cam-t'), mic: $('#ch-mic'), micT: $('#ch-mic-t'),
  caps: $('#ch-caps'), aviao: $('#ch-aviao'),
};
const CORES_EN = ['verde', 'laranja', 'vermelho', 'off'];

function iconeBateria(nivel) {
  return nivel <= 15 ? '#i-bat-0' : nivel <= 40 ? '#i-bat-1' : nivel <= 70 ? '#i-bat-2' : '#i-bat-3';
}

// ---------- Aba Sistema (pintada só enquanto está na tela) ----------
export function pintarSistema() {
  // Rede
  const r = S.sis.rede;
  const online = !!(r && r.conectado);
  setUso(el.redeIc, online ? (r.wifi ? '#i-wifi' : '#i-cabo') : '#i-sem-rede');
  setTexto(el.redeRot, online ? (r.wifi ? t('Wi-Fi') : t('Cabo')) : t('Rede'));
  setTexto(el.redeVal, online ? (r.nome || t('Conectado')) : r ? t('Sem internet') : '—');
  el.rede.classList.toggle('off', !online);

  // Energia: bateria quando existe; num desktop o cartão mostra o modo avião
  const b = S.bat;
  const temBat = !!(b && b.temBateria);
  let cor;
  if (temBat) {
    const n = Math.round(b.nivel);
    setUso(el.enIc, b.carregando ? '#i-bat-raio' : iconeBateria(n));
    setTexto(el.enRot, b.carregando ? t('Carregando') : t('Bateria'));
    setTexto(el.enVal, `${n}%`);
    cor = b.carregando ? 'verde' : n <= 10 ? 'vermelho' : n <= 20 ? 'laranja' : 'off';
  } else {
    setUso(el.enIc, '#i-aviao');
    setTexto(el.enRot, t('Modo avião'));
    setTexto(el.enVal, S.sis.aviao ? t('Ativado') : t('Desativado'));
    cor = S.sis.aviao ? '' : 'off';
  }
  for (const c of CORES_EN) el.en.classList.toggle(c, c === cor);

  // Fichas: câmera e microfone mostram o app que está usando
  const p = S.priv;
  el.cam.classList.toggle('on', !!p.camera);
  setTexto(el.camT, p.camera ? (p.appsCamera[0] || t('Câmera')) : t('Câmera'));
  el.mic.classList.toggle('on', !!p.microfone);
  setTexto(el.micT, p.microfone ? (p.appsMicrofone[0] || t('Mic')) : t('Mic'));
  el.caps.classList.toggle('on', !!S.sis.capslock);
  el.aviao.classList.toggle('on', !!S.sis.aviao);
  el.aviao.classList.toggle('fora', !temBat);   // sem bateria, o avião já está no cartão
  pintarPerifericos();
  pintarAudio();
}

// ---------- Avisos do sistema ----------
// Estado inicial (estado_inicial.avisos): só guarda, sem transiente
export function aplicarAvisos(v) {
  S.sis = {
    capslock: !!v.capslock,
    aviao: v.aviao == null ? null : !!v.aviao,
    rede: v.rede ? { conectado: !!v.rede.conectado, nome: v.rede.nome || '', wifi: !!v.rede.wifi } : null,
  };
}

// Com os avisos desligados nas configurações, o estado é guardado mas nada aparece
function avisar(icone, opcoes) {
  if (S.cfg.avisos) abrirTransiente('aviso', icone, opcoes);
  else render();
}

// Evento `aviso`: guarda e mostra como transiente
export function aoAviso(a) {
  if (!a) return;
  if (a.tipo === 'capslock') {
    S.sis.capslock = !!a.ativo;
    avisar('#i-caps', { texto: t(a.ativo ? 'Caps Lock ativado' : 'Caps Lock desativado'), off: !a.ativo });
  } else if (a.tipo === 'aviao') {
    S.sis.aviao = !!a.ativo;
    avisar('#i-aviao', { texto: t(a.ativo ? 'Modo avião ativado' : 'Modo avião desativado'), off: !a.ativo });
  } else if (a.tipo === 'rede') {
    S.sis.rede = { conectado: !!a.conectado, nome: a.nome || '', wifi: !!a.wifi };
    if (a.conectado) avisar(a.wifi ? '#i-wifi' : '#i-cabo', { texto: a.nome ? t('Conectado a {0}', a.nome) : t('Conectado') });
    else avisar('#i-sem-rede', { texto: t('Sem internet'), off: true });
  }
}

// ---------- Bateria ----------
// Evento `bateria`: alerta só quando vem com `evento`; senão só atualiza a aba Sistema
export function aoBateria(b) {
  if (!b) return;
  S.bat = b;
  if (!b.temBateria || !b.evento) { if (S.atual === 'sistema') render(); return; }
  const n = Math.round(b.nivel);
  const dur = TEMPO.alerta;
  if (b.evento === 'fraca') mostrarAlerta({ icone: '#i-bat-0', tit: t('Bateria fraca'), det: t('{0}% restante · conecte o carregador', n), cls: n <= 10 ? 'critica' : 'fraca', dur });
  else if (b.evento === 'carregador-ligado') mostrarAlerta({ icone: '#i-bat-raio', tit: t('Carregando'), det: `${n}%`, cls: 'carga', dur });
  else mostrarAlerta({ icone: iconeBateria(n), tit: t('Carregador desconectado'), det: t('{0}% restante', n), cls: 'off', dur });
}

// ---------- Privacidade (câmera/microfone em uso) ----------
export function aplicarPrivacidade(p) {
  S.priv = {
    camera: !!(p && p.camera), microfone: !!(p && p.microfone),
    appsCamera: (p && p.appsCamera) || [], appsMicrofone: (p && p.appsMicrofone) || [],
  };
}

export function aoPrivacidade(p) {
  aplicarPrivacidade(p);
  render();
}
