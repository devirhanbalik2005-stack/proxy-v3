# B-2 T-5 (ADR-016): Jeder Beleg eines ENFORCED-Eintrags in tabellen.json muss im selben
# CI-Lauf bestanden sein. Aufruf mit der Belegart und der Ausgabe des Testschritts:
#   e2e, gcc, shell  Zeile "<ID> ok" in der Ausgabe von cargo test (--nocapture).
#   ctest     Ausgabe von "ctest -V" (der Aufrufer prueft den Exit-Code): Der CTest mit dem Fall
#             ist bestanden (K -> sb_kern_appcontainer, W- -> psb_windows_unit), und kein Beleg ist
#             als "NICHT AUSGEFUEHRT" gemeldet. Eine Meldung ohne Fall-ID (ganzer Test uebersprungen)
#             gilt fuer alle Belege.
# Bricht mit throw ab, wenn ein Beleg fehlt; nennt sonst die Zahl der geprueften Belege.
param(
    [Parameter(Mandatory)] [ValidateSet('e2e', 'gcc', 'ctest', 'shell')] [string] $Art,
    [Parameter(Mandatory)] [AllowEmptyCollection()] [AllowEmptyString()] [string[]] $Ausgabe
)
$ErrorActionPreference = 'Stop'

$datei = Join-Path $PSScriptRoot 'tabellen.json'
$tabellen = (Get-Content -Raw -Encoding utf8 $datei | ConvertFrom-Json).tabellen
$zeilen = @($Ausgabe | ForEach-Object { "$_" -split "`r?`n" })
$ctestName = @{ 'K' = 'sb_kern_appcontainer'; 'W' = 'psb_windows_unit' }

$nicht = @($zeilen | Where-Object { $_ -match 'NICHT AUSGEFUEHRT' })
$ganzUebersprungen = @($nicht | Where-Object { $_ -notmatch '(?<![\w-])(K\d+\w*|W-\d+)' })

$fehlt = @()
$geprueft = 0
foreach ($t in $tabellen) {
    foreach ($e in $t.eintraege) {
        if ($e.status -ne 'ENFORCED') { continue }
        foreach ($b in @($e.belege)) {
            $teile = $b.Split(':', 2)
            if ($teile[0] -ne $Art) { continue }
            $id = $teile[1]
            $muster = [regex]::Escape($id)
            $geprueft++
            $wo = "$($t.broker)/psb $($t.proto) $($e.nr) $($e.garantie): $b"
            if ($Art -eq 'ctest') {
                $name = $ctestName[$id.Substring(0, 1)]
                if (-not $name) { $fehlt += "${wo}: kein CTest fuer diesen Fall bekannt"; continue }
                if (-not ($zeilen | Where-Object { $_ -match "Test\s+#\d+: $name \.+\s+Passed" })) {
                    $fehlt += "${wo}: CTest $name nicht bestanden"
                }
                if ($nicht | Where-Object { $_ -match "(?<![\w-])$muster[\w-]*\s.*NICHT AUSGEFUEHRT" }) {
                    $fehlt += "${wo}: als NICHT AUSGEFUEHRT gemeldet"
                }
                if ($ganzUebersprungen.Count -gt 0) {
                    $fehlt += "${wo}: Test uebersprungen ($($ganzUebersprungen[0].Trim()))"
                }
            }
            elseif (-not ($zeilen | Where-Object { $_ -match "(?<![\w-])$muster ok" })) {
                $fehlt += "${wo}: Zeile '$id ok' fehlt"
            }
        }
    }
}

if ($geprueft -eq 0) { throw "T-5: keine Belege der Art $Art in $datei" }
if ($fehlt.Count -gt 0) {
    $fehlt | ForEach-Object { Write-Host "FEHLT $_" }
    throw "T-5: $($fehlt.Count) von $geprueft Belegen ($Art) nicht im selben Lauf bestanden"
}
Write-Host "T-5 ok: $geprueft Belege ($Art) im selben Lauf bestanden"
