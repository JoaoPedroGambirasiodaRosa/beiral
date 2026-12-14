// Inicialização: registra os ouvintes dos eventos do Rust, monta o estado inicial e o primeiro render.
// ponte.js vem primeiro para os ganchos de erro valerem desde o início.
import { TEM_TAURI, invoke, listen, registrarLog, textoDe } from './ponte.js';
import './i18n.js';   // colhe os textos do HTML antes de os outros módulos escreverem neles
import { S, render } from './estado.js';
import './render.js';
import './acoes.js';
import { limparHover } from './area.js';
import { escolherAba } from './abas.js';
import { aoMidia, reajustarMarquees } from './midia.js';
import { aoVolume, aplicarVolume, aplicarVolumeApp } from './volume.js';
import { abrirTransiente } from './transiente.js';
import { aoAviso, aoBateria, aoPrivacidade, aplicarAvisos, aplicarPrivacidade } from './sistema.js';
import { tmrIniciarTimer, tmrIniciarCron, tmrAlternarPausa, tmrFim } from './timer.js';
import { aplicarEscala, aoMonitor } from './escala.js';
import { aoPrateleira, aplicarPrateleira, aoArrasto, aoPrateleiraNovo } from './prateleira.js';
import { aoClaude, aplicarClaude, aoClaudeAviso } from './claude.js';
import { aoClaudeSessoes, aplicarSessoes } from './sessoes.js';
import { aoAudio, aplicarAudio } from './audio-disp.js';
import { aoPerifericos, aplicarPerifericos } from './perifericos.js';
import { aoAgenda, aplicarAgenda } from './agenda.js';
import { carregarNotas } from './notas.js';
import { aoTeclado } from './teclado.js';
import { aoConfig, aplicarConfig, aoAbrirConfig } from './config.js';

function aoTelaCheia(t) {
  S.tela = !!(t && t.ativa);
  if (S.tela) { limparHover(); S.hover = false; }
  render();
}

// Ganchos só para o mock/testes no navegador (fora do Tauri); ponte.js já criou window.ilha
if (!TEM_TAURI) {
  Object.assign(window.ilha, {
    hover(v) { limparHover(); S.hover = !!v; render(); },
    congelar() { S.congelado = true; },
    timer(restanteMs, durMs) { tmrIniciarTimer(durMs || restanteMs, restanteMs); },
    cron(acumMs) { tmrIniciarCron(acumMs); },
    pausarTimer() { if (S.tmr && !S.tmr.pausado) tmrAlternarPausa(); },
    fimTimer() { tmrFim(true); },
    aba(nome) { escolherAba(nome); },
    espiada(v) { S.espiada = !!v; render(); },
    espiadaClaude(v) { S.claudeEspiada = !!v; render(); },
  });
}

// 1) registra TODOS os ouvintes; 2) pede o estado inicial. Um evento que chegue antes da resposta
// é mais novo que ela, então o instantâneo só preenche o que nenhum evento tocou.
async function iniciar() {
  const vistos = new Set();
  const ev = (nome, fn) => listen(nome, (e) => { vistos.add(nome); fn(e.payload); });
  await Promise.all([
    ev('config', aoConfig),
    ev('abrir-config', aoAbrirConfig),
    ev('midia', aoMidia),
    ev('volume', aoVolume),
    ev('volume-app', aplicarVolumeApp),
    ev('brilho', (b) => abrirTransiente('brilho', '#i-brilho', { nivel: b.nivel })),
    ev('privacidade', aoPrivacidade),
    ev('bateria', aoBateria),
    ev('aviso', aoAviso),
    ev('tela-cheia', aoTelaCheia),
    ev('monitor', aoMonitor),
    ev('prateleira', aoPrateleira),
    ev('arrasto-arquivo', aoArrasto),
    ev('claude', aoClaude),
    ev('claude-aviso', aoClaudeAviso),
    ev('prateleira-novo', aoPrateleiraNovo),
    ev('claude-sessoes', aoClaudeSessoes),
    ev('audio-dispositivos', aoAudio),
    ev('perifericos', aoPerifericos),
    ev('agenda', aoAgenda),
    ev('teclado', aoTeclado),
  ]);

  aplicarEscala(null);
  let ini = null;
  try { ini = await invoke('estado_inicial'); } catch (e) { registrarLog('erro', `estado_inicial falhou: ${textoDe(e)}`); }
  if (ini) {
    const usar = (evento, campo, fn) => { if (ini[campo] && !vistos.has(evento)) fn(ini[campo]); };
    usar('config', 'config', aplicarConfig);   // primeiro: os textos abaixo já saem no idioma certo
    usar('monitor', 'monitor', aplicarEscala);
    usar('volume', 'volume', aplicarVolume);
    usar('volume-app', 'volumeApp', aplicarVolumeApp);
    usar('privacidade', 'privacidade', aplicarPrivacidade);
    usar('bateria', 'bateria', (b) => { S.bat = b; });
    usar('aviso', 'avisos', aplicarAvisos);
    usar('tela-cheia', 'telaCheia', (t) => { S.tela = !!t.ativa; });
    usar('midia', 'midia', aoMidia);
    usar('prateleira', 'prateleira', aplicarPrateleira);
    usar('claude', 'claude', aplicarClaude);
    usar('claude-sessoes', 'claudeSessoes', aplicarSessoes);
    usar('audio-dispositivos', 'audioDispositivos', aplicarAudio);
    usar('perifericos', 'perifericos', aplicarPerifericos);
    usar('agenda', 'agenda', aplicarAgenda);
  }
  render();
  carregarNotas();
  if (document.fonts && document.fonts.ready) document.fonts.ready.then(reajustarMarquees);
}

// Documento escondido/visível: render() para ou retoma equalizador, progresso, timer e relógio
document.addEventListener('visibilitychange', render);

iniciar().then(() => { if (window.ilha && window.ilha.aoIniciar) window.ilha.aoIniciar(); });
