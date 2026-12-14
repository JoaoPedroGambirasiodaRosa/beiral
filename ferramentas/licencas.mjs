// Gera LICENCAS-DE-TERCEIROS.txt: avisos e licenças das bibliotecas que vão dentro do executável.
// Uso: node ferramentas/licencas.mjs
import { execFileSync } from 'node:child_process';
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const raiz = join(dirname(fileURLToPath(import.meta.url)), '..');
const alvo = 'x86_64-pc-windows-msvc';
const cargo = (...a) => execFileSync('cargo', a, { cwd: join(raiz, 'src-tauri'), maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'ignore'] }).toString();

const usados = new Set(cargo('tree', '-e', 'normal', '--prefix', 'none', '--target', alvo, '-f', '{p}')
  .split('\n').map((l) => l.trim().split(' ').slice(0, 2).join(' ').replace(' v', ' ')));
const pacotes = JSON.parse(cargo('metadata', '--format-version', '1', '--filter-platform', alvo)).packages
  .filter((p) => p.source && usados.has(`${p.name} ${p.version}`))
  .sort((a, b) => a.name.localeCompare(b.name, 'en') || a.version.localeCompare(b.version, 'en'));

const textos = new Map();   // texto da licença -> bibliotecas que o trazem
for (const p of pacotes) {
  const pasta = dirname(p.manifest_path);
  for (const f of readdirSync(pasta).filter((n) => /^(licen[sc]e|copying|notice|unlicense|copyright)/i.test(n)).sort()) {
    let t;
    try { t = readFileSync(join(pasta, f), 'utf8').replace(/\r/g, '').trim(); } catch { continue; }   // pasta
    if (t) textos.set(t, [...(textos.get(t) || []), `${p.name} ${p.version}`]);
  }
}

// Carregador do WebView2 (SDK da Microsoft), embutido pela webview2-com-sys sem o texto da licença
textos.set(`Copyright (C) Microsoft Corporation. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * The name of Microsoft Corporation, or the names of its contributors
may not be used to endorse or promote products derived from this
software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.`, ['Microsoft WebView2 Loader']);

const regua = '='.repeat(78);
const saida = [
  'Beiral usa as bibliotecas abaixo. Cada uma pertence aos seus autores e segue a',
  'própria licença. / Beiral includes the libraries below, under their own licenses.',
  '',
  'O código-fonte de todas, inclusive as de licença MPL-2.0 (usadas sem alteração),',
  'está em https://crates.io/crates/NOME/VERSAO.',
  'Source code for all of them, including the unmodified MPL-2.0 ones, is available there.',
  '', regua, '',
  ...pacotes.map((p) => `${p.name} ${p.version} | ${p.license || 'ver texto'}${p.authors.length ? ` | ${p.authors.map((a) => a.replace(/\s*<[^>]*>/, '')).join(', ')}` : ''}`),
  ...[...textos].flatMap(([t, nomes]) => ['', regua, [...new Set(nomes)].join(', '), regua, '', t]),
  '',
].join('\n');
writeFileSync(join(raiz, 'LICENCAS-DE-TERCEIROS.txt'), saida);
console.log(`Licenças: ${pacotes.length} bibliotecas, ${textos.size} textos`);
