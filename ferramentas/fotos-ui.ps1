# Captura a UI (com o mock, sem Tauri) em cada estado, via Edge headless, em 2x.
# Uso: .\fotos-ui.ps1 -Tag novo [-Faixa 0] [-Estados ociosa,compacta]
param(
  [string]$Tag = 'ui',
  [int]$Faixa = 0,
  [string]$Idioma = 'pt',
  [string[]]$Estados = @('ociosa','compacta','espiada','inicio','inicio-midia','inicio-timer','inicio-midia-timer','pausada','sistema','sistema-midia','timer','timer-midia','cronometro','transiente','transiente-brilho','alerta','alerta-critica','alerta-carga','alerta-off','alerta-timer','aviso-caps','aviso-aviao','aviso-rede','aviso-sem-rede','privacidade','privacidade-total','prateleira','prateleira-vazia','arrastando','notas','agenda','agenda-sem-link','claude','claude-fechada','claude-espiada','inicio-reuniao','inicio-tarefas','claude-trabalhando','claude-terminou','inicio-sessoes','inicio-sessoes-midia','bandeja-auto','bandeja-espiada','sistema-audio','mic-mudo','periferico-espiada','compacta-com-claude','config','versao-nova','oculta')
)
$ErrorActionPreference = 'Continue'
$raiz = Split-Path $PSScriptRoot -Parent
$ui = Join-Path $raiz 'ui'
$saida = Join-Path $PSScriptRoot "capturas\ui-$Tag"
New-Item -ItemType Directory -Force $saida | Out-Null
$perfil = Join-Path $env:TEMP 'beiral-edge-headless'
$serv = Join-Path $env:TEMP 'beiral-serv.js'
@'
const http=require('http'),fs=require('fs'),path=require('path');const raiz=process.argv[2];
const tipos={'.html':'text/html','.js':'text/javascript','.css':'text/css','.svg':'image/svg+xml','.png':'image/png'};
http.createServer((q,r)=>{let f=path.join(raiz,decodeURIComponent(q.url.split('?')[0]));if(f.endsWith(path.sep))f+='index.html';
fs.readFile(f,(e,d)=>{if(e){r.writeHead(404);r.end();return;}r.writeHead(200,{'Content-Type':tipos[path.extname(f)]||'application/octet-stream'});r.end(d);});}).listen(8765,'127.0.0.1');
'@ | Set-Content -Encoding utf8 $serv
$srv = Start-Process node -ArgumentList "`"$serv`"","`"$ui`"" -PassThru -WindowStyle Hidden
try {
  Start-Sleep -Milliseconds 600
  $edge = 'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe'
  foreach ($e in $Estados) {
    $out = Join-Path $saida "$e.png"
    & $edge --headless=new --disable-gpu --hide-scrollbars --user-data-dir="$perfil" --force-device-scale-factor=2 `
      --window-size=700,232 --default-background-color=d8dbe2ff --virtual-time-budget=2500 `
      --screenshot="$out" "http://127.0.0.1:8765/index.html?estado=$e&painel=0&faixa=$Faixa&mon=2048&idioma=$Idioma" 2>$null | Out-Null
    "{0,-18} {1}" -f $e, $out
  }
} finally { Stop-Process -Id $srv.Id -Force -ErrorAction SilentlyContinue }
