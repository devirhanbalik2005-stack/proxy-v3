/*
 * psb.h - Protokoll psb/3 zwischen Rust-Harness und Sandbox-Broker (AP 3, S3-1).
 *
 * psb/3 (ADR-048) ersetzt psb/2 vollstaendig: jeder Startauftrag nennt sein Profil. Das Journal behaelt sein
 * Format (PSB_JOURNAL_FORMAT); vorhandene Journale gelten weiter, eine Migration ist nicht noetig.
 *
 * psb/2 ersetzte psb/1 vollstaendig (kein Parallelbetrieb, kein Rueckfall: Downgrade-Schutz). Damals neu:
 * Journal-Genesis nur mit Freigabe, Broker-Identitaet, Anker des Harness, Abgleich, Integritaetsmodus,
 * an Befund und Nonce gebundene Freigaben, Journalposition in jeder Antwort.
 *
 * Verbindliche Beschreibung: broker/protocol/PROTOCOL.md. Dieser Teil ist bewusst ohne Windows-
 * Abhaengigkeit (laesst sich auch unter Linux mit Sanitizern pruefen):
 *
 *   psb_nachricht.c  Anfragen lesen (Jansson + strenge Schemapruefung), Antworten bauen, Base64
 *   psb_broker.c     Sitzung (hello, id-Folge, Token), Slot-Zustand, Journal (Kette, Wiederherstellung)
 *
 * Alles, was das Betriebssystem beruehrt (Prozesse, Dateien, Hash), kommt ueber psb_backend.
 */
#ifndef PSB_H
#define PSB_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define PSB_VERSION            3
#define PSB_JOURNAL_FORMAT     2       /* genesis.proto; unveraendert seit psb/2 */
#define PSB_BROKER_VERSION     "0.7.0"
#define PSB_MIN_NACHRICHT      2u
#define PSB_MAX_NACHRICHT      65536u
#define PSB_MAX_ARGV           128     /* AP 4: ld braucht ca. 40-60 */
#define PSB_MAX_ARG_BYTES      4096u
#define PSB_MAX_STUECK         32768u
#define PSB_MAX_AUSGABE        65536u  /* Profil nachweis */
#define PSB_MAX_AUSGABE_SHELL  1048576u /* Profil shell: Obergrenze von shell.ausgabe_kb */
#define PSB_MAX_PROZESSE       64u
#define PSB_MAX_PROZESSE_SHELL 256u
#define PSB_MAX_WARTEN_MS      30000u
#define PSB_MAX_PROGRAMME      16
#define PSB_MAX_ID             9007199254740991ULL   /* 2^53 - 1 */
#define PSB_JOB_ID_ZEICHEN     36
#define PSB_APPROVAL_ZEICHEN   64
#define PSB_PROGRAMM_ZEICHEN   32
#define PSB_CLIENT_ZEICHEN     64
#define PSB_GRUND_BYTES        256
#define PSB_DETAIL_ZEICHEN     200
#define PSB_JOURNAL_MAX_BYTES  ((size_t)16 * 1024 * 1024)
#define PSB_JOURNAL_MAX_ZEILE  4096u
#define PSB_ID_ZEICHEN         32      /* broker_id und nonce: 128 Bit, 32 Hex klein */
#define PSB_ORT_ZEICHEN        80
#define PSB_GRUND_CODE_ZEICHEN 40
#define PSB_LESEN_MAX_BYTES    24000u  /* Rohbytes je journal_lesen-Antwort (escaped hoechstens doppelt) */
/* AP 4: Kette (Arbeitsordner ueber mehrere Auftraege, GCC-Einzelschritte) */
#define PSB_NAME_BYTES         128u    /* Dateiname in der Kette, relativ, '/' als Trenner */
#define PSB_NAME_SEGMENTE      4
#define PSB_NAME_SEGMENT_BYTES 64u
#define PSB_KETTE_MAX_DATEIEN  256u
#define PSB_KETTE_MAX_BYTES    ((uint64_t)64 * 1024 * 1024)
#define PSB_DATEI_MAX_BYTES    ((uint64_t)64 * 1024 * 1024)
/* T-1b (ADR-046): Rust-Kette. Nur dieses Programm startet dort, und es startet nur dort. */
#define PSB_PROGRAMM_RUST      "rustc"
#define PSB_UMGEBUNGSWERT_BYTES 128u

/* ADR-048: Profil eines Auftrags. 0 = nicht genannt; es gibt keine Vorgabe. */
#define PSB_PROFIL_SHELL_NAME  "shell"
#define PSB_PROGRAMM_SHELL     "cmd"   /* Name im Journal; kein Name der Allowlist, kein Feld der Anfrage */
typedef enum { PSB_PROFIL_KEINS = 0, PSB_PROFIL_NACHWEIS = 1, PSB_PROFIL_SHELL = 2 } psb_profil;

/* Art einer Kette. Sie bestimmt Dateiarten und Programm; ohne Angabe gilt C (GCC-Einzelschritte). */
typedef enum { PSB_KETTE_C = 0, PSB_KETTE_RUST = 1 } psb_kettenart;

typedef enum {
    PSB_OP_HELLO = 1,
    PSB_OP_START,
    PSB_OP_STATUS,
    PSB_OP_WAIT,
    PSB_OP_CANCEL,
    PSB_OP_OUTPUT,
    PSB_OP_RELEASE,
    PSB_OP_RECOVER,
    PSB_OP_JOURNAL_LESEN,
    PSB_OP_ABGLEICH_ENDE,
    PSB_OP_INTEGRITAET_MELDEN,
    PSB_OP_JOURNAL_ANLEGEN,
    PSB_OP_INTEGRITAET_AUFHEBEN,
    PSB_OP_KETTE_OEFFNEN,
    PSB_OP_DATEI_SCHREIBEN,
    PSB_OP_DATEI_LESEN,
    PSB_OP_KETTE_SCHLIESSEN
} psb_op;

typedef enum {
    PSB_OK = 0,
    PSB_E_FRAME,
    PSB_E_SCHEMA,
    PSB_E_SEQUENCE,
    PSB_E_VERSION,
    PSB_E_AUTH,
    PSB_BUSY,
    PSB_E_DUPLICATE,
    PSB_E_UNKNOWN_JOB,
    PSB_E_STATE,
    PSB_E_LIMIT,
    PSB_E_PATH,
    PSB_E_START,
    PSB_E_RECOVERY,
    PSB_E_SETUP,
    PSB_E_INTERNAL,
    PSB_E_MODUS,        /* Operation im Modus ohne_journal oder abgleich nicht erlaubt */
    PSB_E_INTEGRITAET,  /* Broker im Integritaetsmodus */
    PSB_E_FREIGABE      /* Befund, Nonce oder Anker passt nicht (Freigabe gilt nicht) */
} psb_code;

/* Name wie im Protokoll ("E_SCHEMA" ...); 1 = Verbindung wird nach der Antwort getrennt. */
const char *psb_code_name(psb_code c);
int psb_code_trennt(psb_code c);

/* Optionale Grenze in einer Startanfrage. */
typedef struct {
    int gesetzt;
    uint32_t wert;
} psb_opt;

typedef struct {
    psb_opt wandzeit_ms, cpu_ms, prozesse, speicher_prozess_mb, speicher_job_mb;
} psb_grenzen;

typedef struct {
    uint64_t id;
    psb_op op;
    /* hello */
    uint32_t proto_min, proto_max;
    char client[PSB_CLIENT_ZEICHEN + 1];
    char token[64 + 1];
    /* gemeinsam */
    char job_id[PSB_JOB_ID_ZEICHEN + 1];
    /* start */
    char approval_id[PSB_APPROVAL_ZEICHEN + 1];
    char programm[PSB_PROGRAMM_ZEICHEN + 1];
    int argc;
    char *argv[PSB_MAX_ARGV];         /* UTF-8, nullterminiert, gehoert der Anfrage */
    psb_grenzen grenzen;
    int warten_job;                   /* 0 = hauptprozess, 1 = job */
    /* wait */
    uint32_t timeout_ms;
    /* output */
    uint32_t offset, laenge;
    /* recover */
    char grund[PSB_GRUND_BYTES + 1];
    /* psb/2: hello.anker (optional) */
    int anker_gesetzt;
    char anker_broker_id[PSB_ID_ZEICHEN + 1];
    uint64_t anker_n;
    char anker_sha256[64 + 1];
    /* psb/2: gebundene Freigabe (recover, journal_anlegen, integritaet_aufheben) */
    char nonce[PSB_ID_ZEICHEN + 1];
    char befund_sha256[64 + 1];
    /* psb/2: journal_lesen.ab, abgleich_ende.n/sha256 */
    uint64_t ab;
    uint64_t ziel_n;
    char ziel_sha256[64 + 1];
    /* AP 4: Kette (start optional, kette_* und datei_* Pflicht) */
    int kette_gesetzt;
    char kette_id[PSB_JOB_ID_ZEICHEN + 1];
    char name[PSB_NAME_BYTES + 1];
    uint64_t datei_offset;
    unsigned char *daten;             /* datei_schreiben: dekodierte Bytes (malloc), gehoert der Anfrage */
    size_t daten_n;
    /* T-1b: kette_oeffnen.art (optional) und start.umgebung (optional, dann beide Werte) */
    psb_kettenart kettenart;
    int umgebung_gesetzt;
    char cargo_pkg_version[PSB_UMGEBUNGSWERT_BYTES + 1];
    char cargo_manifest_dir[PSB_UMGEBUNGSWERT_BYTES + 1];
    /* psb/3: start.profil (Pflicht). shell: kopie_id und das Skript in daten/daten_n; programm und argv leer. */
    psb_profil profil;
    char kopie_id[PSB_JOB_ID_ZEICHEN + 1];
} psb_anfrage;

/* Liest eine Anfrage (Inhalt eines Rahmens). PSB_OK oder PSB_E_SCHEMA / PSB_E_VERSION; dann steht in
 * detail eine kurze ASCII-Meldung und *a ist leer. Bei PSB_OK muss psb_anfrage_frei folgen. */
psb_code psb_anfrage_lesen(const unsigned char *daten, size_t n, psb_anfrage *a, char *detail, size_t detail_n);
void psb_anfrage_frei(psb_anfrage *a);

/* Rahmenkopf (4 Bytes, little endian) pruefen. PSB_OK oder PSB_E_FRAME. */
psb_code psb_rahmen_laenge(const unsigned char kopf[4], uint32_t *laenge);
void psb_rahmen_kopf(uint32_t laenge, unsigned char kopf[4]);

/* ------------------------------------------------------------------------------------------ */
/* Ergebnis eines Auftrags                                                                    */
/* ------------------------------------------------------------------------------------------ */
typedef enum {
    PSB_ENDE_NORMAL = 0,
    PSB_ENDE_WANDZEIT,
    PSB_ENDE_CPUZEIT,
    PSB_ENDE_ABBRUCH,
    PSB_ENDE_FEHLER,
    PSB_ENDE_PLATTE   /* SB-5 */
} psb_ende;
typedef enum { PSB_ABBRUCH_KEINER = 0, PSB_ABBRUCH_AUFTRAG, PSB_ABBRUCH_VERBINDUNG, PSB_ABBRUCH_BEENDEN } psb_abbruch;

typedef struct {
    psb_ende ende;
    psb_abbruch abbruch;
    uint32_t exit_code;
    uint64_t wall_ms, user_ms, kernel_ms;
    uint32_t prozesse_gesamt;
    int cpu_grenze, prozess_grenze, speicher_grenze;
    uint32_t abnormale_enden;
    int restprozesse_beendet, alle_beendet;
    uint32_t wartefehler;
    uint64_t ausgabe_erzeugt;
    uint32_t ausgabe_gespeichert;
    int ausgabe_gekuerzt;
    char ausgabe_sha256[65];
} psb_ergebnis;

const char *psb_ende_name(psb_ende e);
const char *psb_abbruch_name(psb_abbruch a);

/* ------------------------------------------------------------------------------------------ */
/* Antworten. Alle liefern 1 und einen mit malloc angelegten Puffer (*aus, *aus_n) oder 0.     */
/* Kompaktes JSON, nur ASCII; hoechstens PSB_MAX_NACHRICHT Bytes. Jede Antwort traegt in der   */
/* Huelle die Journalposition nach der Operation ("journal":{"n":..,"sha256":..}).             */
/* ------------------------------------------------------------------------------------------ */
typedef struct {
    uint64_t n;                       /* Nummer der letzten Zeile, 0 = kein Journal */
    char sha256[65];                  /* SHA-256 der letzten Zeile, 64 Nullen bei n = 0 */
} psb_jpos;

/* Befund (Zustand, den eine Freigabe bindet). Kanonische Form und Hash: psb_befund_text. */
typedef struct {
    char zustand[16];                 /* ohne_journal, abgleich, integritaet, bereit, recovery */
    char grund[PSB_GRUND_CODE_ZEICHEN + 1];
    char konfig_sha256[65];
    char ort[PSB_ORT_ZEICHEN + 1];
    char broker_id[PSB_ID_ZEICHEN + 1];
    uint64_t journal_n;
    char journal_sha256[65];
    char anker_broker_id[PSB_ID_ZEICHEN + 1];
    uint64_t anker_n;
    char anker_sha256[65];
    char offener_job[PSB_JOB_ID_ZEICHEN + 1];
} psb_befund;

/* Kanonischer Text des Befunds (siehe PROTOCOL.md 6.9). Liefert die Laenge (< n) oder 0. */
size_t psb_befund_text(const psb_befund *b, char *ziel, size_t n);

/* ADR-048: Zustand des Profils shell. verfuegbar = 0: grund nennt die Ursache, die Grenzen sind 0. */
typedef struct {
    int verfuegbar;
    char grund[PSB_DETAIL_ZEICHEN + 1];        /* druckbares ASCII; "" wenn verfuegbar */
    uint32_t wandzeit_ms, cpu_ms, prozesse, speicher_prozess_mb, speicher_job_mb, platte_mb, ausgabe_kb;
} psb_shell;

typedef struct {
    const char *konfig_sha256;
    const char *modus;                /* ohne_journal, abgleich, integritaet, bereit, recovery */
    const char *broker_id;            /* "" = keiner */
    const char *offener_job;          /* nur bei recovery */
    int offener_beendet;              /* nur bei recovery: 0 = gestartet, 1 = beendet */
    int programme_n;
    const char *const *programme;
    const psb_befund *befund;
    const char *befund_sha256;
    const psb_shell *shell;
} psb_hello_info;

int psb_antwort_hello(uint64_t id, const psb_jpos *j, const psb_hello_info *h, unsigned char **aus, size_t *aus_n);
/* zustand: "laeuft", "bricht_ab", "beendet" (dann ergebnis != NULL) oder "freigegeben" */
int psb_antwort_zustand(uint64_t id, const psb_jpos *j, const char *job_id, const char *zustand,
                        const psb_ergebnis *ergebnis, unsigned char **aus, size_t *aus_n);
int psb_antwort_output(uint64_t id, const psb_jpos *j, const char *job_id, uint32_t offset,
                       const unsigned char *daten, size_t n, uint32_t gespeichert, int gekuerzt, const char *sha256,
                       unsigned char **aus, size_t *aus_n);
int psb_antwort_recover(uint64_t id, const psb_jpos *j, const char *job_id, unsigned char **aus, size_t *aus_n);
/* AP 4: Kette. phase: "bereitstellen", "schritte", "geschlossen" */
int psb_antwort_kette(uint64_t id, const psb_jpos *j, const char *kette_id, const char *phase, unsigned char **aus,
                      size_t *aus_n);
int psb_antwort_geschrieben(uint64_t id, const psb_jpos *j, const char *kette_id, const char *name, uint64_t groesse,
                            unsigned char **aus, size_t *aus_n);
int psb_antwort_datei(uint64_t id, const psb_jpos *j, const char *kette_id, const char *name, uint64_t offset,
                      const unsigned char *daten, size_t n, uint64_t groesse, const char *sha256, unsigned char **aus,
                      size_t *aus_n);
int psb_antwort_fehler(uint64_t id, const psb_jpos *j, psb_code code, const char *detail, uint32_t win32,
                       unsigned char **aus, size_t *aus_n);
/* Modus und Befund (abgleich_ende, integritaet_melden, journal_anlegen, integritaet_aufheben) */
int psb_antwort_modus(uint64_t id, const psb_jpos *j, const psb_hello_info *h, unsigned char **aus, size_t *aus_n);
/* journal_lesen: zeilen[i] (ohne '\n') ab Nummer ab */
int psb_antwort_zeilen(uint64_t id, const psb_jpos *j, uint64_t ab, const char *const *zeilen, const size_t *laengen,
                       size_t anzahl, unsigned char **aus, size_t *aus_n);

/* Base64 (RFC 4648, mit '='). Liefert die Laenge ohne Nullzeichen; ziel braucht 4*((n+2)/3)+1. */
size_t psb_base64(const unsigned char *d, size_t n, char *ziel);
/* Strenges Dekodieren (nur kanonisches RFC 4648 mit '='). 1 = gueltig; ziel braucht 3*(n/4) Bytes. */
int psb_base64_lesen(const char *s, size_t n, unsigned char *ziel, size_t *ziel_n);
void psb_hex(const unsigned char *d, size_t n, char *ziel);   /* ziel: 2n+1 */

/* Formatpruefungen (auch fuer das Journal) */
int psb_job_id_gueltig(const char *s, size_t n);
int psb_approval_id_gueltig(const char *s, size_t n);
int psb_programmname_gueltig(const char *s, size_t n);
int psb_hex64_gueltig(const char *s, size_t n);
int psb_hex32_gueltig(const char *s, size_t n);   /* broker_id, nonce */
/* Dateiname einer Kette (PROTOCOL.md 8, AP 4). segmente_max 1 = nur ein Segment (datei_lesen). */
int psb_dateiname_gueltig(const char *s, size_t n, int segmente_max);
/* P-1 (Abschlusspruefung AP 3): Endungen in der Kette. Eingaben (datei_schreiben) nur Quellen und
 * Header; im Kettenordner vor einem Schritt zusaetzlich .s und .o. Keine .dll/.exe u. a.: cc1 sucht
 * DLLs im aktuellen Verzeichnis vor PATH. seg = letztes Segment, Gross-/Kleinschreibung egal. */
int psb_endung_eingabe(const char *seg, size_t n);
int psb_endung_kette(const char *seg, size_t n);
/* psb_dateiname_gueltig mit allen Segmenten, Zwischenordner ohne '.', Endung nach psb_endung_eingabe */
int psb_eingabename_gueltig(const char *s, size_t n);
/* T-1b: dieselben drei Pruefungen je Kettenart. C wie oben. Rust: Eingabe nur .rs, im Kettenordner
 * zusaetzlich .rmeta; keine C-Dateien, keine Objektdatei, keine DLL, kein Programm. Eine unbekannte Art
 * erlaubt nichts. */
int psb_endung_eingabe_art(psb_kettenart art, const char *seg, size_t n);
int psb_endung_kette_art(psb_kettenart art, const char *seg, size_t n);
int psb_eingabename_art(psb_kettenart art, const char *s, size_t n);
/* T-1b: Programm darf in dieser Kette starten (kette 0 = Auftrag ohne Kette): rustc nur in der
 * Rust-Kette, dort nichts anderes. Die Allowlist gilt zusaetzlich. */
int psb_programm_passt(int kette, psb_kettenart art, const char *programm);
/* T-1b: Wert von CARGO_PKG_VERSION und CARGO_MANIFEST_DIR: 1..128 Zeichen [A-Za-z0-9._+/-], ohne "..",
 * nicht mit '/' am Anfang (kein Laufwerk, kein absoluter Pfad, kein Backslash, kein Trennzeichen). */
int psb_umgebungswert_gueltig(const char *s, size_t n);

/* ------------------------------------------------------------------------------------------ */
/* Broker: Sitzung, Slot, Journal                                                             */
/* ------------------------------------------------------------------------------------------ */
typedef struct {
    const char *job_id;
    const char *programm;             /* Name aus der Allowlist */
    int argc;
    char *const *argv;                /* UTF-8 */
    uint32_t wandzeit_ms, cpu_ms, prozesse, speicher_prozess_mb, speicher_job_mb;   /* wirksam */
    int warten_job;
    const char *kette_id;             /* NULL = eigener Laufordner; sonst Ordner der offenen Kette */
    psb_kettenart kettenart;          /* T-1b: Art der offenen Kette (nur mit kette_id) */
    const char *cargo_pkg_version;    /* T-1b: beide gesetzt oder beide NULL; nur in der Rust-Kette */
    const char *cargo_manifest_dir;
    psb_profil profil;                /* ADR-048; bei shell: programm "cmd", argc 0, keine Kette */
    const char *kopie_id;             /* nur shell: Arbeitskopie <shell.kopie_basis>\kopie_<id> */
    const unsigned char *skript;      /* nur shell */
    size_t skript_n;
} psb_start_auftrag;

typedef struct psb_broker psb_broker;

typedef struct {
    void *ctx;
    /* Haengt eine Zeile (ohne '\n') an das Journal und bringt sie auf die Platte. 1 = geschrieben. */
    int (*journal_anhaengen)(void *ctx, const char *zeile, size_t n);
    /* Genesis: legt das Journal mit genau dieser ersten Zeile an (vorher dauerhaft geschrieben, dann
     * atomar an seinen Platz gebracht; ein vorhandenes Journal wird nie ueberschrieben). archivieren = 1:
     * das vorhandene Journal wird vorher umbenannt (nie geloescht). 1 = angelegt und zum Anhaengen offen. */
    int (*journal_anlegen)(void *ctx, int archivieren, const char *zeile, size_t n);
    /* Kennung des Zustandsordners (Volume-Seriennummer und Datei-ID), hoechstens PSB_ORT_ZEICHEN ASCII. */
    void (*ort)(void *ctx, char aus[PSB_ORT_ZEICHEN + 1]);
    /* Kryptografischer Zufall. 1 = gefuellt. */
    int (*zufall)(void *ctx, unsigned char *aus, size_t n);
    void (*sha256)(void *ctx, const void *d, size_t n, unsigned char aus[32]);
    void (*zeit)(void *ctx, char aus[32]);   /* "2026-12-08T00:00:00.000Z" */
    /* Startet den Auftrag. PSB_OK, PSB_E_PATH, PSB_E_LIMIT, PSB_E_SETUP oder PSB_E_START. */
    psb_code (*starten)(void *ctx, const psb_start_auftrag *s, uint32_t *win32, char *detail, size_t detail_n);
    /* Meldet den Abbruch an den laufenden Auftrag (kehrt sofort zurueck). */
    void (*abbrechen)(void *ctx);
    /* Wartet hoechstens ms auf das Ende des Auftrags. Endet er, ruft das Backend vor der Rueckkehr
     * psb_broker_job_fertig auf. */
    void (*warten)(void *ctx, uint32_t ms);
    /* AP 4: Kette. Nur bei freiem Slot aufgerufen. Rueckgabe PSB_OK oder PSB_E_PATH, PSB_E_LIMIT,
     * PSB_E_SETUP, PSB_E_STATE (Meldung in detail). */
    /* Raeumt auf (wie vor jedem Start) und legt den Ordner der Kette neu an. */
    psb_code (*kette_oeffnen)(void *ctx, const char *kette_id, uint32_t *win32, char *detail, size_t detail_n);
    /* Haengt n Bytes an name an (offset 0: neu anlegen, sonst = aktuelle Groesse). *groesse: danach. */
    psb_code (*datei_schreiben)(void *ctx, const char *name, uint64_t offset, const unsigned char *d, size_t n,
                                uint64_t *groesse, uint32_t *win32, char *detail, size_t detail_n);
    /* Liest hoechstens max Bytes ab offset (malloc in *d, auch bei n = 0 erlaubt NULL), dazu Groesse und
     * SHA-256 (Hex) der ganzen Datei. */
    psb_code (*datei_lesen)(void *ctx, const char *name, uint64_t offset, size_t max, unsigned char **d, size_t *n,
                            uint64_t *groesse, char sha256[65], uint32_t *win32, char *detail, size_t detail_n);
    /* Loescht den Ordner der Kette (ohne Reparse Points zu folgen). */
    psb_code (*kette_schliessen)(void *ctx, uint32_t *win32, char *detail, size_t detail_n);
} psb_backend;

typedef struct {
    unsigned char token[32];
    char konfig_sha256[65];
    uint32_t max_wandzeit_ms, max_cpu_ms, max_prozesse, max_speicher_prozess_mb, max_speicher_job_mb;
    int programme_n;
    char programme[PSB_MAX_PROGRAMME][PSB_PROGRAMM_ZEICHEN + 1];
    psb_shell shell;                  /* ADR-048; leer = kein Profil shell */
} psb_broker_konfig;

typedef enum {
    PSB_SLOT_FREI = 0,
    PSB_SLOT_LAEUFT,
    PSB_SLOT_BRICHT_AB,
    PSB_SLOT_BEENDET,
    PSB_SLOT_RECOVERY
} psb_slot;

/* Legt den Broker an und prueft das Journal (Text der ganzen Datei; vorhanden = 0: die Datei fehlt).
 * Es wird nichts geschrieben: der Broker startet im Modus ohne_journal, abgleich oder integritaet.
 * NULL bei Fehler (Kette, Schema, unvollstaendige Zeile; Meldung in fehler). */
psb_broker *psb_broker_neu(const psb_broker_konfig *k, const psb_backend *b, int vorhanden, const char *journal,
                           size_t n, char *fehler, size_t fehler_n);
/* Modus als Text (ohne_journal, abgleich, integritaet, bereit, recovery) */
const char *psb_broker_modus(const psb_broker *br);
void psb_broker_frei(psb_broker *br);

/* Neue Verbindung: erwartet hello mit id 1. */
void psb_sitzung_neu(psb_broker *br);

#define PSB_F_TRENNEN 1   /* Verbindung nach der Antwort trennen */
#define PSB_F_BEENDEN 2   /* Broker nach der Antwort beenden (E_AUTH, E_INTERNAL, Journal kaputt) */

/* Verarbeitet einen Rahmeninhalt und liefert die Antwort (malloc). Rueckgabe: PSB_F_*-Flags. */
int psb_verarbeiten(psb_broker *br, const unsigned char *daten, size_t n, unsigned char **antwort, size_t *antwort_n);
/* Antwort auf einen Rahmenfehler (E_FRAME, id 0). Rueckgabe: PSB_F_TRENNEN. */
int psb_rahmenfehler(psb_broker *br, const char *detail, unsigned char **antwort, size_t *antwort_n);

/* Vom Backend: der Auftrag ist beendet. ausgabe wird uebernommen (free). 1 = Journal geschrieben;
 * 0 = Journal nicht schreibbar, der Broker muss sich beenden (psb_broker_kaputt liefert dann 1). */
int psb_broker_job_fertig(psb_broker *br, const psb_ergebnis *e, unsigned char *ausgabe, size_t ausgabe_n);
/* Verbindung verloren oder Broker endet: laufenden Auftrag abbrechen (PE-2). */
void psb_broker_abbrechen(psb_broker *br, psb_abbruch grund);
psb_slot psb_broker_slot(const psb_broker *br);
int psb_broker_kaputt(const psb_broker *br);

#ifdef __cplusplus
}
#endif

#endif /* PSB_H */
