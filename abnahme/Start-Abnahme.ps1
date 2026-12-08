<#
.SYNOPSIS
  Proxy AP 3: lokaler Abnahmelauf T0 bis T10, SB-5, SB-7 mit dem Abnahmepaket.

.DESCRIPTION
  Startet abnahme.exe aus diesem Paket mit drei Testkonfigurationen, die dieses Skript in einem
  NEUEN Ergebnisordner anlegt. Das Skript
    * installiert nichts und aendert keine Systemeinstellung, keine ACL und kein Profil,
    * bricht ab, wenn es mit Administratorrechten laeuft,
    * prueft die SHA-256 aller Paketdateien gegen SHA256SUMS.txt,
    * verlangt einen NEUEN oder LEEREN zustand_basis und loescht nie vorhandene Zustandsdaten,
    * legt nur an: den Ergebnisordner, ggf. zustand_basis, arbeit_basis und den T2-Ordner (wenn
      sie fehlen), im T2-Ordner eine neue Datei t2-<lauf>.exe, und waehrend T4/T5 kurz je eine
      Testdatei psb_t4_*/psb_t5_* in %USERPROFILE% (wird sofort wieder entfernt).
  Die Testergebnisse stehen danach in <Ergebnisordner>\abnahme.jsonl und abnahme.log.

.PARAMETER Freigabe
  Pflicht. Damit gibst du die Genesis des neuen Testjournals in zustand_basis frei.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)] [string] $ContainerName,
    [Parameter(Mandatory = $true)] [string] $ErwarteteSid,
    [Parameter(Mandatory = $true)] [string] $Toolchain,
    [Parameter(Mandatory = $true)] [string] $ArbeitBasis,
    [Parameter(Mandatory = $true)] [string] $ZustandBasis,
    [Parameter(Mandatory = $true)] [string] $T2Ordner,
    [string] $Ergebnisordner = "",
    [string[]] $T5Dateien = @(),
    [switch] $Freigabe
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'
$paket = $PSScriptRoot

function Abbruch([string] $text) {
    Write-Host ""
    Write-Host "ABBRUCH: $text" -ForegroundColor Red
    exit 2
}

# --- 1. Rechte ------------------------------------------------------------------------------
$ich = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
$admin = $ich.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if ($admin -and $env:PSB_ERHOEHT_ERLAUBT -ne 'ci') {
    Abbruch "Bitte in einer normalen PowerShell ohne Administratorrechte starten."
}
if (-not $Freigabe) {
    Abbruch "Ohne -Freigabe wird kein Testjournal angelegt. Mit -Freigabe gibst du die Genesis in '$ZustandBasis' frei."
}

# --- 2. Paket pruefen -----------------------------------------------------------------------
$summen = Join-Path $paket 'SHA256SUMS.txt'
if (-not (Test-Path -LiteralPath $summen)) { Abbruch "SHA256SUMS.txt fehlt im Paket." }
$geprueft = 0
foreach ($zeile in Get-Content -LiteralPath $summen) {
    if ($zeile -match '^\s*#' -or $zeile.Trim() -eq '') { continue }
    if ($zeile -notmatch '^([0-9a-fA-F]{64})\s+\*?(.+)$') { Abbruch "Unlesbare Zeile in SHA256SUMS.txt: $zeile" }
    $soll = $Matches[1].ToLowerInvariant()
    $datei = Join-Path $paket $Matches[2].Trim()
    if (-not (Test-Path -LiteralPath $datei)) { Abbruch "Paketdatei fehlt: $datei" }
    $ist = (Get-FileHash -Algorithm SHA256 -LiteralPath $datei).Hash.ToLowerInvariant()
    if ($ist -ne $soll) { Abbruch "SHA-256 stimmt nicht: $datei" }
    $geprueft++
}
foreach ($n in 'abnahme.exe', 'proxy-sandbox-broker.exe', 'psb_testprog.exe') {
    if (-not (Test-Path -LiteralPath (Join-Path $paket $n))) { Abbruch "Paketdatei fehlt: $n" }
}
Write-Host "Paket: $geprueft Dateien gegen SHA256SUMS.txt geprueft."
Get-Content -LiteralPath $summen | Where-Object { $_ -match '^\s*#' } | ForEach-Object { Write-Host "  $_" }

# --- 3. Ordner ------------------------------------------------------------------------------
if (Test-Path -LiteralPath $ZustandBasis) {
    if (@(Get-ChildItem -LiteralPath $ZustandBasis -Force).Count -ne 0) {
        Abbruch "zustand_basis '$ZustandBasis' ist nicht leer. Jeder Lauf braucht einen neuen, leeren Ordner. Vorhandene Zustandsdaten werden nicht geloescht."
    }
} else {
    New-Item -ItemType Directory -Path $ZustandBasis | Out-Null
}
foreach ($o in $ArbeitBasis, $T2Ordner) {
    if (-not (Test-Path -LiteralPath $o)) { New-Item -ItemType Directory -Path $o | Out-Null }
}
$libexec = Join-Path $Toolchain 'lib\gcc\x86_64-w64-mingw32\15.2.0'
$gcc = @{
    'gcc' = Join-Path $Toolchain 'bin\gcc.exe'; 'gxx' = Join-Path $Toolchain 'bin\g++.exe'
    'cc1' = Join-Path $libexec 'cc1.exe'; 'cc1plus' = Join-Path $libexec 'cc1plus.exe'
    'as' = Join-Path $Toolchain 'bin\as.exe'; 'ld' = Join-Path $Toolchain 'bin\ld.exe'
}
foreach ($p in $gcc.Values) { if (-not (Test-Path -LiteralPath $p)) { Abbruch "Toolchain-Datei fehlt: $p" } }

$lauf = (Get-Date).ToUniversalTime().ToString('yyyyMMdd-HHmmss')
if ($Ergebnisordner -eq '') { $Ergebnisordner = Join-Path (Get-Location) "abnahme-ergebnis-$lauf" }
if (Test-Path -LiteralPath $Ergebnisordner) { Abbruch "Ergebnisordner '$Ergebnisordner' existiert bereits." }
New-Item -ItemType Directory -Path $Ergebnisordner | Out-Null
$t2 = Join-Path $T2Ordner "t2-$lauf.exe"
if (Test-Path -LiteralPath $t2) { Abbruch "$t2 existiert bereits." }

# --- 4. Testkonfigurationen (nie die produktive) --------------------------------------------
function Konfig([string] $name, [string[]] $zeilen) {
    $pfad = Join-Path $Ergebnisordner $name
    [IO.File]::WriteAllText($pfad, (($zeilen -join "`n") + "`n"), (New-Object Text.UTF8Encoding($false)))
    return $pfad
}
$basis = @(
    'version = 1',
    "container_name = $ContainerName",
    "erwartete_sid = $ErwarteteSid",
    "toolchain = $Toolchain",
    "arbeit_basis = $ArbeitBasis",
    "zustand_basis = $ZustandBasis"
)
$gccZeilen = $basis + @(
    'wandzeit_ms = 150000', 'cpu_ms = 150000', 'prozesse = 4',
    'speicher_prozess_mb = 2048', 'speicher_job_mb = 4096', 'platte_mb = 1024'
) + ($gcc.GetEnumerator() | Sort-Object Name | ForEach-Object { "programm.$($_.Name) = $($_.Value)" })
$kGcc = Konfig 'abnahme-gcc.conf' $gccZeilen
$kT2 = Konfig 'abnahme-t2.conf' ($gccZeilen + @("programm.t2 = $t2"))
$kTp = Konfig 'abnahme-testprog.conf' ($basis + @(
    'wandzeit_ms = 60000', 'cpu_ms = 60000', 'prozesse = 8',
    'speicher_prozess_mb = 256', 'speicher_job_mb = 512', 'platte_mb = 64',
    "programm.testprog = $(Join-Path $paket 'psb_testprog.exe')"
))

# --- 5. Lauf --------------------------------------------------------------------------------
$ergebnis = Join-Path $Ergebnisordner 'abnahme.jsonl'
$log = Join-Path $Ergebnisordner 'abnahme.log'
$gesetzt = @{
    'PSB_ABN_BROKER' = Join-Path $paket 'proxy-sandbox-broker.exe'
    'PSB_ABN_KONFIG' = $kGcc
    'PSB_ABN_KONFIG_T2' = $kT2
    'PSB_ABN_KONFIG_TESTPROG' = $kTp
    'PSB_ABN_TESTPROG' = Join-Path $paket 'psb_testprog.exe'
    'PSB_ABN_T2_EXE' = $t2
    'PSB_ABN_ERGEBNIS' = $ergebnis
    'PSB_ABN_FREIGABE' = 'ja'
}
if ($T5Dateien.Count -gt 0) { $gesetzt['PSB_ABN_T5_DATEIEN'] = ($T5Dateien -join ';') }
Write-Host "Lauf $lauf, Ergebnisse in $Ergebnisordner"
$code = 1
try {
    foreach ($k in $gesetzt.Keys) { Set-Item -Path "Env:$k" -Value $gesetzt[$k] }
    $ErrorActionPreference = 'Continue'
    & (Join-Path $paket 'abnahme.exe') abnahme_lauf --exact --ignored --test-threads=1 --nocapture 2>&1 |
        ForEach-Object { "$_" } | Tee-Object -FilePath $log
    $code = $LASTEXITCODE
} finally {
    foreach ($k in $gesetzt.Keys) { Remove-Item -Path "Env:$k" -ErrorAction SilentlyContinue }
}

# --- 6. Zusammenfassung ---------------------------------------------------------------------
Write-Host ""
if (Test-Path -LiteralPath $ergebnis) {
    Get-Content -LiteralPath $ergebnis | ForEach-Object { $_ | ConvertFrom-Json } |
        Format-Table -AutoSize test, ergebnis, detail | Out-String -Width 220 | Write-Host
} else {
    Write-Host "Keine Ergebnisdatei: der Lauf endete vor der Auswertung (siehe abnahme.log)."
}
$ende = Select-String -LiteralPath $log -Pattern 'ABNAHME-ENDE ok' -Quiet
Write-Host "Exit-Code $code, ABNAHME-ENDE ok: $ende"
Write-Host "zustand_basis '$ZustandBasis' bleibt erhalten; fuer einen neuen Lauf einen neuen, leeren Ordner angeben."
if ($code -ne 0 -or -not $ende) { exit 1 }
exit 0
