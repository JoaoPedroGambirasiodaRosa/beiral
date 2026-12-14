# Funcoes compartilhadas das ferramentas do Beiral (uso: . "$PSScriptRoot\comum.ps1")
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$script:Raiz        = Split-Path -Parent $PSScriptRoot
$script:SrcTauri    = Join-Path $script:Raiz 'src-tauri'
$script:UiDir       = Join-Path $script:Raiz 'ui'
$script:ExeDev      = Join-Path $script:SrcTauri 'target\release\beiral.exe'
$script:DirInstalada = Join-Path $env:LOCALAPPDATA 'Beiral'
$script:ExeInstalada = Join-Path $script:DirInstalada 'beiral.exe'
$script:PastaInstalador = Join-Path $script:SrcTauri 'target\release\bundle\nsis'
$script:LogBeiral     = Join-Path $env:LOCALAPPDATA 'io.github.joaopedrogambirasiodarosa.beiral\logs\beiral.log'
# Versao fixa do empacotador (npx baixa na primeira vez)
$script:TauriCli    = '@tauri-apps/cli@2.13.1'

# Os caminhos desta maquina nao entram no executavel (mensagens de panico das bibliotecas).
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE '.rustup' }
$env:CARGO_ENCODED_RUSTFLAGS = @("--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$rustupHome=rustup", "--remap-path-prefix=$($script:Raiz)=beiral") -join [char]0x1f

# Modo simulacao: os scripts definem $global:BeiralSimular = $true quando recebem -WhatIf.
if (-not (Get-Variable -Name BeiralSimular -Scope Global -ErrorAction SilentlyContinue)) { $global:BeiralSimular = $false }

function Ok($m)    { Write-Host ("  " + [char]0x2714 + " $m") -ForegroundColor Green }
function Falha($m) { Write-Host ("  " + [char]0x2716 + " $m") -ForegroundColor Red }
function Etapa($m) { Write-Host ""; Write-Host "== $m" -ForegroundColor Cyan }
function Simula($m){ Write-Host "  [simulacao] $m" -ForegroundColor Yellow }

# Executa um programa nativo juntando stdout+stderr sem disparar erro do PowerShell 5.1.
# Retorna o texto; o codigo de saida fica em $global:CodigoSaida.
function Executar-Nativo([string]$Exe, [string[]]$Args_, [string]$Pasta = $script:Raiz) {
    $anterior = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    Push-Location $Pasta
    try {
        $saida = & $Exe @Args_ 2>&1 | ForEach-Object { "$_" }
        $global:CodigoSaida = $LASTEXITCODE
    } finally { Pop-Location; $ErrorActionPreference = $anterior }
    return ($saida -join "`n")
}

function Parar-Beiral {
    $procs = @(Get-Process -Name 'beiral' -ErrorAction SilentlyContinue)
    if ($global:BeiralSimular) { Simula "pararia $($procs.Count) instancia(s) do Beiral"; return }
    if ($procs.Count -eq 0) { Ok 'Beiral nao estava rodando'; return }
    $procs | ForEach-Object { try { $_.CloseMainWindow() | Out-Null } catch {} }
    Start-Sleep -Milliseconds 800
    Get-Process -Name 'beiral' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    $fim = (Get-Date).AddSeconds(15)
    while ((Get-Process -Name 'beiral' -ErrorAction SilentlyContinue) -and (Get-Date) -lt $fim) { Start-Sleep -Milliseconds 200 }
    if (Get-Process -Name 'beiral' -ErrorAction SilentlyContinue) { throw 'Nao consegui encerrar o Beiral.' }
    Ok 'Beiral encerrado'
}

function Iniciar-Beiral([string]$Caminho) {
    if ($global:BeiralSimular) { Simula "iniciaria $Caminho"; return $null }
    if (-not (Test-Path $Caminho)) { throw "Executavel nao encontrado: $Caminho" }
    $p = Start-Process -FilePath $Caminho -WorkingDirectory (Split-Path $Caminho) -PassThru
    Ok "Beiral iniciado (pid $($p.Id)): $Caminho"
    return $p
}

function Compilar-Release([switch]$Instalador) {
    $passo = if ($Instalador) { 'tauri build (exe e instalador)' } else { 'cargo build --release' }
    if ($global:BeiralSimular) { Simula "rodaria: $passo (falha com warning/error)"; return }
    # A copia de desenvolvimento em execucao trava o exe que o cargo precisa substituir;
    # a instalada fica em outro caminho e continua rodando.
    $dev = @(Get-Process -Name 'beiral' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $script:ExeDev })
    if ($dev.Count -gt 0) {
        $dev | Stop-Process -Force -ErrorAction SilentlyContinue
        $dev | ForEach-Object { $_.WaitForExit(10000) | Out-Null }
        Ok 'Copia de desenvolvimento encerrada para compilar'
    }
    Write-Host "  compilando ($passo)..."
    if ($Instalador) { $log = Executar-Nativo 'npx.cmd' @('--yes', $script:TauriCli, 'build', '--ci') $script:SrcTauri }
    else { $log = Executar-Nativo 'cargo' @('build', '--release') $script:SrcTauri }
    if ($global:CodigoSaida -ne 0) { Write-Host $log; throw 'A compilacao falhou.' }
    if ($log -match '(?m)^\s*(warning|error)(\[|:)') {
        Write-Host $log
        throw 'A compilacao emitiu warning/error; o criterio e zero avisos.'
    }
    Ok 'Compilacao sem warnings'
}

function Checar-JS {
    $arqs = @(Get-ChildItem -Path $script:UiDir -Recurse -Filter *.js -File)
    if ($global:BeiralSimular) { Simula "rodaria node --check em $($arqs.Count) arquivo(s) .js de ui\"; return }
    if (-not (Get-Command node -ErrorAction SilentlyContinue)) { throw 'node nao encontrado no PATH.' }
    $erros = 0
    foreach ($a in $arqs) {
        $r = Executar-Nativo 'node' @('--check', $a.FullName)
        if ($global:CodigoSaida -ne 0) { Falha "$($a.FullName)"; Write-Host $r; $erros++ }
    }
    if ($erros -gt 0) { throw "$erros arquivo(s) JS com erro de sintaxe." }
    Ok "JS valido ($($arqs.Count) arquivos)"
}

function Checar-Textos {
    if ($global:BeiralSimular) { Simula 'rodaria: node ferramentas\conferir-textos.mjs'; return }
    $r = Executar-Nativo 'node' @((Join-Path $PSScriptRoot 'conferir-textos.mjs'))
    if ($global:CodigoSaida -ne 0) { Write-Host $r; throw 'Faltam traducoes.' }
    Ok $r
}

# O arquivo de licencas precisa acompanhar as dependencias atuais.
function Gerar-Licencas {
    if ($global:BeiralSimular) { Simula 'rodaria: node ferramentas\licencas.mjs'; return }
    $r = Executar-Nativo 'node' @((Join-Path $PSScriptRoot 'licencas.mjs'))
    if ($global:CodigoSaida -ne 0) { Write-Host $r; throw 'Nao consegui gerar as licencas.' }
    if ((Executar-Nativo 'git' @('status', '--porcelain', '--', 'LICENCAS-DE-TERCEIROS.txt')).Trim()) { throw 'LICENCAS-DE-TERCEIROS.txt mudou; commite e rode de novo.' }
    Ok $r
}

function Testar-Rust {
    if ($global:BeiralSimular) { Simula 'rodaria: cargo test --release --lib'; return }
    $r = Executar-Nativo 'cargo' @('test', '--release', '--lib') $script:SrcTauri
    if ($global:CodigoSaida -ne 0) { Write-Host $r; throw 'Testes do Rust falharam.' }
    Ok (($r -split "`n" | Where-Object { $_ -match '^test result' }) -join ' ')
}
