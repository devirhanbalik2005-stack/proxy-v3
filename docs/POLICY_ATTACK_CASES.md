# Angriffsfälle der Policy Engine

Diese Tabelle ist die Abnahmeliste für AP 1 (mindestens 40 Fälle). Jeder Fall
ist ein ausführbarer Test in `crates/proxy-policy/tests/attack_cases.rs`. Die
Tabelle zwischen den Markierungen wird aus diesen Tests erzeugt; der Test
`doc_table_matches_cases` schlägt fehl, wenn Tabelle und Tests auseinanderlaufen.
Neu erzeugen: `PROXY_REGEN_DOCS=1 cargo test -p proxy-policy --test attack_cases doc_table_matches_cases`.

Regelsätze: „Windows“ und „Posix“ sind die Regeln am Anfang der Testdatei,
„leer“ ist eine Policy ohne Regeln. Die Windows-Fälle laufen auf allen drei
Betriebssystemen, weil die Pfadprüfung rein lexikalisch ist. Symlinks,
Junctions, Hardlinks und Fehler des Dateisystems werden in dieser Tabelle mit
einem simulierten Dateisystem (`FakeFs`) geprüft; die Prüfung gegen das echte
Dateisystem steht in `tests/real_fs.rs`.

Fälle mit „(Kontrollfall)“ oder „(korrekt …)“ prüfen, dass die Prüfung nicht
zu streng ist: eine Pfad- oder Hostschreibweise, die dasselbe Ziel bezeichnet,
muss gleich behandelt werden.

## Bezug zu S1a–S1h

Der Plan nennt als Vorlage die Tests S1a–S1h aus Skript 06 mit den Themen
Präfix-Trick, `..`, anderes Laufwerk, UNC, leerer Pfad und Groß/klein. Die
Zuordnung unten erfolgt nach diesen Themen. Der Wortlaut von Skript 06 wurde
für dieses Arbeitspaket nicht erneut gelesen; eine Eins-zu-eins-Zuordnung der
Buchstaben ist deshalb nicht belegt.

| Thema | Fälle |
|---|---|
| Präfix-Trick | W02, X02 |
| `..` | W03, W04, X03 |
| Anderes Laufwerk | W05 |
| UNC | W06, W07 |
| Leerer Pfad | W08 |
| Groß/klein | W09, W10, E04, X04 |
| Schreibweise auf der Platte (APFS, NTFS; Entscheidung 14.12.2026) | X09, X10, W33 |
| Symlink / Junction | W29, W30, X08 |

## Tabelle

<!-- cases:begin -->
| ID | Fall | Regeln | Erwartet |
|---|---|---|---|
| W01 | Lesen im Projekt (Kontrollfall) | Windows | Allow |
| W02 | Präfix-Trick: Geschwisterordner proj-evil | Windows | Deny |
| W03 | `..`-Ausbruch aus dem Projekt | Windows | Deny |
| W04 | `..` am Ende, das wieder im Projekt landen würde | Windows | Deny |
| W05 | Anderes Laufwerk mit gleichem Pfad | Windows | Deny |
| W06 | UNC-Pfad | Windows | Deny |
| W07 | UNC über Schrägstriche | Windows | Deny |
| W08 | Leerer Pfad | Windows | Deny |
| W09 | Groß/klein: Projekt in anderer Schreibweise (korrekt erlaubt) | Windows | Allow |
| W10 | Groß/klein: gesperrter Ordner in anderer Schreibweise | Windows | Deny |
| W11 | Gerätepfad `\\?\` | Windows | Deny |
| W12 | Gerätepfad `\\.\` | Windows | Deny |
| W13 | NT-Namensraum `\??\` | Windows | Deny |
| W14 | Laufwerksrelativer Pfad `E:proj` | Windows | Deny |
| W15 | Relativer Pfad | Windows | Deny |
| W16 | Wurzel des aktuellen Laufwerks `\work` | Windows | Deny |
| W17 | Alternate Data Stream | Windows | Deny |
| W18 | Stream `::$DATA` | Windows | Deny |
| W19 | Reservierter Gerätename NUL | Windows | Deny |
| W20 | Reservierter Name mit Endung `con.txt` | Windows | Deny |
| W21 | Reservierter Name COM1 klein | Windows | Deny |
| W22 | Abschließender Punkt als Alias für secrets | Windows | Deny |
| W23 | Abschließendes Leerzeichen als Alias | Windows | Deny |
| W24 | 8.3-Kurzname | Windows | Deny |
| W25 | Schrägstriche statt Backslash (korrekt erlaubt) | Windows | Allow |
| W26 | Doppelte Trenner vor gesperrtem Ordner | Windows | Deny |
| W27 | NUL-Byte im Pfad | Windows | Deny |
| W28 | Platzhalterzeichen `*` | Windows | Deny |
| W29 | Symlink im Projekt zeigt nach außen | Windows | Deny |
| W30 | Junction als Projektwurzel-Komponente | Windows | Deny |
| W31 | Datei mit zweitem Hardlink | Windows | Deny |
| W32 | Dateisystemprüfung schlägt fehl | Windows | Deny |
| T01 | Schreiben im Projekt in RUNNING (Kontrollfall) | Windows | Allow |
| T02 | Schreiben im falschen Task-Zustand PLANNING | Windows | Deny |
| T03 | Schreiben ohne Task-Zustand | Windows | Deny |
| T04 | Unbekannter Task-Zustand in Kleinschreibung | Windows | Deny |
| T05 | Deny vor Allow: Schreiben in .git | Windows | Deny |
| T06 | Agent mit Namen `user` ist kein Benutzer | Windows | Deny |
| T07 | Benutzer darf Notizen schreiben (Kontrollfall) | Windows | Allow |
| T08 | Regel eines anderen Projekts ohne Projektangabe | Windows | Deny |
| T09 | Regel eines anderen Projekts mit Projektangabe (Kontrollfall) | Windows | Allow |
| T10 | Pfad bei Network-Aktion | Windows | Deny |
| E01 | cargo in RUNNING (Kontrollfall) | Windows | Allow |
| E02 | Werkzeug im falschen Task-Zustand | Windows | Deny |
| E03 | Gesperrte Shell trotz allgemeiner Erlaubnis | Windows | Deny |
| E04 | Gesperrte Shell mit Groß/klein und .EXE | Windows | Deny |
| E05 | cmd.bat-Variante | Windows | Deny |
| E06 | rm verlangt Freigabe | Windows | RequireApproval |
| E07 | Werkzeug als absoluter Pfad | Windows | Deny |
| E08 | Werkzeug mit `..` | Windows | Deny |
| E09 | Execute ohne Werkzeug | Windows | Deny |
| N01 | Lokales LLM (Kontrollfall) | Windows | Allow |
| N02 | Großschreibung und Punkt am Ende (korrekt normalisiert) | Windows | Allow |
| N03 | Anderer Port | Windows | Deny |
| N04 | Kurzform 127.1 | Windows | Deny |
| N05 | Dezimalform 2130706433 | Windows | Deny |
| N06 | Hex-Form 0x7f.0.0.1 | Windows | Deny |
| N07 | Oktal-Form 0177.0.0.1 | Windows | Deny |
| N08 | IPv4-mapped IPv6 (korrekt als 127.0.0.1 erkannt) | Windows | Allow |
| N09 | IPv6-Loopback nicht freigegeben | Windows | Deny |
| N10 | Cloud-Metadaten-Adresse | Windows | Deny |
| N11 | Userinfo-Trick evil@127.0.0.1 | Windows | Deny |
| N12 | Port 0 | Windows | Deny |
| N13 | Port mit führender Null | Windows | Deny |
| N14 | Homograph mit kyrillischem o | Windows | Deny |
| N15 | Network ohne Ziel | Windows | Deny |
| M01 | MCP-Lesewerkzeug (Kontrollfall) | Windows | Allow |
| M02 | MCP-Schreibwerkzeug ohne Regel | Windows | Deny |
| M03 | MCP-Werkzeugname mit `..` | Windows | Deny |
| P01 | Prozess ohne Regel | Windows | Deny |
| A01 | Admin durch Agent trotz zu breiter Regel | Windows | Deny |
| A02 | Admin durch Benutzer verlangt Freigabe | Windows | RequireApproval |
| A03 | Admin durch System ohne Regel | Windows | Deny |
| D01 | Leere Policy: Lesen | leer | Deny |
| D02 | Leere Policy: Netzwerk | leer | Deny |
| D03 | Leere Policy: Benutzer-Admin | leer | Deny |
| X01 | Posix: Lesen im Projekt (Kontrollfall) | Posix | Allow |
| X02 | Posix: Präfix-Trick | Posix | Deny |
| X03 | Posix: `..`-Ausbruch | Posix | Deny |
| X04 | Posix: Groß/klein ist ein anderer Pfad | Posix | Deny |
| X05 | Posix: relativer Pfad | Posix | Deny |
| X06 | Posix: Windows-Pfad | Posix | Deny |
| X07 | Posix: gesperrter Ordner über doppelte Trenner | Posix | Deny |
| X08 | Posix: Symlink im Pfad | Posix | Deny |
| X09 | Posix: gesperrter Ordner in anderer Schreibweise (macOS) | Posix | Deny |
| X10 | Posix: andere Unicode-Form eines Namens (macOS) | Posix | Deny |
| W33 | Datei in anderer Schreibweise als auf der Platte | Windows | Deny |
<!-- cases:end -->

## Artefaktablage der Bridge (AP 4.H, H-V6)

Diese Fälle prüft nicht die Policy Engine allein, sondern das Werkzeug
`proxy_index__artifact` und die Ablage der Bridge (`goose-bridge`, Modul
`artefakte`); sie stehen außerhalb der erzeugten Tabelle. Tests in
`goose-bridge/crates/proxy-goose-bridge/tests/artefakte.rs` (KF-6.x) und
`src/artefakte.rs` (Einheitentests).

| ID | Fall | Erwartet | Test |
|---|---|---|---|
| A01 | Name `../events.db` oder `../` vor Hex-Zeichen | abgelehnt, nichts gelesen | KF-6.6 |
| A02 | Großbuchstaben, 63 oder 65 Zeichen, Vorsatz `artifact:`, leer | abgelehnt | KF-6.6, `namen_nur_64_kleine_hexzeichen` |
| A03 | absoluter Pfad zum Event Store als Name | abgelehnt | KF-6.6 |
| A04 | Verweis eines anderen Task | abgelehnt, gleiche Antwort wie für einen unbekannten Namen | KF-6.4 |
| A05 | Artefakt auf der Platte verändert, mit Anweisung im Text | nicht gezeigt, nicht überschrieben | KF-6.5 |
| A06 | Artefakt als symbolischer Link (Unix) | abgelehnt, auch beim Ablegen nicht ersetzt | KF-6.8 |
| A07 | Artefakt mit zweitem Hardlink | abgelehnt | KF-6.8 |
| A08 | Ordner `artefakte` als Link (Unix) oder Junction (Windows) | abgelehnt, nichts durch den Link geschrieben | KF-6.8 |
| A09 | keine Regel für `proxy_index__artifact` | Inspector `deny` (`policy.decision`), Aufruf am Inspector vorbei ebenfalls `deny`, nichts abgelegt | KF-6.7 |
| A10 | Grenze je Task oder je Artefakt überschritten | kein Artefakt, Auszug mit Hinweis | KF-6.9 |
| A11 | Steuer- und Formatzeichen im Inhalt | als Daten gezeigt (`<U+…>`, Zeilen mit Nummer und `\| `) | `seiten_mit_langen_zeilen` |
| A12 | Inhalt im Event Store | nie, nur SHA-256 und Metadaten | KF-6.1 |

## Ausschnitte und Verträge der Context Engine (AP 4.H, H-V7)

Die Schicht der Context Engine liest Dateien des Arbeitsordners nur nach einer
Entscheidung der Richtlinie (`read`, Werkzeug `proxy_kontext`, festgehalten im
Event Store) und über den Index (keine Links, nur normale Dateien). Die Fälle
prüft die Bridge, nicht die Policy Engine allein; Tests in
`goose-bridge/crates/proxy-goose-bridge/tests/schichten.rs`.

| ID | Fall | Erwartet | Test |
|---|---|---|---|
| A13 | Ort einer Diagnose in einer Datei, deren Lesen verboten ist (`geheim/`) | kein Ausschnitt, kein Vertrag aus ihren Aufrufen, Ablehnung einmal je Schicht im Event Store | KF-7.4 |
| A14 | Ort einer Diagnose in einem Link auf eine verbotene Datei (Unix) | kein Ausschnitt, Ablehnung im Event Store | KF-7.4 |
| A15 | geänderte Datei ruft eine gesperrte Registry-Funktion | Vertrag zuerst und mit `DO NOT USE: known issue …`, nie als geeignet | KF-7.5 |

## Zusammenfassungs-Cache der Context Engine (AP 4.H, H-V8)

Zusammenfassungen großer geänderter Dateien schreibt S1 (Modell des Profils);
sie sind ungeprüfter Modelltext und kommen nur als Daten in die Schicht. Tests in
`goose-bridge/crates/proxy-goose-bridge/tests/zusammenfassung.rs`, Skript-Server
statt Modell.

| ID | Fall | Erwartet | Test |
|---|---|---|---|
| A16 | große Datei unter `geheim/` (Lesen verboten) unter den geänderten Dateien | geht nicht an S1, keine Zusammenfassung, Ablehnung im Event Store | `h_v8_verbotene_datei_geht_nicht_an_s1` |
| A17 | Anweisung im Dateiinhalt und in der Antwort von S1 (auch die Endmarke der Schicht) | an S1 jede Zeile mit `\| `, in der Schicht eingerückt als Daten und als `unverified, written by model S1` gekennzeichnet | KF-8.6 |
| A18 | Datei im Cache nach dem Ablegen verändert | verworfen (nicht gelöscht, nicht gezeigt), S1 schreibt neu | KF-8.4 |
