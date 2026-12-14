// Simula o Rust no navegador (sem Tauri): eventos do contrato + painel de controle fora da área 700x232.
// (capas saem como URL blob:, como o servidor do Rust; &hover=1 expande qualquer estado)
// Parâmetros: ?estado=ociosa|compacta|espiada|inicio|inicio-midia|inicio-timer|inicio-midia-timer|transiente|transiente-brilho|alerta|alerta-critica|alerta-carga|alerta-off|timer|timer-midia|cronometro|alerta-timer|aviso-caps|aviso-aviao|aviso-rede|aviso-sem-rede|privacidade|privacidade-total|oculta|pausada|sistema|sistema-midia
//             fases 2 e 3: prateleira|prateleira-vazia|arrastando|notas|agenda|agenda-sem-link|claude|claude-fechada|claude-espiada|inicio-reuniao|inicio-tarefas
//             v0.7: claude-trabalhando|claude-terminou|inicio-sessoes|inicio-sessoes-midia|bandeja-auto|bandeja-espiada|sistema-audio|mic-mudo|periferico-espiada|compacta-com-claude
//             configurações: config|versao-nova  &idioma=en (interface em inglês)
//             (nomes antigos ainda aceitos: painel/relogio = inicio, expandida = inicio-midia, timer-expandida = inicio-timer, timer-midia-expandida = inicio-midia-timer)
//             (com ?estado o relógio fica parado em qui 13/11/2026 15:12 e o equalizador sem sorteio: capturas comparáveis)
//             &faixa=0..3 (3 = Firefox sem duração e com app em ID hexadecimal)  &mon=1536|2048 (largura lógica)
//             &vol=N (volume inicial)  &volapp=N (volume do app)  &semapp=1 (sem sessão de áudio do app: o slider da Mídia cai no geral)  &painel=0 (esconde o painel)  &area=1 (desenha a área interativa enviada)
const params = new URLSearchParams(location.search.replace(/;/g, '&')); // aceita ';' como separador (facilita linha de comando)

function gerarCapa(i) {
  const c = document.createElement('canvas');
  c.width = c.height = 160;
  const g = c.getContext('2d');
  const h = [215, 12, 150, 275][i % 4];
  const fundo = g.createLinearGradient(0, 0, 160, 160);
  fundo.addColorStop(0, `hsl(${h} 70% 55%)`);
  fundo.addColorStop(1, `hsl(${(h + 50) % 360} 65% 22%)`);
  g.fillStyle = fundo;
  g.fillRect(0, 0, 160, 160);
  g.fillStyle = `hsla(${(h + 30) % 360} 90% 80% / .35)`;
  g.beginPath(); g.arc(110, 52, 46, 0, Math.PI * 2); g.fill();
  g.fillStyle = 'rgba(0,0,0,.28)';
  g.beginPath(); g.arc(40, 130, 62, 0, Math.PI * 2); g.fill();
  g.strokeStyle = 'rgba(255,255,255,.5)';
  g.lineWidth = 3;
  g.beginPath(); g.arc(80, 80, 30, 0, Math.PI * 2); g.stroke();
  // Como no Rust, a UI recebe uma URL (aqui blob:), nunca os bytes da imagem
  const bin = atob(c.toDataURL('image/png').split(',')[1]);
  const bytes = Uint8Array.from(bin, (ch) => ch.charCodeAt(0));
  return URL.createObjectURL(new Blob([bytes], { type: 'image/png' }));
}

// Miniatura fictícia (como a do Rust: uma URL, aqui blob:)
function gerarMiniatura(i) {
  const c = document.createElement('canvas');
  c.width = c.height = 96;
  const g = c.getContext('2d');
  const h = [200, 30, 120, 300, 60][i % 5];
  const f = g.createLinearGradient(0, 0, 96, 96);
  f.addColorStop(0, `hsl(${h} 60% 60%)`);
  f.addColorStop(1, `hsl(${(h + 60) % 360} 55% 25%)`);
  g.fillStyle = f; g.fillRect(0, 0, 96, 96);
  g.fillStyle = 'rgba(255,255,255,.35)';
  g.beginPath(); g.moveTo(0, 96); g.lineTo(34, 40); g.lineTo(56, 70); g.lineTo(70, 52); g.lineTo(96, 96); g.fill();
  g.beginPath(); g.arc(70, 24, 9, 0, Math.PI * 2); g.fill();
  const bin = atob(c.toDataURL('image/png').split(',')[1]);
  return URL.createObjectURL(new Blob([Uint8Array.from(bin, (ch) => ch.charCodeAt(0))], { type: 'image/png' }));
}

// Itens de exemplo da prateleira (o mais novo primeiro, como no Rust)
const EXEMPLOS_PRAT = [
  { nome: 'foto-viagem.jpg', ext: 'jpg', tamanho: 2411724, existe: true, pasta: false, mini: 0 },
  { nome: 'Relatório trimestral 2026 - versão final.pdf', ext: 'pdf', tamanho: 845312, existe: true, pasta: false },
  { nome: 'Projetos', ext: '', tamanho: 0, existe: true, pasta: true },
  { nome: 'captura-de-tela.png', ext: 'png', tamanho: 318400, existe: true, pasta: false, mini: 2 },
  { nome: 'antigo.zip', ext: 'zip', tamanho: 15728640, existe: false, pasta: false },
  { nome: 'planilha.xlsx', ext: 'xlsx', tamanho: 56320, existe: true, pasta: false },
  { nome: 'musica-demo.mp3', ext: 'mp3', tamanho: 4194304, existe: true, pasta: false },
];

const FAIXAS = [
  { titulo: 'Pontos de Luz', artista: 'Aurora Vale', album: 'Noite Aberta', app: 'Spotify', duracaoMs: 214000, podeBuscar: true },
  { titulo: 'Uma Música com um Título Absurdamente Longo para Testar a Rolagem Suave do Beiral', artista: 'Banda de Nomes Compridos e Os Companheiros', album: 'Ao Vivo', app: 'Spotify', duracaoMs: 301000, podeBuscar: true },
  { titulo: 'Maré Baixa', artista: 'Trio Litoral', album: 'Vento Sul', app: 'Firefox', duracaoMs: 337000, podeBuscar: false },
  // Firefox de verdade: sem linha do tempo e com AUMID hexadecimal no lugar do nome
  { titulo: 'Como funciona um relógio mecânico - YouTube', artista: 'Canal de Engenharia', album: '', app: '308046B0AF4A39CB', duracaoMs: 0, podeBuscar: false },
];

const MONITORES = { 1536: [1536, 864], 2048: [2048, 1152] };

export function criarMock() {
  const ouvintes = {};
  const sim = {
    faixa: 0,
    midia: { ativo: false, tocando: false, titulo: '', artista: '', album: '', app: '', capa: null, podeBuscar: false, posicaoMs: 0, duracaoMs: 0, atualizadoEm: Date.now() },
    volume: { nivel: Number(params.get('vol') ?? 42), mudo: false, dispositivo: 'Alto-falantes' },
    monitor: (([w, h]) => ({ indice: 0, escala: 1.25, larguraLogica: w, alturaLogica: h }))(MONITORES[params.get('mon')] || MONITORES[1536]),
    brilho: { nivel: 60 },
    volApp: { disponivel: false, app: '', nivel: Number(params.get('volapp') ?? 68), mudo: false },
    priv: { camera: false, microfone: false, apps: [] },
    bat: { temBateria: true, nivel: 62, carregando: false, evento: null },
    tela: false,
    prat: [],
    notas: { texto: '', tarefas: [] },
    agenda: { configurada: false, eventos: [], erro: null },
    claude: [],
    sessoes: [],
    audio: { saidas: [], microfoneMudo: false, temMicrofone: true },   // saídas: preenchidas depois de SAIDAS
    perifs: [],
    colagens: 0,
    cfg: { idioma: params.get('idioma') || 'auto', idiomaEfetivo: params.get('idioma') || 'pt', iniciarComWindows: true, capturas: true, downloads: true, claude: true, perifericos: true, avisos: true, notas: true, agenda: true, atualizacoes: true, versao: '1.0.0', versaoNova: null },
  };
  let seqPrat = 0, seqClaude = 0, seqSessao = 0;
  const capas = [];
  let relogioMidia = 0;

  const emitir = (nome, payload) => (ouvintes[nome] || []).forEach((f) => f({ event: nome, payload }));

  function posNow() {
    const m = sim.midia;
    return m.tocando ? m.posicaoMs + (Date.now() - m.atualizadoEm) : m.posicaoMs;
  }
  function emitirMidia() { emitir('midia', { ...sim.midia }); }
  function emitirVolApp() { emitir('volume-app', { ...sim.volApp }); }
  function carregarFaixa(i, pos = 0, tocando = true) {
    sim.faixa = ((i % FAIXAS.length) + FAIXAS.length) % FAIXAS.length;
    capas[sim.faixa] = capas[sim.faixa] || gerarCapa(sim.faixa);
    sim.midia = { ativo: true, tocando, ...FAIXAS[sim.faixa], capa: capas[sim.faixa], posicaoMs: pos, atualizadoEm: Date.now() };
    // O app do volume é o da faixa (AUMID hexadecimal vira Firefox, como o nome_app do Rust)
    const nome = /^[0-9a-f]{12,}$/i.test(FAIXAS[sim.faixa].app) ? 'Firefox' : FAIXAS[sim.faixa].app;
    Object.assign(sim.volApp, { disponivel: params.get('semapp') !== '1', app: nome });
    ajustarRelogioMidia();
  }
  function ajustarRelogioMidia() {
    clearInterval(relogioMidia); relogioMidia = 0;
    // Como o Rust: o evento midia sai em mudança real e, enquanto toca, num reforço a cada ~15 s (a UI extrapola a posição)
    if (sim.midia.tocando) relogioMidia = setInterval(() => {
      sim.midia.posicaoMs = posNow(); sim.midia.atualizadoEm = Date.now(); emitirMidia();
    }, 15000);
  }
  function tocar(i) { carregarFaixa(i ?? sim.faixa, i === undefined && sim.midia.ativo ? posNow() : 0, true); emitirMidia(); emitirVolApp(); }
  function pausar() {
    if (!sim.midia.ativo) return;
    sim.midia.posicaoMs = posNow(); sim.midia.tocando = false; sim.midia.atualizadoEm = Date.now();
    ajustarRelogioMidia(); emitirMidia();
  }
  function alternar() { if (!sim.midia.ativo) return; sim.midia.tocando ? pausar() : tocar(); }
  function parar() { sim.midia = { ...sim.midia, ativo: false, tocando: false }; sim.volApp.disponivel = false; ajustarRelogioMidia(); emitirMidia(); emitirVolApp(); }

  // Avisos do sistema (só em mudança real; nada no arranque)
  const aviso = (a) => emitir('aviso', a);
  const vol = (d) => { sim.volume.nivel = Math.max(0, Math.min(100, sim.volume.nivel + d)); sim.volume.mudo = false; emitir('volume', { ...sim.volume }); };
  const mudo = () => { sim.volume.mudo = !sim.volume.mudo; emitir('volume', { ...sim.volume }); };
  const bri = (d) => { sim.brilho.nivel = Math.max(0, Math.min(100, sim.brilho.nivel + d)); emitir('brilho', { ...sim.brilho }); };
  const priv = (k, v) => {
    sim.priv[k] = v === undefined ? !sim.priv[k] : v;
    sim.priv.apps = [sim.priv.camera && 'Chrome', sim.priv.microfone && 'Discord'].filter(Boolean);
    emitir('privacidade', { ...sim.priv });
  };
  const bat = (nivel, carregando, evento) => { sim.bat = { temBateria: true, nivel, carregando, evento }; emitir('bateria', { ...sim.bat }); sim.bat.evento = null; };
  const tela = (v) => { sim.tela = v === undefined ? !sim.tela : v; emitir('tela-cheia', { ativa: sim.tela }); };
  const monitor = (larg) => {
    if (larg) { const [w, h] = MONITORES[larg]; sim.monitor = { indice: 1, escala: 1.25, larguraLogica: w, alturaLogica: h }; }
    emitir('monitor', { ...sim.monitor });
  };
  // Como o Rust: o slider da ilha chama volume_definir e o volume ecoa de volta como evento
  const volDefinir = ({ nivel }) => {
    sim.volume.nivel = Math.max(0, Math.min(100, Math.round(nivel)));
    sim.volume.mudo = false;
    setTimeout(() => emitir('volume', { ...sim.volume }), 30);
  };

  // Volume do app: mesmo eco do geral, em evento próprio
  const appVol = (d) => { sim.volApp.nivel = Math.max(0, Math.min(100, sim.volApp.nivel + d)); sim.volApp.mudo = false; emitirVolApp(); };
  const appMudo = () => { sim.volApp.mudo = !sim.volApp.mudo; emitirVolApp(); };

  // ---------- Prateleira, notas, agenda, Claude (fases 2 e 3) ----------
  const emitirPrat = () => emitir('prateleira', { itens: sim.prat.map((i) => ({ ...i })) });
  function addPrat(n = 1) {
    for (let k = 0; k < n; k++) {
      const ex = EXEMPLOS_PRAT[seqPrat % EXEMPLOS_PRAT.length];
      const { mini, ...it } = ex;
      sim.prat.unshift({ id: (0x1000000000000000 + seqPrat * 7919).toString(16).padStart(16, '0'), origem: 'manual', expiraEm: null, ...it, miniatura: mini !== undefined ? (capasPrat[mini] = capasPrat[mini] || gerarMiniatura(mini)) : null });
      seqPrat++;
    }
    sim.prat = sim.prat.slice(0, 30);
  }
  const capasPrat = [];
  // Item automático (captura ou download) com saída em `min` minutos; devolve o id
  function addAuto(origem, nome, ext, tamanho, mini, min) {
    const id = (0x1000000000000000 + seqPrat * 7919).toString(16).padStart(16, '0');
    seqPrat++;
    sim.prat.unshift({ id, nome, ext, tamanho, existe: true, pasta: false, origem, expiraEm: Date.now() + min * 60000, miniatura: mini != null ? (capasPrat[mini] = capasPrat[mini] || gerarMiniatura(mini)) : null });
    sim.prat = sim.prat.slice(0, 30);
    return id;
  }
  const printNovo = () => addAuto('captura', 'Captura de tela 2026-11-15 141203.png', 'png', 412000, seqPrat % 5, 60);
  const downloadNovo = () => addAuto('download', 'instalador-app-setup-1.4.2.exe', 'exe', 48234496, null, 120);
  const avisarNovo = (id, origem) => { emitirPrat(); emitir('prateleira-novo', { id, origem }); };

  // ---------- Claude ao vivo, áudio, periféricos (v0.7) ----------
  const emitirSessoes = () => emitir('claude-sessoes', { sessoes: sim.sessoes.map((x) => ({ ...x })) });
  const novaSessao = (estado = 'trabalhando', minAtras = 0, projeto) => {
    const n = seqSessao++;
    sim.sessoes.push({ id: 's' + n, projeto: projeto || ['beiral', 'loja-web', 'scripts'][n % 3], estado, desde: Date.now() - minAtras * 60000 });
  };
  const sessaoAtiva = () => [...sim.sessoes].reverse().find((x) => x.estado !== 'terminou');
  const sessaoEstado = (estado) => { const x = sessaoAtiva(); if (x) { x.estado = estado; x.desde = Date.now(); } emitirSessoes(); };
  const SAIDAS = [
    { id: 'a1', nome: 'Alto-falantes', padrao: true },
    { id: 'a2', nome: 'Fones Bluetooth', padrao: false },
    { id: 'a3', nome: 'Monitor (HDMI)', padrao: false },
    { id: 'a4', nome: 'Headset USB', padrao: false },
  ];
  sim.audio.saidas = SAIDAS.map((x) => ({ ...x }));
  const emitirAudio = () => emitir('audio-dispositivos', { saidas: sim.audio.saidas.map((x) => ({ ...x })), microfoneMudo: sim.audio.microfoneMudo, temMicrofone: sim.audio.temMicrofone });
  const PERIFS = [
    { id: 'p1', nome: 'Fone Bluetooth', tipo: 'fone', bateria: 80, conectado: true },
    { id: 'p2', nome: 'Controle', tipo: 'controle', bateria: 12, conectado: true },
    { id: 'p3', nome: 'Mouse sem fio', tipo: 'mouse', bateria: 54, conectado: true },
    { id: 'p4', nome: 'Teclado sem fio', tipo: 'teclado', bateria: null, conectado: false },
  ];
  const emitirPerifs = () => emitir('perifericos', { itens: sim.perifs.map((x) => ({ ...x })) });
  const perif = (id, mudar) => {
    let p = sim.perifs.find((x) => x.id === id);
    if (!p) { p = { ...PERIFS.find((x) => x.id === id), conectado: false }; sim.perifs.push(p); }
    Object.assign(p, mudar);
    emitirPerifs();
  };
  const arrasto = (fase, quantos = 1) => emitir('arrasto-arquivo', { fase, quantos });

  const emitirCfg = () => emitir('config', { ...sim.cfg });
  const emitirAgenda = () => emitir('agenda', { configurada: sim.agenda.configurada, eventos: sim.agenda.eventos.map((e) => ({ ...e })), erro: sim.agenda.erro });
  // Eventos relativos a "agora" (parado em 13/11/2026 15:12 com ?estado=); variante 'reuniao' começa com a próxima em 25 min
  function eventosAgenda(variante) {
    const agora = Date.now(), min = 60000;
    const hoje = new Date(); hoje.setHours(0, 0, 0, 0);
    const dia = (n, h, m) => new Date(hoje.getFullYear(), hoje.getMonth(), hoje.getDate() + n, h, m).getTime();
    const e = (id, titulo, inicio, dur, extra = {}) => ({ id, titulo, inicio, fim: inicio + dur * min, diaInteiro: false, local: '', link: null, ...extra });
    const lista = variante === 'reuniao'
      ? [e('r1', 'Planejamento semanal do time', agora + 25 * min, 45, { local: 'Sala Orquídea', link: 'https://meet.google.com/abc-defg-hij' })]
      : [
          e('a1', 'Daily do time', agora - 42 * min, 60, { link: 'https://meet.google.com/abc-defg-hij', local: 'Google Meet' }),
          { ...e('a2', 'Aniversário da Marina', dia(0, 0, 0), 1440), diaInteiro: true, fim: dia(1, 0, 0) },
          e('a3', 'Revisão de design do Beiral', dia(0, 17, 0), 60, { local: 'Sala 3, 2º andar' }),
        ];
    if (variante !== 'reuniao') {
      lista.push(
        e('a4', 'Consulta com Dr. Paulo', dia(1, 9, 0), 45, { local: 'Clínica Vida, Av. Paulista 1000' }),
        e('a5', 'Apresentação do trimestre', dia(1, 14, 0), 90, { link: 'https://zoom.us/j/123456789' }),
        e('a6', 'Almoço em família', dia(2, 12, 30), 120, { local: 'Casa da vó' }),
      );
    } else {
      lista.push(e('r2', 'Almoço com cliente', dia(1, 12, 0), 90, { local: 'Restaurante Sabor' }));
    }
    return lista;
  }

  const emitirClaude = () => emitir('claude', { pedidos: sim.claude.map((p) => ({ ...p })) });
  function novoPedido(extra = {}) {
    const n = ++seqClaude;
    sim.claude.push({
      id: `c${n}`, projeto: n % 2 ? 'beiral' : 'loja-web', ferramenta: n % 2 ? 'Bash' : 'Edit',
      resumo: n % 2 ? 'cargo build --release --manifest-path src-tauri/Cargo.toml && powershell -File ferramentas/testar.ps1 -Versao 0.7.0' : 'C:\\Codigo\\loja-web\\app\\Http\\Controllers\\PedidoController.php',
      desde: Date.now() - 8000, ...extra,
    });
  }

  const comandos = {
    prateleira_remover: ({ id }) => { sim.prat = sim.prat.filter((i) => i.id !== id); emitirPrat(); },
    prateleira_limpar: () => { sim.prat = []; emitirPrat(); },
    prateleira_abrir: () => {},
    prateleira_mostrar: () => {},
    prateleira_conferir: () => { emitirPrat(); },
    prateleira_arrastar: () => {},
    notas_ler: () => ({ texto: sim.notas.texto, tarefas: sim.notas.tarefas.map((t) => ({ ...t })) }),
    notas_salvar: ({ dados }) => { sim.notas = { texto: dados.texto, tarefas: dados.tarefas.map((t) => ({ ...t })) }; },
    janela_teclado: () => {},
    janela_memoria: () => {},   // memória do WebView baixa com a ilha fechada (no navegador não faz nada)
    claude_responder: ({ id }) => { sim.claude = sim.claude.filter((p) => p.id !== id); setTimeout(emitirClaude, 40); },
    agenda_colar_link: () => {
      // Primeira tentativa: a área de transferência não tem um link (erro amigável); a segunda funciona
      if (sim.colagens++ === 0) throw new Error('A área de transferência não tem um link de agenda (ICS). Copie o endereço secreto e tente de novo.');
      sim.agenda = { configurada: true, eventos: eventosAgenda(), erro: null };
      emitirAgenda();
    },
    agenda_abrir_link: () => {},
    agenda_desconectar: () => { sim.agenda = { configurada: false, eventos: [], erro: null }; emitirAgenda(); },
    atualizacao_abrir: () => {},
    config_definir: ({ chave, valor }) => {
      sim.cfg[chave] = valor;
      if (chave === 'idioma') sim.cfg.idiomaEfetivo = valor === 'auto' ? 'pt' : valor;
      setTimeout(emitirCfg, 30);
    },
    agenda_atualizar: () => { emitirAgenda(); },
    midia_tocar_pausar: alternar,
    midia_proxima: () => { if (sim.midia.ativo) tocar(sim.faixa + 1); },
    midia_anterior: () => { if (sim.midia.ativo) tocar(sim.faixa - 1); },
    midia_buscar: ({ posicaoMs }) => {
      // O player aplica a posição e emite; o primeiro evento chega ainda com a posição antiga (testa o descarte)
      const m = sim.midia;
      if (!m.ativo || !m.podeBuscar) return;
      const antiga = { ...m, posicaoMs: posNow(), atualizadoEm: Date.now() };
      m.posicaoMs = posicaoMs; m.atualizadoEm = Date.now();
      setTimeout(() => emitir('midia', antiga), 150);
      setTimeout(emitirMidia, 400);
    },
    midia_abrir_player: () => {},
    audio_definir_saida: ({ id }) => { sim.audio.saidas.forEach((x) => { x.padrao = x.id === id; }); setTimeout(emitirAudio, 60); },
    microfone_alternar_mudo: () => { sim.audio.microfoneMudo = !sim.audio.microfoneMudo; setTimeout(emitirAudio, 60); },
    volume_definir: volDefinir,
    volume_alternar_mudo: () => { sim.volume.mudo = !sim.volume.mudo; setTimeout(() => emitir('volume', { ...sim.volume }), 30); },
    app_volume_definir: ({ nivel }) => {
      sim.volApp.nivel = Math.max(0, Math.min(100, Math.round(nivel)));
      if (sim.volApp.nivel > 0) sim.volApp.mudo = false;
      setTimeout(emitirVolApp, 30);
    },
    app_volume_alternar_mudo: () => { sim.volApp.mudo = !sim.volApp.mudo; setTimeout(emitirVolApp, 30); },
    definir_area_interativa: (a) => { areaDebug(a); },
    estado_inicial: () => ({
      config: { ...sim.cfg },
      midia: { ...sim.midia },
      volume: { ...sim.volume },
      volumeApp: { ...sim.volApp },
      privacidade: { ...sim.priv },
      bateria: { ...sim.bat },
      monitor: { ...sim.monitor },
      telaCheia: { ativa: sim.tela },
      avisos: { capslock: false, aviao: false, rede: { conectado: true, nome: 'Casa 5G', wifi: true } },
      prateleira: { itens: sim.prat.map((i) => ({ ...i })) },
      claude: { pedidos: sim.claude.map((p) => ({ ...p })) },
      claudeSessoes: { sessoes: sim.sessoes.map((x) => ({ ...x })) },
      audioDispositivos: { saidas: sim.audio.saidas.map((x) => ({ ...x })), microfoneMudo: sim.audio.microfoneMudo, temMicrofone: sim.audio.temMicrofone },
      perifericos: { itens: sim.perifs.map((x) => ({ ...x })) },
      agenda: { configurada: sim.agenda.configurada, eventos: sim.agenda.eventos.map((e) => ({ ...e })), erro: sim.agenda.erro },
    }),
  };

  let areaEl = null;
  function areaDebug(a) {
    if (params.get('area') !== '1') return;
    if (!areaEl) {
      areaEl = document.createElement('div');
      areaEl.style.cssText = 'position:fixed;border:1px dashed #ff3b6b;pointer-events:none;z-index:9';
      document.body.appendChild(areaEl);
    }
    Object.assign(areaEl.style, { left: a.x + 'px', top: a.y + 'px', width: a.largura + 'px', height: a.altura + 'px' });
  }

  async function invoke(cmd, args) {
    const f = comandos[cmd];
    if (!f) { console.warn('[mock] comando desconhecido', cmd); return null; }
    if (cmd !== 'estado_inicial') console.log('[mock] invoke', cmd, args === undefined ? '' : JSON.stringify(args));
    return f(args);
  }
  async function listen(nome, cb) {
    (ouvintes[nome] = ouvintes[nome] || []).push(cb);
    return () => { ouvintes[nome] = ouvintes[nome].filter((f) => f !== cb); };
  }

  // ---------- Roteiro automático ----------
  let timersRoteiro = [];
  const ROTEIRO = [
    [0, () => tocar(0)],
    [1000, () => window.ilha.hover(true)], [2200, () => window.ilha.hover(false)],
    [3500, () => window.ilha.hover(true)],
    [7000, () => window.ilha.hover(false)],
    [8500, () => vol(+13)], [8900, () => vol(+13)], [9300, () => vol(+13)],
    [12000, () => bri(+15)],
    [14500, () => priv('camera', true)],
    [16500, () => bat(14, false, 'fraca')],
    [20000, () => priv('microfone', true)],
    [22000, () => bat(62, true, 'carregador-ligado')],
    [26000, () => priv('camera', false)],
    [27000, () => mudo()],
    [29500, () => priv('microfone', false)],
    [30000, pausar],
    [31500, () => tocar(3)],
    [33000, () => monitor(2048)],
    [35000, () => tela(true)],
    [38000, () => tela(false)],
    [40000, () => tocar()],
    [43000, () => monitor(1536)],
    [44000, parar],
    [45000, () => window.ilha.hover(true)], [46500, () => window.ilha.hover(false)],
  ];
  function roteiro(ligar) {
    timersRoteiro.forEach(clearTimeout); timersRoteiro = [];
    if (!ligar) return;
    ROTEIRO.forEach(([t, f]) => timersRoteiro.push(setTimeout(f, t)));
    timersRoteiro.push(setTimeout(() => roteiro(true), 47000));
  }

  // ---------- Painel ----------
  function montarPainel() {
    if (params.get('painel') === '0') return;
    const css = document.createElement('style');
    css.textContent = `
      html{background:linear-gradient(135deg,#2b3a67 0%,#6b4a7a 45%,#c06c5c 100%) fixed}
      #palco{outline:1px dashed rgba(255,255,255,.18);outline-offset:0}
      #mock{position:fixed;left:800px;top:8px;width:252px;font:11px/1.2 system-ui,sans-serif;color:#e8e8ee;background:rgba(20,20,26,.78);border:1px solid rgba(255,255,255,.12);border-radius:10px;padding:8px;z-index:20}
      #mock h4{margin:6px 0 4px;font-size:10px;letter-spacing:.08em;text-transform:uppercase;color:#9a9aa8;font-weight:600}
      #mock h4:first-child{margin-top:0}
      #mock div{display:flex;flex-wrap:wrap;gap:4px}
      #mock button{font:inherit;color:inherit;background:rgba(255,255,255,.09);border:1px solid rgba(255,255,255,.1);border-radius:6px;padding:4px 7px;cursor:pointer}
      #mock button:hover{background:rgba(255,255,255,.18)}
      #mock .on{background:#e8e8ee;color:#15151a}`;
    document.head.appendChild(css);
    const p = document.createElement('aside');
    p.id = 'mock';
    document.body.appendChild(p);
    const grupo = (t, itens) => {
      const h = document.createElement('h4'); h.textContent = t; p.appendChild(h);
      const d = document.createElement('div'); p.appendChild(d);
      for (const [rot, f] of itens) {
        const b = document.createElement('button'); b.textContent = rot;
        b.onclick = () => f(b); d.appendChild(b);
      }
    };
    grupo('Mídia', [['Tocar', () => tocar()], ['Pausar', pausar], ['Faixa 1', () => tocar(0)], ['Faixa longa', () => tocar(1)], ['Faixa 3', () => tocar(2)], ['Firefox sem duração', () => tocar(3)], ['Parar', parar]]);
    grupo('Volume / brilho', [['Vol +', () => vol(+10)], ['Vol -', () => vol(-10)], ['Mudo', mudo], ['Brilho +', () => bri(+10)], ['Brilho -', () => bri(-10)]]);
    grupo('Volume do app', [['App +', () => appVol(+10)], ['App -', () => appVol(-10)], ['Mudo app', appMudo]]);
    grupo('Abas', [['Início', () => window.ilha.aba('inicio')], ['Prateleira', () => window.ilha.aba('prateleira')], ['Notas', () => window.ilha.aba('notas')], ['Agenda', () => window.ilha.aba('agenda')], ['Sistema', () => window.ilha.aba('sistema')], ['Configurações', () => emitir('abrir-config', null)], ['Versão nova', () => { sim.cfg.versaoNova = '1.1.0'; emitirCfg(); }]]);
    grupo('Prateleira', [['+ item', () => { addPrat(); emitirPrat(); }], ['Arrasto entra', () => arrasto('entrou', 2)], ['Arrasto sai', () => arrasto('saiu', 2)], ['Arrasto solta', () => { arrasto('soltou', 2); addPrat(2); emitirPrat(); }]]);
    grupo('Claude Code', [['Pedido', () => { novoPedido(); emitirClaude(); }], ['Aviso: terminou', () => emitir('claude-aviso', { projeto: 'beiral', mensagem: 'terminou' })], ['Aviso: aguardando', () => emitir('claude-aviso', { projeto: 'loja-web', mensagem: 'aguardando você' })]]);
    grupo('Claude ao vivo', [['Sessão inicia', () => { novaSessao(); emitirSessoes(); }], ['Esperando', () => sessaoEstado('esperando')], ['Trabalhando', () => sessaoEstado('trabalhando')], ['Terminou', () => sessaoEstado('terminou')], ['Limpar', () => { sim.sessoes = []; emitirSessoes(); }]]);
    grupo('Bandeja automática', [['Print novo', () => avisarNovo(printNovo(), 'captura')], ['Download novo', () => avisarNovo(downloadNovo(), 'download')], ['Arrastado (manual)', () => { addPrat(); emitirPrat(); emitir('prateleira-novo', { id: sim.prat[0].id, origem: 'manual' }); }]]);
    grupo('Áudio', [['Carregar saídas', () => { sim.audio.saidas = SAIDAS.map((x) => ({ ...x })); emitirAudio(); }], ['Só 1 saída', () => { sim.audio.saidas = SAIDAS.slice(0, 1).map((x) => ({ ...x })); emitirAudio(); }], ['Mic mudo', () => { sim.audio.microfoneMudo = !sim.audio.microfoneMudo; emitirAudio(); }], ['Sem microfone', () => { sim.audio.temMicrofone = !sim.audio.temMicrofone; emitirAudio(); }]]);
    grupo('Periféricos', [['Fone conecta', () => perif('p1', { conectado: true, bateria: 80 })], ['Fone desconecta', () => perif('p1', { conectado: false })], ['Fone 14%', () => perif('p1', { conectado: true, bateria: 14 })], ['Fone 60%', () => perif('p1', { conectado: true, bateria: 60 })], ['Controle 12%', () => perif('p2', { conectado: true, bateria: 12 })], ['Mouse 54%', () => perif('p3', { conectado: true, bateria: 54 })], ['Teclado', () => perif('p4', { conectado: true, bateria: 90 })]]);
    grupo('Agenda', [['Evento em 5 min', () => { const t = Date.now() + 5 * 60000; sim.agenda.configurada = true; sim.agenda.eventos.push({ id: 'x' + t, titulo: 'Reunião de teste', inicio: t, fim: t + 1800000, diaInteiro: false, local: 'Sala 1', link: 'https://meet.google.com/xyz' }); emitirAgenda(); }], ['Erro de rede', () => { sim.agenda.erro = 'Sem conexão: mostrando a última lista.'; emitirAgenda(); }]]);
    grupo('Privacidade', [['Câmera', () => priv('camera')], ['Microfone', () => priv('microfone')]]);
    grupo('Bateria', [['Fraca 14%', () => bat(14, false, 'fraca')], ['Carregador on', () => bat(62, true, 'carregador-ligado')], ['Carregador off', () => bat(63, false, 'carregador-desligado')]]);
    grupo('Avisos do sistema', [['Caps on', () => aviso({ tipo: 'capslock', ativo: true })], ['Caps off', () => aviso({ tipo: 'capslock', ativo: false })], ['Avião on', () => aviso({ tipo: 'aviao', ativo: true })], ['Avião off', () => aviso({ tipo: 'aviao', ativo: false })], ['Wi-Fi', () => aviso({ tipo: 'rede', conectado: true, nome: 'Casa 5G', wifi: true })], ['Cabo', () => aviso({ tipo: 'rede', conectado: true, nome: 'Ethernet', wifi: false })], ['Sem internet', () => aviso({ tipo: 'rede', conectado: false, nome: '', wifi: true })]]);
    grupo('Timer', [['Timer 5 min', () => window.ilha.timer(300000)], ['Timer 10 s', () => window.ilha.timer(10000)], ['Cronômetro', () => window.ilha.cron(0)], ['Fim do timer', () => window.ilha.fimTimer()]]);
    grupo('Janela', [['Tela cheia', () => tela()], ['Monitor 1536', () => monitor(1536)], ['Monitor 2048', () => monitor(2048)], ['Hover on', () => window.ilha.hover(true)], ['Hover off', () => window.ilha.hover(false)]]);
    let ligado = false;
    grupo('Roteiro', [['Roteiro automático', (b) => { ligado = !ligado; b.classList.toggle('on', ligado); roteiro(ligado); }]]);
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', montarPainel); else montarPainel();

  // ---------- ?estado= : força cada estado de forma determinística ----------
  const ALIAS = { painel: 'inicio', relogio: 'inicio', expandida: 'inicio-midia', 'timer-expandida': 'inicio-timer', 'timer-midia-expandida': 'inicio-midia-timer' };
  const forcado = ALIAS[params.get('estado')] || params.get('estado');
  const V07 = ['claude-trabalhando', 'claude-terminou', 'inicio-sessoes', 'inicio-sessoes-midia', 'bandeja-auto', 'bandeja-espiada', 'sistema-audio', 'mic-mudo', 'periferico-espiada', 'compacta-com-claude'];
  const NOVOS = ['prateleira', 'prateleira-vazia', 'arrastando', 'notas', 'agenda', 'agenda-sem-link', 'claude', 'claude-fechada', 'claude-espiada', 'inicio-reuniao', 'inicio-tarefas'];
  if (forcado) {
    // Capturas comparáveis pixel a pixel: relógio parado (qui 13/11/2026 15:12) e equalizador sem sorteio
    const DataReal = Date, FIXO = new DataReal(2026, 10, 13, 15, 12, 0).getTime();
    globalThis.Date = class extends DataReal {
      constructor(...a) { super(...(a.length ? a : [FIXO])); }
      static now() { return FIXO; }
    };
    Math.random = () => 0.5;
    const sem = document.createElement('style');
    sem.textContent = '*,*::before,*::after{transition:none!important}';
    document.head.appendChild(sem);
    const tocando = ['compacta', 'espiada', 'inicio-midia', 'inicio-midia-timer', 'privacidade-total', 'transiente', 'transiente-brilho', 'alerta', 'alerta-critica', 'alerta-carga', 'alerta-off', 'timer-midia', 'sistema-midia', 'mic-mudo', 'compacta-com-claude', 'inicio-sessoes-midia'].includes(forcado);
    if (tocando || forcado === 'pausada') {
      carregarFaixa(Number(params.get('faixa') ?? 0), 71000, forcado !== 'pausada');
      if (forcado === 'pausada') { sim.midia.posicaoMs = 71000; }
    }
    if (forcado === 'privacidade') sim.priv = { camera: true, microfone: false, apps: ['Chrome'] };
    if (forcado === 'privacidade-total' || forcado === 'sistema-midia') sim.priv = { camera: true, microfone: true, apps: ['Chrome', 'Discord'], appsCamera: ['Chrome'], appsMicrofone: ['Discord'] };
    if (params.get('longo') === '1' && sim.midia.ativo) { carregarFaixa(1, 71000, true); }
    if (params.get('priv') === '1') sim.priv = { camera: true, microfone: true, apps: [] };
    // Dados das fases 2 e 3 só nos estados novos (os antigos continuam idênticos)
    if (forcado === 'prateleira' || forcado === 'arrastando') { addPrat(forcado === 'arrastando' ? 2 : 7); sim.prat.reverse(); sim.prat = sim.prat.slice(0, 7); }
    if (forcado === 'notas' || forcado === 'inicio-tarefas') {
      sim.notas = {
        texto: forcado === 'notas' ? 'Ideias para o Beiral\n- ajustar o brilho da capa\n- testar com dois monitores\n\nLembrar de pedir o link da agenda para a equipe.' : '',
        tarefas: [
          { id: 't1', texto: 'Responder o e-mail do banco', feita: false },
          { id: 't2', texto: 'Revisar o PR da prateleira com um título bem comprido para testar', feita: false },
          { id: 't3', texto: 'Comprar café', feita: true },
          { id: 't4', texto: 'Agendar dentista', feita: false },
        ],
      };
    }
    if (forcado === 'agenda') sim.agenda = { configurada: true, eventos: eventosAgenda(), erro: null };
    if (forcado === 'inicio-reuniao') sim.agenda = { configurada: true, eventos: eventosAgenda('reuniao'), erro: null };
    if (forcado === 'claude' || forcado === 'claude-fechada' || forcado === 'claude-espiada') { novoPedido(); novoPedido(); }
    // v0.7: dados iniciais determinísticos (relógio fixo: "desde" e "expiraEm" são relativos ao instante parado)
    if (['claude-trabalhando', 'compacta-com-claude'].includes(forcado)) novaSessao('trabalhando', 3, 'beiral');
    if (forcado === 'claude-terminou') novaSessao('trabalhando', 7, 'loja-web');
    if (forcado === 'inicio-sessoes' || forcado === 'inicio-sessoes-midia') { novaSessao('terminou', 12, 'scripts'); novaSessao('esperando', 1, 'loja-web'); novaSessao('trabalhando', 3, 'beiral'); }
    if (forcado === 'bandeja-auto') {
      addAuto('captura', 'Captura de tela 2026-11-15 141203.png', 'png', 412000, 2, 40);
      addAuto('download', 'instalador-app-setup-1.4.2.exe', 'exe', 48234496, null, 80);
      addAuto('download', 'Relatório de vendas.pdf', 'pdf', 845312, null, 1380);
      addPrat(2);
      addAuto('captura', 'Captura de tela 2026-11-15 135901.png', 'png', 288000, 4, 8);
      sim.prat = [sim.prat[0], sim.prat[1], sim.prat[2], sim.prat[3], sim.prat[4], sim.prat[5]];
    }
    if (forcado === 'bandeja-espiada') { addPrat(2); }
    if (forcado === 'sistema-audio') {
      sim.audio.saidas = SAIDAS.map((x) => ({ ...x }));
      sim.perifs = PERIFS.slice(0, 3).map((x) => ({ ...x }));
    }
    if (forcado === 'mic-mudo') { sim.audio.saidas = SAIDAS.map((x) => ({ ...x })); sim.audio.microfoneMudo = true; }
    if (forcado === 'periferico-espiada') sim.perifs = [{ ...PERIFS[0], conectado: false }];
    // depois que o app montar
    window.ilha.aoIniciar = () => {
      if (NOVOS.includes(forcado)) window.ilha.aba(forcado === 'inicio-reuniao' || forcado === 'inicio-tarefas' || forcado.startsWith('claude') ? 'inicio' : forcado.replace('-vazia', '').replace('-sem-link', '').replace('arrastando', 'prateleira'));
      if (forcado === 'claude-espiada') window.ilha.espiadaClaude(true);
      if (forcado === 'arrastando') arrasto('entrou', 2);
      if (['prateleira', 'prateleira-vazia', 'notas', 'agenda', 'agenda-sem-link', 'claude', 'inicio-reuniao', 'inicio-tarefas'].includes(forcado)) window.ilha.hover(true);
      window.ilha.congelar();
      window.ilha.espiada(forcado === 'espiada');
      if (forcado.startsWith('inicio') || params.get('hover') === '1') window.ilha.hover(true);
      if (forcado === 'timer' || forcado === 'timer-midia' || forcado === 'inicio-timer' || forcado === 'inicio-midia-timer') window.ilha.timer(272000, 300000);
      if (forcado === 'cronometro') window.ilha.cron(754000);
      if (forcado === 'alerta-timer') { window.ilha.timer(300000); window.ilha.fimTimer(); }
      if (forcado === 'aviso-caps') aviso({ tipo: 'capslock', ativo: true });
      if (forcado === 'aviso-aviao') aviso({ tipo: 'aviao', ativo: true });
      if (forcado === 'aviso-rede') aviso({ tipo: 'rede', conectado: true, nome: 'Casa 5G', wifi: true });
      if (forcado === 'aviso-sem-rede') aviso({ tipo: 'rede', conectado: false, nome: '', wifi: true });
      if (forcado === 'transiente') vol(+20);
      if (forcado === 'transiente-brilho') bri(+25);
      if (forcado === 'alerta') bat(14, false, 'fraca');
      if (forcado === 'alerta-critica') bat(7, false, 'fraca');
      if (forcado === 'alerta-carga') bat(62, true, 'carregador-ligado');
      if (forcado === 'alerta-off') bat(63, false, 'carregador-desligado');
      if (forcado === 'oculta') tela(true);
      if (V07.includes(forcado)) {
        if (['inicio-sessoes', 'inicio-sessoes-midia', 'bandeja-auto', 'sistema-audio'].includes(forcado)) window.ilha.hover(true);
        if (forcado === 'bandeja-auto') window.ilha.aba('prateleira');
        if (forcado === 'sistema-audio') window.ilha.aba('sistema');
        if (forcado === 'claude-terminou') sessaoEstado('terminou');
        if (forcado === 'periferico-espiada') perif('p1', { conectado: true, bateria: 80 });
        if (forcado === 'bandeja-espiada') avisarNovo(printNovo(), 'captura');
      }
      if (forcado === 'config') { window.ilha.hover(true); window.ilha.aba('config'); }
      if (forcado === 'versao-nova') { sim.cfg.versaoNova = '1.1.0'; emitirCfg(); }
      if (forcado === 'sistema' || forcado === 'sistema-midia') { window.ilha.hover(true); window.ilha.aba('sistema'); }
    };
  }

  return { invoke, listen };
}
