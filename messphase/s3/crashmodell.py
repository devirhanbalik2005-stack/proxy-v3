"""S-3 Machbarkeit: Pruefmodell der Schreib- und Absturzreihenfolge fuer den Journal-Anker.

KEINE Implementierung und kein Test des echten Brokers. Das Modell zaehlt alle Absturzpunkte einer
Folge von Journal-Zeilen auf und prueft die Regeln des vorgeschlagenen Ablaufs S3-1 gegen die
Anforderungen. Es zeigt ausserdem, dass zwei falsche Reihenfolgen die Anforderungen verletzen.

Modellannahmen (aus der Analyse; im Modell nicht beweisbar, im echten System zu messen):
  A1  Nach erfolgreichem FlushFileBuffers ist eine Journal-Zeile dauerhaft.
  A2  Ein Commit des Event Store (WAL, synchronous=FULL) ist nach Rueckkehr dauerhaft und atomar.
  A3  Eine nicht geflushte Zeile kann nach einem Absturz fehlen, teilweise oder ganz vorhanden sein.

Ablauf S3-1: beim ersten hello verankert das Harness die Zeile "oeffnen" (Genesis-Anker), bevor ein
Auftrag moeglich ist. Danach je Zeile k:  H0 Absicht im Event Store (nur fuer start)  ->  B1 schreiben  ->  B2 flush
                          ->  B3 Antwort (n,hash)  ->  H4 Commit Anker (n,hash)
Pruefregel beim Neustart (Harness und Broker):
  - Journal fehlt und Anker vorhanden                -> INTEGRITAET (nie neu anlegen)
  - Anker fehlt, Journal enthaelt mehr als "oeffnen"  -> INTEGRITAET (Event Store verloren oder fremd)
  - Anker fehlt, Journal nur "oeffnen"-Zeilen        -> Ersteinrichtung, Genesis-Anker setzen
  - letzte Zeile unvollstaendig                      -> REPARATUR_NOETIG (manuell, wie heute)
  - n_journal < n_anker oder hash(Zeile n_anker) != h -> INTEGRITAET
  - offener start im Journal                         -> RECOVERY
  - Absicht im Event Store ohne bestaetigtes Ende    -> RECOVERY (auch wenn das Journal nichts zeigt)
  - sonst                                            -> BEREIT
"""
import hashlib
import itertools
import sys

FOLGE = [("oeffnen", "-"), ("start", "j1"), ("ende", "j1"), ("release", "j1"), ("start", "j2"), ("ende", "j2"), ("release", "j2")]


def h(text):
    return hashlib.sha256(text.encode()).hexdigest()


def zeilen_bauen():
    zeilen, vor = [], "0" * 64
    for n, (art, job) in enumerate(FOLGE, start=1):
        t = f'{{"n":{n},"vor":"{vor}","art":"{art}","job":"{job}"}}'
        zeilen.append(t)
        vor = h(t)
    return zeilen


ZEILEN = zeilen_bauen()


class Zustand:
    def __init__(self):
        self.dauerhaft = []          # geflushte Zeilen
        self.fluechtig = None        # geschriebene, nicht geflushte Zeile
        self.anker = None            # (n, hash) im Event Store
        self.absichten = {}          # job -> "offen" | "erledigt" (Event Store)
        self.journal_existiert = True


def pruefen(dateiinhalt, journal_existiert, anker, absichten):
    """Ergebnis der Pruefregel beim Neustart."""
    if not journal_existiert:
        return "INTEGRITAET" if anker is not None else "BEREIT_NEU"
    if dateiinhalt and not dateiinhalt.endswith("\n"):
        return "REPARATUR_NOETIG"
    zeilen = [z for z in dateiinhalt.split("\n") if z]
    vor = "0" * 64
    for i, z in enumerate(zeilen, start=1):   # Kette (der Broker prueft heute schon so)
        if f'"n":{i},' not in z or f'"vor":"{vor}"' not in z:
            return "KETTE_KAPUTT"
        vor = h(z)
    if anker is None and any('"art":"oeffnen"' not in z for z in zeilen):
        return "INTEGRITAET"   # Anker fehlt, aber es lief schon ein Auftrag
    # Anker fehlt und das Journal enthaelt nur "oeffnen"-Zeilen: es lief nie ein Auftrag -> Ersteinrichtung
    if anker is not None:
        n_a, h_a = anker
        if len(zeilen) < n_a or h(zeilen[n_a - 1]) != h_a:
            return "INTEGRITAET"
    offen = set()
    for z in zeilen:
        job = z.split('"job":"')[1].split('"')[0]
        if '"art":"start"' in z:
            offen.add(job)
        if '"art":"release"' in z:
            offen.discard(job)
    if offen:
        return "RECOVERY"
    if any(v == "offen" for v in absichten.values()):
        return "RECOVERY"
    return "BEREIT"


def lauf(variante, k_absturz, punkt, fluechtig_ausgang):
    """Fuehrt die Folge bis Zeile k_absturz aus und stuerzt an `punkt` ab.
    variante: S3-1 (richtig), FALSCH_ANKER_VOR_FLUSH, S3-2_LESEN_OHNE_FLUSH."""
    z = Zustand()
    for k, (art, job) in enumerate(FOLGE[: k_absturz + 1]):
        letzte = k == k_absturz
        zeile = ZEILEN[k]
        n = k + 1
        if art == "start":
            z.absichten[job] = "offen"                     # H0
        if letzte and punkt == "vor_B1":
            break
        z.fluechtig = zeile                                # B1
        if variante == "FALSCH_ANKER_VOR_FLUSH" and art != "oeffnen":
            z.anker = (n, h(zeile))                        # falsche Reihenfolge
        if variante == "S3-2_LESEN_OHNE_FLUSH" and art == "ende":
            z.anker = (n, h(zeile))                        # Harness liest die Datei, Zeile noch nicht geflusht
        if letzte and punkt == "nach_B1":
            break
        z.dauerhaft.append(zeile)                          # B2
        z.fluechtig = None
        if letzte and punkt == "nach_B2":
            break
        if letzte and punkt == "nach_B3":
            break
        if variante == "S3-1" or art == "oeffnen":
            z.anker = (n, h(zeile))                        # H4 (Genesis-Anker in allen Varianten)
        if art == "release":
            z.absichten[job] = "erledigt"
        if letzte and punkt == "nach_H4":
            break
    # Absturz: fluechtige Zeile fehlt, ist halb oder ganz da (A3)
    inhalt = "".join(x + "\n" for x in z.dauerhaft)
    if z.fluechtig is not None:
        if fluechtig_ausgang == "halb":
            inhalt += z.fluechtig[: len(z.fluechtig) // 2]
        elif fluechtig_ausgang == "ganz":
            inhalt += z.fluechtig + "\n"
    return pruefen(inhalt, True, z.anker, z.absichten), z, inhalt


def manipulationen(z, inhalt):
    """Manipulationen nach einem gueltigen Zustand. Rueckgabe: Liste (name, ergebnis, erwartet)."""
    zeilen = [x for x in inhalt.split("\n") if x]
    erg = []
    for k in range(1, len(zeilen) + 1):
        rest = "".join(x + "\n" for x in zeilen[:-k])
        e = pruefen(rest, True, z.anker, z.absichten)
        unter_anker = z.anker is not None and len(zeilen) - k < z.anker[0]
        erwartet = "INTEGRITAET" if unter_anker else None   # ueber dem Anker: siehe Absicht
        erg.append((f"letzte {k} Zeile(n) entfernt", e, erwartet))
    erg.append(("Journal geloescht", pruefen("", False, z.anker, z.absichten),
                "INTEGRITAET" if z.anker else "BEREIT_NEU"))
    for i in range(len(zeilen)):
        kaputt = zeilen[:]
        kaputt[i] = kaputt[i].replace('"art":"', '"art":"x')
        e = pruefen("".join(x + "\n" for x in kaputt), True, z.anker, z.absichten)
        # Zeilen mit Nachfolger bricht die Kette; die angeankerte Zeile erkennt der Anker; Zeilen ueber dem
        # Anker ohne Nachfolger sind ungeschuetzt (dort muss die Absicht im Event Store greifen, R4b).
        if i < len(zeilen) - 1:
            erwartet = "KETTE_KAPUTT"
        elif z.anker is not None and i + 1 <= z.anker[0]:
            erwartet = "INTEGRITAET"
        else:
            erwartet = None
        erg.append((f"Zeile {i + 1} veraendert", e, erwartet))
    nur_oeffnen = all('"art":"oeffnen"' in x for x in zeilen)
    erg.append(("Anker fehlt (Event Store neu)", pruefen(inhalt, True, None, {}),
                "BEREIT" if nur_oeffnen else "INTEGRITAET"))
    return erg


def main():
    punkte = ["vor_B1", "nach_B1", "nach_B2", "nach_B3", "nach_H4"]
    verletzungen = {"S3-1": [], "FALSCH_ANKER_VOR_FLUSH": [], "S3-2_LESEN_OHNE_FLUSH": []}
    faelle = 0
    for variante in verletzungen:
        for k, punkt, aus in itertools.product(range(len(FOLGE)), punkte, ["fehlt", "halb", "ganz"]):
            if aus != "fehlt" and punkt != "nach_B1":
                continue
            ergebnis, z, inhalt = lauf(variante, k, punkt, aus)
            faelle += 1
            art, job = FOLGE[k]
            # Anforderungen:
            # R1 ein Absturz allein fuehrt nie zu INTEGRITAET (kein Fehlalarm)
            if ergebnis == "INTEGRITAET":
                verletzungen[variante].append((k, punkt, aus, "R1 Fehlalarm INTEGRITAET nach blossem Absturz"))
            # R2 der Anker zeigt nie ueber den dauerhaften Stand hinaus
            if z.anker is not None and z.anker[0] > len(z.dauerhaft):
                verletzungen[variante].append((k, punkt, aus, "R2 Anker vor dauerhafter Zeile"))
            # R3 ein angeforderter, nicht freigegebener Auftrag fuehrt nie zu BEREIT
            if any(v == "offen" for v in z.absichten.values()) and ergebnis == "BEREIT":
                verletzungen[variante].append((k, punkt, aus, "R3 offener Auftrag nicht erkannt"))
            # R4 Manipulationen unter dem Anker werden erkannt, ein offener Auftrag nie als BEREIT
            if variante == "S3-1" and ergebnis in ("BEREIT", "RECOVERY"):
                for name, e, erwartet in manipulationen(z, inhalt):
                    if erwartet is not None and e != erwartet:
                        verletzungen[variante].append((k, punkt, aus, f"R4 {name}: {e} statt {erwartet}"))
                    # Ein Prozess entsteht erst nach dem Flush der start-Zeile (heute schon so, OpStart).
                    gelaufen = {x.split('"job":"')[1].split('"')[0] for x in z.dauerhaft if '"art":"start"' in x}
                    freigegeben = {x.split('"job":"')[1].split('"')[0] for x in z.dauerhaft if '"art":"release"' in x}
                    if e == "BEREIT" and gelaufen - freigegeben:
                        verletzungen[variante].append((k, punkt, aus, f"R4 {name}: gelaufener Auftrag verborgen"))
    print(f"Faelle je Variante: {faelle // 3}")
    for v, liste in verletzungen.items():
        print(f"{v}: {len(liste)} Verletzungen")
        for x in liste[:6]:
            print("   ", x)
    ok = (not verletzungen["S3-1"] and verletzungen["FALSCH_ANKER_VOR_FLUSH"]
          and verletzungen["S3-2_LESEN_OHNE_FLUSH"])
    print("ERGEBNIS:", "Modell bestaetigt S3-1 und widerlegt die beiden falschen Reihenfolgen" if ok
          else "Modell zeigt Probleme (siehe oben)")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
