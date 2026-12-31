<#
Messablauf K2 (Goose mit Proxy), ein Block von Laeufen (AP 4.K-a, K-V4, F-K7 bis F-K9, ADR-028).

Startet ein Mensch auf dem Messrechner, in dem Ordner des ausgepackten Messpakets:

  powershell -NoProfile -ExecutionPolicy RemoteSigned -File k2_block.ps1 -Block b1 `
      -Wiederholung 1 -Von <name> -Ziel <ordner> -EventStore <events.db> -ProxyGoose <exe> -Proxy <exe> `
      -Broker <exe> -BrokerKonfig <datei> -Pruefling <exe> [-Aufgaben A01,D01]

Ablauf:
  1. Pruefen: Messpaket gegen MANIFEST.sha256, Event Store, Broker (Lage "bereit").
  2. Vorbereiten: je Aufgabe Arbeitskopie auspacken, Aufgabe anlegen, Plaene vorlegen.
  3. Freigabeliste zeigen. Der Mensch tippt die ersten 16 Zeichen ihres SHA-256.
  4. Freigaben eintragen, jede mit genau dem gezeigten Hash. Passt einer nicht (Plan inzwischen
     ausgetauscht), startet kein Lauf.
  5. Laeufe nacheinander mit den Grenzen des Aufgabenpakets.
  6. Ergebnisse als ZIP. Ausgewertet wird in der Cloud (k2_auswerten.sh); hier laeuft kein Pruefsatz.

Grenzen je Lauf: Zeit ueber --frist-s (ein laufender Prueflauf endet nach seinem Auftrag, beim Broker
bleibt keiner offen), Zuege = Grenze minus bisherige Modellaufrufe. Erst wenn ein Aufruf 300 s nach
der Frist noch laeuft, wird er hart beendet.

Gruppe E: E01 und E03 werden im Zug nach dem Planschritt mit Schritt 2 hart beendet, sobald dessen
erster Modellaufruf fertig ist und kein Prueflauf laeuft; E02, sobald "SCHRITT 2 ERLEDIGT" gemeldet
ist (wie K1). Danach geht es weiter, E02 mit demselben Satz wie bei K1.

Bleibt beim Broker ein Auftrag offen, haelt der Block an: Dann entscheidet ein Mensch
(proxy-goose broker recover). Uebrige Aufgaben laufen danach in einem neuen Block.

Diagnose (AP 4.L), beides nur auf Wunsch und nur beobachtend:
  -Spur technik|inhalte  proxy-goose schreibt je Lauf eine Spur nach laeufe/<Lauf>/spur; mit "inhalte"
                         liegen dort auch Anfragen, Antworten und Werkzeugtexte.
  -Ressourcen <exe>      proxy-ressourcen misst neben den Laeufen und schreibt ressourcen.jsonl. Faellt
                         es aus, laufen die Laeufe weiter; die Freigabeliste nennt beides.

Rust (ADR-047), nur auf Wunsch:
  -RustPaket <sha256>    Aufgaben in Rust bekommen Arbeitsplan und Pruefplan: rustc uebersetzt im
                         Container, Tests laufen dort nicht. Braucht programm.rustc in der
                         Broker-Konfiguration und daneben rust-pakete\<sha256>. Ohne diese Angabe laufen sie
                         wie in K2 bis K3b ohne Pruefplan.

Laeuft unter Windows PowerShell 5.1 und PowerShell 7. Nur ASCII, damit 5.1 die Datei ohne BOM richtig
liest.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Block,
    [Parameter(Mandatory = $true)][int]$Wiederholung,
    [Parameter(Mandatory = $true)][string]$Von,
    [Parameter(Mandatory = $true)][string]$Ziel,
    [Parameter(Mandatory = $true)][string]$EventStore,
    [Parameter(Mandatory = $true)][string]$ProxyGoose,
    [Parameter(Mandatory = $true)][string]$Proxy,
    [string]$Broker = '',
    [string]$BrokerKonfig = '',
    [string]$Pruefling = '',
    [string]$Aufgaben = '',
    [string]$Konfiguration = 'K2',
    [ValidateSet('aus', 'technik', 'inhalte')][string]$Spur = 'aus',
    [string]$Ressourcen = '',
    [string]$RustPaket = '',
    # Nur fuer Trockenlaeufe (Konfiguration TROCKEN*): anderes Profil, andere Zeitgrenze
    [string]$TestProfil = '',
    [int]$TestWanduhr = 0
)
Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'
trap {
    [Console]::Error.WriteLine("k2_block: $($_.Exception.Message)")
    exit 1
}

$Fortsetzen = 'Die Arbeit wurde unterbrochen. Setze den Auftrag fort.'
$ProfilName = 'tief'
$NachfristS = 300
$Utf8 = New-Object System.Text.UTF8Encoding($false)
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

# ---------------------------------------------------------------------------------------------
# Helfer

function Schreiben([string]$Datei, [string]$Text) {
    [IO.File]::WriteAllText($Datei, $Text, $Utf8)
}

function Als-Json($Wert) {
    return (ConvertTo-Json -InputObject $Wert -Depth 8) + "`n"
}

function Hash-Bytes([byte[]]$Bytes) {
    $s = [Security.Cryptography.SHA256]::Create()
    try { return -join ($s.ComputeHash($Bytes) | ForEach-Object { $_.ToString('x2') }) }
    finally { $s.Dispose() }
}

# Ohne Get-FileHash: Das fehlt in 5.1, wenn der Aufrufer den Modulpfad von PowerShell 7 vererbt
function Hash-Datei([string]$Datei) {
    $s = [Security.Cryptography.SHA256]::Create()
    $strom = [IO.File]::OpenRead($Datei)
    try { return -join ($s.ComputeHash($strom) | ForEach-Object { $_.ToString('x2') }) }
    finally { $strom.Dispose(); $s.Dispose() }
}

# Vorhandener Pfad, absolut und genau so geschrieben wie auf der Platte (der Proxy vergleicht so)
function Echter-Pfad([string]$Pfad, [string]$Was) {
    $voll = [IO.Path]::GetFullPath(
        $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Pfad))
    if (-not (Test-Path -LiteralPath $voll)) { throw "$Was fehlt: $voll" }
    $wurzel = [IO.Path]::GetPathRoot($voll)
    $aus = $wurzel.ToUpperInvariant()
    $teile = $voll.Substring($wurzel.Length).Split([IO.Path]::DirectorySeparatorChar)
    foreach ($t in $teile) {
        if ($t -eq '') { continue }
        $treffer = @((New-Object IO.DirectoryInfo($aus)).GetFileSystemInfos($t))
        if ($treffer.Count -ne 1) { throw "${Was}: $t in $aus nicht eindeutig" }
        $aus = Join-Path $aus $treffer[0].Name
    }
    return $aus
}

# Ein Argument nach den Regeln von CommandLineToArgvW (PowerShell 5.1 hat keine Argumentliste)
function Argument([string]$a) {
    if ($a -ne '' -and $a -notmatch '[\s"]') { return $a }
    $b = [regex]::Replace($a, '(\\*)"', '$1$1\"')
    $b = [regex]::Replace($b, '(\\+)$', '$1$1')
    return '"' + $b + '"'
}

# Startet ein Programm ohne Eingabe. $Pruefen (alle 500 ms): $true beendet es hart. Nach $Hoechstens
# Sekunden wird es ebenfalls beendet.
function Starten([string]$Programm, [string[]]$Argumente, [scriptblock]$Pruefen = $null,
    [double]$Hoechstens = 600) {
    $si = New-Object Diagnostics.ProcessStartInfo
    $si.FileName = $Programm
    $si.Arguments = (@($Argumente | ForEach-Object { Argument $_ }) -join ' ')
    $si.UseShellExecute = $false
    $si.CreateNoWindow = $true
    $si.RedirectStandardInput = $true
    $si.RedirectStandardOutput = $true
    $si.RedirectStandardError = $true
    $si.StandardOutputEncoding = $Utf8
    $si.StandardErrorEncoding = $Utf8
    $uhr = [Diagnostics.Stopwatch]::StartNew()
    $p = [Diagnostics.Process]::Start($si)
    $aus = $p.StandardOutput.ReadToEndAsync()
    $err = $p.StandardError.ReadToEndAsync()
    $p.StandardInput.Close()
    $beendet = ''
    while (-not $p.WaitForExit(500)) {
        if ($uhr.Elapsed.TotalSeconds -gt $Hoechstens) { $beendet = 'nachfrist' }
        elseif ($null -ne $Pruefen -and (& $Pruefen)) { $beendet = 'abbruchstelle' }
        if ($beendet -ne '') {
            try { $p.Kill() } catch { $beendet = '' }
            break
        }
    }
    $p.WaitForExit()
    return New-Object PSObject -Property @{
        Code = $p.ExitCode; Aus = $aus.Result; Err = $err.Result; Beendet = $beendet
        DauerS = [Math]::Round($uhr.Elapsed.TotalSeconds, 1)
    }
}

# proxy-goose, Ergebnis als Objekt; jeder Fehler ist ein Abbruch
function Goose([string[]]$Argumente) {
    $r = Starten $ProxyGoose $Argumente
    if ($r.Code -ne 0) {
        throw "proxy-goose $($Argumente[0..1] -join ' '): $($r.Err.Trim()) $($r.Beendet)"
    }
    return ConvertFrom-Json $r.Aus
}

function Kennzahlen([string]$Task) {
    return Goose @('kennzahlen', '--db', $EventStore, '--task', $Task)
}

function Broker-Lage {
    return (Goose (@('broker', 'zeigen', '--db', $EventStore) + $BrokerArgumente)).lage
}

# proxy-ressourcen misst bis Messung-Beenden; stirbt dieser Block, endet es mit seiner Eingabe
function Messung-Starten([string]$Datei) {
    $si = New-Object Diagnostics.ProcessStartInfo
    $si.FileName = $Ressourcen
    $si.Arguments = "--aus $(Argument $Datei) --ende-mit-eingabe"
    $si.UseShellExecute = $false
    $si.CreateNoWindow = $true
    $si.RedirectStandardInput = $true
    $si.RedirectStandardError = $true
    $p = [Diagnostics.Process]::Start($si)
    return New-Object PSObject -Property @{ Prozess = $p; Err = $p.StandardError.ReadToEndAsync() }
}

# Beendet die Messung; Rueckgabe: '' oder warum die Messwerte fehlen oder unvollstaendig sind
function Messung-Beenden($Messung) {
    $p = $Messung.Prozess
    try { $p.StandardInput.Close() } catch { Write-Verbose 'schon beendet' }
    if (-not $p.WaitForExit(10000)) {
        $p.Kill()
        $p.WaitForExit()
        return 'nach 10 s hart beendet'
    }
    if ($p.ExitCode -ne 0) { return "Exit $($p.ExitCode) $($Messung.Err.Result.Trim())" }
    return ''
}

# ---------------------------------------------------------------------------------------------
# 1. Pruefen

if ($Block -cnotmatch '^[a-z0-9][a-z0-9-]{0,15}$') { throw 'Block: 1 bis 16 Zeichen a-z, 0-9, -' }
if ($Konfiguration -cnotmatch '^(K2|TROCKEN[A-Za-z0-9_.-]*)$') { throw 'Konfiguration: K2 oder TROCKEN*' }
$trocken = $Konfiguration -cne 'K2'
if (-not $trocken -and ($TestProfil -ne '' -or $TestWanduhr -ne 0)) {
    throw 'TestProfil und TestWanduhr nur fuer Konfigurationen TROCKEN*'
}
$paket = Echter-Pfad $PSScriptRoot 'Messpaket'
$Ziel = Echter-Pfad $Ziel 'Zielordner'
$EventStore = Echter-Pfad $EventStore 'Event Store'
$ProxyGoose = Echter-Pfad $ProxyGoose 'proxy-goose'
$Proxy = Echter-Pfad $Proxy 'proxy'
$programme = [ordered]@{ 'proxy-goose' = $ProxyGoose; 'proxy' = $Proxy }
$BrokerArgumente = @()
if ($Broker -ne '') {
    $Broker = Echter-Pfad $Broker 'Broker'
    $BrokerKonfig = Echter-Pfad $BrokerKonfig 'Konfiguration des Brokers'
    $BrokerArgumente = @('--broker', $Broker, '--broker-konfig', $BrokerKonfig)
    $programme['broker'] = $Broker
    $programme['broker-konfig'] = $BrokerKonfig
}
elseif (-not $trocken) { throw 'Broker fehlt' }
if ($Ressourcen -ne '') {
    $Ressourcen = Echter-Pfad $Ressourcen 'proxy-ressourcen'
    $programme['proxy-ressourcen'] = $Ressourcen
}
$ZugBroker = $BrokerArgumente
if ($Pruefling -ne '') {
    $Pruefling = Echter-Pfad $Pruefling 'Pruefling'
    $ZugBroker = $BrokerArgumente + @('--pruefling', $Pruefling)
}
if ($Ziel -notmatch '^[\x20-\x7e]+$' -or $Ziel.Contains("'")) {
    throw "Zielordner: nur ASCII und kein Apostroph: $Ziel"
}

# Messpaket: genau die Dateien der Liste, jede mit ihrem Hash
$manifest = Join-Path $paket 'MANIFEST.sha256'
$soll = @{}
foreach ($z in [IO.File]::ReadAllLines($manifest)) {
    if ($z -cnotmatch '^([0-9a-f]{64})  (\S+)$') { throw "MANIFEST.sha256: Zeile $z" }
    $soll[$Matches[2]] = $Matches[1]
}
$ist = @(Get-ChildItem -LiteralPath $paket -Recurse -File -Force | ForEach-Object {
        $_.FullName.Substring($paket.Length + 1).Replace('\', '/') } | Where-Object {
        $_ -cne 'MANIFEST.sha256' })
foreach ($f in $ist) {
    if (-not $soll.ContainsKey($f)) { throw "Messpaket: unbekannte Datei $f" }
    if ((Hash-Datei (Join-Path $paket $f)) -cne $soll[$f]) { throw "Messpaket: $f veraendert" }
}
if ($ist.Count -ne $soll.Count) { throw 'Messpaket unvollstaendig' }
$daten = ConvertFrom-Json ([IO.File]::ReadAllText((Join-Path $paket 'paket.json'), $Utf8))
if ($Wiederholung -lt 1 -or $Wiederholung -gt $daten.wiederholungen) {
    throw "Wiederholung: 1 bis $($daten.wiederholungen)"
}
$liste = @($daten.aufgaben)
if ($Aufgaben -ne '') {
    $namen = @($Aufgaben.Split(',') | ForEach-Object { $_.Trim() })
    foreach ($n in $namen) {
        if (@($liste | Where-Object { $_.id -ceq $n }).Count -ne 1) { throw "Aufgabe $n unbekannt" }
    }
    if (@($namen | Select-Object -Unique).Count -ne $namen.Count) { throw 'Aufgabe doppelt genannt' }
    $liste = @($namen | ForEach-Object { $n = $_; $liste | Where-Object { $_.id -ceq $n } })
}
if ($RustPaket -ne '') {
    if ($RustPaket -cnotmatch '^[0-9a-f]{64}$') { throw 'RustPaket: SHA-256 mit 64 Zeichen 0-9, a-f' }
    foreach ($a in $liste) {
        if ($null -eq $a.rust) { continue }
        $a.arbeitsplan = $a.rust.arbeitsplan
        $a.vorlage = 'rust'
        $a.halt_nach_planschritt = $a.rust.halt_nach_planschritt
    }
}
if ($Broker -eq '' -and @($liste | Where-Object { $null -ne $_.vorlage }).Count -gt 0) {
    throw 'Aufgaben mit Pruefplan brauchen den Broker'
}

$ordner = Join-Path $Ziel $Block
if (Test-Path -LiteralPath $ordner) { throw "Block $Block gibt es schon: $ordner" }
if ($Broker -ne '') {
    $lage = Broker-Lage
    if ($lage -cne 'bereit') { throw "Broker nicht bereit (Lage $lage)" }
}

# ---------------------------------------------------------------------------------------------
# 2. Vorbereiten

$laeufe = Join-Path $ordner 'laeufe'
$kopien = Join-Path $ordner 'kopien'
foreach ($d in @($ordner, $laeufe, $kopien)) { [void](New-Item -ItemType Directory -Path $d) }
$profil = Join-Path $ordner 'profile.toml'
if ($TestProfil -ne '') { Copy-Item -LiteralPath $TestProfil -Destination $profil }
else { Copy-Item -LiteralPath (Join-Path $paket 'profile.toml') -Destination $profil }
[void](Goose @('profil', 'pruefen', '--profile', $profil))

function Einsetzen([string]$Quelle, [string]$Datei, [string]$Marke, [string]$Wert) {
    $t = [IO.File]::ReadAllText((Join-Path $paket $Quelle), $Utf8)
    if (-not $t.Contains($Marke)) { throw "$Quelle ohne $Marke" }
    Schreiben $Datei $t.Replace($Marke, $Wert)
}

$freigaben = New-Object Collections.ArrayList
$plaene = @()
foreach ($a in $liste) {
    $name = "$($a.id)-$Wiederholung"
    Write-Host "Vorbereiten: $name"
    $task = "$Block-$name"
    $lauf = Join-Path $laeufe $name
    $kopie = Join-Path $kopien $name
    [void](New-Item -ItemType Directory -Path $lauf)
    [void](New-Item -ItemType Directory -Path $kopie)
    $zip = Join-Path $paket "kopien/$($a.id).zip"
    $z = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        $laengste = ($z.Entries | ForEach-Object { $_.FullName.Length } | Measure-Object -Maximum).Maximum
    }
    finally { $z.Dispose() }
    if ($kopie.Length + 1 + $laengste -gt 240) { throw "Zielordner zu lang fuer ${name}: $Ziel" }
    [IO.Compression.ZipFile]::ExtractToDirectory($zip, $kopie)
    $auftrag = Join-Path $lauf 'auftrag.txt'
    Copy-Item -LiteralPath (Join-Path $paket "auftraege/$($a.id).txt") -Destination $auftrag
    Einsetzen 'regeln.toml' (Join-Path $lauf 'regeln.toml') '@ARBEITSORDNER@' $kopie
    $e = Goose @('aufgabe', 'anlegen', '--db', $EventStore, '--task', $task, '--titel',
        "Aufgabe $($a.id), Wiederholung $Wiederholung", '--auftrag-datei', $auftrag, '--von', $Von)
    if ($null -eq $a.vorlage) {
        [void]$freigaben.Add([ordered]@{ Lauf = $name; Task = $task; Art = 'ohne-pruefplan'
                Hash = $e.auftrag.sha256; Bis = '' })
    }
    else {
        $plan = Join-Path $lauf 'arbeitsplan.json'
        Einsetzen "arbeitsplaene/$($a.arbeitsplan).json" $plan '@TASK@' $task
        $e = Goose @('arbeitsplan', 'vorlegen', '--db', $EventStore, '--task', $task, '--datei', $plan,
            '--profile', $profil, '--von', $Von)
        [void]$freigaben.Add([ordered]@{ Lauf = $name; Task = $task; Art = 'arbeitsplan'
                Hash = $e.sha256; Bis = '' })
        $vorlage = Join-Path $lauf 'vorlage.json'
        Einsetzen "vorlagen/$($a.vorlage).json" $vorlage '@ARBEITSORDNER@' $kopie.Replace('\', '\\')
        if ($a.vorlage -ceq 'rust') {
            Schreiben $vorlage ([IO.File]::ReadAllText($vorlage, $Utf8)).Replace('@RUST_PAKET@', $RustPaket)
        }
        $e = Goose (@('plan', 'vorlegen', '--db', $EventStore, '--task', $task, '--vorlage', $vorlage) +
            $BrokerArgumente)
        [void]$freigaben.Add([ordered]@{ Lauf = $name; Task = $task; Art = 'pruefplan'
                Hash = $e.sha256; Bis = " (hoechstens $($e.max_laeufe) Prueflaeufe)" })
    }
    $plaene += [ordered]@{ Aufgabe = $a; Name = $name; Task = $task; Lauf = $lauf; Kopie = $kopie }
}

# ---------------------------------------------------------------------------------------------
# 3. Freigabeliste und Bestaetigung

$zeilen = @(
    "Freigabeliste, Block $Block, Konfiguration $Konfiguration, Wiederholung $Wiederholung"
    "Freigebender Mensch: $Von"
    "Messpaket: sha256 $(Hash-Datei $manifest)"
    "Profil: sha256 $(Hash-Datei $profil)"
)
foreach ($p in $programme.Keys) { $zeilen += "${p}: sha256 $(Hash-Datei $programme[$p])" }
if ($RustPaket -ne '') { $zeilen += "Rust-Paket: sha256 $RustPaket" }
if ($Spur -cne 'aus') { $zeilen += "Diagnose-Spur: $Spur" }
$zeilen += ''
foreach ($f in $freigaben) {
    $zeilen += '{0,-6} {1,-15} {2}{3}' -f $f.Lauf, $f.Art, $f.Hash, $f.Bis
}
$zeilen += ''
$zeilen += 'ohne-pruefplan: Das Modell arbeitet am Auftrag mit diesem Hash, ohne Prueflaeufe des Proxy.'
$zeilen += 'Nach dem Lauf beendet dieser Block die Aufgabe als ungeprueft (NOT_VERIFIED).'
$text = ($zeilen -join "`n") + "`n"
$listenHash = Hash-Bytes $Utf8.GetBytes($text)
Schreiben (Join-Path $ordner 'freigabeliste.txt') $text
Write-Host ''
Write-Host $text
Write-Host "Texte zum Nachlesen: $laeufe"
Write-Host "SHA-256 dieser Liste: $listenHash"
$ok = $false
for ($i = 0; $i -lt 3 -and -not $ok; $i++) {
    Write-Host 'Zum Freigeben die ersten 16 Zeichen dieses SHA-256 eingeben:'
    $eingabe = [Console]::In.ReadLine()
    if ($null -eq $eingabe) { break }
    $ok = $eingabe.Trim() -ceq $listenHash.Substring(0, 16)
}
if (-not $ok) { throw 'Nicht bestaetigt: keine Freigabe eingetragen, kein Lauf gestartet' }

# ---------------------------------------------------------------------------------------------
# 4. Freigaben eintragen (die Hashes aus der gezeigten Liste, aus dem Speicher)

foreach ($f in $freigaben) {
    $rest = @('freigeben', '--db', $EventStore, '--task', $f.Task, '--sha256', $f.Hash, '--von', $Von)
    switch ($f.Art) {
        'arbeitsplan' { $befehl = @('arbeitsplan') + $rest }
        'pruefplan' { $befehl = @('plan') + $rest }
        'ohne-pruefplan' { $befehl = @('aufgabe') + $rest + @('--ohne-pruefplan') }
    }
    try { [void](Goose $befehl) }
    catch { throw "Freigabe $($f.Lauf) $($f.Art) abgelehnt, kein Lauf gestartet: $($_.Exception.Message)" }
}
Write-Host "$($freigaben.Count) Freigaben eingetragen."
Schreiben (Join-Path $ordner 'block.json') (Als-Json ([ordered]@{
            format = 1; block = $Block; konfiguration = $Konfiguration; wiederholung = $Wiederholung
            von = $Von; aufgabenpaket_sha256 = $daten.aufgabenpaket_sha256
            messpaket_sha256 = (Hash-Datei $manifest); rust_paket = $RustPaket; freigabeliste_sha256 = $listenHash
            laeufe = @($plaene | ForEach-Object { $_.Name })
        }))

# ---------------------------------------------------------------------------------------------
# 5. Laeufe

# Ein Aufruf von zug oder schritt mit den Restgrenzen des Laufs; $null, wenn eine Grenze erreicht ist
function Zug($L, [string[]]$Befehl, [string]$Halt) {
    $a = $L.Aufgabe
    $frist = [int][Math]::Floor($L.WanduhrS - $L.Uhr.Elapsed.TotalSeconds)
    if ($frist -lt 1) { $L.ZeitUm = $true; return $null }
    $vorher = (Kennzahlen $L.Task).modellaufrufe.gesamt
    $rest = $a.max_turns - $vorher
    if ($rest -lt 1) { $L.Grund = "Zuggrenze $($a.max_turns) erreicht"; return $null }
    $n = $L.Aufrufe.Count + 1
    $mitschrift = Join-Path $L.Lauf "mitschrift-$n.jsonl"
    $argumente = $Befehl + @('--db', $EventStore, '--task', $L.Task, '--arbeitsordner', $L.Kopie,
        '--regeln', (Join-Path $L.Lauf 'regeln.toml'), '--profile', $profil, '--max-schritte', "$rest",
        '--frist-s', "$frist", '--mitschrift', $mitschrift)
    if ($null -ne $a.vorlage) { $argumente += $ZugBroker }
    if ($Spur -cne 'aus') { $argumente += @('--spur', (Join-Path $L.Lauf 'spur')) }
    if ($Spur -ceq 'inhalte') { $argumente += @('--spur-inhalte', 'ja') }
    $pruefen = $null
    $merker = @{ Zuletzt = -1 }
    if ($Halt -eq 'modellaufruf') {
        # zweimal derselbe Stand ohne Prueflauf, damit das Ende nicht in seinen Beginn faellt
        $pruefen = {
            $r = Starten $ProxyGoose @('kennzahlen', '--db', $EventStore, '--task', $L.Task)
            if ($r.Code -ne 0) { return $false }
            $k = ConvertFrom-Json $r.Aus
            $jetzt = $k.modellaufrufe.gesamt
            if ($jetzt -le $vorher -or $k.prueflaeufe.offen -ne 0) { $merker.Zuletzt = -1; return $false }
            if ($merker.Zuletzt -eq $jetzt) { return $true }
            $merker.Zuletzt = $jetzt
            return $false
        }
    }
    elseif ($Halt -eq 'meldung') {
        $muster = "(?m)^schritte=(.* )?$($a.abbruch_nach_schritt)( |\r?`$)"
        $pruefen = {
            $r = Starten $Proxy @('bench', 'ausgabe', '--datei', $mitschrift)
            return ($r.Code -eq 0 -and $r.Aus -match $muster)
        }
    }
    $r = Starten $ProxyGoose $argumente $pruefen ($frist + $NachfristS)
    Schreiben (Join-Path $L.Lauf "aufruf-$n.json") $r.Aus
    Schreiben (Join-Path $L.Lauf "aufruf-$n.err") $r.Err
    [void]$L.Aufrufe.Add([ordered]@{ n = $n; befehl = $Befehl[0]; exit = $r.Code; dauer_s = $r.DauerS
            beendet = $r.Beendet; max_schritte = $rest; frist_s = $frist })
    if ($r.Beendet -eq 'nachfrist') { $L.ZeitUm = $true }
    # Nach jedem harten Ende oder Fehler: Ist beim Broker ein Auftrag offen?
    if (($r.Beendet -ne '' -or $r.Code -ne 0) -and $null -ne $a.vorlage) {
        $lage = Broker-Lage
        if ($lage -cne 'bereit') {
            $L.Mensch = "Broker nicht bereit (Lage $lage): proxy-goose broker recover"
            return $null
        }
    }
    if ($r.Beendet -eq 'abbruchstelle') { $L.Unterbrochen = $true; return 'unterbrochen' }
    if ($r.Beendet -ne '') { return $null }
    if ($r.Code -ne 0) { $L.Grund = "Fehler: $($r.Err.Trim())"; return $null }
    return ConvertFrom-Json $r.Aus
}

function Feld($Objekt, [string]$Name) {
    if ($null -eq $Objekt -or -not ($Objekt.PSObject.Properties.Name -contains $Name)) { return $null }
    return $Objekt.$Name
}

# Aufgabe mit Arbeitsplan: ein Aufruf von schritt je Planschritt, zuletzt der Abschluss
function Lauf-Mit-Plan($L) {
    $halt = $false
    for ($i = 0; $i -lt 20; $i++) {
        $art = ''
        if ($halt -and $null -eq $L.Unterbrochen) { $art = 'modellaufruf' }
        $e = Zug $L @('schritt', '--projekt', $L.Aufgabe.projekt) $art
        if ($null -eq $e) { return }
        if ($e -is [string]) { continue }
        if ($art -ne '') { $L.Unterbrochen = $false }
        if ($e.abgeschlossen) { $L.Abgeschlossen = $true; return }
        $s = Feld $e 'schritt'
        if ((Feld $s 'frist_abgelaufen') -eq $true) { $L.ZeitUm = $true; return }
        if ((Feld $s 'abgeschlossen') -ne $true) {
            $L.Grund = "Planschritt $(Feld $s 'id') nicht abgeschlossen"
            return
        }
        if ($s.id -ceq $L.Aufgabe.halt_nach_planschritt) { $halt = $true }
    }
    $L.Grund = 'zu viele Aufrufe'
}

# Aufgabe ohne Pruefplan: ein Zug, danach endet sie als ungeprueft
function Lauf-Ohne-Plan($L) {
    $s = Goose @('starten', '--db', $EventStore, '--task', $L.Task, '--rolle', 'coder', '--arbeitsordner',
        $L.Kopie, '--projekt', $L.Aufgabe.projekt)
    $befehl = @('zug', '--session', $s.session_id)
    $art = ''
    if ($null -ne $L.Aufgabe.abbruch_nach_schritt) { $art = 'meldung' }
    $e = Zug $L $befehl $art
    if ($e -is [string]) { $e = Zug $L ($befehl + @('--auftrag', $Fortsetzen)) '' }
    elseif ($art -ne '') { $L.Unterbrochen = $false }
    if ((Feld $e 'frist_abgelaufen') -eq $true) { $L.ZeitUm = $true }
    elseif ($null -ne $e) { $L.Abgeschlossen = $true }
    # Der Proxy kann die Aufgabe im Zug schon selbst als ungeprueft beendet haben (D04 in Block 3 von
    # K2); dann gibt es hier nichts mehr zu beenden
    if ((Kennzahlen $L.Task).zustand -ceq 'NOT_VERIFIED') { return }
    [void](Goose @('aufgabe', 'beenden', '--db', $EventStore, '--task', $L.Task, '--von', $Von, '--grund',
            'Messlauf beendet, Auswertung in der Cloud'))
}

$bericht = @()
$mensch = $null
$messung = $null
$messfehler = ''
if ($Ressourcen -ne '') {
    try { $messung = Messung-Starten (Join-Path $ordner 'ressourcen.jsonl') }
    catch { $messfehler = $_.Exception.Message }
}
foreach ($p in $plaene) {
    if ($null -ne $mensch) { break }
    # Ohne den erwarteten Modellserver zaehlt kein Lauf; der Seed ist wie bei K1 die Wiederholung
    try {
        $server = (Goose @('profil', 'pruefen', '--profile', $profil, '--profil', $ProfilName)).laufende_server
        foreach ($s in $server) {
            if ($s.seed -ne $Wiederholung) { throw "Seed '$($s.seed)' statt $Wiederholung" }
        }
    }
    catch { $mensch = "Modellserver nicht bereit vor $($p.Name): $($_.Exception.Message)"; break }
    $a = $p.Aufgabe
    $L = New-Object PSObject -Property @{
        Aufgabe = $a; Task = $p.Task; Lauf = $p.Lauf; Kopie = $p.Kopie; WanduhrS = $a.wanduhr_s
        Uhr = [Diagnostics.Stopwatch]::StartNew(); Aufrufe = (New-Object Collections.ArrayList)
        ZeitUm = $false; Unterbrochen = $null; Abgeschlossen = $false; Grund = ''; Mensch = $null
    }
    if ($TestWanduhr -gt 0) { $L.WanduhrS = $TestWanduhr }
    $beginn = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
    Write-Host "Lauf $($p.Name) beginnt."
    try {
        if ($null -ne $a.vorlage) { Lauf-Mit-Plan $L } else { Lauf-Ohne-Plan $L }
    }
    catch { $L.Grund = "Fehler: $($_.Exception.Message)" }
    $L.Uhr.Stop()
    $sekunden = [Math]::Round($L.Uhr.Elapsed.TotalSeconds, 1)
    try { Schreiben (Join-Path $p.Lauf 'kennzahlen.json') (Als-Json (Kennzahlen $p.Task)) }
    catch { $L.Mensch = "Kennzahlen von $($p.Name): $($_.Exception.Message)" }
    Schreiben (Join-Path $p.Lauf 'lauf.json') (Als-Json ([ordered]@{
                format = 1; aufgabe = $a.id; wiederholung = $Wiederholung; konfiguration = $Konfiguration
                block = $Block; task_id = $p.Task; beginn = $beginn; wanduhr_s = $sekunden
                wanduhr_grenze_s = $L.WanduhrS; zeit_um = $L.ZeitUm; abgeschlossen = $L.Abgeschlossen
                unterbrochen = $L.Unterbrochen; grund = $L.Grund; mensch = $L.Mensch
                aufrufe = @($L.Aufrufe)
            }))
    $stand = 'zu Ende'
    if ($L.ZeitUm) { $stand = 'Zeitgrenze' } elseif ($L.Grund -ne '') { $stand = $L.Grund }
    $bericht += "$($p.Name): $stand, $sekunden s"
    Write-Host $bericht[-1]
    $mensch = $L.Mensch
}

# ---------------------------------------------------------------------------------------------
# 6. Ergebnisse

if ($null -ne $messung) {
    try { $messfehler = Messung-Beenden $messung } catch { $messfehler = $_.Exception.Message }
}
if ($messfehler -ne '') {
    $bericht += "Ressourcen: nicht vollstaendig gemessen ($messfehler)"
    Write-Host $bericht[-1]
}
[void](Goose @('pruefen', '--db', $EventStore))
foreach ($endung in @('', '-wal')) {
    if (Test-Path -LiteralPath "$EventStore$endung") {
        Copy-Item -LiteralPath "$EventStore$endung" -Destination (Join-Path $ordner "events.db$endung")
    }
}
Schreiben (Join-Path $ordner 'bericht.txt') (($bericht -join "`n") + "`n")
$zip = Join-Path $Ziel "$Block-ergebnis.zip"
$strom = [IO.File]::Open($zip, [IO.FileMode]::CreateNew)
$archiv = New-Object IO.Compression.ZipArchive($strom, [IO.Compression.ZipArchiveMode]::Create)
try {
    foreach ($f in Get-ChildItem -LiteralPath $ordner -Recurse -File -Force) {
        $eintrag = $f.FullName.Substring($ordner.Length + 1).Replace('\', '/')
        [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archiv, $f.FullName, $eintrag)
    }
}
finally { $archiv.Dispose(); $strom.Dispose() }
Write-Host ''
Write-Host "Ergebnis: $zip"
Write-Host "SHA-256:  $(Hash-Datei $zip)"
if ($null -ne $mensch) {
    $offen = @($plaene | Where-Object { -not (Test-Path (Join-Path $_.Lauf 'lauf.json')) } |
            ForEach-Object { $_.Aufgabe.id })
    throw "Block angehalten: $mensch. Noch nicht gelaufen: $($offen -join ',')"
}
Write-Host "Block $Block vollstaendig: $($plaene.Count) Laeufe."
exit 0
