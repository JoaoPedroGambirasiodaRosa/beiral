// Ponte com o Rust: invoke/listen do Tauri ou, no navegador, do mock (ui/mock.js, que só é
// carregado fora do Tauri). Também leva os erros da UI para o log do app.
const TAURI = window.__TAURI__;
export const TEM_TAURI = !!(TAURI && TAURI.core && TAURI.event);

let ponte;
if (TEM_TAURI) {
  ponte = { invoke: TAURI.core.invoke, listen: TAURI.event.listen };
} else {
  // Ganchos para o mock e os testes no navegador; o mock pendura aoIniciar e main.js os métodos
  window.ilha = {};
  ponte = (await import('../mock.js')).criarMock();
}
export const { invoke, listen } = ponte;

// ---------- Log (UI -> Rust) ----------
// Limite próprio de 10 mensagens/min (um erro em laço não inunda o canal do Rust), texto curto e
// nunca com dados de mídia: só mensagens de erro e nomes de comando. Fora do Tauri, só console.
const LOG = { max: 10, janela: 60000, tamanho: 300 };
let janelaIni = 0, naJanela = 0, descartadas = 0;

function enviarLog(nivel, mensagem) {
  const falhou = (e) => console.warn('[beiral] registrar_log falhou', e);   // nunca registra a própria falha
  try {
    Promise.resolve(invoke('registrar_log', { nivel, origem: 'ui', mensagem })).catch(falhou);
  } catch (e) { falhou(e); }
}

export function registrarLog(nivel, mensagem) {
  const txt = String(mensagem).replace(/\s+/g, ' ').trim().slice(0, LOG.tamanho);
  (nivel === 'erro' ? console.error : console.warn)('[beiral]', txt);
  if (!TEM_TAURI) return;
  const agora = Date.now();
  if (agora - janelaIni >= LOG.janela) {
    janelaIni = agora; naJanela = 0;
    if (descartadas) { naJanela++; enviarLog('aviso', `${descartadas} mensagens da UI descartadas (limite ${LOG.max}/min)`); descartadas = 0; }
  }
  if (naJanela >= LOG.max) { descartadas++; return; }
  naJanela++;
  enviarLog(nivel, txt);
}

// Texto de um erro (Error, string do Tauri ou qualquer coisa) para o log
export const textoDe = (e) => (e && e.message) || String(e);

window.addEventListener('error', (ev) => {
  const onde = ev.filename ? ` (${ev.filename.split('/').pop()}:${ev.lineno}:${ev.colno})` : '';
  registrarLog('erro', `${ev.message || 'erro'}${onde}`);
});
window.addEventListener('unhandledrejection', (ev) => registrarLog('erro', `promessa rejeitada: ${textoDe(ev.reason)}`));

// Comando sem esperar resposta: a falha vai para o log (e para aoFalhar, se houver), nunca derruba a UI.
// Devolve uma promessa que sempre resolve, para quem quer agir depois do comando.
export function comando(cmd, args, aoFalhar) {
  const falhou = (e) => {
    registrarLog('aviso', `comando ${cmd} falhou: ${textoDe(e)}`);
    if (aoFalhar) aoFalhar(e);
  };
  try {
    return Promise.resolve(invoke(cmd, args)).catch(falhou);
  } catch (e) {
    falhou(e);
    return Promise.resolve();
  }
}
