// Referências do DOM usadas por vários módulos e escritas que só tocam o DOM quando o valor muda
// (cada escrita na janela transparente pode virar um redesenho por software).
export const $ = (seletor, raiz = document) => raiz.querySelector(seletor);
export const $$ = (seletor, raiz = document) => [...raiz.querySelectorAll(seletor)];

export const palco = $('#palco');
export const zona = $('#zona');
export const ilha = $('#ilha');

// Uma camada (.v) por estado visual; render() liga só a do estado atual
export const VIEWS = {
  inicio: $('.v-inicio'),
  compacta: $('.v-compacta'),
  transiente: $('.v-transiente'),
  alerta: $('.v-alerta'),
  timer: $('.v-timer'),
  sistema: $('.v-sistema'),
  claude: $('.v-claude'),
  trabalha: $('.v-trabalha'),
  momento: $('.v-momento'),
  prateleira: $('.v-prateleira'),
  notas: $('.v-notas'),
  agenda: $('.v-agenda'),
  config: $('.v-config'),
};

// Widgets do Início (js/inicio.js liga até dois, como .esq e .dir)
export const WIDGETS = {
  midia: $('.w-midia'),
  relogio: $('.w-relogio'),
  timer: $('.w-timer'),
  claude: $('.w-claude'),
  reuniao: $('.w-reuniao'),
  tarefas: $('.w-tarefas'),
  sessoes: $('.w-sessoes'),
};

export const movimentoReduzido = matchMedia('(prefers-reduced-motion: reduce)');

export function setTexto(no, texto) {
  if (no.textContent === texto) return false;
  no.textContent = texto;
  return true;
}

// Troca o símbolo de um <use>
export function setUso(use, href) {
  if (use.getAttribute('href') !== href) use.setAttribute('href', href);
}

export function setAtributo(no, nome, valor) {
  valor = String(valor);
  if (no.getAttribute(nome) !== valor) no.setAttribute(nome, valor);
}

// Variável CSS no estilo do próprio elemento
export function setVar(no, nome, valor) {
  valor = String(valor);
  if (no.style.getPropertyValue(nome) !== valor) no.style.setProperty(nome, valor);
}

// Largura do texto em "em" da fonte do elemento: independe da escala do monitor (que pode mudar
// depois), e o CSS converte com o tamanho base da fonte em --ue.
const ctxMedida = document.createElement('canvas').getContext('2d');
export function larguraEm(no, texto) {
  const cs = getComputedStyle(no);
  // O atalho cs.font vem vazio quando há font-variant-numeric etc.; monta à mão.
  ctxMedida.font = `${cs.fontStyle} ${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
  return ctxMedida.measureText(texto).width / (parseFloat(cs.fontSize) || 1);
}

// Reconstrói os filhos só quando a chave muda (listas pequenas: prateleira, tarefas, agenda)
export function sincronizarFilhos(no, chave, criar) {
  if (no._chave === chave) return false;
  no._chave = chave;
  no.replaceChildren(...criar());
  return true;
}

export function el(tag, classe, texto) {
  const n = document.createElement(tag);
  if (classe) n.className = classe;
  if (texto != null) n.textContent = texto;
  return n;
}

export function icone(href, classe) {
  const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  s.setAttribute('class', classe ? `ic ${classe}` : 'ic');
  const u = document.createElementNS('http://www.w3.org/2000/svg', 'use');
  u.setAttribute('href', href);
  s.appendChild(u);
  return s;
}
