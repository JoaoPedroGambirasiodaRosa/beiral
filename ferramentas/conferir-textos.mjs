// Confere a tradução: todo texto visível (index.html e t('...') nos módulos) precisa existir em
// ui/js/textos-en.js, e nenhuma chave de lá pode estar sobrando. Uso: node ferramentas/conferir-textos.mjs
import { readFileSync, readdirSync } from 'node:fs';

const ui = new URL('../ui/', import.meta.url);
const ler = (p) => readFileSync(new URL(p, ui), 'utf8');
const EN = (await import(new URL('js/textos-en.js', ui))).default;

const html = ler('index.html').split('<div id="palco"')[1].replace(/<!--[\s\S]*?-->/g, '');
const usados = new Set();
for (const [, , v] of html.matchAll(/\b(aria-label|title|placeholder)="([^"]+)"/g)) usados.add(v);
for (const [, v] of html.matchAll(/>([^<]+)</g)) if (/\p{L}{2}/u.test(v)) usados.add(v.trim());

let codigo = '';
for (const f of readdirSync(new URL('js/', ui))) if (f !== 'textos-en.js' && f !== 'i18n.js') codigo += ler(`js/${f}`);
for (const [, args] of codigo.matchAll(/\btr?\(((?:[^()'`]|'[^']*')*)/g)) for (const [, v] of args.matchAll(/'([^']{2,})'/g)) usados.add(v);

// Fora da conta: nomes que não se traduzem e textos montados em tabelas (ORIGENS, ESTADOS, ROTULO)
const NEUTROS = new Set(['0:00', 'PT', 'EN', 'English', 'Português', 'app']);
const faltam = [...usados].filter((x) => !NEUTROS.has(x) && !(x in EN));
const sobram = Object.keys(EN).filter((x) => !usados.has(x) && !codigo.includes(`'${x}'`) && !/ (conectado|com bateria baixa)$/.test(x));
if (faltam.length) console.error('Sem tradução:\n  ' + faltam.join('\n  '));
if (sobram.length) console.error('Sobrando em textos-en.js:\n  ' + sobram.join('\n  '));
if (faltam.length || sobram.length) process.exit(1);
console.log(`Textos conferidos: ${Object.keys(EN).length}`);
