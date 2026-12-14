#!/usr/bin/env node
// Hook do Claude Code para o Beiral (PermissionRequest, Notification, SessionStart, UserPromptSubmit,
// Stop e SessionEnd). Só PermissionRequest espera a decisão do usuário; os outros são status
// ({ tipo: 'status', sessao, cwd, evento, ... }): manda, espera o "{}" do Beiral por no máximo 2 s e
// sai sem imprimir nada (instale-os com "async": true).
// Lê o JSON do hook no stdin, fala com o Beiral pelo pipe \.\pipe\beiral-claude (uma linha de pedido,
// uma linha de resposta) e, só para PermissionRequest com resposta, imprime a decisão.
// Qualquer problema (Beiral fechada, erro, sem resposta, tela cheia) = sai com código 0 sem imprimir
// nada, e o Claude Code segue com o pedido normal no terminal. Nunca falha alto.
'use strict';
const net = require('net');

const PIPE = '\\\\.\\pipe\\beiral-claude';
const ESPERA_MS = 35000;
const ESPERA_STATUS_MS = 2000;
const EVENTOS_STATUS = ['SessionStart', 'UserPromptSubmit', 'Stop', 'SessionEnd', 'Notification'];

function sair() {
  process.exit(0);
}

function curto(texto, max) {
  const t = String(texto ?? '');
  return t.length > max ? t.slice(0, max - 1) + '…' : t;
}

function resumir(ferramenta, entrada) {
  const e = entrada && typeof entrada === 'object' ? entrada : {};
  if (ferramenta === 'Bash' && e.command) return curto(e.command, 300);
  if (['Edit', 'Write', 'Read', 'MultiEdit', 'NotebookEdit'].includes(ferramenta) && (e.file_path || e.notebook_path)) {
    return curto(e.file_path || e.notebook_path, 300);
  }
  if (ferramenta === 'WebFetch' && e.url) return curto(e.url, 300);
  let json = '';
  try { json = JSON.stringify(e); } catch { json = ''; }
  return curto(json, 300);
}

function enviar(pedido, esperaResposta, prazoMs = ESPERA_MS) {
  // Prazo geral: nunca deixa o Claude Code esperando além do combinado.
  setTimeout(sair, prazoMs).unref();
  let dados = '';
  const conexao = net.connect(PIPE);
  conexao.setEncoding('utf8');
  conexao.on('error', sair); // Beiral fechada (pipe inexistente) ou recusou
  conexao.on('connect', () => conexao.write(JSON.stringify(pedido) + '\n'));
  conexao.on('data', (pedaco) => {
    dados += pedaco;
    if (dados.includes('\n')) conexao.destroy();
  });
  conexao.on('close', () => {
    if (!esperaResposta) return sair();
    let decisao = null;
    try { decisao = JSON.parse(dados.split('\n')[0]).decisao; } catch { return sair(); }
    if (decisao !== 'permitir' && decisao !== 'negar') return sair();
    const resposta = { behavior: decisao === 'permitir' ? 'allow' : 'deny' };
    if (decisao === 'negar') resposta.message = 'Negado pelo Beiral';
    process.stdout.write(JSON.stringify({
      hookSpecificOutput: { hookEventName: 'PermissionRequest', decision: resposta },
    }));
    sair();
  });
}

function principal(texto) {
  let hook;
  try { hook = JSON.parse(texto); } catch { return sair(); }
  const base = { sessao: hook.session_id || '', cwd: hook.cwd || '' };
  if (hook.hook_event_name === 'PermissionRequest') {
    const ferramenta = String(hook.tool_name || '');
    enviar({ tipo: 'permissao', ...base, ferramenta, resumo: resumir(ferramenta, hook.tool_input) }, true);
  } else if (EVENTOS_STATUS.includes(hook.hook_event_name)) {
    const status = { tipo: 'status', ...base, evento: hook.hook_event_name };
    if (hook.hook_event_name === 'Notification') {
      status.mensagem = curto(hook.message, 300);
      status.tipoNotificacao = curto(hook.notification_type, 40);
    }
    enviar(status, false, ESPERA_STATUS_MS);
  } else {
    sair();
  }
}

try {
  let entrada = '';
  process.stdin.setEncoding('utf8');
  process.stdin.on('data', (p) => { entrada += p; });
  process.stdin.on('end', () => { try { principal(entrada); } catch { sair(); } });
  process.stdin.on('error', sair);
  setTimeout(sair, ESPERA_MS + 2000).unref();
} catch {
  sair();
}
