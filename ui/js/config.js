// Configurações: guarda o que o Rust manda (evento `config`), aplica idioma e abas, e pinta a aba.
// Os interruptores são otimistas: mudam na hora e voltam se o comando falhar (o Rust reemite `config`).
import { S, TEMPO, abaAtual, render } from './estado.js';
import { $, $$, setTexto, setAtributo } from './dom.js';
import { comando } from './ponte.js';
import { definirIdioma, t } from './i18n.js';
import { aoSairSeFora, limparHover } from './area.js';
import { mostrarAlerta } from './alerta.js';

const chaves = $$('[data-opcao]');
const idiomas = $$('[data-idioma]');
const ui = { versao: $('#cf-versao'), baixar: $('#cf-baixar') };
let avisada = null;   // versão nova já anunciada nesta execução

export function aplicarConfig(c) {
  S.cfg = { ...S.cfg, ...c };
  definirIdioma(S.cfg.idiomaEfetivo);
  if (S.aba && S.aba !== abaAtual()) S.aba = null;   // a aba escolhida acabou de ser desligada
}

export function aoConfig(c) {
  aplicarConfig(c);
  const v = S.cfg.versaoNova;
  if (v && v !== avisada) {
    avisada = v;
    mostrarAlerta({ icone: '#i-download', tit: t('Versão {0} disponível', v), det: t('Clique para baixar'), cls: 'carga', dur: TEMPO.alertaReuniao, aoClicar: baixar });
  }
  render();
}

// Menu da bandeja do Windows: abre a ilha nas configurações; se o mouse não vier, ela recolhe sozinha
export function aoAbrirConfig() {
  limparHover();
  S.aba = 'config';
  S.hover = true;
  render();
  setTimeout(aoSairSeFora, TEMPO.configAberta);
}

// Passo do render, só com a aba à mostra
export function pintarConfig() {
  for (const b of chaves) setAtributo(b, 'aria-checked', !!S.cfg[b.dataset.opcao]);
  for (const b of idiomas) setAtributo(b, 'aria-checked', b.dataset.idioma === S.cfg.idioma);
  const v = S.cfg.versaoNova;
  setTexto(ui.versao, `Beiral ${S.cfg.versao}`);
  ui.versao.classList.toggle('fora', !!v);
  ui.baixar.classList.toggle('fora', !v);
  if (v) setTexto(ui.baixar, t('Baixar {0}', v));
}

function definir(chave, valor) {
  const antes = S.cfg;
  aplicarConfig({ [chave]: valor });
  render();
  comando('config_definir', { chave, valor }, () => { aplicarConfig(antes); render(); });
}

const baixar = () => comando('atualizacao_abrir');

export const acoesConfig = {
  'cf-opcao': (b) => definir(b.dataset.opcao, !S.cfg[b.dataset.opcao]),
  'cf-idioma': (b) => definir('idioma', b.dataset.idioma),
  'cf-baixar': baixar,
};
