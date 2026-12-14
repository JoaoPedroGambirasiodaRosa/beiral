// Equalizador leve: passos discretos só nas barras da camada visível, parado fora disso.
// Cada redesenho da janela transparente (renderização por software) custa ~1% de CPU por passo/s, e o que
// pesa é a quantidade de quadros, não o tamanho da área. Por isso:
// - fechada (fica na tela o tempo todo, com o vídeo tocando): 2 passos/s (era 2,5);
// - widget de mídia aberto: 5 passos/s, e o mesmo passo leva a barra de progresso (aoPasso), então
//   progresso e equalizador saem no mesmo quadro em vez de dois relógios desencontrados;
// - pausado, sem som (semSom tira a mídia da tela), oculto ou com "reduzir movimento": parado.
// Só escreve a barra cujo valor mudou.
import { $$, VIEWS, WIDGETS, movimentoReduzido } from './dom.js';

const PERIODO_EQ = { compacta: 500, inicio: 200 };

const BARRAS = { compacta: $$('.eq b', VIEWS.compacta), inicio: $$('.eq b', WIDGETS.midia) };
const TODAS = [...BARRAS.compacta, ...BARRAS.inicio];
let eqTimer = 0, eqCamada = null, aoPasso = null;

function passoEq() {
  for (const b of BARRAS[eqCamada]) {
    const v = (0.22 + Math.random() * 0.78).toFixed(2);
    if (b._v !== v) { b._v = v; b.style.transform = `scaleY(${v})`; }
  }
  if (aoPasso) aoPasso();
}

function parar() {
  clearInterval(eqTimer);
  eqTimer = 0; eqCamada = null; aoPasso = null;
}

// camada: 'compacta' | 'inicio' com a mídia tocando nela, ou null para parar.
// passo (opcional): chamado junto de cada passo. Devolve true se o equalizador está andando.
export function atualizarEq(camada, passo = null) {
  if (camada && movimentoReduzido.matches) camada = null;
  aoPasso = camada ? passo : null;
  if (camada === eqCamada) return !!camada;
  parar();
  if (!camada) {
    // Parado: as barras que andaram voltam ao desenho do CSS (numa troca de camada, a que sai fica como
    // está até aqui, para não pular durante o fade)
    for (const b of TODAS) if (b._v) { b._v = ''; b.style.transform = ''; }
    return false;
  }
  eqCamada = camada;
  aoPasso = passo;
  passoEq();
  eqTimer = setInterval(passoEq, PERIODO_EQ[camada]);
  return true;
}
