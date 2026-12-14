// Estado da ilha e decisão do estado visual. O Rust só emite eventos; toda a decisão fica aqui.
// Módulo base: não importa nenhum outro, para que todos possam depender dele sem ciclos.

export const TEMPO = {
  hoverEntra: 140,
  hoverSai: 400,
  transiente: 2000,
  alerta: 3000,
  alertaTimer: 10000,
  pausaMax: 30000,
  morph: 380,        // maior duração de morph (abrir); fechar é mais curto
  trocaMonitor: 90,
  volEnvio: 33,       // ~30 comandos/s no arraste
  volIgnora: 250,     // ignora eventos de volume logo após soltar o slider
  volSupTrans: 700,   // eventos vindos dos nossos próprios comandos não viram transiente
  buscaIgnora: 1000,  // após soltar a barra de progresso, ignora posições antigas vindas do player
  abaLembra: 30000,   // aba escolhida à mão vale por 30 s depois de sair da ilha
  abaRoda: 260,       // intervalo mínimo entre trocas de aba pela roda do mouse
  espiada: 3000,      // troca de faixa: o título aparece na ilha fechada por 3 s
  espiadaClaude: 3000, // pedido novo do Claude Code: "pede permissão" na ilha fechada por 3 s
  alertaClaude: 4000, // aviso do Claude Code (terminou, aguardando você)
  alertaReuniao: 8000,
  momento: 4000,      // espiadas de momento (print, download, periférico, Claude terminou, microfone)
  momentoCurto: 3000, // microfone mudo/ativo
  bateriaPeriferico: 15, // alerta de bateria baixa dos periféricos (%)
  bandejaEspera: 700, // espera pelo item novo da bandeja chegar no evento `prateleira`
  notasSalva: 1000,   // agrupa o salvamento de notas e tarefas
  configAberta: 8000, // aberta pelo menu da bandeja do Windows, espera o mouse chegar
  agendaConfirma: 4000, // segundo clique para desconectar a agenda
  reuniaoAntes: 5 * 60000,   // alerta "Reunião em 5 min"
  reuniaoJanela: 2 * 3600000, // o Início mostra a reunião que começa em até 2 h
};

// Tamanho da ilha, igual em qualquer monitor: a aberta de duas
// colunas (600 unidades) mede 640 px lógicos; a fechada (asas, 174 unidades) ~185.
export const ESCALA = 640 / 600;

// Estados da ilha aberta (hover): um por aba; o nome do estado é o nome da aba
export const ORDEM_ABAS = Object.freeze(['inicio', 'prateleira', 'notas', 'agenda', 'sistema', 'config']);
export const ESTADOS_ABAS = new Set(ORDEM_ABAS);

export const S = {
  // configurações (evento `config`); padrões iguais aos do config.rs
  cfg: { idioma: 'auto', idiomaEfetivo: 'pt', iniciarComWindows: false, capturas: true, downloads: true, claude: true, perifericos: true, avisos: true, notas: true, agenda: true, atualizacoes: true, versao: '', versaoNova: null },
  atual: '',       // estado visual desenhado por último (render)
  midia: null,
  priv: { camera: false, microfone: false, appsCamera: [], appsMicrofone: [] },
  bat: null,       // último estado da bateria (aba Sistema)
  sis: { capslock: false, aviao: null, rede: null },   // Caps Lock, modo avião e rede (aba Sistema)
  aba: null,       // aba escolhida à mão (null = automática)
  abaAte: 0,       // até quando a escolha manual vale depois de sair da ilha
  trans: null,     // transiente ativo (volume, brilho ou aviso do sistema)
  alerta: null,    // alerta ativo (bateria ou fim do timer)
  tmr: null,       // timer/cronômetro ativo
  tela: false,     // tela cheia: oculta
  hover: false,
  espiada: false,  // título à mostra na ilha fechada logo após a troca de faixa
  vol: { nivel: 0, mudo: false },                                  // volume geral
  volApp: { disponivel: false, app: '', nivel: 0, mudo: false },   // volume do app da mídia
  arrasto: false,   // usuário arrastando algum slider de volume
  esquecida: false, // pausada há mais de 30 s
  prat: { itens: [] },                    // prateleira de arquivos (evento `prateleira`)
  arrastoArq: false,                      // arquivo sendo arrastado sobre a ilha (evento `arrasto-arquivo`)
  notas: { texto: '', tarefas: [] },      // notas livres e tarefas (notas_ler/notas_salvar)
  sessoes: [],                            // sessões do Claude Code (evento `claude-sessoes`)
  audio: { saidas: [], microfoneMudo: false, temMicrofone: false },   // evento `audio-dispositivos`
  perifs: { itens: [] },                  // evento `perifericos`
  momento: null,                          // espiada de momento na ilha fechada (momento.js)
  claude: [],                             // fila de pedidos de permissão do Claude Code
  claudeResp: new Set(),                  // ids já respondidos aqui, até o Rust reemitir a fila
  claudeEspiada: false,                   // "pede permissão" à mostra na ilha fechada
  agenda: { configurada: false, eventos: [], erro: null },
  campoFoco: false,                       // um campo de texto da ilha está com foco (a ilha não recolhe)
  congelado: false, // só para testes: transiente/alerta não expiram
};

// Arraste na barra de progresso
export const B = { ativo: false, ms: 0, ate: 0 };

// render() mora em render.js, que depende de quase todos os módulos; quem só precisa pedir um
// redesenho chama este, e render.js se registra aqui (evita importação circular).
let desenhar = () => {};
export function definirRender(fn) { desenhar = fn; }
export function render() { desenhar(); }

// ---------- Decisão do estado (transiente > alerta > hover/abas > espiada de momento > atividade principal > ociosa) ----------
export function midiaVisivel() {
  const m = S.midia;
  return !!(m && m.ativo && !S.esquecida);
}

// Abas à mostra: Notas e Agenda podem ser desligadas nas configurações
export function abasVisiveis() {
  return ORDEM_ABAS.filter((a) => (a !== 'notas' && a !== 'agenda') || S.cfg[a]);
}

// Abre no Início; a escolhida à mão vale por um tempo
export function abaAtual() {
  return abasVisiveis().includes(S.aba) ? S.aba : ORDEM_ABAS[0];
}

// Início dinâmico: até dois widgets lado a lado, escolhidos pelo que está acontecendo.
// esq = o principal (mídia se houver; senão o relógio); dir = o de contexto mais relevante (ou null).
export function pedidosClaude() {
  return !S.cfg.claude ? [] : S.claude.filter((p) => !S.claudeResp.has(p.id));
}

export function tarefasPendentes() {
  return !S.cfg.notas ? [] : S.notas.tarefas.filter((t) => !t.feita);
}

// Reunião do momento: em andamento ou começando em até 2 h (dia inteiro não conta)
export function reuniaoDoMomento(agora = Date.now()) {
  if (!S.cfg.agenda) return null;
  let r = null;
  for (const e of S.agenda.eventos) {
    if (e.diaInteiro || e.fim <= agora || e.inicio - agora > TEMPO.reuniaoJanela) continue;
    if (!r || e.inicio < r.inicio) r = e;
  }
  return r;
}

// Sessões do Claude Code: as que estão ativas (trabalhando ou esperando) e as que estão trabalhando
export function sessoesAtivas() {
  return !S.cfg.claude ? [] : S.sessoes.filter((x) => x.estado === 'trabalhando' || x.estado === 'esperando');
}
export function sessoesTrabalhando() {
  return !S.cfg.claude ? [] : S.sessoes.filter((x) => x.estado === 'trabalhando');
}

export function micMudo() {
  return !!(S.audio.temMicrofone && S.audio.microfoneMudo);
}

// Prioridade: pedido do Claude (Início inteiro) > mídia > timer > reunião > sessões > relógio / tarefas.
// `largo`: ocupa as duas colunas mesmo sem widget à direita.
export function composicaoInicio() {
  if (pedidosClaude().length) return { esq: 'claude', dir: null, largo: true };
  const ctx = S.tmr ? 'timer' : reuniaoDoMomento() ? 'reuniao' : sessoesAtivas().length ? 'sessoes' : null;
  if (midiaVisivel()) return { esq: 'midia', dir: ctx || 'relogio', largo: true };
  return { esq: 'relogio', dir: ctx || (tarefasPendentes().length ? 'tarefas' : null), largo: false };
}

// Beiral fechada: UMA atividade principal (pedido do Claude > timer > mídia > Claude trabalhando).
// Devolve o estado visual dela ou null (ociosa).
export function principalFechada() {
  if (pedidosClaude().length) return 'claude';
  if (S.tmr) return 'timer';
  if (midiaVisivel()) return 'compacta';
  if (sessoesTrabalhando().length) return 'trabalha';
  return null;
}

// As demais atividades viram indicadores pequenos à direita (no máximo 2), na ordem timer, mídia, Claude.
export function indicadoresFechada() {
  const p = principalFechada();
  const lista = [];
  if (S.tmr && p !== 'timer') lista.push('tmr');
  if (midiaVisivel() && p !== 'compacta') lista.push('mid');
  if (sessoesAtivas().length && p !== 'trabalha' && p !== 'claude') lista.push('cld');
  return lista.slice(0, 2);
}

export function decidir() {
  if (S.trans) return 'transiente';
  if (S.alerta) return 'alerta';
  if (S.hover) return abaAtual();
  if (S.momento) return 'momento';
  return principalFechada() || 'ociosa';
}
