// Área interativa (fora dela a janela é clique-através), o hover que expande a ilha e o pedido de memória
// baixa ao Rust quando a ilha está fechada.
import { S, B, TEMPO, ESTADOS_ABAS, render } from './estado.js';
import { palco, zona } from './dom.js';
import { invoke, comando, textoDe } from './ponte.js';

// ---------- Área interativa ----------
const VAZIA = { x: 0, y: 0, largura: 0, altura: 0 };
let tEntra = 0, tSai = 0;   // atrasos do hover (abaixo)
let areaEnviada = null, tArea = 0, chaveArea = '';

function medirAlvo() {
  if (S.tela) return VAZIA;
  const r = zona.getBoundingClientRect();   // a zona já é a área interativa (ociosa: generosa)
  const x = Math.max(0, Math.floor(r.left));
  return { x, y: 0, largura: Math.ceil(r.right) - x, altura: Math.ceil(r.height) };
}

function uniao(a, b) {
  const x1 = Math.min(a.x, b.x), y1 = Math.min(a.y, b.y);
  const x2 = Math.max(a.x + a.largura, b.x + b.largura);
  const y2 = Math.max(a.y + a.altura, b.y + b.altura);
  return { x: x1, y: y1, largura: x2 - x1, altura: y2 - y1 };
}

const igual = (a, b) => a && b && a.x === b.x && a.y === b.y && a.largura === b.largura && a.altura === b.altura;

function enviarArea(a) {
  if (igual(a, areaEnviada)) return;
  areaEnviada = a;
  comando('definir_area_interativa', a);
}

// Ao crescer, libera a área nova já; ao encolher, só depois da animação (senão o mouse "cai"
// através da borda que ainda está sendo desenhada).
// O tamanho da zona só depende do estado, das classes e das variáveis no estilo do #palco (--np, --tit-w,
// --av-tw, --al-tw, --hh): sem mudança nelas, não mede de novo (getBoundingClientRect força o layout) e
// mantém a decisão anterior, inclusive o envio adiado do fim do encolhimento.
export function agendarArea() {
  const chave = `${palco.dataset.estado}|${palco.className}|${palco.style.cssText}`;
  if (chave === chaveArea) return;
  chaveArea = chave;
  clearTimeout(tArea);
  tArea = 0;
  const alvo = medirAlvo();
  const ant = areaEnviada;
  if (!ant || S.tela || alvo.largura === 0) { enviarArea(alvo); return; }
  const u = uniao(ant, alvo);
  enviarArea(u);
  if (!igual(u, alvo)) tArea = setTimeout(() => { tArea = 0; enviarArea(medirAlvo()); }, TEMPO.morph + 80);
}

// ---------- Memória do WebView (comando janela_memoria) ----------
// Fechada ou oculta (tela cheia): memória baixa. No começo do hover, antes do morph, volta ao normal para
// a abertura não esperar. Baixar só depois do fechamento terminar (o recolhimento não disputa com a limpeza
// do WebView) e nunca repetir o último pedido. Sem o comando (mock ou Rust antigo): silêncio, sem log.
const ESPERA_BAIXAR = 400;   // > fechamento (230 ms) e recolhimento por tela cheia (260 ms)
let memEnviada = null, tMem = 0, semMemoria = false;

function pedirMemoria(baixa) {
  tMem = 0;
  if (semMemoria || baixa === memEnviada) return;
  memEnviada = baixa;
  const falhou = (e) => { if (/not found|desconhecido|unknown/i.test(textoDe(e))) semMemoria = true; };
  try {
    Promise.resolve(invoke('janela_memoria', { baixa })).catch(falhou);
  } catch (e) { falhou(e); }
}

// Chamado no fim de cada render e nas bordas do hover
export function ajustarMemoria() {
  const aberta = !S.tela && (ESTADOS_ABAS.has(S.atual) || S.hover || !!tEntra);
  if (aberta) {
    clearTimeout(tMem); tMem = 0;
    pedirMemoria(false);
  } else if (!tMem && memEnviada !== true) {
    tMem = setTimeout(pedirMemoria, ESPERA_BAIXAR, true);
  }
}

// ---------- Hover: entra com atraso, sai com atraso maior (não pisca ao passar de raspão) ----------
export function limparHover() {
  clearTimeout(tEntra); clearTimeout(tSai);
  tEntra = tSai = 0;
}

zona.addEventListener('mouseenter', () => {
  clearTimeout(tSai); tSai = 0;
  if (S.hover || tEntra || S.tela) return;
  tEntra = setTimeout(() => {
    tEntra = 0;
    if (S.aba && Date.now() > S.abaAte) S.aba = null;   // a escolha manual de aba expirou
    S.hover = true;
    render();
  }, TEMPO.hoverEntra);
  ajustarMemoria();   // memória normal já no começo do hover
});

// Também chamado ao soltar um arraste (volume/progresso) que terminou fora da zona
export function aoSair() {
  const ia = !!tEntra;
  clearTimeout(tEntra); tEntra = 0;
  if (ia) ajustarMemoria();   // passou de raspão sem abrir: volta a baixar
  if (S.arrasto || B.ativo || S.campoFoco || !S.hover || tSai) return;
  tSai = setTimeout(() => { tSai = 0; S.hover = false; S.abaAte = Date.now() + TEMPO.abaLembra; render(); }, TEMPO.hoverSai);
}
zona.addEventListener('mouseleave', aoSair);
// Rede de segurança: sair da janela também conta como sair da zona (aoSair ignora a repetição)
document.documentElement.addEventListener('mouseleave', aoSair);

// Fim de um arraste ou do modo teclado: se o mouse já saiu da zona, a ilha pode recolher
export function aoSairSeFora() {
  if (!zona.matches(':hover')) aoSair();
}
