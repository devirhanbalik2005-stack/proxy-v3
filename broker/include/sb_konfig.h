/*
 * sb_konfig.h - Konfiguration des Sandbox-Brokers (AP 3, Paket 2, M2).
 *
 * Die Konfiguration ersetzt die festen Werte des PoC (Containername, erwartete SID, Pfade, Grenzen).
 * Sie liegt lokal auf dem Zielrechner und nie im Repository. Format: UTF-8, eine Angabe je Zeile
 * "schluessel = wert", Kommentare mit '#'. Jeder Schluessel ist Pflicht und darf nur einmal vorkommen;
 * unbekannte Schluessel, ungueltige Werte und Werte ausserhalb der Bereiche werden abgelehnt. Es gibt
 * keine stillen Standardwerte.
 *
 *   version             = 1
 *   container_name      = [a-z0-9.-], 1..64 Zeichen, nicht mit '.' oder '-' beginnend/endend
 *   erwartete_sid       = S-1-15-2-<7 Dezimalgruppen>
 *   toolchain           = absoluter Pfad  X:\...
 *   arbeit_basis        = absoluter Pfad  X:\...
 *   wandzeit_ms         = 1000..3600000
 *   cpu_ms              = 1000..3600000   (nur User-Zeit, siehe SB-6)
 *   prozesse            = 1..64
 *   speicher_prozess_mb = 16..65536
 *   speicher_job_mb     = speicher_prozess_mb..262144
 *
 * Die Werte sind die OBERGRENZEN des Brokers. Ein Auftrag darf sie nur unterschreiten (sb_auftrag_pruefen).
 */
#ifndef SB_KONFIG_H
#define SB_KONFIG_H

#include "sb_kern.h"

#ifdef __cplusplus
extern "C" {
#endif

#define SB_KONFIG_VERSION        1
#define SB_KONFIG_MAX_BYTES      ((size_t)64 * 1024)
#define SB_KONFIG_MAX_ZEILE      1024              /* Zeichen je Zeile */
#define SB_SID_ZEICHEN           191
#define SB_PFAD_MAX              (MAX_PATH - 32)   /* Platz fuer Unterordner wie lauf_<Zeit> */

typedef struct {
    wchar_t container_name[SB_NAME_ZEICHEN + 1];
    wchar_t erwartete_sid[SB_SID_ZEICHEN + 1];
    wchar_t toolchain[MAX_PATH];
    wchar_t arbeit_basis[MAX_PATH];
    DWORD wandzeit_ms;
    DWORD cpu_ms;
    DWORD prozesse;
    SIZE_T speicher_prozess;    /* Bytes */
    SIZE_T speicher_job;        /* Bytes */
} sb_konfig;

/* Liest die Konfiguration aus einem UTF-8-Text. 1 = gueltig, 0 = abgelehnt; dann steht in fehler
 * eine Meldung mit Zeilennummer und *k ist vollstaendig geleert. */
int sb_konfig_aus_text(const char *text, size_t laenge, sb_konfig *k, char *fehler, size_t fehler_n);

/* Liest eine Konfigurationsdatei. Abgelehnt werden zusaetzlich: Reparse Points (Symlink, Junction),
 * harte Links (Link-Anzahl > 1), Dateien ueber SB_KONFIG_MAX_BYTES, Ordner und Geraete. */
int sb_konfig_aus_datei(const wchar_t *pfad, sb_konfig *k, char *fehler, size_t fehler_n);

/* Pfadregeln: absoluter Laufwerkspfad X:\..., keine '/', keine leeren Segmente, kein '.' oder '..',
 * kein Segment mit Punkt oder Leerzeichen am Ende, keine Geraetenamen (CON, NUL, COM1 ...), keine
 * Zeichen < 0x20 oder <>:"|?*, kein abschliessendes '\', Laenge hoechstens SB_PFAD_MAX. */
int sb_pfad_gueltig(const wchar_t *pfad);
int sb_containername_gueltig(const wchar_t *name);
int sb_appcontainer_sid_gueltig(const wchar_t *sid);

/* Fuellt einen Auftrag mit den Obergrenzen der Konfiguration. */
void sb_konfig_auftrag(const sb_konfig *k, sb_auftrag *a, const wchar_t *ordner);

/* Prueft einen Auftrag gegen die Obergrenzen: 1 = zulaessig, 0 = abgelehnt (mit Meldung).
 * Verlangt: Programm und Ordner als gueltige Pfade, 1 <= Wert <= Obergrenze fuer Wandzeit, CPU,
 * Prozesse und Speicher, Umgebungsmodus 0 (Diagnosemodi nicht ueber den Broker). */
int sb_auftrag_pruefen(const sb_konfig *k, const sb_auftrag *a, char *fehler, size_t fehler_n);

#ifdef __cplusplus
}
#endif

#endif /* SB_KONFIG_H */
