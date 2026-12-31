<#
.SYNOPSIS
  Test der Projekt-Shell (ADR-048, ADR-049) auf dem eigenen Rechner.

.DESCRIPTION
  Schritte in dieser Reihenfolge, jeder laesst sich wiederholen:

    Pruefen      vergleicht das Paket und die drei heruntergeladenen Werkzeuge mit festen SHA-256, aendert nichts
    Einrichten   legt Ordner, Container, Werkzeuge, Rechte und Konfiguration an; gibt den Befehl fuer NUL aus
    Stand        startet den Broker einmal und nennt, ob es die Shell gibt
    Angriffe     Angriffe und Grenzen gegen den echten Broker, ohne Modell
    Projekte     Beispielprojekte und Einstellungsdatei fuer den Probelauf mit dem eigenen Modell

  Das Skript laeuft ohne Administratorrechte und bricht sonst ab. Es laedt nichts herunter, installiert nichts, loescht
  nichts und aendert Rechte nur auf den Ordnern unter -Basis. Die Freigabe von NUL startet der Mensch selbst.

.PARAMETER Basis
  Neuer Ordner fuer Programme, Werkzeuge und Arbeitskopien.
.PARAMETER Downloads
  Ordner mit den drei heruntergeladenen Werkzeugen (Pruefen, Einrichten).
.PARAMETER Gcc
  Ordner der vorhandenen GCC-Toolchain (Einrichten); er wird kopiert und bleibt unveraendert.
.PARAMETER Modellprofil
  Vorhandenes Modellprofil (Projekte).
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)] [ValidateSet('Pruefen', 'Einrichten', 'Stand', 'Angriffe', 'Projekte')] [string] $Schritt,
    [string] $Basis = 'E:\ProxyShellTest',
    [string] $Projektordner = '',
    [string] $Downloads = (Join-Path $env:USERPROFILE 'Downloads'),
    [string] $Gcc = 'E:\ProxySandbox\toolchain\gcc-15.2.0-ucrt64',
    [string] $Modellprofil = ''
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'

function Abbruch([string] $text) {
    Write-Host ''
    Write-Host "ABBRUCH: $text" -ForegroundColor Red
    exit 2
}

$ich = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
if ($ich.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Abbruch 'Bitte in einer normalen PowerShell ohne Administratorrechte starten.'
}
if (-not [IO.Path]::IsPathRooted($Basis)) { Abbruch '-Basis muss ein vollstaendiger Pfad sein.' }
$Basis = $Basis.TrimEnd('\')
if ($Projektordner -eq '') { $Projektordner = Join-Path (Split-Path $Basis) 'ProxyShellProjekte' }

$programme = Join-Path $Basis 'programme'
$werkzeuge = Join-Path $Basis 'werkzeuge'
$arbeit = Join-Path $Basis 'arbeit'
$kopien = Join-Path $Basis 'kopien'
$kopienAngriffe = Join-Path $Basis 'kopien-angriffe'
$protokolle = Join-Path $Basis 'protokolle'
$privat = Join-Path $env:LOCALAPPDATA 'proxy-shelltest'
$einrichten = Join-Path $programme 'proxy-shell-einrichten.exe'
$broker = Join-Path $programme 'proxy-sandbox-broker.exe'
$lauf = (Get-Date).ToString('yyyyMMdd-HHmmss')

$downloadListe = @(
    @{ Datei = 'cmake-4.5.2-windows-x86_64.zip'
       Sha = '146cb18047db605762c0ac1297fc52236d6d03ac0b866a40bbd680534d96d01d'
       Quelle = 'https://cmake.org/files/v4.5/cmake-4.5.2-windows-x86_64.zip' }
    @{ Datei = 'mingw-w64-ucrt-x86_64-make-4.4.1-7-any.pkg.tar.zst'
       Sha = 'a8ffdb9a26f00276c809bf3e987068e3eb9fba588548e41fd9113b97ca6748a0'
       Quelle = 'https://repo.msys2.org/mingw/ucrt64/mingw-w64-ucrt-x86_64-make-4.4.1-7-any.pkg.tar.zst' }
    @{ Datei = 'rust-1.95.0-x86_64-pc-windows-gnu.tar.gz'
       Sha = 'c67c58a87260d2e6f0f5fffb588b5e502c96b8f3419b696457167039c0246d3a'
       Quelle = 'https://static.rust-lang.org/dist/rust-1.95.0-x86_64-pc-windows-gnu.tar.gz' }
)

function Sha256([string] $datei) { (Get-FileHash -Algorithm SHA256 -LiteralPath $datei).Hash.ToLowerInvariant() }

function Text-Schreiben([string] $datei, [string[]] $zeilen) {
    [IO.File]::WriteAllText($datei, (($zeilen -join "`n") + "`n"), (New-Object Text.UTF8Encoding($false)))
}

# Startet ein Programm und liefert seine Ausgabe als Text. Meldungen auf der Fehlerausgabe sind in Windows PowerShell 5.1
# sonst Fehler des Skripts.
function Starten([string] $exe, [string[]] $argumente) {
    $ErrorActionPreference = 'Continue'
    & $exe @argumente 2>&1 | ForEach-Object { "$_" }
}

function Paket-Pruefen {
    $summen = Join-Path $PSScriptRoot 'SHA256SUMS.txt'
    if (-not (Test-Path -LiteralPath $summen)) { Abbruch 'SHA256SUMS.txt fehlt im Paket.' }
    $n = 0
    foreach ($zeile in Get-Content -LiteralPath $summen) {
        if ($zeile -match '^#') { Write-Host "  $zeile"; continue }
        if ($zeile -notmatch '^([0-9a-f]{64})  (.+)$') { Abbruch "Unlesbare Zeile in SHA256SUMS.txt: $zeile" }
        $soll = $Matches[1]
        $datei = Join-Path $PSScriptRoot $Matches[2]
        if (-not (Test-Path -LiteralPath $datei)) { Abbruch "Paketdatei fehlt: $datei" }
        if ((Sha256 $datei) -ne $soll) { Abbruch "SHA-256 stimmt nicht: $datei" }
        $n++
    }
    if ($n -lt 10) { Abbruch 'SHA256SUMS.txt ist unvollstaendig.' }
    Write-Host "Paket: $n Dateien stimmen."
}

function Downloads-Pruefen {
    foreach ($d in $downloadListe) {
        $datei = Join-Path $Downloads $d.Datei
        if (-not (Test-Path -LiteralPath $datei)) { Abbruch "$($d.Datei) fehlt in $Downloads. Quelle: $($d.Quelle)" }
        if ((Sha256 $datei) -ne $d.Sha) { Abbruch "SHA-256 stimmt nicht: $datei" }
        Write-Host "Werkzeug: $($d.Datei) stimmt."
    }
}

function Container-Sid {
    if (-not (Test-Path -LiteralPath $einrichten)) { Abbruch 'Zuerst den Schritt Einrichten ausfuehren.' }
    $aus = @(Starten $einrichten @('container-zeigen'))
    $sid = @($aus | Where-Object { $_ -match '^SID=S-1-15-2-' } | ForEach-Object { $_.Substring(4) })
    $ordner = @($aus | Where-Object { $_ -match '^ORDNER=' } | ForEach-Object { $_.Substring(7) })
    if ($sid.Count -ne 1 -or $ordner.Count -ne 1) { Abbruch "Container nicht gefunden: $aus" }
    @{ Sid = $sid[0]; Ordner = $ordner[0] }
}

function Recht([string] $ordner, [string] $sid, [string] $recht) {
    $aus = & icacls.exe $ordner /grant "*${sid}:$recht"
    if ($LASTEXITCODE -ne 0) { Abbruch "icacls $ordner`: $aus" }
    Write-Host "Recht: $ordner $recht"
}

function Entpacken([string] $archiv, [string] $ziel, [string[]] $argumente) {
    New-Item -ItemType Directory -Force $ziel | Out-Null
    & "$env:SystemRoot\System32\tar.exe" -xf $archiv -C $ziel @argumente
    if ($LASTEXITCODE -ne 0) { Abbruch "Entpacken gescheitert: $archiv" }
}

# Neue Konfiguration mit neuem, leerem Zustandsordner; eine vorhandene wird nie ueberschrieben
function Konfiguration([string] $name, [string] $sid, [string] $kopieBasis, [string[]] $programmZeilen) {
    $eigene = Join-Path $arbeit $name
    $zustand = Join-Path $privat "zustand-$name"
    foreach ($o in $eigene, $zustand) { New-Item -ItemType Directory -Force $o | Out-Null }
    $datei = Join-Path $privat "$name.conf"
    if (Test-Path -LiteralPath $datei) { return $datei }
    $zeilen = @(
        'version = 1', 'container_name = proxy.shelltest', "erwartete_sid = $sid", "toolchain = $werkzeuge\angriff",
        "arbeit_basis = $eigene", "zustand_basis = $zustand", 'wandzeit_ms = 60000', 'cpu_ms = 60000', 'prozesse = 8',
        'speicher_prozess_mb = 256', 'speicher_job_mb = 512', 'platte_mb = 64',
        "programm.testprog = $werkzeuge\angriff\psb_testprog.exe"
    ) + $programmZeilen
    if ($kopieBasis -ne '') {
        $zeilen += @(
            "shell.kopie_basis = $kopieBasis",
            "shell.pfade = $werkzeuge\cmake\bin;$werkzeuge\gcc\bin;$werkzeuge\rust\bin",
            'shell.wandzeit_ms = 900000', 'shell.cpu_ms = 1800000', 'shell.prozesse = 64', 'shell.speicher_prozess_mb = 2048',
            'shell.speicher_job_mb = 4096', 'shell.platte_mb = 512', 'shell.ausgabe_kb = 1024'
        )
    }
    Text-Schreiben $datei $zeilen
    $datei
}

function Test-Umgebung($c) {
    if (@(Get-Process -Name 'proxy-sandbox-broker' -ErrorAction SilentlyContinue).Count -ne 0) {
        Abbruch 'Es laeuft noch ein Broker. Bitte zuerst den Auftrag oder das Programm beenden, zu dem er gehoert.'
    }
    $env:PSB_E2E_BROKER = $broker
    $env:PSB_E2E_SHELL_ZIELRECHNER = 'ja'
    $env:PSB_E2E_SHELL_KONFIG = Konfiguration "angriffe-$lauf" $c.Sid $kopienAngriffe @()
    $env:PSB_E2E_SHELL_KONFIG_ZWEI = Konfiguration "zwei-$lauf" $c.Sid '' @()
    $env:PSB_E2E_SHELL_KOPIEN = $kopienAngriffe
    $env:PSB_E2E_SHELL_WERKZEUGE = $werkzeuge
    $env:PSB_E2E_SHELL_AC = $c.Ordner
    $env:PSB_E2E_SHELL_SID = $c.Sid
    $env:PSB_E2E_SHELL_VORLAGEN = Join-Path $PSScriptRoot 'projekte'
}

switch ($Schritt) {
    'Pruefen' {
        Paket-Pruefen
        Downloads-Pruefen
        Write-Host 'PRUEFEN ok'
    }

    'Einrichten' {
        Paket-Pruefen
        Downloads-Pruefen
        foreach ($p in 'gcc.exe', 'zstd.exe') {
            if (-not (Test-Path -LiteralPath "$Gcc\bin\$p")) { Abbruch "$Gcc\bin\$p fehlt. Bitte -Gcc angeben." }
        }
        foreach ($o in $Basis, $programme, $werkzeuge, "$werkzeuge\angriff", "$werkzeuge\pruefling", $arbeit, $kopien,
                       $kopienAngriffe, $protokolle, $Projektordner, $privat) {
            New-Item -ItemType Directory -Force $o | Out-Null
        }
        foreach ($p in 'proxy-shell-einrichten.exe', 'proxy-sandbox-broker.exe', 'proxy-goose.exe', 'shelltest.exe') {
            Copy-Item -LiteralPath "$PSScriptRoot\$p" $programme
        }
        foreach ($p in 'angriff.exe', 'psb_testprog.exe') { Copy-Item -LiteralPath "$PSScriptRoot\$p" "$werkzeuge\angriff" }
        # Platzhalter: der Broker verlangt die Datei, Proxy ersetzt sie bei Projekten mit app, src und tests
        if (-not (Test-Path -LiteralPath "$werkzeuge\pruefling\pruefling.exe")) {
            Copy-Item -LiteralPath "$PSScriptRoot\psb_testprog.exe" "$werkzeuge\pruefling\pruefling.exe"
        }
        Get-ChildItem -Recurse -File -LiteralPath $programme, "$werkzeuge\angriff", "$werkzeuge\pruefling" | Unblock-File

        $vorher = Join-Path $protokolle 'nul-vorher.txt'
        if (-not (Test-Path -LiteralPath $vorher)) { Text-Schreiben $vorher @(Starten $einrichten @('nul-zeigen')) }
        $aus = @(Starten $einrichten @('container-anlegen'))
        if ($LASTEXITCODE -ne 0) { Abbruch "$aus" }
        $aus | Write-Host
        $c = Container-Sid

        # Zuerst die Rechte, dann die Dateien: sie erben. Ordner fuer Programme bekommt der Container nicht.
        Recht $Basis $c.Sid '(RX)'
        Recht $kopien $c.Sid '(RX)'
        Recht $kopienAngriffe $c.Sid '(RX)'
        Recht $werkzeuge $c.Sid '(OI)(CI)(RX)'
        Recht $arbeit $c.Sid '(OI)(CI)(F)'

        $fertig = Join-Path $werkzeuge 'fertig.txt'
        if (-not (Test-Path -LiteralPath $fertig)) {
            Write-Host 'Werkzeuge kopieren und entpacken, das dauert einige Minuten ...'
            & robocopy.exe $Gcc "$werkzeuge\gcc" /E /NFL /NDL /NJH /NJS /R:1 /W:1 /MT:16 | Out-Null
            if ($LASTEXITCODE -ge 8) { Abbruch "robocopy $LASTEXITCODE" }
            $cmake, $make, $rust = $downloadListe | ForEach-Object { Join-Path $Downloads $_.Datei }
            Entpacken $cmake "$werkzeuge\cmake" @('--strip-components=1')
            $tar = Join-Path $protokolle 'make.tar'
            & "$Gcc\bin\zstd.exe" -q -d -f $make -o $tar
            if ($LASTEXITCODE -ne 0) { Abbruch "zstd $LASTEXITCODE" }
            Entpacken $tar "$werkzeuge\gcc" @('--strip-components=1', 'ucrt64/bin/mingw32-make.exe', 'ucrt64/share/licenses/make')
            $r = 'rust-1.95.0-x86_64-pc-windows-gnu'
            Entpacken $rust "$werkzeuge\rust" @('--strip-components=2', "$r/rustc", "$r/cargo", "$r/rust-mingw",
                                                 "$r/rust-std-x86_64-pc-windows-gnu")
            foreach ($p in 'cmake\bin\cmake.exe', 'gcc\bin\mingw32-make.exe', 'rust\bin\cargo.exe', 'rust\bin\rustc.exe') {
                if (-not (Test-Path -LiteralPath "$werkzeuge\$p")) { Abbruch "$p fehlt nach dem Entpacken." }
            }
            Text-Schreiben $fertig @($downloadListe | ForEach-Object { "$($_.Sha)  $($_.Datei)" })
        }
        $k = Konfiguration 'auftrag' $c.Sid $kopien @("programm.pruefling = $werkzeuge\pruefling\pruefling.exe")
        Write-Host "Konfiguration: $k"
        Write-Host ''
        Write-Host 'Jetzt in einer PowerShell als Administrator, danach das Fenster schliessen:'
        Write-Host "  & '$einrichten' nul-freigeben"
        Write-Host 'EINRICHTEN ok'
    }

    'Stand' {
        $c = Container-Sid
        Starten $einrichten @('nul-zeigen') | Write-Host
        $vorher = Join-Path $protokolle 'nul-vorher.txt'
        if (Test-Path -LiteralPath $vorher) { Write-Host "Vor der Einrichtung: $(Get-Content -LiteralPath $vorher)" }
        Test-Umgebung $c
        $aus = @(Starten "$programme\shelltest.exe" @('shell_stand', '--exact', '--ignored', '--nocapture'))
        $stand = @($aus | Where-Object { $_ -match 'STAND shell (verfuegbar|aus)' })
        if ($stand.Count -ne 1) { $aus | Write-Host; Abbruch 'Der Broker hat keinen Stand gemeldet.' }
        Write-Host $stand[0]
        if ($stand[0] -notmatch 'verfuegbar') { exit 3 }
    }

    'Angriffe' {
        Paket-Pruefen
        $c = Container-Sid
        foreach ($p in 'shelltest.exe', 'proxy-sandbox-broker.exe') {
            if ((Sha256 "$programme\$p") -ne (Sha256 "$PSScriptRoot\$p")) { Abbruch "$programme\$p ist nicht die Datei aus dem Paket." }
        }
        Test-Umgebung $c
        $protokoll = Join-Path $protokolle "angriffe-$lauf.txt"
        Write-Host "Angriffe laufen, das dauert einige Minuten. Protokoll: $protokoll"
        $argumente = @('broker_shell_e2e', '--exact', '--ignored', '--test-threads=1', '--nocapture')
        $zeilen = @(Starten "$programme\shelltest.exe" $argumente | ForEach-Object {
            Add-Content -LiteralPath $protokoll -Value $_ -Encoding UTF8
            if ($_ -match 'S-[A-Z]+ (ok|NICHT)|NICHT GEPRUEFT|abgewehrt|OHNE GEGENPROBE|^Messung') { Write-Host $_ }
            $_
        })
        $code = $LASTEXITCODE
        $pflicht = 'S-CMD', 'S-CMAKE', 'S-CARGO', 'S-NETZ', 'S-LESEN', 'S-SCHREIBEN', 'S-KOPIEN', 'S-LINK', 'S-AUSBRUCH',
                   'S-HINTERGRUND', 'S-WANDZEIT', 'S-CPU', 'S-PROZESSE', 'S-SPEICHER', 'S-AUSGABE', 'S-PLATTE', 'S-RESTE',
                   'S-VERLUST', 'S-REGELN', 'S-ENDE'
        $fehlt = @($pflicht | Where-Object { $id = $_; -not ($zeilen | Where-Object { $_ -match "(?<![\w-])$id ok" }) })
        Write-Host ''
        if ($code -ne 0 -or $fehlt.Count -ne 0) {
            $zeilen | Select-Object -Last 25 | Write-Host
            if ($zeilen | Where-Object { $_ -match 'ANGRIFF GELUNGEN' }) { Write-Host 'EIN ANGRIFF IST GELUNGEN. Die Shell bleibt aus.' -ForegroundColor Red }
            Abbruch "ANGRIFFE nicht bestanden (Exit-Code $code). Nicht erreicht: $($fehlt -join ', ')"
        }
        Write-Host "ANGRIFFE ok: $($pflicht.Count) Bereiche bestanden"
    }

    'Projekte' {
        $null = Container-Sid
        if ($Modellprofil -eq '' -or -not (Test-Path -LiteralPath $Modellprofil)) { Abbruch 'Bitte -Modellprofil <Pfad zu profile.toml> angeben.' }
        $Modellprofil = (Resolve-Path -LiteralPath $Modellprofil).ProviderPath
        foreach ($n in 'cmake', 'cargo', 'fehler') {
            $ziel = Join-Path $Projektordner "beispiel-$n"
            if (Test-Path -LiteralPath $ziel) { Write-Host "bleibt: $ziel"; continue }
            Copy-Item -Recurse -LiteralPath "$PSScriptRoot\projekte\$n" $ziel
            Write-Host "neu: $ziel"
        }
        $store = Join-Path $privat 'ereignisse'
        New-Item -ItemType Directory -Force $store | Out-Null
        $datei = Join-Path $privat 'einstellungen.conf'
        if (Test-Path -LiteralPath $datei) { Write-Host "bleibt: $datei" } else {
            Text-Schreiben $datei @(
                "event_store = $store\events.db", "modellprofil = $Modellprofil", "broker = $broker",
                "broker_konfig = $privat\auftrag.conf", "pruefling = $werkzeuge\pruefling\pruefling.exe",
                "arbeitsordner = $Projektordner", 'shell = an'
            )
            Write-Host "neu: $datei"
        }
        $g = "& '$programme\proxy-goose.exe'"
        Write-Host ''
        Write-Host 'Einmal, der zweite Befehl fragt nach 16 Zeichen:'
        Write-Host "  $g store anlegen --db '$store\events.db'"
        Write-Host "  $g broker einrichten --db '$store\events.db' --von $env:USERNAME --grund 'Shell-Test' --broker '$broker' --broker-konfig '$privat\auftrag.conf'"
        Write-Host 'Dann je Auftrag:'
        foreach ($x in @('cmake', '1-cmake'), @('cargo', '2-cargo'), @('fehler', '3-fehler')) {
            Write-Host "  $g auftrag --projekt '$Projektordner\beispiel-$($x[0])' --auftrag-datei '$PSScriptRoot\auftraege\$($x[1]).txt' --einstellungen '$datei'"
        }
        Write-Host 'PROJEKTE ok'
    }
}
exit 0
