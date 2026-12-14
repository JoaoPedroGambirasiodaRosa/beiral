// Claude Code: fila de pedidos de permissão (widget do Início e ilha fechada) e avisos.
// A decisão fica com o usuário: a ilha nunca abre sozinha por causa de um pedido.
import { S, TEMPO, pedidosClaude, render } from './estado.js';
import { $, setTexto } from './dom.js';
import { comando } from './ponte.js';
import { mostrarAlerta } from './alerta.js';
import { t } from './i18n.js';

const el = { rot: $('#cl-rot'), ferr: $('#cl-ferr'), cmd: $('#cl-cmd'), fila: $('#cl-fila'), n: $('#cl-n') };
let vistos = new Set(), tEspiada = 0;

function fila(pedidos) {
  return Array.isArray(pedidos) ? pedidos.filter((p) => p && p.id != null) : [];
}

// Estado inicial: só guarda (sem espiada)
export function aplicarClaude(c) {
  S.claude = fila(c && c.pedidos);
  S.claudeResp = new Set();
  vistos = new Set(S.claude.map((p) => p.id));
}

// Evento `claude`: a fila inteira. Pedido novo com a ilha fechada vira espiada de 3 s.
export function aoClaude(c) {
  const nova = fila(c && c.pedidos);
  const chegou = nova.some((p) => !vistos.has(p.id));
  S.claude = nova;
  S.claudeResp = new Set();   // o Rust reemitiu: vale a fila dele
  for (const p of nova) vistos.add(p.id);
  if (chegou && !S.hover) {
    S.claudeEspiada = true;
    clearTimeout(tEspiada);
    tEspiada = setTimeout(() => { tEspiada = 0; S.claudeEspiada = false; render(); }, TEMPO.espiadaClaude);
  } else if (!nova.length) {
    clearTimeout(tEspiada); tEspiada = 0;
    S.claudeEspiada = false;
  }
  render();
}

// Evento `claude-aviso`: alerta curto com ícone de terminal
export function aoClaudeAviso(a) {
  if (!a) return;
  const det = String(a.mensagem || '').replace(/\s+/g, ' ').trim().slice(0, 60);
  mostrarAlerta({ icone: '#i-terminal', tit: 'Claude Code', det: det || t('aviso'), cls: 'claude', dur: TEMPO.alertaClaude });
}

// Botões Permitir / Negar / No terminal: o pedido sai da tela já; se o comando falhar, volta
export function responder(decisao) {
  const p = pedidosClaude()[0];
  if (!p) return;
  S.claudeResp.add(p.id);
  render();
  comando('claude_responder', { id: p.id, decisao }, () => { S.claudeResp.delete(p.id); render(); });
}

// Passo do render: textos do widget do Início e contagem da ilha fechada (só quando visíveis)
export function pintarClaude(est, comp) {
  const ps = pedidosClaude();
  if (est === 'claude') setTexto(el.n, String(ps.length));
  if (est !== 'inicio' || comp.esq !== 'claude' || !ps.length) return;
  const p = ps[0];
  setTexto(el.rot, p.projeto ? `Claude Code · ${p.projeto}` : 'Claude Code');
  setTexto(el.ferr, p.ferramenta || '');
  setTexto(el.cmd, p.resumo || '');
  setTexto(el.fila, ps.length > 1 ? t('+{0} na fila', ps.length - 1) : '');
}
