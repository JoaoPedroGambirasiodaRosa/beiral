# Compila e roda a versao de TESTE no lugar da instalada.
[CmdletBinding(SupportsShouldProcess)]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$global:BeiralSimular = [bool]$WhatIfPreference
. "$PSScriptRoot\comum.ps1"

try {
    Etapa '1/3 Compilar (release)'
    Compilar-Release | Out-Null
    Etapa '2/3 Parar o Beiral em execucao'
    Parar-Beiral
    Etapa '3/3 Iniciar a versao de desenvolvimento'
    Iniciar-Beiral $script:ExeDev | Out-Null
    Write-Host ''
    Write-Host 'rodando a versao de TESTE; para publicar: .\ferramentas\publicar.ps1 -Versao X.Y.Z' -ForegroundColor Green
} catch {
    Falha $_.Exception.Message
    exit 1
}
