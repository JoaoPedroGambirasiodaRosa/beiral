// Capa da mídia (URL servida pelo Rust em http://beiral.localhost/capa/<id>, ou null) e a cor de
// destaque --tom tirada dela.
import { $$, palco } from './dom.js';

const capas = $$('.capa');
let ultimaCapa;   // undefined = nada aplicado ainda (null já é "sem capa")

// crossOrigin antes do src: o servidor responde com CORS e o canvas da extração de cor não fica "sujo".
for (const c of capas) {
  const img = c.firstElementChild;
  img.crossOrigin = 'anonymous';
  img.addEventListener('error', () => { if (ultimaCapa) c.classList.add('sem-capa'); });
}

export function setCapa(url) {
  if (url === ultimaCapa) return;   // mesma URL: nada a recarregar nem a recalcular
  ultimaCapa = url;
  for (const c of capas) {
    const img = c.firstElementChild;
    if (url) img.src = url; else img.removeAttribute('src');
    c.classList.toggle('sem-capa', !url);
  }
  aplicarTom(url);
}

// ---------- Cor de destaque da capa (--tom) ----------
// Roda só quando a capa muda (setCapa deduplica), de forma assíncrona (decode) e em 24x24 px.
// Se outra capa chegar no meio, o resultado atrasado é descartado.
function aplicarTom(capa) {
  if (!capa) { definirTom(null); return; }
  extrairTom(capa).then(
    (tom) => { if (capa === ultimaCapa) definirTom(tom); },
    () => { if (capa === ultimaCapa) definirTom(null); },
  );
}

function definirTom(tom) {
  if (tom) palco.style.setProperty('--tom', tom); else palco.style.removeProperty('--tom');
  palco.classList.toggle('com-tom', !!tom);
}

// Matiz dominante da imagem como hsl com luminosidade fixa 66% e saturação 60–95% (legível sobre o
// preto); null quando a capa é quase toda cinza, preta ou branca.
async function extrairTom(src) {
  const img = new Image();
  img.crossOrigin = 'anonymous';
  img.src = src;
  await img.decode();
  const cv = document.createElement('canvas');
  cv.width = cv.height = 24;
  const g = cv.getContext('2d', { willReadFrequently: true });
  g.drawImage(img, 0, 0, 24, 24);
  const d = g.getImageData(0, 0, 24, 24).data;
  // Histograma de matiz (12 faixas de 30°) ponderado pela saturação; ignora quase preto/branco/cinza.
  const peso = new Float64Array(12), sat = new Float64Array(12), sx = new Float64Array(12), sy = new Float64Array(12);
  for (let i = 0; i < d.length; i += 4) {
    if (d[i + 3] < 128) continue;
    const r = d[i] / 255, gg = d[i + 1] / 255, b = d[i + 2] / 255;
    const mx = Math.max(r, gg, b), mn = Math.min(r, gg, b), c = mx - mn;
    if (mx < 0.16 || mn > 0.92) continue;               // quase preto / quase branco
    const l = (mx + mn) / 2;
    const s = c / (1 - Math.abs(2 * l - 1) || 1);
    if (s < 0.22 || c < 0.12) continue;                 // cinza
    let h = mx === r ? ((gg - b) / c) % 6 : mx === gg ? (b - r) / c + 2 : (r - gg) / c + 4;
    h = (h * 60 + 360) % 360;
    const k = Math.floor(h / 30) % 12;
    peso[k] += s; sat[k] += s * s;
    const a = (h * Math.PI) / 180;
    sx[k] += s * Math.cos(a); sy[k] += s * Math.sin(a);
  }
  // Faixa dominante + vizinhas (matiz médio circular dentro dela)
  let melhor = -1, mp = 0;
  for (let k = 0; k < 12; k++) {
    const p = peso[k] + 0.5 * (peso[(k + 11) % 12] + peso[(k + 1) % 12]);
    if (p > mp) { mp = p; melhor = k; }
  }
  if (melhor < 0 || mp < 1.5) return null;
  let X = 0, Y = 0, P = 0, St = 0;
  for (const k of [(melhor + 11) % 12, melhor, (melhor + 1) % 12]) { X += sx[k]; Y += sy[k]; P += peso[k]; St += sat[k]; }
  const h = ((Math.atan2(Y, X) * 180) / Math.PI + 360) % 360;
  const s = Math.min(0.95, Math.max(0.6, (St / P) * 1.15));
  return `hsl(${h.toFixed(0)} ${(s * 100).toFixed(0)}% 66%)`;
}
