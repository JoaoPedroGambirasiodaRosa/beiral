// Modo teclado: a janela da ilha não recebe teclas. Só depois de um clique num campo de texto
// ([data-teclado]) pedimos ao Rust para aceitar o foco; ao sair do campo, Esc ou fechar a ilha, devolvemos.
// Nunca é ativado sem clique.
import { S } from './estado.js';
import { ilha } from './dom.js';
import { comando } from './ponte.js';
import { aoSairSeFora } from './area.js';

let ativo = false;
const campoDe = (n) => (n && n.closest ? n.closest('[data-teclado]') : null);

function ativar(campo) {
  if (ativo) return;
  ativo = true;
  // Depois que a janela aceita o foco, reentrega o foco ao campo clicado
  comando('janela_teclado', { ativo: true }).then(() => {
    if (ativo && document.activeElement !== campo) campo.focus();
  });
}

function desativar() {
  if (!ativo) return;
  ativo = false;
  S.campoFoco = false;
  comando('janela_teclado', { ativo: false });
  aoSairSeFora();   // o mouse já saiu enquanto digitava: agora a ilha pode recolher
}

ilha.addEventListener('pointerdown', (ev) => { const c = campoDe(ev.target); if (c) ativar(c); }, true);
ilha.addEventListener('focusin', (ev) => {
  const c = campoDe(ev.target);
  if (!c) return;
  if (!ativo) { c.blur(); return; }   // foco sem clique: ignora
  S.campoFoco = true;
});
ilha.addEventListener('focusout', (ev) => {
  if (!campoDe(ev.target)) return;
  setTimeout(() => { if (!campoDe(document.activeElement)) desativar(); }, 0);
});
ilha.addEventListener('keydown', (ev) => {
  if (ev.key === 'Escape' && campoDe(ev.target)) { ev.preventDefault(); ev.target.blur(); }
});

// Passo do render: fora da aba Notas (ilha fechada, outra aba) o campo perde o foco
export function ajustarTeclado(est) {
  if (!ativo || est === 'notas') return;
  const a = document.activeElement;
  if (campoDe(a)) a.blur();
  desativar();
}

// Evento `teclado` { ativo: false }: o Rust saiu do modo teclado sozinho (outro app em primeiro plano,
// tela cheia). Tira o foco do campo sem chamar janela_teclado de novo e deixa a ilha recolher.
export function aoTeclado(t) {
  if (t && t.ativo) return;
  ativo = false;
  S.campoFoco = false;
  const a = document.activeElement;
  if (campoDe(a)) a.blur();
  aoSairSeFora();
}
