// Idiomas: o texto em português é a própria chave; textos-en.js traz o inglês. t('Conectado a {0}', nome).
// Os textos fixos do index.html são trocados no lugar (texto, aria-label, title e placeholder).
import EN from './textos-en.js';

const ATRIBUTOS = ['aria-label', 'title', 'placeholder'];
let idioma = 'pt';
const aoTrocar = [];

export function t(texto, ...args) {
  const base = idioma === 'en' ? EN[texto] ?? texto : texto;
  return args.length ? base.replace(/\{(\d)\}/g, (_, i) => args[i]) : base;
}

// Formatos de data, hora e número
export function local() {
  if (idioma === 'pt') return 'pt-BR';
  return navigator.language.startsWith('en') ? navigator.language : 'en-US';
}

// 15:12 em português; 3:12 PM onde o relógio é de 12 h
export const hora = (d) => new Date(d).toLocaleTimeString(local(), { hour: idioma === 'pt' ? '2-digit' : 'numeric', minute: '2-digit' });

// Textos fixos do HTML, colhidos antes de qualquer módulo escrever neles
const fixos = [];
for (const no of document.querySelectorAll('#palco *')) {
  for (const a of ATRIBUTOS) if (no.hasAttribute(a)) fixos.push({ chave: no.getAttribute(a), por: (v) => no.setAttribute(a, v) });
  for (const f of no.childNodes) {
    const chave = f.nodeType === Node.TEXT_NODE ? f.nodeValue.trim() : '';
    if (/\p{L}{2}/u.test(chave)) fixos.push({ chave, por: (v) => { f.nodeValue = v; } });
  }
}
export const chavesFixas = () => fixos.map((f) => f.chave);

// Quem guarda texto pronto (listas, caches) se registra para refazê-lo
export function aoTrocarIdioma(fn) { aoTrocar.push(fn); }

export function definirIdioma(novo) {
  if (novo === idioma) return;
  idioma = novo;
  document.documentElement.lang = local();
  for (const f of fixos) f.por(t(f.chave));
  for (const no of document.querySelectorAll('#palco *')) if (no._chave !== undefined) no._chave = undefined;
  for (const fn of aoTrocar) fn();
}
