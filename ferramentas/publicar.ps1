# O portao: so publica (instala aqui, cria a tag e a release no GitHub) se tudo passar.
[CmdletBinding(SupportsShouldProcess)]
param(
    [string]$Versao,
    # Arquivo Markdown com o texto da release; sem ele o GitHub gera a lista de commits
    [string]$Notas
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$global:BeiralSimular = [bool]$WhatIfPreference
. "$PSScriptRoot\comum.ps1"
$sim = $global:BeiralSimular

$cargoToml = Join-Path $script:SrcTauri 'Cargo.toml'
$tauriConf = Join-Path $script:SrcTauri 'tauri.conf.json'
$utf8 = New-Object System.Text.UTF8Encoding($false)

function Ler-VersaoCargo {
    $dentro = $false
    foreach ($l in [IO.File]::ReadAllLines($cargoToml)) {
        if ($l -match '^\s*\[(.+)\]\s*$') { $dentro = ($Matches[1] -eq 'package'); continue }
        if ($dentro -and $l -match '^\s*version\s*=\s*"([^"]+)"') { return $Matches[1] }
    }
    throw 'Nao achei version em [package] do Cargo.toml.'
}

function Definir-VersaoCargo([string]$v) {
    $dentro = $false; $feito = $false
    $novas = foreach ($l in [IO.File]::ReadAllLines($cargoToml)) {
        if ($l -match '^\s*\[(.+)\]\s*$') { $dentro = ($Matches[1] -eq 'package') }
        if ($dentro -and -not $feito -and $l -match '^(\s*version\s*=\s*)"[^"]+"(.*)$') {
            $l = $Matches[1] + '"' + $v + '"' + $Matches[2]; $feito = $true
        }
        $l
    }
    if (-not $feito) { throw 'Falha ao atualizar o Cargo.toml.' }
    [IO.File]::WriteAllText($cargoToml, (($novas -join "`r`n") + "`r`n"), $utf8)
    $txt = [IO.File]::ReadAllText($tauriConf)
    $re = New-Object System.Text.RegularExpressions.Regex('("version"\s*:\s*)"[^"]*"')
    if (-not $re.IsMatch($txt)) { throw 'Nao achei "version" no tauri.conf.json.' }
    [IO.File]::WriteAllText($tauriConf, $re.Replace($txt, ('$1"' + $v + '"'), 1), $utf8)
}

function Git-Ok([string[]]$a) {
    $s = Executar-Nativo 'git' $a
    if ($global:CodigoSaida -ne 0) { throw "git $($a -join ' ') falhou:`n$s" }
    return $s
}

$promoveu = $false
try {
    if ($sim) { Write-Host 'MODO SIMULACAO (-WhatIf): nada sera compilado, parado, copiado nem commitado.' -ForegroundColor Yellow }

    # a. arvore limpa
    Etapa 'a) Arvore git limpa'
    if ($sim) { Simula 'rodaria: git status --porcelain (precisa estar vazio)' }
    else {
        $st = (Git-Ok @('status', '--porcelain')).Trim()
        if ($st) { Falha 'Ha alteracoes nao commitadas; commite ou descarte antes de aprovar:'; Write-Host $st; exit 1 }
        Ok 'Arvore limpa'
    }

    # b. versao
    Etapa 'b) Versao'
    $atual = Ler-VersaoCargo
    if ($Versao) {
        if ($Versao -notmatch '^\d+\.\d+\.\d+$') { Falha "Versao invalida '$Versao' (use X.Y.Z)"; exit 1 }
        if ($sim) { Simula "atualizaria Cargo.toml e tauri.conf.json de $atual para $Versao e commitaria 'Versao $Versao'" }
        else {
            Definir-VersaoCargo $Versao
            # Atualiza a versao do proprio pacote no Cargo.lock (sem tocar nas dependencias).
            Executar-Nativo 'cargo' @('update', '--workspace', '--offline') $script:SrcTauri | Out-Null
            Git-Ok @('add', 'src-tauri/Cargo.toml', 'src-tauri/Cargo.lock', 'src-tauri/tauri.conf.json') | Out-Null
            Git-Ok @('commit', '-m', "Versao $Versao") | Out-Null
            Ok "Versao $Versao gravada e commitada"
        }
    } else {
        $Versao = $atual
        if ($sim) { Simula "usaria a versao atual $Versao; pararia se a tag v$Versao ja existisse" }
        else {
            $t = (Git-Ok @('tag', '--list', "v$Versao")).Trim()
            if ($t) { Falha "A tag v$Versao ja existe. Rode de novo com -Versao <nova> (ex.: -Versao 0.1.1)."; exit 1 }
            Ok "Usando a versao atual $Versao (tag v$Versao livre)"
        }
    }
    $tag = "v$Versao"

    # c. JS + build
    Etapa 'c) Checagens, testes e compilacao sem warnings'
    Checar-JS
    Checar-Textos
    Gerar-Licencas
    Testar-Rust
    Compilar-Release -Instalador
    $instalador = Join-Path $script:PastaInstalador "Beiral_$($Versao)_x64-setup.exe"
    if (-not $sim -and -not (Test-Path $instalador)) { throw "Instalador nao encontrado: $instalador" }

    # d. teste de fumaca
    Etapa 'd) Teste de fumaca (~22 s)'
    $temInstalada = Test-Path $script:ExeInstalada
    if ($sim) {
        Simula 'pararia o Beiral, iniciaria a de desenvolvimento e esperaria 12 s'
        Simula "conferiria: processo vivo; log com 'app iniciada v$Versao ... pid=<n>' desta execucao; nenhuma linha ERRO depois"
        Simula 'mediria CPU de beiral.exe + msedgewebview2 filhos por 10 s (falha se > 3% de um nucleo)'
        Simula 'se falhar: pararia a de teste, reiniciaria a instalada (se existir) e sairia com erro'
    } else {
        Parar-Beiral
        $proc = Iniciar-Beiral $script:ExeDev
        $falhou = $null
        Start-Sleep -Seconds 12
        $proc.Refresh()
        if ($proc.HasExited) { $falhou = "O Beiral encerrou sozinha (codigo $($proc.ExitCode))." }
        if (-not $falhou) {
            if (-not (Test-Path $script:LogBeiral)) { $falhou = "Log nao encontrado: $($script:LogBeiral)" }
            else {
                $linhas = @(Get-Content -Path $script:LogBeiral -Encoding UTF8)
                $idx = -1
                for ($i = $linhas.Count - 1; $i -ge 0; $i--) {
                    if ($linhas[$i] -match "INFO\s+app iniciada v$([regex]::Escape($Versao))\b" -and $linhas[$i] -match "pid=$($proc.Id)\b") { $idx = $i; break }
                }
                if ($idx -lt 0) { $falhou = "O log nao tem 'app iniciada v$Versao' com pid=$($proc.Id) desta execucao." }
                else {
                    Ok "Log: $($linhas[$idx])"
                    $erros = @()
                    if ($linhas.Count -gt $idx + 1) { $erros = @($linhas[($idx + 1)..($linhas.Count - 1)] | Where-Object { $_ -match '^\S+ \S+ ERRO\s' }) }
                    if ($erros.Count -gt 0) { $falhou = "O log tem $($erros.Count) linha(s) ERRO desde a inicializacao:`n" + ($erros -join "`n") }
                    else { Ok 'Log sem linhas ERRO' }
                }
            }
        }
        if (-not $falhou) {
            $todos = @(Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name)
            $ids0 = @($proc.Id); $achou = $true
            while ($achou) {
                $achou = $false
                foreach ($p in $todos) {
                    if (($ids0 -contains $p.ParentProcessId) -and ($ids0 -notcontains $p.ProcessId) -and $p.Name -eq 'msedgewebview2.exe') { $ids0 += $p.ProcessId; $achou = $true }
                }
            }
            $amostra = {
                param($ids)
                $m = @{}
                foreach ($id in $ids) { $q = Get-Process -Id $id -ErrorAction SilentlyContinue; if ($q) { $m[$id] = $q.TotalProcessorTime.TotalSeconds } }
                $m
            }
            $a = & $amostra $ids0
            $t0 = Get-Date
            Start-Sleep -Seconds 10
            $b = & $amostra $ids0
            $dt = ((Get-Date) - $t0).TotalSeconds
            $soma = 0.0
            foreach ($k in @($a.Keys)) { if ($b.ContainsKey($k)) { $soma += ($b[$k] - $a[$k]) } }
            $cpu = [math]::Round(100 * $soma / $dt, 2)
            $proc.Refresh()
            if ($proc.HasExited) { $falhou = 'O Beiral encerrou durante a medicao de CPU.' }
            elseif ($cpu -gt 3) { $falhou = "CPU media $cpu% de um nucleo (limite 3%)." }
            else { Ok "CPU media $cpu% de um nucleo em 10 s ($($ids0.Count) processo(s))" }
        }
        if ($falhou) {
            Falha $falhou
            Parar-Beiral
            if ($temInstalada) { Write-Host '  reiniciando a versao instalada...'; Iniciar-Beiral $script:ExeInstalada | Out-Null }
            Falha 'Teste de fumaca REPROVADO; nada foi publicado.'
            exit 1
        }
    }

    # e. instalacao
    Etapa 'e) Instalacao nesta maquina'
    Parar-Beiral
    if ($sim) { Simula "rodaria: $instalador /S" }
    else {
        $p = Start-Process -FilePath $instalador -ArgumentList '/S' -PassThru -Wait
        if ($p.ExitCode -ne 0) { throw "O instalador saiu com codigo $($p.ExitCode)." }
        $promoveu = $true
        Ok "Instalado em $($script:DirInstalada)"
    }
    Iniciar-Beiral $script:ExeInstalada | Out-Null

    # f. tag e push
    Etapa 'f) Tag, envio e release no GitHub'
    if ($sim) { Simula "rodaria: git tag -a $tag, git push --follow-tags e gh release create" }
    else {
        Git-Ok @('tag', '-a', $tag, '-m', "Beiral $Versao") | Out-Null
        Ok "Tag $tag criada"
        $o = Executar-Nativo 'git' @('push', '--follow-tags')
        if ($global:CodigoSaida -ne 0) { throw "git push falhou (a versao ja esta instalada e com tag local):`n$o" }
        Ok 'Enviado ao GitHub'
        $soma = "$instalador.sha256"
        $hash = (Get-FileHash $instalador -Algorithm SHA256).Hash.ToLower()
        [IO.File]::WriteAllText($soma, "$hash  $(Split-Path $instalador -Leaf)`n", $utf8)
        $args_ = @('release', 'create', $tag, $instalador, $soma, '--title', "Beiral $Versao", '--verify-tag')
        if ($Notas) { $args_ += @('--notes-file', $Notas) } else { $args_ += '--generate-notes' }
        $o = Executar-Nativo 'gh' $args_
        if ($global:CodigoSaida -ne 0) { throw "gh release create falhou (a tag ja foi enviada):`n$o" }
        Ok "Release publicada: $o"
    }

    # g. resumo
    Etapa 'g) Resumo'
    if ($sim) { Write-Host "  Simulacao concluida para a versao $Versao (tag $tag)." -ForegroundColor Yellow }
    else {
        Ok "Versao $Versao publicada e instalada em $($script:ExeInstalada)"
    }
} catch {
    Falha $_.Exception.Message
    if ($promoveu) { Write-Host '  A versao nova ja tinha sido instalada; para voltar, rode o instalador da release anterior.' }
    exit 1
}
