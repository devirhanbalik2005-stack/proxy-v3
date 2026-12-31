/*
 * test_psb.c - Tests fuer psb/1 ohne Windows-Abhaengigkeit (AP 3, Paket 3).
 *
 *   P-01 gemeinsame Testvektoren: gueltige Anfragen werden angenommen, ungueltige mit genau dem Code
 *        aus dem Dateinamen abgelehnt; gueltige Antworten erzeugt der Broker byte-gleich
 *   P-02 Rahmenkopf, Base64 (RFC 4648), Formate
 *   P-03 Sitzung: hello zuerst, id-Folge, Token (E_AUTH beendet), Trennen bei Schemafehlern
 *   P-04 Slot: BUSY, E_DUPLICATE, E_PATH, E_LIMIT, Ablauf start -> wait -> output -> release
 *   P-05 Abbruch durch Auftrag und durch Verbindungsverlust (PE-2)
 *   P-06 Journal: Kette, Wiederherstellung nach Absturz, Sperre der job_id, Manipulation, Abriss
 *   P-07 Journal nicht schreibbar: Broker beendet sich (fail closed)
 *   P-08 Zufallseingaben (Mutationen der gueltigen Vektoren) fuehren nie zu Absturz oder Annahme
 *   P-09 psb/2 (S3-1): Genesis nur mit Freigabe, Anker und Integritaet (X1-X4), Abgleich, gebundene
 *        Freigaben (Befund, Nonce, kein Replay), psb/1-Journal nur ueber neu beginnen, Downgrade
 *        einer Nachricht, die nicht dem Schema entspricht
 *   P-11 Rust-Kette (T-1b, ADR-046): Dateiarten je Kette, rustc nur dort und nichts anderes, zwei feste
 *        Umgebungswerte, Art und Werte ueberleben weder Schritt, Kette noch Verbindung
 *
 *   P-12 Profil shell (psb/3, ADR-048): ohne Konfiguration kein Start; eigene Grenzen, eigene Ausgabe, keine
 *        Kette; Journalzeile mit Arbeitskopie und Hash des Skripts, auch nach Neustart lesbar
 *
 * Aufruf: test_psb <Ordner broker/protocol/beispiele>
 */
#include "psb.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#else
#include <dirent.h>
#endif

static int g_fehler = 0, g_geprueft = 0;

#define PRUEFE(bed)                                                                                      \
    do {                                                                                                 \
        ++g_geprueft;                                                                                    \
        if (!(bed)) {                                                                                    \
            ++g_fehler;                                                                                  \
            fprintf(stderr, "FEHLER %s:%d: %s\n", __FILE__, __LINE__, #bed);                             \
        }                                                                                                \
    } while (0)

static const char JOB[] = "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f";
static const char JOB2[] = "11111111-2222-4333-8444-555555555555";
static const char TOKEN[] = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
static const char SHA_LEER[] = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
static const char SHA_HALLO[] = "753692ec36adb4c794c973945eb2a99c1649703ea6f76bf259abb4fb838e013e";
static const char NULL64[] = "0000000000000000000000000000000000000000000000000000000000000000";
static const char BROKER_ID[] = "0123456789abcdef0123456789abcdef";

/* ------------------------------------------------------------------------------------------ */
/* Dateien                                                                                    */
/* ------------------------------------------------------------------------------------------ */
static unsigned char *DateiLesen(const char *pfad, size_t *n)
{
    FILE *f = fopen(pfad, "rb");
    unsigned char *p;
    long l;
    if (f == NULL) {
        return NULL;
    }
    fseek(f, 0, SEEK_END);
    l = ftell(f);
    fseek(f, 0, SEEK_SET);
    p = (unsigned char *)malloc((size_t)l + 1);
    if (p == NULL || fread(p, 1, (size_t)l, f) != (size_t)l) {
        free(p);
        fclose(f);
        return NULL;
    }
    fclose(f);
    *n = (size_t)l;
    return p;
}

typedef void (*DateiFn)(const char *ordner, const char *name);

/* ziel = a + b + c; 0 wenn es nicht passt. Statt snprintf, damit GCC keine format-truncation meldet. */
static int Pfad(char *ziel, size_t n, const char *a, const char *b, const char *c)
{
    size_t la = strlen(a), lb = strlen(b), lc = strlen(c);
    if (la + lb + lc + 1 > n) {
        ziel[0] = '\0';
        return 0;
    }
    memcpy(ziel, a, la);
    memcpy(ziel + la, b, lb);
    memcpy(ziel + la + lb, c, lc + 1);
    return 1;
}

static int OrdnerDurchlaufen(const char *ordner, DateiFn fn)
{
    int anzahl = 0;
#ifdef _WIN32
    char muster[1024];
    WIN32_FIND_DATAA fd;
    HANDLE h;
    if (!Pfad(muster, sizeof muster, ordner, "\\*.json", "")) {
        return 0;
    }
    h = FindFirstFileA(muster, &fd);
    if (h == INVALID_HANDLE_VALUE) {
        return 0;
    }
    do {
        fn(ordner, fd.cFileName);
        ++anzahl;
    } while (FindNextFileA(h, &fd));
    FindClose(h);
#else
    DIR *d = opendir(ordner);
    struct dirent *e;
    if (d == NULL) {
        return 0;
    }
    while ((e = readdir(d)) != NULL) {
        size_t l = strlen(e->d_name);
        if (l > 5 && strcmp(e->d_name + l - 5, ".json") == 0) {
            fn(ordner, e->d_name);
            ++anzahl;
        }
    }
    closedir(d);
#endif
    return anzahl;
}

static unsigned char *Lesen(const char *ordner, const char *name, size_t *n)
{
    char pfad[1024];
    if (!Pfad(pfad, sizeof pfad, ordner, "/", name)) {
        *n = 0;
        return NULL;
    }
    return DateiLesen(pfad, n);
}

/* ------------------------------------------------------------------------------------------ */
/* P-01 Testvektoren                                                                          */
/* ------------------------------------------------------------------------------------------ */
static void AnfrageGueltig(const char *ordner, const char *name)
{
    size_t n = 0;
    unsigned char *d = Lesen(ordner, name, &n);
    psb_anfrage a;
    char detail[256];
    psb_code c;
    PRUEFE(d != NULL);
    if (d == NULL) {
        return;
    }
    c = psb_anfrage_lesen(d, n, &a, detail, sizeof detail);
    if (c != PSB_OK) {
        fprintf(stderr, "  %s: %s (%s)\n", name, psb_code_name(c), detail);
    }
    PRUEFE(c == PSB_OK);
    if (c == PSB_OK && strcmp(name, "start_voll.json") == 0) {
        PRUEFE(a.argc == 7);
        PRUEFE(strcmp(a.argv[2], "say \"hi\"") == 0);
        PRUEFE(strcmp(a.argv[3], "C:\\pfad\\ende\\") == 0);
        PRUEFE(a.argv[4][0] == '\0');
        PRUEFE(strcmp(a.argv[5], "\xc3\xa4\xe2\x82\xac") == 0);
        PRUEFE(strcmp(a.argv[6], "a\tb\nc") == 0);
        PRUEFE(a.grenzen.prozesse.gesetzt && a.grenzen.prozesse.wert == 4);
        PRUEFE(a.warten_job == 1);
        PRUEFE(strcmp(a.programm, "gcc_15-2") == 0);
    }
    if (c == PSB_OK && strcmp(name, "start_grenze_einzeln.json") == 0) {
        PRUEFE(a.grenzen.prozesse.gesetzt && !a.grenzen.wandzeit_ms.gesetzt && !a.grenzen.cpu_ms.gesetzt);
    }
    psb_anfrage_frei(&a);
    free(d);
}

static void AnfrageUngueltig(const char *ordner, const char *name)
{
    size_t n = 0;
    unsigned char *d = Lesen(ordner, name, &n);
    psb_anfrage a;
    char detail[256], erwartet[32];
    const char *trenner = strstr(name, "__");
    psb_code c;
    size_t i;
    PRUEFE(d != NULL && trenner != NULL && (size_t)(trenner - name) < sizeof erwartet);
    if (d == NULL || trenner == NULL) {
        free(d);
        return;
    }
    memcpy(erwartet, name, (size_t)(trenner - name));
    erwartet[trenner - name] = '\0';
    c = psb_anfrage_lesen(d, n, &a, detail, sizeof detail);
    if (strcmp(psb_code_name(c), erwartet) != 0) {
        fprintf(stderr, "  %s: erhalten %s (%s)\n", name, psb_code_name(c), detail);
    }
    PRUEFE(strcmp(psb_code_name(c), erwartet) == 0);
    for (i = 0; detail[i] != '\0'; ++i) {
        PRUEFE((unsigned char)detail[i] >= 0x20 && (unsigned char)detail[i] < 0x7F);
    }
    free(d);
}

static psb_ergebnis ErgebnisBeispiel(void)
{
    psb_ergebnis e;
    memset(&e, 0, sizeof e);
    e.ende = PSB_ENDE_NORMAL;
    e.abbruch = PSB_ABBRUCH_KEINER;
    e.wall_ms = 412;
    e.user_ms = 15;
    e.kernel_ms = 31;
    e.prozesse_gesamt = 1;
    e.alle_beendet = 1;
    e.ausgabe_erzeugt = 5;
    e.ausgabe_gespeichert = 5;
    memcpy(e.ausgabe_sha256, SHA_HALLO, 65);
    return e;
}

static void AntwortGueltig(const char *ordner, const char *name)
{
    size_t n = 0, m = 0;
    unsigned char *soll = Lesen(ordner, name, &n), *ist = NULL;
    psb_ergebnis e = ErgebnisBeispiel();
    psb_hello_info hi;
    psb_shell sh;
    psb_befund bf;
    psb_jpos jp, *j = &jp;
    const char *zwei[] = {"hallo", "gcc_15-2"}, *eins[] = {"hallo"};
    const char *zeilen[] = {"{\"n\":7}", "{\"n\":8,\"x\":\"a\\\"b\"}"};
    size_t laengen[] = {7, 0};
    int ok = -1;
    laengen[1] = strlen(zeilen[1]);
    jp.n = 7;
    memcpy(jp.sha256, SHA_HALLO, 65);
    memset(&bf, 0, sizeof bf);
    strcpy(bf.zustand, "bereit");
    strcpy(bf.grund, "-");
    strcpy(bf.konfig_sha256, SHA_LEER);
    strcpy(bf.ort, "vol:0000002a:id:000000000000000000000000000000ff");
    strcpy(bf.broker_id, BROKER_ID);
    bf.journal_n = 7;
    strcpy(bf.journal_sha256, SHA_HALLO);
    strcpy(bf.anker_broker_id, BROKER_ID);
    bf.anker_n = 6;
    strcpy(bf.anker_sha256, SHA_LEER);
    strcpy(bf.offener_job, "-");
    memset(&hi, 0, sizeof hi);
    hi.konfig_sha256 = SHA_LEER;
    hi.modus = "bereit";
    hi.broker_id = BROKER_ID;
    hi.befund = &bf;
    hi.befund_sha256 = SHA_LEER;
    memset(&sh, 0, sizeof sh);
    strcpy(sh.grund, "nicht konfiguriert");
    hi.shell = &sh;
    if (strcmp(name, "hello__bereit.json") == 0) {
        hi.programme_n = 2;
        hi.programme = zwei;
        ok = psb_antwort_hello(1, j, &hi, &ist, &m);
    } else if (strcmp(name, "hello__shell.json") == 0) {
        sh.verfuegbar = 1;
        sh.grund[0] = '\0';
        sh.wandzeit_ms = 600000;
        sh.cpu_ms = 1200000;
        sh.prozesse = 64;
        sh.speicher_prozess_mb = 2048;
        sh.speicher_job_mb = 4096;
        sh.platte_mb = 4096;
        sh.ausgabe_kb = 1024;
        hi.programme_n = 1;
        hi.programme = eins;
        ok = psb_antwort_hello(1, j, &hi, &ist, &m);
    } else if (strcmp(name, "hello__recovery.json") == 0) {
        hi.modus = "recovery";
        strcpy(bf.zustand, "recovery");
        strcpy(bf.offener_job, JOB);
        hi.offener_job = JOB;
        hi.programme_n = 1;
        hi.programme = eins;
        ok = psb_antwort_hello(1, j, &hi, &ist, &m);
    } else if (strcmp(name, "hello__ohne_journal.json") == 0) {
        hi.modus = "ohne_journal";
        hi.broker_id = "";
        strcpy(bf.zustand, "ohne_journal");
        strcpy(bf.broker_id, "-");
        bf.journal_n = 0;
        strcpy(bf.journal_sha256, NULL64);
        strcpy(bf.anker_broker_id, "-");
        bf.anker_n = 0;
        strcpy(bf.anker_sha256, "-");
        hi.programme_n = 1;
        hi.programme = eins;
        jp.n = 0;
        ok = psb_antwort_hello(1, j, &hi, &ist, &m);
    } else if (strcmp(name, "abgleich_ende__bereit.json") == 0) {
        ok = psb_antwort_modus(3, j, &hi, &ist, &m);
    } else if (strcmp(name, "integritaet_melden__integritaet.json") == 0) {
        hi.modus = "integritaet";
        strcpy(bf.zustand, "integritaet");
        strcpy(bf.grund, "harness_befund");
        ok = psb_antwort_modus(3, j, &hi, &ist, &m);
    } else if (strcmp(name, "journal_lesen__zeilen.json") == 0) {
        ok = psb_antwort_zeilen(2, j, 7, zeilen, laengen, 2, &ist, &m);
    } else if (strcmp(name, "start__laeuft.json") == 0) {
        ok = psb_antwort_zustand(2, j, JOB, "laeuft", NULL, &ist, &m);
    } else if (strcmp(name, "status__laeuft.json") == 0) {
        ok = psb_antwort_zustand(3, j, JOB, "laeuft", NULL, &ist, &m);
    } else if (strcmp(name, "status__beendet.json") == 0) {
        ok = psb_antwort_zustand(3, j, JOB, "beendet", &e, &ist, &m);
    } else if (strcmp(name, "wait__bricht_ab.json") == 0) {
        ok = psb_antwort_zustand(4, j, JOB, "bricht_ab", NULL, &ist, &m);
    } else if (strcmp(name, "wait__beendet_abbruch.json") == 0) {
        e.ende = PSB_ENDE_ABBRUCH;
        e.abbruch = PSB_ABBRUCH_VERBINDUNG;
        e.exit_code = 0xDEAD0003u;
        e.ausgabe_erzeugt = 70000;
        e.ausgabe_gespeichert = 65536;
        e.ausgabe_gekuerzt = 1;
        memcpy(e.ausgabe_sha256, SHA_LEER, 65);
        ok = psb_antwort_zustand(4, j, JOB, "beendet", &e, &ist, &m);
    } else if (strcmp(name, "cancel__bricht_ab.json") == 0) {
        ok = psb_antwort_zustand(5, j, JOB, "bricht_ab", NULL, &ist, &m);
    } else if (strcmp(name, "output__teil.json") == 0) {
        ok = psb_antwort_output(6, j, JOB, 0, (const unsigned char *)"Hallo", 5, 5, 0, SHA_HALLO, &ist, &m);
    } else if (strcmp(name, "output__leer.json") == 0) {
        ok = psb_antwort_output(6, j, JOB, 5, (const unsigned char *)"", 0, 5, 0, SHA_HALLO, &ist, &m);
    } else if (strcmp(name, "release__freigegeben.json") == 0) {
        ok = psb_antwort_zustand(7, j, JOB, "freigegeben", NULL, &ist, &m);
    } else if (strcmp(name, "recover__bereit.json") == 0) {
        ok = psb_antwort_recover(2, j, JOB, &ist, &m);
    } else if (strcmp(name, "kette_oeffnen__bereitstellen.json") == 0) {
        ok = psb_antwort_kette(2, j, "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee", "bereitstellen", &ist, &m);
    } else if (strcmp(name, "kette_schliessen__geschlossen.json") == 0) {
        ok = psb_antwort_kette(2, j, "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee", "geschlossen", &ist, &m);
    } else if (strcmp(name, "datei_schreiben__groesse.json") == 0) {
        ok = psb_antwort_geschrieben(2, j, "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee", "src/a.c", 5, &ist, &m);
    } else if (strcmp(name, "datei_lesen__teil.json") == 0) {
        ok = psb_antwort_datei(2, j, "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee", "a.o", 0, (const unsigned char *)"Hallo", 5,
                               5, SHA_HALLO, &ist, &m);
    } else if (strcmp(name, "datei_lesen__ende.json") == 0) {
        ok = psb_antwort_datei(2, j, "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee", "a.o", 5, (const unsigned char *)"", 0, 5,
                               SHA_HALLO, &ist, &m);
    } else if (strcmp(name, "fehler__busy.json") == 0) {
        ok = psb_antwort_fehler(2, j, PSB_BUSY, "Slot belegt", 0, &ist, &m);
    } else if (strcmp(name, "fehler__schema_id0.json") == 0) {
        ok = psb_antwort_fehler(0, j, PSB_E_SCHEMA, "args.job_id: ungueltig", 0, &ist, &m);
    } else if (strcmp(name, "fehler__start_win32.json") == 0) {
        ok = psb_antwort_fehler(2, j, PSB_E_START, "CreateProcessW", 5, &ist, &m);
    }
    if (ok == -1) {
        fprintf(stderr, "  %s: kein Erzeuger im Test\n", name);
    }
    PRUEFE(ok == 1);
    PRUEFE(soll != NULL && ist != NULL && n == m && memcmp(soll, ist, n) == 0);
    if (soll != NULL && ist != NULL && (n != m || memcmp(soll, ist, n) != 0)) {
        fprintf(stderr, "  %s\n    soll: %.*s\n    ist:  %.*s\n", name, (int)n, soll, (int)m, ist);
    }
    free(soll);
    free(ist);
}

/* ------------------------------------------------------------------------------------------ */
/* Attrappe fuer das Backend                                                                  */
/* ------------------------------------------------------------------------------------------ */
typedef struct {
    psb_broker *br;
    char journal[1 << 16];
    size_t journal_n;
    int journal_kaputt_ab;          /* >0: ab dieser Zeilennummer scheitert das Schreiben */
    int zeilen;
    int gestartet, abgebrochen;
    psb_code start_code;
    int fertig_bei_warten;          /* 1: warten beendet den Auftrag */
    psb_ende ende;
    psb_start_auftrag letzter;
    int letzte_argc;
    char archiv[1 << 16];           /* journal_anlegen mit archivieren: altes Journal */
    size_t archiv_n;
    int angelegt, archiviert;
    int anlegen_kaputt;
    unsigned zufall;
    /* AP 4: Kette (Dateien im Speicher) */
    int kette_offen, ketten_geoeffnet, ketten_geschlossen;
    char kette_id[PSB_JOB_ID_ZEICHEN + 1];
    char start_kette[PSB_JOB_ID_ZEICHEN + 1];   /* kette_id des letzten Starts, "" = keine */
    psb_code oeffnen_code, schliessen_code;
    /* T-1b: Umgebungswerte des letzten Starts, "" = keine */
    char start_version[PSB_UMGEBUNGSWERT_BYTES + 1], start_ordner[PSB_UMGEBUNGSWERT_BYTES + 1];
    char dnamen[8][PSB_NAME_BYTES + 1];
    unsigned char *ddaten[8];
    size_t dn[8];
    int dateien;
} Attrappe;

static int A_Anlegen(void *ctx, int archivieren, const char *zeile, size_t n)
{
    Attrappe *a = (Attrappe *)ctx;
    if (a->anlegen_kaputt || n + 1 > sizeof a->journal) {
        return 0;
    }
    if (archivieren) {
        memcpy(a->archiv, a->journal, a->journal_n);
        a->archiv_n = a->journal_n;
        ++a->archiviert;
    } else if (a->journal_n != 0) {
        return 0;   /* nie ueberschreiben */
    }
    memcpy(a->journal, zeile, n);
    a->journal[n] = '\n';
    a->journal_n = n + 1;
    ++a->angelegt;
    return 1;
}

static void A_Ort(void *ctx, char aus[PSB_ORT_ZEICHEN + 1])
{
    (void)ctx;
    strcpy(aus, "vol:0000002a:id:000000000000000000000000000000ff");
}

static int A_Zufall(void *ctx, unsigned char *aus, size_t n)
{
    Attrappe *a = (Attrappe *)ctx;
    size_t i;
    ++a->zufall;
    for (i = 0; i < n; ++i) {
        aus[i] = (unsigned char)(a->zufall * 31u + i);
    }
    return 1;
}

static int A_Journal(void *ctx, const char *zeile, size_t n)
{
    Attrappe *a = (Attrappe *)ctx;
    ++a->zeilen;
    if (a->journal_kaputt_ab > 0 && a->zeilen >= a->journal_kaputt_ab) {
        return 0;
    }
    if (a->journal_n + n + 1 > sizeof a->journal) {
        return 0;
    }
    memcpy(a->journal + a->journal_n, zeile, n);
    a->journal_n += n;
    a->journal[a->journal_n++] = '\n';
    return 1;
}

/* Kein echter SHA-256 (der kommt im Windows-Backend von BCrypt), aber deterministisch und
 * empfindlich fuer jedes Byte: genug, um die Kette zu pruefen. */
static void A_Sha(void *ctx, const void *d, size_t n, unsigned char aus[32])
{
    const unsigned char *p = (const unsigned char *)d;
    unsigned long long h = 1469598103934665603ULL;
    size_t i;
    int k;
    (void)ctx;
    for (i = 0; i < n; ++i) {
        h = (h ^ p[i]) * 1099511628211ULL;
    }
    for (k = 0; k < 32; ++k) {
        h = (h ^ (unsigned long long)k) * 1099511628211ULL;
        aus[k] = (unsigned char)(h >> 56);
    }
}

static void A_Zeit(void *ctx, char aus[32])
{
    (void)ctx;
    strcpy(aus, "2026-12-08T00:00:00.000Z");
}

static psb_code A_Starten(void *ctx, const psb_start_auftrag *s, uint32_t *win32, char *detail, size_t dn)
{
    Attrappe *a = (Attrappe *)ctx;
    a->letzter = *s;
    snprintf(a->start_kette, sizeof a->start_kette, "%s", s->kette_id != NULL ? s->kette_id : "");
    a->letzte_argc = s->argc;
    snprintf(a->start_version, sizeof a->start_version, "%s", s->cargo_pkg_version != NULL ? s->cargo_pkg_version : "");
    snprintf(a->start_ordner, sizeof a->start_ordner, "%s", s->cargo_manifest_dir != NULL ? s->cargo_manifest_dir : "");
    if (a->start_code != PSB_OK) {
        *win32 = 5;
        snprintf(detail, dn, "Attrappe");
        return a->start_code;
    }
    ++a->gestartet;
    return PSB_OK;
}

static void Fertig(Attrappe *a, psb_ende ende)
{
    psb_ergebnis e;
    unsigned char *aus = (unsigned char *)malloc(5);
    memset(&e, 0, sizeof e);
    e.ende = ende;
    e.exit_code = ende == PSB_ENDE_ABBRUCH ? 0xDEAD0003u : 0;
    e.alle_beendet = 1;
    e.ausgabe_erzeugt = 5;
    memcpy(aus, "Hallo", 5);
    psb_broker_job_fertig(a->br, &e, aus, 5);
}

static void A_Abbrechen(void *ctx)
{
    Attrappe *a = (Attrappe *)ctx;
    ++a->abgebrochen;
}

static void A_Warten(void *ctx, uint32_t ms)
{
    Attrappe *a = (Attrappe *)ctx;
    (void)ms;
    if (a->abgebrochen) {
        Fertig(a, PSB_ENDE_ABBRUCH);
    } else if (a->fertig_bei_warten) {
        Fertig(a, a->ende);
    }
}

static void DateienFrei(Attrappe *a)
{
    int i;
    for (i = 0; i < a->dateien; ++i) {
        free(a->ddaten[i]);
        a->ddaten[i] = NULL;
    }
    a->dateien = 0;
}

static psb_code A_KetteOeffnen(void *ctx, const char *kette_id, uint32_t *win32, char *detail, size_t dn)
{
    Attrappe *a = (Attrappe *)ctx;
    (void)win32;
    if (a->oeffnen_code != PSB_OK) {
        snprintf(detail, dn, "Attrappe: Aufraeumen");
        return a->oeffnen_code;
    }
    DateienFrei(a);
    a->kette_offen = 1;
    ++a->ketten_geoeffnet;
    snprintf(a->kette_id, sizeof a->kette_id, "%s", kette_id);
    return PSB_OK;
}

static int DateiIndex(const Attrappe *a, const char *name)
{
    int i;
    for (i = 0; i < a->dateien; ++i) {
        if (strcmp(a->dnamen[i], name) == 0) {
            return i;
        }
    }
    return -1;
}

static psb_code A_DateiSchreiben(void *ctx, const char *name, uint64_t offset, const unsigned char *d, size_t n,
                                 uint64_t *groesse, uint32_t *win32, char *detail, size_t dn)
{
    Attrappe *a = (Attrappe *)ctx;
    int i = DateiIndex(a, name);
    unsigned char *p;
    (void)win32;
    if (!a->kette_offen) {
        snprintf(detail, dn, "keine Kette");
        return PSB_E_STATE;
    }
    if (offset == 0) {
        if (i >= 0 || a->dateien == 8) {
            snprintf(detail, dn, "Datei vorhanden");
            return PSB_E_STATE;
        }
        i = a->dateien++;
        snprintf(a->dnamen[i], sizeof a->dnamen[i], "%s", name);
        a->ddaten[i] = NULL;
        a->dn[i] = 0;
    } else if (i < 0 || offset != a->dn[i]) {
        snprintf(detail, dn, "offset passt nicht");
        return PSB_E_STATE;
    }
    p = (unsigned char *)realloc(a->ddaten[i], a->dn[i] + n);
    if (p == NULL) {
        return PSB_E_SETUP;
    }
    memcpy(p + a->dn[i], d, n);
    a->ddaten[i] = p;
    a->dn[i] += n;
    *groesse = a->dn[i];
    return PSB_OK;
}

static psb_code A_DateiLesen(void *ctx, const char *name, uint64_t offset, size_t max, unsigned char **d, size_t *n,
                             uint64_t *groesse, char sha256[65], uint32_t *win32, char *detail, size_t dn)
{
    Attrappe *a = (Attrappe *)ctx;
    int i = DateiIndex(a, name);
    unsigned char h[32];
    size_t k;
    (void)win32;
    *d = NULL;
    *n = 0;
    if (i < 0) {
        snprintf(detail, dn, "Datei fehlt");
        return PSB_E_PATH;
    }
    if (offset > a->dn[i]) {
        snprintf(detail, dn, "offset hinter dem Ende");
        return PSB_E_LIMIT;
    }
    k = a->dn[i] - (size_t)offset;
    if (k > max) {
        k = max;
    }
    *d = (unsigned char *)malloc(k + 1);
    if (*d == NULL) {
        return PSB_E_SETUP;
    }
    memcpy(*d, a->ddaten[i] + offset, k);
    *n = k;
    *groesse = a->dn[i];
    A_Sha(NULL, a->ddaten[i], a->dn[i], h);
    psb_hex(h, 32, sha256);
    return PSB_OK;
}

static psb_code A_KetteSchliessen(void *ctx, uint32_t *win32, char *detail, size_t dn)
{
    Attrappe *a = (Attrappe *)ctx;
    (void)win32;
    DateienFrei(a);
    a->kette_offen = 0;
    ++a->ketten_geschlossen;
    if (a->schliessen_code != PSB_OK) {
        snprintf(detail, dn, "Attrappe: Ordner nicht loeschbar");
        return a->schliessen_code;
    }
    return PSB_OK;
}

static psb_backend Backend(Attrappe *a)
{
    psb_backend b;
    b.ctx = a;
    b.kette_oeffnen = A_KetteOeffnen;
    b.datei_schreiben = A_DateiSchreiben;
    b.datei_lesen = A_DateiLesen;
    b.kette_schliessen = A_KetteSchliessen;
    b.journal_anhaengen = A_Journal;
    b.journal_anlegen = A_Anlegen;
    b.ort = A_Ort;
    b.zufall = A_Zufall;
    b.sha256 = A_Sha;
    b.zeit = A_Zeit;
    b.starten = A_Starten;
    b.abbrechen = A_Abbrechen;
    b.warten = A_Warten;
    return b;
}

static int g_mit_shell = 0;   /* P-12: 1 = Profil shell verfuegbar */
static int g_mit_rustc = 0;   /* T-1b: 1 = Allowlist zusaetzlich mit rustc */

static psb_broker_konfig Konfig(void)
{
    psb_broker_konfig k;
    int i;
    memset(&k, 0, sizeof k);
    for (i = 0; i < 32; ++i) {
        k.token[i] = (unsigned char)(((i % 16) << 4) | (i % 16));
    }
    strcpy(k.konfig_sha256, SHA_LEER);
    k.max_wandzeit_ms = 60000;
    k.max_cpu_ms = 30000;
    k.max_prozesse = 8;
    k.max_speicher_prozess_mb = 512;
    k.max_speicher_job_mb = 1024;
    k.programme_n = 2;
    strcpy(k.programme[0], "hallo");
    strcpy(k.programme[1], "gcc");
    if (g_mit_rustc) {
        strcpy(k.programme[k.programme_n++], PSB_PROGRAMM_RUST);
    }
    if (g_mit_shell) {
        k.shell.verfuegbar = 1;
        k.shell.wandzeit_ms = 600000;
        k.shell.cpu_ms = 1200000;
        k.shell.prozesse = 64;
        k.shell.speicher_prozess_mb = 2048;
        k.shell.speicher_job_mb = 4096;
        k.shell.platte_mb = 4096;
        k.shell.ausgabe_kb = 128;
    }
    return k;
}

/* Sendet eine Anfrage, liefert die Flags und kopiert die Antwort nach antwort (nullterminiert). */
static int Senden(psb_broker *br, const char *anfrage, char *antwort, size_t an)
{
    unsigned char *aus = NULL;
    size_t n = 0;
    int f = psb_verarbeiten(br, (const unsigned char *)anfrage, strlen(anfrage), &aus, &n);
    if (aus != NULL && n < an) {
        memcpy(antwort, aus, n);
        antwort[n] = '\0';
    } else {
        antwort[0] = '\0';
    }
    free(aus);
    return f;
}

static char g_anfrage[4096];

static char g_anker[512];   /* "" oder ,"anker":{...} fuer Hello */

static const char *Hello(int id, const char *token)
{
    snprintf(g_anfrage, sizeof g_anfrage,
             "{\"v\":3,\"id\":%d,\"op\":\"hello\",\"args\":{\"proto_min\":3,\"proto_max\":3,\"client\":\"t\","
             "\"token\":\"%s\"%s}}",
             id, token, g_anker);
    return g_anfrage;
}

/* Wert eines Textfelds "name":"..." aus einer Antwort (erstes Vorkommen). */
static const char *Wert(const char *ant, const char *name, char *ziel, size_t n)
{
    char muster[64];
    const char *p, *e;
    snprintf(muster, sizeof muster, "\"%s\":\"", name);
    p = strstr(ant, muster);
    ziel[0] = '\0';
    if (p == NULL) {
        return ziel;
    }
    p += strlen(muster);
    e = strchr(p, '"');
    if (e == NULL || (size_t)(e - p) >= n) {
        return ziel;
    }
    memcpy(ziel, p, (size_t)(e - p));
    ziel[e - p] = '\0';
    return ziel;
}

/* Anfrage mit Freigabe-Bindung */
static const char *Bindung(int id, const char *op, const char *nonce, const char *befund, const char *extra)
{
    snprintf(g_anfrage, sizeof g_anfrage,
             "{\"v\":3,\"id\":%d,\"op\":\"%s\",\"args\":{\"approval_id\":\"9\",\"nonce\":\"%s\","
             "\"befund_sha256\":\"%s\"%s}}",
             id, op, nonce, befund, extra);
    return g_anfrage;
}

static const char *AbgleichEnde(int id, unsigned long long n, const char *sha)
{
    snprintf(g_anfrage, sizeof g_anfrage,
             "{\"v\":3,\"id\":%d,\"op\":\"abgleich_ende\",\"args\":{\"n\":%llu,\"sha256\":\"%s\"}}", id, n, sha);
    return g_anfrage;
}

/* Journalposition aus der Huelle einer Antwort */
static unsigned long long JN(const char *ant, char sha[65])
{
    const char *p = strstr(ant, "\"journal\":{\"n\":");
    unsigned long long n = 0;
    char w[65];
    if (p == NULL) {
        return 0;
    }
    n = strtoull(p + 15, NULL, 10);
    if (sha != NULL) {
        Wert(p, "sha256", w, sizeof w);
        memcpy(sha, w, 65);
    }
    return n;
}

static const char *Start(int id, const char *job, const char *programm, const char *extra)
{
    snprintf(g_anfrage, sizeof g_anfrage,
             "{\"v\":3,\"id\":%d,\"op\":\"start\",\"args\":{\"job_id\":\"%s\",\"approval_id\":\"17\","
             "\"profil\":\"nachweis\",\"programm\":\"%s\",\"argv\":[\"a\",\"b c\"]%s,\"warten\":\"hauptprozess\"}}",
             id, job, programm, extra);
    return g_anfrage;
}

static const char *Op(int id, const char *op, const char *job, const char *extra)
{
    snprintf(g_anfrage, sizeof g_anfrage, "{\"v\":3,\"id\":%d,\"op\":\"%s\",\"args\":{\"job_id\":\"%s\"%s}}", id, op,
             job, extra);
    return g_anfrage;
}

static int Enthaelt(const char *s, const char *teil)
{
    return strstr(s, teil) != NULL;
}

static psb_broker *NeuV(Attrappe *a, int vorhanden, const char *journal, size_t n, char *fehler, size_t fn)
{
    psb_broker_konfig k = Konfig();
    psb_backend b = Backend(a);
    if (journal != NULL && journal != a->journal) {
        memcpy(a->journal, journal, n);
        a->journal_n = n;
    }
    a->br = psb_broker_neu(&k, &b, vorhanden, journal, n, fehler, fn);
    return a->br;
}

/* Broker mit vorhandenem Journal (n > 0) */
static psb_broker *Neu(Attrappe *a, const char *journal, size_t n, char *fehler, size_t fn)
{
    return NeuV(a, 1, journal, n, fehler, fn);
}

static unsigned g_nonce = 0;
static const char *Nonce(char ziel[33])
{
    snprintf(ziel, 33, "%032x", ++g_nonce);
    return ziel;
}

/* Neuer Broker ohne Journal bis zum Betrieb: hello, journal_anlegen (Genesis mit Freigabe), abgleich_ende.
 * *id ist danach die naechste Anfrage-id. */
static psb_broker *Betrieb(Attrappe *a, int *id)
{
    char f[256], ant[8192], befund[65], sha[65], non[33];
    unsigned long long n;
    psb_broker *br = NeuV(a, 0, NULL, 0, f, sizeof f);
    PRUEFE(br != NULL && strcmp(f, "ohne_journal") == 0);
    if (br == NULL) {
        return NULL;
    }
    g_anker[0] = '\0';
    *id = 1;
    PRUEFE(Senden(br, Hello((*id)++, TOKEN), ant, sizeof ant) == 0 && Enthaelt(ant, "\"modus\":\"ohne_journal\""));
    Wert(ant, "befund_sha256", befund, sizeof befund);
    PRUEFE(Senden(br, Bindung((*id)++, "journal_anlegen", Nonce(non), befund, ""), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"modus\":\"abgleich\""));
    n = JN(ant, sha);
    PRUEFE(n == 1);
    PRUEFE(Senden(br, AbgleichEnde((*id)++, n, sha), ant, sizeof ant) == 0 && Enthaelt(ant, "\"modus\":\"bereit\""));
    return br;
}

/* Anker = Ende des Journals der Attrappe (so wie das Harness es nach der letzten Antwort kennt). */
static void AnkerAusJournal(const Attrappe *a, unsigned long long bis)
{
    unsigned char h[32];
    char hex[65], id[65];
    const char *p = a->journal, *letzte = a->journal;
    unsigned long long nr = 0;
    size_t len = 0;
    while (p < a->journal + a->journal_n && nr < bis) {
        const char *nl = memchr(p, '\n', (size_t)(a->journal + a->journal_n - p));
        letzte = p;
        len = (size_t)(nl - p);
        p = nl + 1;
        ++nr;
    }
    A_Sha(NULL, letzte, len, h);
    psb_hex(h, 32, hex);
    Wert(a->journal, "broker_id", id, sizeof id);
    snprintf(g_anker, sizeof g_anker, ",\"anker\":{\"broker_id\":\"%s\",\"n\":%llu,\"sha256\":\"%s\"}", id, nr, hex);
}

/* Neustart mit dem Journal der Attrappe src: hello mit Anker (Ende), abgleich_ende. */
static psb_broker *Neustart(Attrappe *src, Attrappe *a, int *id, char *ant, size_t an)
{
    char f[256], sha[65];
    unsigned long long n;
    psb_broker *br = Neu(a, src->journal, src->journal_n, f, sizeof f);
    PRUEFE(br != NULL && strcmp(f, "abgleich") == 0);
    if (br == NULL) {
        return NULL;
    }
    AnkerAusJournal(a, ~0ULL);
    *id = 1;
    PRUEFE(Senden(br, Hello((*id)++, TOKEN), ant, an) == 0 && Enthaelt(ant, "\"modus\":\"abgleich\""));
    n = JN(ant, sha);
    PRUEFE(Senden(br, AbgleichEnde((*id)++, n, sha), ant, an) == 0);
    g_anker[0] = '\0';
    return br;
}

/* ------------------------------------------------------------------------------------------ */
/* P-02                                                                                       */
/* ------------------------------------------------------------------------------------------ */
static void TestGrundlagen(void)
{
    unsigned char kopf[4];
    uint32_t l = 0;
    char b64[64];
    static const struct {
        const char *ein, *aus;
    } rfc[] = {{"", ""},         {"f", "Zg=="},       {"fo", "Zm8="},        {"foo", "Zm9v"},
               {"foob", "Zm9vYg=="}, {"fooba", "Zm9vYmE="}, {"foobar", "Zm9vYmFy"}};
    size_t i;
    psb_rahmen_kopf(65536, kopf);
    PRUEFE(kopf[0] == 0 && kopf[1] == 0 && kopf[2] == 1 && kopf[3] == 0);
    PRUEFE(psb_rahmen_laenge(kopf, &l) == PSB_OK && l == 65536);
    psb_rahmen_kopf(65537, kopf);
    PRUEFE(psb_rahmen_laenge(kopf, &l) == PSB_E_FRAME);
    psb_rahmen_kopf(1, kopf);
    PRUEFE(psb_rahmen_laenge(kopf, &l) == PSB_E_FRAME);
    psb_rahmen_kopf(0, kopf);
    PRUEFE(psb_rahmen_laenge(kopf, &l) == PSB_E_FRAME);
    psb_rahmen_kopf(2, kopf);
    PRUEFE(psb_rahmen_laenge(kopf, &l) == PSB_OK && l == 2);
    kopf[0] = 0xFF;
    kopf[1] = 0xFF;
    kopf[2] = 0xFF;
    kopf[3] = 0xFF;
    PRUEFE(psb_rahmen_laenge(kopf, &l) == PSB_E_FRAME);
    for (i = 0; i < sizeof rfc / sizeof rfc[0]; ++i) {
        PRUEFE(psb_base64((const unsigned char *)rfc[i].ein, strlen(rfc[i].ein), b64) == strlen(rfc[i].aus));
        PRUEFE(strcmp(b64, rfc[i].aus) == 0);
    }
    PRUEFE(psb_job_id_gueltig(JOB, 36) == 1);
    PRUEFE(psb_job_id_gueltig("3F2B8C1E-4D5A-4B6C-9E7F-0A1B2C3D4E5F", 36) == 0);
    PRUEFE(psb_programmname_gueltig("hallo", 5) == 1);
    PRUEFE(psb_programmname_gueltig("hallo.exe", 9) == 0);
    PRUEFE(psb_programmname_gueltig("..", 2) == 0);
    PRUEFE(psb_approval_id_gueltig("a b", 3) == 0);
    /* Rahmen ausserhalb der Grenzen direkt an psb_anfrage_lesen */
    {
        psb_anfrage a;
        char d[64];
        unsigned char *gross = (unsigned char *)calloc(1, PSB_MAX_NACHRICHT + 1);
        PRUEFE(psb_anfrage_lesen((const unsigned char *)"{", 1, &a, d, sizeof d) == PSB_E_FRAME);
        PRUEFE(gross != NULL && psb_anfrage_lesen(gross, PSB_MAX_NACHRICHT + 1, &a, d, sizeof d) == PSB_E_FRAME);
        free(gross);
    }
}

/* ------------------------------------------------------------------------------------------ */
/* P-03 Sitzung                                                                               */
/* ------------------------------------------------------------------------------------------ */
static const char *RecoverAnfrage(int id, const char *job, const char *nonce, const char *befund)
{
    snprintf(g_anfrage, sizeof g_anfrage,
             "{\"v\":3,\"id\":%d,\"op\":\"recover\",\"args\":{\"job_id\":\"%s\",\"grund\":\"geprueft\","
             "\"approval_id\":\"9\",\"nonce\":\"%s\",\"befund_sha256\":\"%s\"}}",
             id, job, nonce, befund);
    return g_anfrage;
}

static void TestSitzung(void)
{
    static Attrappe a;
    char f[256], ant[8192];
    char falsch[65];
    psb_broker *br;
    memset(&a, 0, sizeof a);
    g_anker[0] = '\0';
    br = NeuV(&a, 0, NULL, 0, f, sizeof f);
    PRUEFE(br != NULL);
    if (br == NULL) {
        return;
    }
    /* Ohne hello: E_SEQUENCE, trennen */
    PRUEFE(Senden(br, Op(1, "status", JOB, ""), ant, sizeof ant) == PSB_F_TRENNEN);
    PRUEFE(Enthaelt(ant, "\"code\":\"E_SEQUENCE\""));
    /* falsche id */
    psb_sitzung_neu(br);
    PRUEFE(Senden(br, Hello(2, TOKEN), ant, sizeof ant) == PSB_F_TRENNEN);
    PRUEFE(Enthaelt(ant, "E_SEQUENCE"));
    /* richtig; jede Antwort traegt die Journalposition */
    psb_sitzung_neu(br);
    PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0);
    PRUEFE(Enthaelt(ant, "\"ok\":true") && Enthaelt(ant, "\"modus\":\"ohne_journal\"") &&
           Enthaelt(ant, "\"programme\":[\"hallo\",\"gcc\"]") && Enthaelt(ant, "\"journal\":{\"n\":0,"));
    PRUEFE(!Enthaelt(ant, TOKEN));
    /* hello doppelt */
    PRUEFE(Senden(br, Hello(2, TOKEN), ant, sizeof ant) == PSB_F_TRENNEN && Enthaelt(ant, "E_SEQUENCE"));
    /* id-Luecke und Wiederholung */
    psb_sitzung_neu(br);
    PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0);
    PRUEFE(Senden(br, Op(3, "status", JOB, ""), ant, sizeof ant) == PSB_F_TRENNEN && Enthaelt(ant, "E_SEQUENCE"));
    psb_sitzung_neu(br);
    PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0);
    PRUEFE(Senden(br, Op(1, "status", JOB, ""), ant, sizeof ant) == PSB_F_TRENNEN && Enthaelt(ant, "E_SEQUENCE"));
    /* Schemafehler: id 0, trennen */
    psb_sitzung_neu(br);
    PRUEFE(Senden(br, "{\"v\":3,\"id\":1,\"op\":\"hello\",\"args\":{}}", ant, sizeof ant) == PSB_F_TRENNEN);
    PRUEFE(Enthaelt(ant, "\"id\":0") && Enthaelt(ant, "E_SCHEMA"));
    /* Downgrade: psb/1 wird abgelehnt (Huelle und Protokollbereich) */
    psb_sitzung_neu(br);
    PRUEFE(Senden(br, "{\"v\":1,\"id\":1,\"op\":\"hello\",\"args\":{\"proto_min\":1,\"proto_max\":1,\"client\":\"t\","
                      "\"token\":\"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff\"}}",
                  ant, sizeof ant) == PSB_F_TRENNEN);
    PRUEFE(Enthaelt(ant, "E_VERSION"));
    psb_sitzung_neu(br);
    PRUEFE(Senden(br, "{\"v\":3,\"id\":1,\"op\":\"hello\",\"args\":{\"proto_min\":1,\"proto_max\":1,\"client\":\"t\","
                      "\"token\":\"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff\"}}",
                  ant, sizeof ant) == PSB_F_TRENNEN);
    PRUEFE(Enthaelt(ant, "E_VERSION"));
    /* Rahmenfehler */
    {
        unsigned char *aus = NULL;
        size_t n = 0;
        PRUEFE(psb_rahmenfehler(br, "zu lang", &aus, &n) == PSB_F_TRENNEN);
        PRUEFE(aus != NULL && Enthaelt((const char *)aus, "E_FRAME"));
        free(aus);
    }
    /* falsches Token: E_AUTH, Broker beendet sich; ein Zeichen Unterschied genuegt */
    psb_sitzung_neu(br);
    memcpy(falsch, TOKEN, sizeof falsch);
    falsch[63] = falsch[63] == 'f' ? 'e' : 'f';
    PRUEFE(Senden(br, Hello(1, falsch), ant, sizeof ant) == (PSB_F_TRENNEN | PSB_F_BEENDEN));
    PRUEFE(Enthaelt(ant, "E_AUTH") && !Enthaelt(ant, TOKEN));
    psb_broker_frei(br);
}

/* ------------------------------------------------------------------------------------------ */
/* P-04 / P-05 Slot                                                                           */
/* ------------------------------------------------------------------------------------------ */
static void TestSlot(void)
{
    static Attrappe a;
    char ant[8192], non[33];
    psb_broker *br;
    int id = 1;
    memset(&a, 0, sizeof a);
    br = Betrieb(&a, &id);
    PRUEFE(br != NULL);
    if (br == NULL) {
        return;
    }
    /* E_PATH, E_LIMIT vor jedem Journal-Eintrag */
    PRUEFE(Senden(br, Start(id++, JOB, "cmd", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH"));
    PRUEFE(Senden(br, Start(id++, JOB, "hallo", ",\"grenzen\":{\"prozesse\":9}"), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_LIMIT"));
    PRUEFE(Senden(br, Start(id++, JOB, "hallo", ",\"grenzen\":{\"speicher_job_mb\":100,\"speicher_prozess_mb\":200}"),
                  ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_LIMIT"));
    PRUEFE(a.zeilen == 1);   /* nur "oeffnen" (Genesis kommt ueber journal_anlegen) */
    PRUEFE(JN(ant, NULL) == 2);
    /* unbekannter Auftrag */
    PRUEFE(Senden(br, Op(id++, "status", JOB, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_UNKNOWN_JOB"));
    /* Start: wirksame Grenzen = Obergrenzen, ausser den gesetzten */
    PRUEFE(Senden(br, Start(id++, JOB, "hallo", ",\"grenzen\":{\"prozesse\":2}"), ant, sizeof ant) == 0);
    PRUEFE(Enthaelt(ant, "\"zustand\":\"laeuft\"") && JN(ant, NULL) == 3);
    PRUEFE(a.gestartet == 1 && a.letzter.prozesse == 2 && a.letzter.wandzeit_ms == 60000 && a.letzte_argc == 2);
    PRUEFE(a.zeilen == 2 && Enthaelt(a.journal, "\"art\":\"start\""));
    /* zweiter Start: BUSY, nie parallel */
    PRUEFE(Senden(br, Start(id++, JOB2, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "\"code\":\"BUSY\""));
    PRUEFE(a.gestartet == 1);
    /* Ausgabe und Freigabe vor dem Ende: E_STATE */
    PRUEFE(Senden(br, Op(id++, "output", JOB, ",\"offset\":0,\"laenge\":10"), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_STATE"));
    PRUEFE(Senden(br, Op(id++, "release", JOB, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    /* wait ohne Ende */
    PRUEFE(Senden(br, Op(id++, "wait", JOB, ",\"timeout_ms\":10"), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"zustand\":\"laeuft\""));
    /* wait mit Ende */
    a.fertig_bei_warten = 1;
    a.ende = PSB_ENDE_NORMAL;
    PRUEFE(Senden(br, Op(id++, "wait", JOB, ",\"timeout_ms\":10"), ant, sizeof ant) == 0);
    PRUEFE(Enthaelt(ant, "\"zustand\":\"beendet\"") && Enthaelt(ant, "\"ende\":\"normal\"") &&
           Enthaelt(ant, "\"ausgabe_gespeichert\":5") && JN(ant, NULL) == 4);
    PRUEFE(Enthaelt(a.journal, "\"art\":\"ende\""));
    /* cancel nach Ende: E_STATE */
    PRUEFE(Senden(br, Op(id++, "cancel", JOB, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    /* output in Stuecken */
    PRUEFE(Senden(br, Op(id++, "output", JOB, ",\"offset\":0,\"laenge\":3"), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"daten_b64\":\"SGFs\""));
    PRUEFE(Senden(br, Op(id++, "output", JOB, ",\"offset\":3,\"laenge\":3"), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"daten_b64\":\"bG8=\""));
    PRUEFE(Senden(br, Op(id++, "output", JOB, ",\"offset\":5,\"laenge\":3"), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"daten_b64\":\"\""));
    PRUEFE(Senden(br, Op(id++, "output", JOB, ",\"offset\":6,\"laenge\":3"), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_LIMIT"));
    /* release */
    PRUEFE(Senden(br, Op(id++, "release", JOB, ""), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"zustand\":\"freigegeben\"") && JN(ant, NULL) == 5);
    PRUEFE(psb_broker_slot(br) == PSB_SLOT_FREI);
    /* dieselbe job_id nie wieder */
    PRUEFE(Senden(br, Start(id++, JOB, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_DUPLICATE"));
    /* recover ausserhalb recovery */
    PRUEFE(Senden(br, RecoverAnfrage(id++, JOB, Nonce(non), SHA_LEER), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_STATE"));
    /* Operationen des Abgleichs und der Genesis sind im Betrieb nicht erlaubt */
    PRUEFE(Senden(br, AbgleichEnde(id++, 5, SHA_LEER), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    PRUEFE(Senden(br, Bindung(id++, "journal_anlegen", Nonce(non), SHA_LEER, ""), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_STATE"));

    /* P-05 Abbruch durch Auftrag */
    a.fertig_bei_warten = 0;
    PRUEFE(Senden(br, Start(id++, JOB2, "gcc", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "laeuft"));
    PRUEFE(Senden(br, Op(id++, "cancel", JOB2, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "\"zustand\":\"bricht_ab\""));
    PRUEFE(a.abgebrochen == 1);
    PRUEFE(Senden(br, Op(id++, "cancel", JOB2, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "bricht_ab"));
    PRUEFE(a.abgebrochen == 1);   /* nur einmal gemeldet */
    PRUEFE(Senden(br, Op(id++, "wait", JOB2, ",\"timeout_ms\":10"), ant, sizeof ant) == 0);
    PRUEFE(Enthaelt(ant, "\"ende\":\"abbruch\"") && Enthaelt(ant, "\"abbruch\":\"auftrag\""));
    PRUEFE(Senden(br, Op(id++, "release", JOB2, ""), ant, sizeof ant) == 0);

    /* P-05 Verbindungsverlust (PE-2): Auftrag wird abgebrochen, Ergebnis bleibt fuer die neue Sitzung */
    {
        const char *job3 = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
        a.abgebrochen = 0;
        PRUEFE(Senden(br, Start(id++, job3, "hallo", ""), ant, sizeof ant) == 0);
        AnkerAusJournal(&a, ~0ULL);   /* Anker des Harness: nach start */
        psb_broker_abbrechen(br, PSB_ABBRUCH_VERBINDUNG);
        PRUEFE(a.abgebrochen == 1 && psb_broker_slot(br) == PSB_SLOT_BRICHT_AB);
        A_Warten(&a, 10);
        PRUEFE(psb_broker_slot(br) == PSB_SLOT_BEENDET);
        psb_sitzung_neu(br);
        id = 1;
        /* Anker hinter dem Journalende (ende wurde ohne Verbindung geschrieben) ist in Ordnung */
        PRUEFE(Senden(br, Hello(id++, TOKEN), ant, sizeof ant) == 0 && Enthaelt(ant, "\"modus\":\"bereit\""));
        PRUEFE(Senden(br, Op(id++, "status", job3, ""), ant, sizeof ant) == 0 &&
               Enthaelt(ant, "\"abbruch\":\"verbindung\""));
        PRUEFE(Enthaelt(a.journal, "\"abbruch\":\"verbindung\""));
        /* Neue Sitzung ohne Anker im Betrieb: Integritaet */
        psb_sitzung_neu(br);
        g_anker[0] = '\0';
        id = 1;
        PRUEFE(Senden(br, Hello(id++, TOKEN), ant, sizeof ant) == 0 && Enthaelt(ant, "\"modus\":\"integritaet\"") &&
               Enthaelt(ant, "\"grund\":\"anker_fehlt\""));
        PRUEFE(Senden(br, Op(id++, "status", job3, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_INTEGRITAET"));
    }
    psb_broker_frei(br);
}

/* ------------------------------------------------------------------------------------------ */
/* P-06 Journal                                                                               */
/* ------------------------------------------------------------------------------------------ */
static void TestJournal(void)
{
    static Attrappe a, b, c;
    char f[256], ant[8192], befund[65], non[33];
    psb_broker *br;
    char *kopie;
    size_t n;
    int id = 1;
    memset(&a, 0, sizeof a);
    br = Betrieb(&a, &id);
    PRUEFE(br != NULL);
    if (br == NULL) {
        return;
    }
    PRUEFE(Senden(br, Start(id++, JOB, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "laeuft"));
    /* "Absturz": der Broker verschwindet ohne ende/release */
    psb_broker_frei(br);

    /* Neustart mit demselben Journal: zuerst Abgleich (nichts wird geschrieben), dann recovery */
    memset(&b, 0, sizeof b);
    br = Neu(&b, a.journal, a.journal_n, f, sizeof f);
    PRUEFE(br != NULL && strcmp(f, "abgleich") == 0 && psb_broker_slot(br) == PSB_SLOT_RECOVERY);
    if (br == NULL) {
        return;
    }
    PRUEFE(b.zeilen == 0);
    AnkerAusJournal(&b, ~0ULL);
    id = 1;
    PRUEFE(Senden(br, Hello(id++, TOKEN), ant, sizeof ant) == 0 && Enthaelt(ant, "\"modus\":\"abgleich\""));
    PRUEFE(Senden(br, Start(id++, JOB2, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_MODUS"));
    {
        char sha[65];
        unsigned long long jn = JN(ant, sha);
        PRUEFE(Senden(br, AbgleichEnde(id++, jn, SHA_LEER), ant, sizeof ant) == 0 && Enthaelt(ant, "E_FREIGABE"));
        PRUEFE(Senden(br, AbgleichEnde(id++, jn, sha), ant, sizeof ant) == 0);
    }
    PRUEFE(Enthaelt(ant, "\"modus\":\"recovery\"") && Enthaelt(ant, "\"offener_job\":\"3f2b8c1e") &&
           Enthaelt(ant, "\"offener_zustand\":\"gestartet\"") && b.zeilen == 1);
    Wert(ant, "befund_sha256", befund, sizeof befund);
    /* nichts ausser recover, und nie automatisch wiederholen */
    PRUEFE(Senden(br, Start(id++, JOB2, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_RECOVERY"));
    PRUEFE(Senden(br, Op(id++, "status", JOB, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_RECOVERY"));
    PRUEFE(b.gestartet == 0);
    PRUEFE(Senden(br, RecoverAnfrage(id++, JOB2, Nonce(non), befund), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_UNKNOWN_JOB"));
    /* recover nur mit passendem Befund */
    PRUEFE(Senden(br, RecoverAnfrage(id++, JOB, Nonce(non), SHA_LEER), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_FREIGABE"));
    PRUEFE(Senden(br, RecoverAnfrage(id++, JOB, Nonce(non), befund), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"modus\":\"bereit\""));
    PRUEFE(Enthaelt(b.journal, non) && Enthaelt(b.journal, befund));
    PRUEFE(psb_broker_slot(br) == PSB_SLOT_FREI);
    PRUEFE(Senden(br, Start(id++, JOB, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_DUPLICATE"));
    PRUEFE(Senden(br, Start(id++, JOB2, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "laeuft"));
    PRUEFE(b.gestartet == 1);
    b.fertig_bei_warten = 1;
    PRUEFE(Senden(br, Op(id++, "wait", JOB2, ",\"timeout_ms\":5"), ant, sizeof ant) == 0 && Enthaelt(ant, "beendet"));
    psb_broker_frei(br);   /* Absturz nach ende, vor release */

    /* Neustart: recovery mit offener_zustand beendet; die Kette ueber alle Zeilen ist gueltig */
    memset(&c, 0, sizeof c);
    br = Neustart(&b, &c, &id, ant, sizeof ant);
    PRUEFE(br != NULL);
    if (br != NULL) {
        PRUEFE(Enthaelt(ant, "\"offener_zustand\":\"beendet\""));
        psb_broker_frei(br);
    }

    /* Manipulationen werden erkannt */
    n = b.journal_n;
    kopie = (char *)malloc(n + 1);
    memcpy(kopie, b.journal, n);
    kopie[n] = '\0';
    {
        char *p = strstr(kopie, "\"programm\":\"hallo\"");
        PRUEFE(p != NULL);
        if (p != NULL) {
            p[12] = 'g';   /* "gallo" */
            memset(&c, 0, sizeof c);
            PRUEFE(Neu(&c, kopie, n, f, sizeof f) == NULL && Enthaelt(f, "Hash-Kette"));
            p[12] = 'h';
        }
    }
    /* Zeile entfernt */
    {
        char *zweite = strchr(kopie, '\n') + 1;
        char *dritte = strchr(zweite, '\n') + 1;
        char *ohne = (char *)malloc(n);
        size_t l1 = (size_t)(zweite - kopie), rest = n - (size_t)(dritte - kopie);
        memcpy(ohne, kopie, l1);
        memcpy(ohne + l1, dritte, rest);
        memset(&c, 0, sizeof c);
        PRUEFE(Neu(&c, ohne, l1 + rest, f, sizeof f) == NULL);
        free(ohne);
    }
    /* Genesis nicht in Zeile 1: erste Zeile entfernt und Kette neu: abgelehnt (Nummer/Kette) */
    {
        char *zweite = strchr(kopie, '\n') + 1;
        memset(&c, 0, sizeof c);
        PRUEFE(Neu(&c, zweite, n - (size_t)(zweite - kopie), f, sizeof f) == NULL);
    }
    /* unvollstaendige letzte Zeile (Absturz beim Schreiben) */
    memset(&c, 0, sizeof c);
    PRUEFE(Neu(&c, kopie, n - 1, f, sizeof f) == NULL && Enthaelt(f, "unvollstaendig"));
    memset(&c, 0, sizeof c);
    PRUEFE(Neu(&c, kopie, n - 10, f, sizeof f) == NULL);
    /* doppelte Schluessel in einer Zeile */
    {
        const char *z = "{\"n\":1,\"n\":1,\"vor\":\"0000000000000000000000000000000000000000000000000000000000000000\","
                        "\"zeit\":\"2026-12-08T00:00:00.000Z\",\"art\":\"oeffnen\",\"konfig_sha256\":\"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\",\"broker\":\"0.3.0\"}\n";
        memset(&c, 0, sizeof c);
        PRUEFE(Neu(&c, z, strlen(z), f, sizeof f) == NULL);
    }
    /* unbekanntes Feld */
    {
        const char *z = "{\"n\":1,\"vor\":\"0000000000000000000000000000000000000000000000000000000000000000\","
                        "\"zeit\":\"2026-12-08T00:00:00.000Z\",\"art\":\"oeffnen\",\"konfig_sha256\":\"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\",\"broker\":\"0.3.0\",\"x\":1}\n";
        memset(&c, 0, sizeof c);
        PRUEFE(Neu(&c, z, strlen(z), f, sizeof f) == NULL);
    }
    /* gueltige psb/1-Zeile wird gelesen, fuehrt aber in den Integritaetsmodus (Migration noetig) */
    {
        const char *z = "{\"n\":1,\"vor\":\"0000000000000000000000000000000000000000000000000000000000000000\","
                        "\"zeit\":\"2026-12-08T00:00:00.000Z\",\"art\":\"oeffnen\",\"konfig_sha256\":\"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\",\"broker\":\"0.3.0\"}\n";
        memset(&c, 0, sizeof c);
        br = Neu(&c, z, strlen(z), f, sizeof f);
        PRUEFE(br != NULL && strcmp(f, "integritaet") == 0);
        psb_broker_frei(br);
    }
    free(kopie);
}

/* ------------------------------------------------------------------------------------------ */
/* P-07 Journal nicht schreibbar                                                              */
/* ------------------------------------------------------------------------------------------ */
static void TestJournalKaputt(void)
{
    static Attrappe a;
    char f[256], ant[8192], befund[65], non[33], sha[65];
    psb_broker *br;
    int id;
    /* Genesis scheitert: E_INTERNAL, beenden */
    memset(&a, 0, sizeof a);
    a.anlegen_kaputt = 1;
    g_anker[0] = '\0';
    br = NeuV(&a, 0, NULL, 0, f, sizeof f);
    PRUEFE(br != NULL);
    if (br != NULL) {
        PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0);
        Wert(ant, "befund_sha256", befund, sizeof befund);
        PRUEFE(Senden(br, Bindung(2, "journal_anlegen", Nonce(non), befund, ""), ant, sizeof ant) ==
               (PSB_F_TRENNEN | PSB_F_BEENDEN));
        PRUEFE(Enthaelt(ant, "E_INTERNAL") && psb_broker_kaputt(br));
        psb_broker_frei(br);
    }
    /* "oeffnen" nach dem Abgleich scheitert: E_INTERNAL, beenden */
    memset(&a, 0, sizeof a);
    a.journal_kaputt_ab = 1;
    br = NeuV(&a, 0, NULL, 0, f, sizeof f);
    PRUEFE(br != NULL);
    if (br != NULL) {
        PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0);
        Wert(ant, "befund_sha256", befund, sizeof befund);
        PRUEFE(Senden(br, Bindung(2, "journal_anlegen", Nonce(non), befund, ""), ant, sizeof ant) == 0);
        PRUEFE(Senden(br, AbgleichEnde(3, JN(ant, sha), sha), ant, sizeof ant) == (PSB_F_TRENNEN | PSB_F_BEENDEN));
        PRUEFE(Enthaelt(ant, "E_INTERNAL") && psb_broker_kaputt(br));
        psb_broker_frei(br);
    }
    /* "start" scheitert: E_INTERNAL, beenden, kein Prozess */
    memset(&a, 0, sizeof a);
    a.journal_kaputt_ab = 2;
    br = Betrieb(&a, &id);
    PRUEFE(br != NULL);
    if (br != NULL) {
        PRUEFE(Senden(br, Start(id++, JOB, "hallo", ""), ant, sizeof ant) == (PSB_F_TRENNEN | PSB_F_BEENDEN));
        PRUEFE(Enthaelt(ant, "E_INTERNAL") && a.gestartet == 0 && psb_broker_kaputt(br));
        psb_broker_frei(br);
    }
    /* "ende" scheitert: Broker kaputt, wait meldet E_INTERNAL und beendet */
    memset(&a, 0, sizeof a);
    a.journal_kaputt_ab = 3;
    br = Betrieb(&a, &id);
    PRUEFE(br != NULL);
    if (br != NULL) {
        PRUEFE(Senden(br, Start(id++, JOB, "hallo", ""), ant, sizeof ant) == 0 && a.gestartet == 1);
        a.fertig_bei_warten = 1;
        PRUEFE(Senden(br, Op(id++, "wait", JOB, ",\"timeout_ms\":5"), ant, sizeof ant) == (PSB_F_TRENNEN | PSB_F_BEENDEN));
        PRUEFE(Enthaelt(ant, "E_INTERNAL"));
        PRUEFE(Senden(br, Op(id++, "status", JOB, ""), ant, sizeof ant) == (PSB_F_TRENNEN | PSB_F_BEENDEN));
        psb_broker_frei(br);
    }
    /* Start scheitert im Backend: Journal ende(startfehler)+release, Slot frei, job_id gesperrt */
    memset(&a, 0, sizeof a);
    a.start_code = PSB_E_START;
    br = Betrieb(&a, &id);
    PRUEFE(br != NULL);
    if (br != NULL) {
        PRUEFE(Senden(br, Start(id++, JOB, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "\"code\":\"E_START\"") &&
               Enthaelt(ant, "\"win32\":5") && JN(ant, NULL) == 5);
        PRUEFE(psb_broker_slot(br) == PSB_SLOT_FREI && Enthaelt(a.journal, "startfehler") &&
               Enthaelt(a.journal, "\"art\":\"release\""));
        a.start_code = PSB_E_PATH;
        PRUEFE(Senden(br, Start(id++, JOB, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_DUPLICATE"));
        PRUEFE(Senden(br, Start(id++, JOB2, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "\"code\":\"E_PATH\""));
        psb_broker_frei(br);
    }
}

/* ------------------------------------------------------------------------------------------ */
/* P-09 psb/2: Genesis, Anker, Integritaet, gebundene Freigaben (S3-1 A-F, X1-X4)             */
/* ------------------------------------------------------------------------------------------ */
static void TestIntegritaet(void)
{
    static Attrappe a, b, c;
    char f[256], ant[8192], befund[65], befund2[65], non[33], non2[33], sha[65], id_alt[65];
    psb_broker *br;
    int id;
    unsigned long long n;

    /* A: ohne Journal wird nichts angelegt; Betrieb erst nach Genesis mit Freigabe */
    memset(&a, 0, sizeof a);
    g_anker[0] = '\0';
    br = NeuV(&a, 0, NULL, 0, f, sizeof f);
    PRUEFE(br != NULL && a.journal_n == 0);
    if (br == NULL) {
        return;
    }
    id = 1;
    PRUEFE(Senden(br, Hello(id++, TOKEN), ant, sizeof ant) == 0 && Enthaelt(ant, "\"modus\":\"ohne_journal\"") &&
           Enthaelt(ant, "\"broker_id\":\"-\"") && Enthaelt(ant, "\"ort\":\"vol:0000002a"));
    Wert(ant, "befund_sha256", befund, sizeof befund);
    PRUEFE(Senden(br, Start(id++, JOB, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_MODUS"));
    PRUEFE(Senden(br, Op(id++, "journal_lesen", JOB, ""), ant, sizeof ant) == PSB_F_TRENNEN);   /* Schema */
    psb_sitzung_neu(br);
    id = 1;
    PRUEFE(Senden(br, Hello(id++, TOKEN), ant, sizeof ant) == 0);
    PRUEFE(Senden(br, Bindung(id++, "journal_anlegen", Nonce(non), SHA_LEER, ""), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_FREIGABE") && a.angelegt == 0);
    PRUEFE(Senden(br, Bindung(id++, "journal_anlegen", Nonce(non), befund, ""), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"modus\":\"abgleich\"") && a.angelegt == 1 && a.archiviert == 0);
    PRUEFE(Enthaelt(a.journal, "\"art\":\"genesis\"") && Enthaelt(a.journal, non) && Enthaelt(a.journal, befund) &&
           Enthaelt(a.journal, "\"proto\":2") && Enthaelt(a.journal, "\"vorgaenger_n\":0"));
    /* Replay derselben Freigabe: im Abgleich nicht erlaubt */
    PRUEFE(Senden(br, Bindung(id++, "journal_anlegen", non, befund, ""), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_STATE") && a.angelegt == 1);
    /* journal_lesen liefert die Genesis-Zeile roh */
    snprintf(g_anfrage, sizeof g_anfrage, "{\"v\":3,\"id\":%d,\"op\":\"journal_lesen\",\"args\":{\"ab\":1}}", id++);
    PRUEFE(Senden(br, g_anfrage, ant, sizeof ant) == 0 && Enthaelt(ant, "\"ab\":1,\"zeilen\":[\"{\\\"n\\\":1,"));
    snprintf(g_anfrage, sizeof g_anfrage, "{\"v\":3,\"id\":%d,\"op\":\"journal_lesen\",\"args\":{\"ab\":3}}", id++);
    PRUEFE(Senden(br, g_anfrage, ant, sizeof ant) == 0 && Enthaelt(ant, "E_LIMIT"));
    n = JN(ant, sha);
    PRUEFE(n == 1);
    PRUEFE(Senden(br, AbgleichEnde(id++, n, sha), ant, sizeof ant) == 0 && Enthaelt(ant, "\"modus\":\"bereit\""));
    psb_broker_frei(br);

    /* G2: Genesis geschrieben, Anker fehlt noch: Neustart ohne Anker -> abgleich (Harness prueft Freigabe) */
    memset(&b, 0, sizeof b);
    br = Neu(&b, a.journal, a.journal_n, f, sizeof f);
    PRUEFE(br != NULL);
    if (br != NULL) {
        g_anker[0] = '\0';
        PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0 && Enthaelt(ant, "\"modus\":\"abgleich\""));
        Wert(ant, "befund_sha256", befund, sizeof befund);
        /* integritaet_melden: nur mit dem aktuellen Befund */
        snprintf(g_anfrage, sizeof g_anfrage,
                 "{\"v\":3,\"id\":2,\"op\":\"integritaet_melden\",\"args\":{\"befund_sha256\":\"%s\"}}", SHA_LEER);
        PRUEFE(Senden(br, g_anfrage, ant, sizeof ant) == 0 && Enthaelt(ant, "E_FREIGABE"));
        snprintf(g_anfrage, sizeof g_anfrage,
                 "{\"v\":3,\"id\":3,\"op\":\"integritaet_melden\",\"args\":{\"befund_sha256\":\"%s\"}}", befund);
        PRUEFE(Senden(br, g_anfrage, ant, sizeof ant) == 0 && Enthaelt(ant, "\"modus\":\"integritaet\"") &&
               Enthaelt(ant, "\"grund\":\"harness_befund\""));
        psb_broker_frei(br);
    }

    /* X2: Anker hinter dem Journalende (gekuerzt) */
    memset(&b, 0, sizeof b);
    br = Neu(&b, a.journal, a.journal_n, f, sizeof f);
    if (br != NULL) {
        AnkerAusJournal(&b, ~0ULL);
        {
            char *p = strstr(g_anker, "\"n\":");
            if (p != NULL) {
                p[4] = '9';
            }
        }
        PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0 && Enthaelt(ant, "\"modus\":\"integritaet\"") &&
               Enthaelt(ant, "\"grund\":\"journal_kuerzer_als_anker\""));
        PRUEFE(Senden(br, Start(2, JOB, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_INTEGRITAET"));
        PRUEFE(Senden(br, RecoverAnfrage(3, JOB, Nonce(non), SHA_LEER), ant, sizeof ant) == 0 &&
               Enthaelt(ant, "E_INTEGRITAET"));
        PRUEFE(Senden(br, AbgleichEnde(4, 2, SHA_LEER), ant, sizeof ant) == 0 && Enthaelt(ant, "E_INTEGRITAET"));
        psb_broker_frei(br);
    }
    /* X3: Hash an der Ankerstelle falsch; fremde broker_id */
    memset(&b, 0, sizeof b);
    br = Neu(&b, a.journal, a.journal_n, f, sizeof f);
    if (br != NULL) {
        AnkerAusJournal(&b, 1);
        {
            char *p = strstr(g_anker, "\"sha256\":\"");
            if (p != NULL) {
                p[10] = p[10] == '0' ? '1' : '0';
            }
        }
        PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0 && Enthaelt(ant, "\"grund\":\"hash_abweichend\""));
        psb_broker_frei(br);
    }
    memset(&b, 0, sizeof b);
    br = Neu(&b, a.journal, a.journal_n, f, sizeof f);
    if (br != NULL) {
        AnkerAusJournal(&b, ~0ULL);
        Wert(g_anker, "broker_id", id_alt, sizeof id_alt);
        {
            char *p = strstr(g_anker, id_alt);
            if (p != NULL) {
                p[0] = p[0] == 'a' ? 'b' : 'a';
            }
        }
        PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0 && Enthaelt(ant, "\"grund\":\"broker_id_abweichend\""));
        Wert(ant, "befund_sha256", befund, sizeof befund);
        /* Aufheben (uebernehmen): nur mit dem Befund; danach Abgleich, Replay unmoeglich */
        PRUEFE(Senden(br, Bindung(2, "integritaet_aufheben", Nonce(non), SHA_LEER, ""), ant, sizeof ant) == 0 &&
               Enthaelt(ant, "E_FREIGABE"));
        PRUEFE(Senden(br, Bindung(3, "integritaet_aufheben", non, befund, ""), ant, sizeof ant) == 0 &&
               Enthaelt(ant, "\"modus\":\"abgleich\"") && Enthaelt(b.journal, "integritaet_aufgehoben"));
        PRUEFE(Senden(br, Bindung(4, "integritaet_aufheben", non, befund, ""), ant, sizeof ant) == 0 &&
               Enthaelt(ant, "E_STATE"));
        n = JN(ant, sha);
        PRUEFE(n == 3);
        PRUEFE(Senden(br, AbgleichEnde(5, n, sha), ant, sizeof ant) == 0 && Enthaelt(ant, "\"modus\":\"bereit\""));
        psb_broker_frei(br);
        /* Das Journal nach der Aufhebung ist gueltig und wird wieder gelesen */
        memset(&c, 0, sizeof c);
        br = Neu(&c, b.journal, b.journal_n, f, sizeof f);
        PRUEFE(br != NULL && strcmp(f, "abgleich") == 0);
        psb_broker_frei(br);
    }
    /* X1: Anker vorhanden, Journal fehlt -> Integritaet; neu beginnen nur mit Freigabe */
    memset(&b, 0, sizeof b);
    br = NeuV(&b, 0, NULL, 0, f, sizeof f);
    if (br != NULL) {
        AnkerAusJournal(&a, ~0ULL);
        PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0 && Enthaelt(ant, "\"grund\":\"journal_fehlt\""));
        Wert(ant, "befund_sha256", befund, sizeof befund);
        PRUEFE(Senden(br, Bindung(2, "integritaet_aufheben", Nonce(non), befund, ""), ant, sizeof ant) == 0 &&
               Enthaelt(ant, "E_STATE"));
        PRUEFE(Senden(br, Bindung(3, "journal_anlegen", Nonce(non), befund, ""), ant, sizeof ant) == 0 &&
               Enthaelt(ant, "\"modus\":\"abgleich\"") && b.angelegt == 1 && b.archiviert == 0);
        psb_broker_frei(br);
    }
    /* psb/1-Journal: Integritaet journal_v1; nur neu beginnen (archivieren, nie loeschen) */
    {
        static const char v1[] =
            "{\"n\":1,\"vor\":\"0000000000000000000000000000000000000000000000000000000000000000\","
            "\"zeit\":\"2026-12-08T00:00:00.000Z\",\"art\":\"oeffnen\",\"konfig_sha256\":"
            "\"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\",\"broker\":\"0.3.0\"}\n";
        memset(&b, 0, sizeof b);
        br = Neu(&b, v1, strlen(v1), f, sizeof f);
        PRUEFE(br != NULL && strcmp(f, "integritaet") == 0);
        if (br != NULL) {
            g_anker[0] = '\0';
            PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0 && Enthaelt(ant, "\"grund\":\"journal_v1\""));
            Wert(ant, "befund_sha256", befund2, sizeof befund2);
            PRUEFE(Senden(br, Bindung(2, "integritaet_aufheben", Nonce(non2), befund2, ""), ant, sizeof ant) == 0 &&
                   Enthaelt(ant, "E_STATE"));
            PRUEFE(Senden(br, Bindung(3, "journal_anlegen", Nonce(non2), befund2, ""), ant, sizeof ant) == 0 &&
                   Enthaelt(ant, "\"modus\":\"abgleich\""));
            PRUEFE(b.archiviert == 1 && b.archiv_n == strlen(v1) && memcmp(b.archiv, v1, b.archiv_n) == 0);
            PRUEFE(Enthaelt(b.journal, "\"vorgaenger_n\":1") && Enthaelt(b.journal, "\"art\":\"genesis\""));
            psb_broker_frei(br);
        }
    }
    /* leere Datei: Integritaet journal_leer */
    memset(&b, 0, sizeof b);
    br = NeuV(&b, 1, "", 0, f, sizeof f);
    PRUEFE(br != NULL && strcmp(f, "integritaet") == 0);
    psb_broker_frei(br);
    g_anker[0] = '\0';
}

/* ------------------------------------------------------------------------------------------ */
/* P-08 Mutationen                                                                            */
/* ------------------------------------------------------------------------------------------ */
static unsigned long long g_zufall = 0x9E3779B97F4A7C15ULL;
static unsigned Zufall(void)
{
    g_zufall ^= g_zufall << 13;
    g_zufall ^= g_zufall >> 7;
    g_zufall ^= g_zufall << 17;
    return (unsigned)(g_zufall >> 32);
}

static const char *g_vektor_ordner;
static unsigned char *g_vektoren[32];
static size_t g_vektor_n[32];
static int g_vektoren_anzahl = 0;

static void VektorMerken(const char *ordner, const char *name)
{
    if (g_vektoren_anzahl < 32) {
        g_vektoren[g_vektoren_anzahl] = Lesen(ordner, name, &g_vektor_n[g_vektoren_anzahl]);
        if (g_vektoren[g_vektoren_anzahl] != NULL) {
            ++g_vektoren_anzahl;
        }
    }
}

static void TestMutationen(long runden)
{
    unsigned char puffer[PSB_MAX_NACHRICHT];
    long r;
    long angenommen = 0;
    int i;
    (void)g_vektor_ordner;
    for (r = 0; r < runden && g_vektoren_anzahl > 0; ++r) {
        int v = (int)(Zufall() % (unsigned)g_vektoren_anzahl);
        size_t n = g_vektor_n[v];
        int schritte = 1 + (int)(Zufall() % 4);
        psb_anfrage a;
        char d[256];
        memcpy(puffer, g_vektoren[v], n);
        for (i = 0; i < schritte; ++i) {
            unsigned art = Zufall() % 4;
            size_t pos = n > 0 ? Zufall() % n : 0;
            if (art == 0 && n > 0) {
                puffer[pos] = (unsigned char)Zufall();
            } else if (art == 1 && n > 2) {
                memmove(puffer + pos, puffer + pos + 1, n - pos - 1);
                --n;
            } else if (art == 2 && n + 1 < sizeof puffer) {
                memmove(puffer + pos + 1, puffer + pos, n - pos);
                static const char zeichen[] = "{}[]\",:\\0123456789aeu-\x80\xff";
                puffer[pos] = (unsigned char)zeichen[Zufall() % (sizeof zeichen - 1)];
                ++n;
            } else if (n > 0) {
                puffer[pos] ^= (unsigned char)(1u << (Zufall() % 8));
            }
        }
        if (psb_anfrage_lesen(puffer, n, &a, d, sizeof d) == PSB_OK) {
            /* Angenommen nur, wenn die Mutation wieder eine gueltige Anfrage ergab: die Felder
             * muessen dann alle Regeln erfuellen. */
            ++angenommen;
            PRUEFE(a.id >= 1 && a.id <= PSB_MAX_ID);
            PRUEFE(a.op >= PSB_OP_HELLO && a.op <= PSB_OP_KETTE_SCHLIESSEN);
            PRUEFE(a.op == PSB_OP_HELLO || a.op > PSB_OP_RECOVER || psb_job_id_gueltig(a.job_id, strlen(a.job_id)));
            PRUEFE(a.argc >= 0 && a.argc <= PSB_MAX_ARGV);
            psb_anfrage_frei(&a);
        }
    }
    printf("P-08: %ld Mutationen, davon %ld wieder gueltig\n", runden, angenommen);
}

/* ------------------------------------------------------------------------------------------ */
/* P-10 Kette (AP 4): Zustaende, Namen, Anhaengen, BUSY, verwaist, argv bis 128                */
/* ------------------------------------------------------------------------------------------ */
static const char KETTE[] = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
static const char KETTE2[] = "aaaaaaaa-bbbb-4ccc-8ddd-ffffffffffff";
static const char J3[] = "33333333-3333-4333-8333-333333333333";
static const char J4[] = "44444444-4444-4444-8444-444444444444";
static const char J5[] = "55555555-5555-4555-8555-555555555555";

static const char *KOp(int id, const char *op, const char *kette, const char *extra)
{
    snprintf(g_anfrage, sizeof g_anfrage, "{\"v\":3,\"id\":%d,\"op\":\"%s\",\"args\":{\"kette_id\":\"%s\"%s}}", id, op,
             kette, extra);
    return g_anfrage;
}

static const char *KSchreiben(int id, const char *kette, const char *name, unsigned long long off, const char *b64)
{
    snprintf(g_anfrage, sizeof g_anfrage,
             "{\"v\":3,\"id\":%d,\"op\":\"datei_schreiben\",\"args\":{\"kette_id\":\"%s\",\"name\":\"%s\","
             "\"offset\":%llu,\"daten_b64\":\"%s\"}}",
             id, kette, name, off, b64);
    return g_anfrage;
}

static const char *KLesen(int id, const char *kette, const char *name, unsigned long long off, unsigned laenge)
{
    snprintf(g_anfrage, sizeof g_anfrage,
             "{\"v\":3,\"id\":%d,\"op\":\"datei_lesen\",\"args\":{\"kette_id\":\"%s\",\"name\":\"%s\","
             "\"offset\":%llu,\"laenge\":%u}}",
             id, kette, name, off, laenge);
    return g_anfrage;
}

static void Schritt(psb_broker *br, Attrappe *a, int *id, const char *job, char *ant, size_t an)
{
    char extra[128];
    snprintf(extra, sizeof extra, ",\"kette_id\":\"%s\"", KETTE);
    PRUEFE(Senden(br, Start((*id)++, job, "gcc", extra), ant, an) == 0 && Enthaelt(ant, "\"zustand\":\"laeuft\""));
    PRUEFE(strcmp(a->start_kette, KETTE) == 0);
    a->fertig_bei_warten = 1;
    a->ende = PSB_ENDE_NORMAL;
    PRUEFE(Senden(br, Op((*id)++, "wait", job, ",\"timeout_ms\":10"), ant, an) == 0 && Enthaelt(ant, "beendet"));
    PRUEFE(Senden(br, Op((*id)++, "release", job, ""), ant, an) == 0 && Enthaelt(ant, "freigegeben"));
}

/* Neue Verbindung mit Anker = Ende des Journals (wie das Harness nach einem Abbruch der Pipe) */
static void Wiederverbinden(psb_broker *br, const Attrappe *a, int *id, char *ant, size_t an)
{
    psb_sitzung_neu(br);
    *id = 1;
    AnkerAusJournal(a, ~0ULL);
    PRUEFE(Senden(br, Hello((*id)++, TOKEN), ant, an) == 0 && Enthaelt(ant, "\"modus\":\"bereit\""));
    g_anker[0] = '\0';
}

static void TestKette(void)
{
    static Attrappe a;
    char ant[8192], f[256], extra[128];
    unsigned char hb[32];
    char hx[65];
    psb_broker *br;
    int id = 1, i;
    size_t zeilen;
    memset(&a, 0, sizeof a);
    br = Betrieb(&a, &id);
    PRUEFE(br != NULL);
    if (br == NULL) {
        return;
    }
    zeilen = (size_t)a.zeilen;
    /* Namen */
    PRUEFE(psb_dateiname_gueltig("a.c", 3, 4) == 1);
    PRUEFE(psb_dateiname_gueltig("src/inc/x_y-1.h", 15, 4) == 1);
    PRUEFE(psb_dateiname_gueltig("src/a.c", 7, 1) == 0);
    PRUEFE(psb_dateiname_gueltig("a/b/c/d/e", 9, 4) == 0);
    PRUEFE(psb_dateiname_gueltig("../a.c", 6, 4) == 0);
    PRUEFE(psb_dateiname_gueltig("a/../b", 6, 4) == 0);
    PRUEFE(psb_dateiname_gueltig(".a", 2, 4) == 0);
    PRUEFE(psb_dateiname_gueltig("a.", 2, 4) == 0);
    PRUEFE(psb_dateiname_gueltig("a//b", 4, 4) == 0);
    PRUEFE(psb_dateiname_gueltig("a/", 2, 4) == 0);
    PRUEFE(psb_dateiname_gueltig("/a", 2, 4) == 0);
    PRUEFE(psb_dateiname_gueltig("c:a", 3, 4) == 0);
    PRUEFE(psb_dateiname_gueltig("a\\b", 3, 4) == 0);
    PRUEFE(psb_dateiname_gueltig("NUL", 3, 4) == 0);
    PRUEFE(psb_dateiname_gueltig("con.txt", 7, 4) == 0);
    PRUEFE(psb_dateiname_gueltig("Com7.c", 6, 4) == 0);
    PRUEFE(psb_dateiname_gueltig("lpt1", 4, 4) == 0);
    PRUEFE(psb_dateiname_gueltig("console.c", 9, 4) == 1);
    PRUEFE(psb_dateiname_gueltig("a b", 3, 4) == 0);
    PRUEFE(psb_dateiname_gueltig("a.c:stream", 10, 4) == 0);
    /* P-1: Endungen (Eingaben nur Quellen/Header; im Kettenordner zusaetzlich .s und .o) */
    PRUEFE(psb_eingabename_gueltig("a.c", 3) == 1);
    PRUEFE(psb_eingabename_gueltig("src/inc/x.HPP", 13) == 1);
    PRUEFE(psb_eingabename_gueltig("x.inc", 5) == 1);
    PRUEFE(psb_eingabename_gueltig("zlib1.dll", 9) == 0);
    PRUEFE(psb_eingabename_gueltig("ZLIB1.DLL", 9) == 0);
    PRUEFE(psb_eingabename_gueltig("cc1.exe", 7) == 0);
    PRUEFE(psb_eingabename_gueltig("cc1.exe.local", 13) == 0);
    PRUEFE(psb_eingabename_gueltig("a.c.dll", 7) == 0);
    PRUEFE(psb_eingabename_gueltig("a.s", 3) == 0);
    PRUEFE(psb_eingabename_gueltig("a.o", 3) == 0);
    PRUEFE(psb_eingabename_gueltig("Makefile", 8) == 0);
    PRUEFE(psb_eingabename_gueltig("x.dll/a.c", 9) == 0);
    PRUEFE(psb_eingabename_gueltig("v1.2/a.c", 8) == 0);
    PRUEFE(psb_eingabename_gueltig("c", 1) == 0);
    PRUEFE(psb_endung_kette("a.o", 3) == 1 && psb_endung_kette("a.S", 3) == 1 && psb_endung_kette("a.c", 3) == 1);
    PRUEFE(psb_endung_kette("p.exe", 5) == 0 && psb_endung_kette("x.dll", 5) == 0 && psb_endung_kette("o", 1) == 0);
    /* Base64 streng */
    {
        unsigned char z[16];
        size_t zn = 0;
        PRUEFE(psb_base64_lesen("SGFsbG8=", 8, z, &zn) == 1 && zn == 5 && memcmp(z, "Hallo", 5) == 0);
        PRUEFE(psb_base64_lesen("SGFsbG9=", 8, z, &zn) == 0);   /* nicht kanonisch */
        PRUEFE(psb_base64_lesen("SGFsbG8", 7, z, &zn) == 0);
        PRUEFE(psb_base64_lesen("SG=sbG8=", 8, z, &zn) == 0);
        PRUEFE(psb_base64_lesen("SGFs bG8", 8, z, &zn) == 0);
    }
    /* ohne Kette: datei_* und schliessen E_STATE, start mit kette_id E_STATE */
    PRUEFE(Senden(br, KSchreiben(id++, KETTE, "a.c", 0, "SGFsbG8="), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    PRUEFE(Senden(br, KLesen(id++, KETTE, "a.c", 0, 10), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    PRUEFE(Senden(br, KOp(id++, "kette_schliessen", KETTE, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    snprintf(extra, sizeof extra, ",\"kette_id\":\"%s\"", KETTE);
    PRUEFE(Senden(br, Start(id++, J3, "gcc", extra), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    PRUEFE(a.gestartet == 0);
    /* oeffnen */
    PRUEFE(Senden(br, KOp(id++, "kette_oeffnen", KETTE, ""), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"phase\":\"bereitstellen\"") && a.kette_offen && strcmp(a.kette_id, KETTE) == 0);
    PRUEFE(Senden(br, KOp(id++, "kette_oeffnen", KETTE2, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    /* start ohne kette_id bei offener Kette, fremde kette_id */
    PRUEFE(Senden(br, Start(id++, J3, "gcc", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    snprintf(extra, sizeof extra, ",\"kette_id\":\"%s\"", KETTE2);
    PRUEFE(Senden(br, Start(id++, J3, "gcc", extra), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    PRUEFE(a.gestartet == 0 && (size_t)a.zeilen == zeilen);
    /* schreiben: anlegen, anhaengen, falscher offset, doppelt, ungueltiger Name (Schema) */
    PRUEFE(Senden(br, KSchreiben(id++, KETTE, "src/a.c", 0, "SGFs"), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"groesse\":3"));
    PRUEFE(Senden(br, KSchreiben(id++, KETTE, "src/a.c", 3, "bG8="), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"groesse\":5"));
    PRUEFE(Senden(br, KSchreiben(id++, KETTE, "src/a.c", 3, "bG8="), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    PRUEFE(Senden(br, KSchreiben(id++, KETTE, "src/a.c", 0, "bG8="), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    /* P-1: DLL und andere Endungen als Eingabe: E_PATH, nichts geschrieben */
    PRUEFE(Senden(br, KSchreiben(id++, KETTE, "zlib1.dll", 0, "bG8="), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH"));
    PRUEFE(Senden(br, KSchreiben(id++, KETTE, "a.o", 0, "bG8="), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH"));
    PRUEFE((Senden(br, KSchreiben(id++, KETTE, "../a.c", 0, "bG8="), ant, sizeof ant) & PSB_F_TRENNEN) != 0 &&
           Enthaelt(ant, "E_SCHEMA"));
    /* nach Schemafehler neu verbinden: die Kette ist danach verwaist */
    Wiederverbinden(br, &a, &id, ant, sizeof ant);
    PRUEFE(Senden(br, KSchreiben(id++, KETTE, "b.c", 0, "bG8="), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE") &&
           Enthaelt(ant, "verworfen"));
    PRUEFE(Senden(br, KLesen(id++, KETTE, "b.c", 0, 4), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    /* neue Kette verwirft die verwaiste zuerst; dieselbe kette_id nie wieder */
    PRUEFE(Senden(br, KOp(id++, "kette_oeffnen", KETTE, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_DUPLICATE"));
    PRUEFE(a.ketten_geschlossen == 1 && !a.kette_offen);
    PRUEFE(Senden(br, KOp(id++, "kette_oeffnen", KETTE2, ""), ant, sizeof ant) == 0 && a.kette_offen);
    PRUEFE(Senden(br, KOp(id++, "kette_schliessen", KETTE2, ""), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"phase\":\"geschlossen\"") && a.ketten_geschlossen == 2);
    /* Ablauf mit frischem Broker: bereitstellen -> Schritte -> lesen -> schliessen */
    psb_broker_frei(br);
    DateienFrei(&a);
    memset(&a, 0, sizeof a);
    br = Betrieb(&a, &id);
    PRUEFE(br != NULL);
    if (br == NULL) {
        return;
    }
    zeilen = (size_t)a.zeilen;
    PRUEFE(Senden(br, KOp(id++, "kette_oeffnen", KETTE, ""), ant, sizeof ant) == 0);
    PRUEFE(Senden(br, KSchreiben(id++, KETTE, "a.c", 0, "SGFsbG8="), ant, sizeof ant) == 0);
    Schritt(br, &a, &id, J3, ant, sizeof ant);
    PRUEFE(a.gestartet == 1 && (size_t)a.zeilen == zeilen + 3);   /* start, ende, release: wie jeder Auftrag */
    /* nach dem ersten Schritt: kein Schreiben mehr, Lesen erlaubt */
    PRUEFE(Senden(br, KSchreiben(id++, KETTE, "x.c", 0, "bG8="), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    PRUEFE(Senden(br, KLesen(id++, KETTE, "a.c", 0, 3), ant, sizeof ant) == 0 && Enthaelt(ant, "\"daten_b64\":\"SGFs\"") &&
           Enthaelt(ant, "\"groesse\":5"));
    A_Sha(NULL, "Hallo", 5, hb);
    psb_hex(hb, 32, hx);
    PRUEFE(Enthaelt(ant, hx));
    PRUEFE(Senden(br, KLesen(id++, KETTE, "a.c", 5, 3), ant, sizeof ant) == 0 && Enthaelt(ant, "\"daten_b64\":\"\""));
    PRUEFE(Senden(br, KLesen(id++, KETTE, "a.c", 6, 3), ant, sizeof ant) == 0 && Enthaelt(ant, "E_LIMIT"));
    PRUEFE(Senden(br, KLesen(id++, KETTE, "fehlt.o", 0, 3), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH"));
    PRUEFE((Senden(br, KLesen(id++, KETTE, "src/a.c", 0, 3), ant, sizeof ant) & PSB_F_TRENNEN) != 0);   /* 1 Segment */
    Wiederverbinden(br, &a, &id, ant, sizeof ant);
    /* verwaiste Kette: start ohne kette_id verwirft sie und laeuft */
    PRUEFE(Senden(br, Start(id++, J4, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "laeuft"));
    PRUEFE(a.ketten_geschlossen == 1 && a.start_kette[0] == '\0');
    /* waehrend eines Laufs: BUSY fuer Kettenoperationen */
    PRUEFE(Senden(br, KOp(id++, "kette_oeffnen", KETTE2, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "BUSY"));
    a.fertig_bei_warten = 1;
    PRUEFE(Senden(br, Op(id++, "wait", J4, ",\"timeout_ms\":10"), ant, sizeof ant) == 0);
    PRUEFE(Senden(br, Op(id++, "release", J4, ""), ant, sizeof ant) == 0);
    /* Aufraeumen beim Oeffnen scheitert: E_SETUP, keine Kette offen */
    a.oeffnen_code = PSB_E_SETUP;
    PRUEFE(Senden(br, KOp(id++, "kette_oeffnen", KETTE2, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_SETUP"));
    PRUEFE(Senden(br, Start(id++, J5, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "laeuft"));
    PRUEFE(Senden(br, Op(id++, "wait", J5, ",\"timeout_ms\":10"), ant, sizeof ant) == 0);
    PRUEFE(Senden(br, Op(id++, "release", J5, ""), ant, sizeof ant) == 0);
    /* Grenzen: mehr als 128 argv ist ein Schemafehler, 128 gehen */
    {
        static char gross[2048];
        size_t o = 0;
        for (i = 0; i < 129; ++i) {
            o += (size_t)snprintf(gross + o, sizeof gross - o, "%s\"a%d\"", i == 0 ? "" : ",", i);
        }
        snprintf(g_anfrage, sizeof g_anfrage,
                 "{\"v\":3,\"id\":%d,\"op\":\"start\",\"args\":{\"job_id\":\"%s\",\"approval_id\":\"1\","
                 "\"profil\":\"nachweis\",\"programm\":\"hallo\",\"argv\":[%s],\"warten\":\"job\"}}",
                 id, JOB2, gross);
        {
            psb_anfrage q;
            char d[128];
            PRUEFE(psb_anfrage_lesen((const unsigned char *)g_anfrage, strlen(g_anfrage), &q, d, sizeof d) ==
                   PSB_E_SCHEMA);
            /* 128 Eintraege */
            o = 0;
            for (i = 0; i < 128; ++i) {
                o += (size_t)snprintf(gross + o, sizeof gross - o, "%s\"a%d\"", i == 0 ? "" : ",", i);
            }
            snprintf(g_anfrage, sizeof g_anfrage,
                     "{\"v\":3,\"id\":%d,\"op\":\"start\",\"args\":{\"job_id\":\"%s\",\"approval_id\":\"1\","
                     "\"profil\":\"nachweis\",\"programm\":\"hallo\",\"argv\":[%s],\"warten\":\"job\"}}",
                     id, JOB2, gross);
            PRUEFE(psb_anfrage_lesen((const unsigned char *)g_anfrage, strlen(g_anfrage), &q, d, sizeof d) == PSB_OK &&
                   q.argc == 128);
            psb_anfrage_frei(&q);
        }
    }
    /* Kettenoperationen ausserhalb von "bereit": E_MODUS */
    psb_broker_frei(br);
    DateienFrei(&a);
    memset(&a, 0, sizeof a);
    br = NeuV(&a, 0, NULL, 0, f, sizeof f);
    PRUEFE(br != NULL);
    if (br != NULL) {
        id = 1;
        PRUEFE(Senden(br, Hello(id++, TOKEN), ant, sizeof ant) == 0);
        PRUEFE(Senden(br, KOp(id++, "kette_oeffnen", KETTE, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_MODUS"));
        PRUEFE(a.ketten_geoeffnet == 0);
        psb_broker_frei(br);
    }
    DateienFrei(&a);
    printf("P-10: Kette geprueft\n");
}

/* ------------------------------------------------------------------------------------------ */
/* P-11 Rust-Kette (T-1b, ADR-046): Art, Dateiarten, Bindung an rustc, zwei Umgebungswerte     */
/* ------------------------------------------------------------------------------------------ */
static int g_rust_vektoren = 0;

static void AnfrageGueltigRust(const char *ordner, const char *name)
{
    size_t n = 0;
    unsigned char *d = Lesen(ordner, name, &n);
    psb_anfrage a;
    char detail[256];
    psb_code c;
    PRUEFE(d != NULL);
    if (d == NULL) {
        return;
    }
    c = psb_anfrage_lesen(d, n, &a, detail, sizeof detail);
    if (c != PSB_OK) {
        fprintf(stderr, "  %s: %s (%s)\n", name, psb_code_name(c), detail);
    }
    PRUEFE(c == PSB_OK);
    if (strcmp(name, "kette_oeffnen.json") == 0) {
        PRUEFE(a.op == PSB_OP_KETTE_OEFFNEN && a.kettenart == PSB_KETTE_RUST && !a.umgebung_gesetzt);
        ++g_rust_vektoren;
    } else if (strcmp(name, "datei_schreiben.json") == 0) {
        PRUEFE(psb_eingabename_art(PSB_KETTE_RUST, a.name, strlen(a.name)) == 1);
        PRUEFE(psb_eingabename_gueltig(a.name, strlen(a.name)) == 0);
        ++g_rust_vektoren;
    } else if (strcmp(name, "start.json") == 0) {
        PRUEFE(a.op == PSB_OP_START && a.kette_gesetzt && !a.umgebung_gesetzt && a.cargo_pkg_version[0] == '\0');
        ++g_rust_vektoren;
    } else if (strcmp(name, "start_umgebung.json") == 0) {
        PRUEFE(a.umgebung_gesetzt && strcmp(a.cargo_pkg_version, "0.1.0") == 0 &&
               strcmp(a.cargo_manifest_dir, "crates/proxy-index") == 0);
        ++g_rust_vektoren;
    } else if (strcmp(name, "start_umgebung_grenze.json") == 0) {
        PRUEFE(a.umgebung_gesetzt && strlen(a.cargo_manifest_dir) == 128 &&
               strcmp(a.cargo_pkg_version, "1.2.3-rc.1+Build_7") == 0);
        ++g_rust_vektoren;
    }
    psb_anfrage_frei(&a);
    free(d);
}

/* Ungueltige Vektoren der Rust-Kette: die Ablehnung nennt das Feld, um das es geht (nicht irgendeinen
 * anderen Fehler der Anfrage). */
static void AnfrageUngueltigRust(const char *ordner, const char *name)
{
    int umgebung = strncmp(name, "E_SCHEMA__umgebung_", 19) == 0;
    int art = strncmp(name, "E_SCHEMA__kette_art_", 20) == 0;
    size_t n = 0;
    unsigned char *d;
    psb_anfrage a;
    char detail[256];
    if ((!umgebung && !art) || Enthaelt(name, "_doppelt") || Enthaelt(name, "_nullzeichen") ||
        Enthaelt(name, "_beim_schliessen")) {
        return;   /* diese lehnt schon das JSON-Lesen bzw. die Feldliste ab */
    }
    d = Lesen(ordner, name, &n);
    PRUEFE(d != NULL);
    if (d == NULL) {
        return;
    }
    PRUEFE(psb_anfrage_lesen(d, n, &a, detail, sizeof detail) == PSB_E_SCHEMA);
    if (!Enthaelt(detail, umgebung ? "umgebung" : "art")) {
        fprintf(stderr, "  %s: %s\n", name, detail);
    }
    PRUEFE(Enthaelt(detail, umgebung ? "umgebung" : "art"));
    ++g_rust_vektoren;
    free(d);
}

static const char KETTE3[] = "aaaaaaaa-bbbb-4ccc-8ddd-000000000003";
static const char KETTE4[] = "aaaaaaaa-bbbb-4ccc-8ddd-000000000004";
static const char J6[] = "66666666-6666-4666-8666-666666666666";
static const char J7[] = "77777777-7777-4777-8777-777777777777";
static const char J8[] = "88888888-8888-4888-8888-888888888888";
static const char UMGEBUNG[] = ",\"umgebung\":{\"CARGO_MANIFEST_DIR\":\"crates/a\",\"CARGO_PKG_VERSION\":\"0.1.0\"}";

static const char *KStart(int id, const char *job, const char *programm, const char *kette, const char *mehr)
{
    char extra[256];
    snprintf(extra, sizeof extra, "%s%s%s%s", kette != NULL ? ",\"kette_id\":\"" : "", kette != NULL ? kette : "",
             kette != NULL ? "\"" : "", mehr);
    return Start(id, job, programm, extra);
}

static void Beenden(psb_broker *br, Attrappe *a, int *id, const char *job, char *ant, size_t an)
{
    a->fertig_bei_warten = 1;
    a->ende = PSB_ENDE_NORMAL;
    PRUEFE(Senden(br, Op((*id)++, "wait", job, ",\"timeout_ms\":10"), ant, an) == 0 && Enthaelt(ant, "beendet"));
    PRUEFE(Senden(br, Op((*id)++, "release", job, ""), ant, an) == 0 && Enthaelt(ant, "freigegeben"));
}

static void TestRustRegeln(void)
{
    /* Dateiarten: jede Kette kennt nur ihre eigenen, eine unbekannte Art kennt keine */
    static const struct {
        const char *name;
        int c_ein, c_kette, rust_ein, rust_kette;
    } arten[] = {
        {"lib.rs", 0, 0, 1, 1},      {"LIB.RS", 0, 0, 1, 1},       {"liba.rmeta", 0, 0, 0, 1}, {"A.RMETA", 0, 0, 0, 1},
        {"a.c", 1, 1, 0, 0},         {"a.h", 1, 1, 0, 0},          {"a.cpp", 1, 1, 0, 0},      {"a.inc", 1, 1, 0, 0},
        {"a.s", 0, 1, 0, 0},         {"a.o", 0, 1, 0, 0},          {"a.dll", 0, 0, 0, 0},      {"a.exe", 0, 0, 0, 0},
        {"a.rs.dll", 0, 0, 0, 0},    {"a.rs.exe", 0, 0, 0, 0},     {"a.rmeta.dll", 0, 0, 0, 0}, {"liba.rlib", 0, 0, 0, 0},
        {"a.so", 0, 0, 0, 0},        {"a.lib", 0, 0, 0, 0},        {"a.pdb", 0, 0, 0, 0},      {"a.d", 0, 0, 0, 0},
        {"a.ll", 0, 0, 0, 0},        {"a.bc", 0, 0, 0, 0},         {"a.obj", 0, 0, 0, 0},      {"Cargo.toml", 0, 0, 0, 0},
        {"config.toml", 0, 0, 0, 0}, {"x.json", 0, 0, 0, 0},       {"rustc-ice-1.txt", 0, 0, 0, 0}, {"args.rsp", 0, 0, 0, 0},
        {"x.manifest", 0, 0, 0, 0},  {"rustc.exe.local", 0, 0, 0, 0}, {".rs", 0, 0, 0, 0},     {"rs", 0, 0, 0, 0},
        {".rmeta", 0, 0, 0, 0},      {"ars", 0, 0, 0, 0},          {"a.rs2", 0, 0, 0, 0},      {"a.crs", 0, 0, 0, 0}};
    /* rustc nur in der Rust-Kette, dort nichts anderes */
    static const char *const andere[] = {"gcc", "g++", "cc1", "cc1plus", "as", "ld", "hallo", "cargo", "rustdoc",
                                         "clippy-driver", "rust", "rustc2", "rustc-1", "prueflingrustc", ""};
    static const char *const gut[] = {"0.1.0", "1.2.3-rc.1+Build_7", "crates/proxy-index", ".", "a", "a.b/c.d", "./a", "a/"};
    static const char *const schlecht[] = {"", "..", "a/..", "../a", "a/../b", "1..2", "/", "/a", "//server/x", "C:", "C:/x",
                                           "a:b", "a\\b", "\\\\s\\x", "a b", "a=b", "a;b", "%A%", "a\"b", "a\nb", "\xc3\xa4"};
    const psb_kettenart fremd = (psb_kettenart)7;
    char lang[130];
    size_t i;
    int c;
    for (i = 0; i < sizeof arten / sizeof arten[0]; ++i) {
        const char *s = arten[i].name;
        size_t n = strlen(s);
        if (psb_endung_eingabe_art(PSB_KETTE_RUST, s, n) != arten[i].rust_ein ||
            psb_endung_kette_art(PSB_KETTE_RUST, s, n) != arten[i].rust_kette) {
            fprintf(stderr, "  Dateiart %s\n", s);
        }
        PRUEFE(psb_endung_eingabe_art(PSB_KETTE_RUST, s, n) == arten[i].rust_ein);
        PRUEFE(psb_endung_kette_art(PSB_KETTE_RUST, s, n) == arten[i].rust_kette);
        PRUEFE(psb_endung_eingabe_art(PSB_KETTE_C, s, n) == arten[i].c_ein && psb_endung_eingabe(s, n) == arten[i].c_ein);
        PRUEFE(psb_endung_kette_art(PSB_KETTE_C, s, n) == arten[i].c_kette && psb_endung_kette(s, n) == arten[i].c_kette);
        PRUEFE(psb_endung_eingabe_art(fremd, s, n) == 0 && psb_endung_kette_art(fremd, s, n) == 0);
    }
    PRUEFE(psb_endung_kette_art(PSB_KETTE_RUST, NULL, 0) == 0 && psb_endung_eingabe_art(PSB_KETTE_RUST, NULL, 0) == 0);
    /* Name mit Ordnern: dieselben Regeln wie bisher, nur die Endung haengt an der Art */
    PRUEFE(psb_eingabename_art(PSB_KETTE_RUST, "crates/a/src/lib.rs", 19) == 1);
    PRUEFE(psb_eingabename_art(PSB_KETTE_C, "crates/a/src/lib.rs", 19) == 0);
    PRUEFE(psb_eingabename_art(PSB_KETTE_RUST, "crates/a/src/lib.c", 18) == 0);
    PRUEFE(psb_eingabename_art(PSB_KETTE_RUST, "x.dll/lib.rs", 12) == 0);
    PRUEFE(psb_eingabename_art(PSB_KETTE_RUST, "../lib.rs", 9) == 0);
    PRUEFE(psb_eingabename_art(PSB_KETTE_RUST, "a/b/c/d/lib.rs", 14) == 0);
    PRUEFE(psb_eingabename_art(PSB_KETTE_RUST, "NUL.rs", 6) == 0);
    PRUEFE(psb_eingabename_art(PSB_KETTE_RUST, "liba.rmeta", 10) == 0);
    PRUEFE(psb_eingabename_art(fremd, "lib.rs", 6) == 0 && psb_eingabename_art(fremd, "a.c", 3) == 0);
    /* Programm und Art */
    PRUEFE(psb_programm_passt(1, PSB_KETTE_RUST, "rustc") == 1);
    PRUEFE(psb_programm_passt(1, PSB_KETTE_C, "rustc") == 0);
    PRUEFE(psb_programm_passt(0, PSB_KETTE_C, "rustc") == 0);
    PRUEFE(psb_programm_passt(0, PSB_KETTE_RUST, "rustc") == 0);
    PRUEFE(psb_programm_passt(1, fremd, "rustc") == 0);
    PRUEFE(psb_programm_passt(1, PSB_KETTE_RUST, NULL) == 0 && psb_programm_passt(0, PSB_KETTE_C, NULL) == 0);
    for (i = 0; i < sizeof andere / sizeof andere[0]; ++i) {
        PRUEFE(psb_programm_passt(1, PSB_KETTE_RUST, andere[i]) == 0);
        PRUEFE(psb_programm_passt(1, PSB_KETTE_C, andere[i]) == 1 && psb_programm_passt(0, PSB_KETTE_C, andere[i]) == 1);
    }
    /* Umgebungswerte */
    for (i = 0; i < sizeof gut / sizeof gut[0]; ++i) {
        PRUEFE(psb_umgebungswert_gueltig(gut[i], strlen(gut[i])) == 1);
    }
    for (i = 0; i < sizeof schlecht / sizeof schlecht[0]; ++i) {
        PRUEFE(psb_umgebungswert_gueltig(schlecht[i], strlen(schlecht[i])) == 0);
    }
    memset(lang, 'a', sizeof lang);
    PRUEFE(psb_umgebungswert_gueltig(lang, 128) == 1 && psb_umgebungswert_gueltig(lang, 129) == 0);
    PRUEFE(psb_umgebungswert_gueltig("a\0b", 3) == 0 && psb_umgebungswert_gueltig(NULL, 1) == 0);
    for (c = 0; c < 256; ++c) {
        char s[3];
        int soll = (c >= '0' && c <= '9') || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || c == '.' || c == '_' ||
                   c == '+' || c == '-' || c == '/';
        s[0] = 'a';
        s[1] = (char)c;
        s[2] = 'b';
        PRUEFE(psb_umgebungswert_gueltig(s, 3) == soll);
    }
}

static void TestRustKette(void)
{
    static const char *const verboten[] = {"a.c", "a.h", "a.s", "a.o", "liba.rmeta", "liba.rlib", "a.dll", "rustc.exe",
                                           "a.rs.dll", "Cargo.toml", "build.toml", "a.json", "x.dll/a.rs"};
    static const char *const fremde[] = {"hallo", "gcc"};
    static Attrappe a;
    char ant[8192];
    const char *letzte;
    psb_broker *br;
    int id = 1, zeilen, dateien;
    size_t i;
    memset(&a, 0, sizeof a);
    g_mit_rustc = 1;
    br = Betrieb(&a, &id);
    PRUEFE(br != NULL);
    if (br == NULL) {
        g_mit_rustc = 0;
        return;
    }
    zeilen = a.zeilen;

    /* ohne Kette: rustc startet nicht, Umgebungswerte gibt es nicht; kein Start, keine Journalzeile */
    PRUEFE(Senden(br, KStart(id++, J3, "rustc", NULL, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH") &&
           Enthaelt(ant, "nur in der Rust-Kette"));
    PRUEFE(Senden(br, KStart(id++, J3, "rustc", NULL, UMGEBUNG), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH"));
    PRUEFE(Senden(br, KStart(id++, J3, "hallo", NULL, UMGEBUNG), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE") &&
           Enthaelt(ant, "umgebung"));
    PRUEFE(a.gestartet == 0 && a.zeilen == zeilen);

    /* C-Kette (ohne art, wie bisher): keine Rust-Dateien, kein rustc, keine Umgebungswerte */
    PRUEFE(Senden(br, KOp(id++, "kette_oeffnen", KETTE, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "bereitstellen"));
    PRUEFE(Senden(br, KSchreiben(id++, KETTE, "src/lib.rs", 0, "SGFs"), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH"));
    PRUEFE(Senden(br, KSchreiben(id++, KETTE, "liba.rmeta", 0, "SGFs"), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH"));
    PRUEFE(Senden(br, KSchreiben(id++, KETTE, "a.c", 0, "SGFs"), ant, sizeof ant) == 0 && Enthaelt(ant, "\"groesse\":3"));
    PRUEFE(Senden(br, KStart(id++, J3, "rustc", KETTE, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH"));
    PRUEFE(Senden(br, KStart(id++, J3, "rustc", KETTE, UMGEBUNG), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH"));
    PRUEFE(Senden(br, KStart(id++, J3, "gcc", KETTE, UMGEBUNG), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    PRUEFE(a.gestartet == 0 && a.zeilen == zeilen);
    PRUEFE(Senden(br, KStart(id++, J3, "gcc", KETTE, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "laeuft"));
    PRUEFE(a.letzter.kettenart == PSB_KETTE_C && a.start_version[0] == '\0' && a.start_ordner[0] == '\0');
    Beenden(br, &a, &id, J3, ant, sizeof ant);
    PRUEFE(Senden(br, KOp(id++, "kette_schliessen", KETTE, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "geschlossen"));

    /* Rust-Kette: nur .rs als Eingabe */
    PRUEFE(Senden(br, KOp(id++, "kette_oeffnen", KETTE2, ",\"art\":\"rust\""), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"phase\":\"bereitstellen\""));
    dateien = a.dateien;
    for (i = 0; i < sizeof verboten / sizeof verboten[0]; ++i) {
        PRUEFE(Senden(br, KSchreiben(id++, KETTE2, verboten[i], 0, "SGFs"), ant, sizeof ant) == 0 &&
               Enthaelt(ant, "E_PATH"));
    }
    PRUEFE(a.dateien == dateien);
    PRUEFE(Senden(br, KSchreiben(id++, KETTE2, "crates/a/src/lib.rs", 0, "SGFs"), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"groesse\":3"));
    /* kein anderes Programm, auch nicht mit Umgebungswerten; die Kette bleibt vor dem ersten Schritt */
    zeilen = a.zeilen;
    for (i = 0; i < sizeof fremde / sizeof fremde[0]; ++i) {
        PRUEFE(Senden(br, KStart(id++, J4, fremde[i], KETTE2, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH") &&
               Enthaelt(ant, "nur rustc"));
        PRUEFE(Senden(br, KStart(id++, J4, fremde[i], KETTE2, UMGEBUNG), ant, sizeof ant) == 0 &&
               Enthaelt(ant, "E_PATH"));
    }
    PRUEFE(Senden(br, KStart(id++, J4, "cargo", KETTE2, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "Allowlist"));
    PRUEFE(Senden(br, KStart(id++, J4, "rustc", NULL, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    PRUEFE(Senden(br, KStart(id++, J4, "rustc", KETTE, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    PRUEFE(a.gestartet == 1 && a.zeilen == zeilen);
    PRUEFE(Senden(br, KSchreiben(id++, KETTE2, "crates/a/src/b.rs", 0, "SGFs"), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"groesse\":3"));
    /* rustc mit beiden Werten, danach ohne: nichts bleibt vom vorigen Schritt */
    PRUEFE(Senden(br, KStart(id++, J4, "rustc", KETTE2, UMGEBUNG), ant, sizeof ant) == 0 && Enthaelt(ant, "laeuft"));
    PRUEFE(a.letzter.kettenart == PSB_KETTE_RUST && strcmp(a.start_kette, KETTE2) == 0);
    PRUEFE(strcmp(a.start_version, "0.1.0") == 0 && strcmp(a.start_ordner, "crates/a") == 0);
    Beenden(br, &a, &id, J4, ant, sizeof ant);
    /* Journalzeile wie bei jedem Auftrag: keine Art, keine Werte */
    a.journal[a.journal_n < sizeof a.journal ? a.journal_n : sizeof a.journal - 1] = '\0';
    letzte = strstr(a.journal, J4);
    PRUEFE(letzte != NULL && Enthaelt(letzte, "\"programm\":\"rustc\",\"warten\":\"hauptprozess\"}\n"));
    PRUEFE(!Enthaelt(a.journal, "CARGO") && !Enthaelt(a.journal, "umgebung") && !Enthaelt(a.journal, "crates/a"));
    PRUEFE(Senden(br, KStart(id++, J5, "rustc", KETTE2, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "laeuft"));
    PRUEFE(a.letzter.kettenart == PSB_KETTE_RUST && a.start_version[0] == '\0' && a.start_ordner[0] == '\0');
    Beenden(br, &a, &id, J5, ant, sizeof ant);
    /* nach dem ersten Schritt keine Eingaben mehr, auch keine .rs */
    PRUEFE(Senden(br, KSchreiben(id++, KETTE2, "c.rs", 0, "SGFs"), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));

    /* verwaiste Rust-Kette: die neue Verbindung erbt nichts, rustc startet nicht mehr */
    Wiederverbinden(br, &a, &id, ant, sizeof ant);
    PRUEFE(Senden(br, KStart(id++, J6, "rustc", KETTE2, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    PRUEFE(Senden(br, KStart(id++, J6, "rustc", NULL, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH"));
    PRUEFE(a.gestartet == 3);
    /* die Art der verworfenen Kette geht auch an keinen Auftrag ohne Kette mit */
    PRUEFE(Senden(br, KStart(id++, J8, "hallo", NULL, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "laeuft"));
    PRUEFE(a.letzter.kettenart == PSB_KETTE_C && a.start_kette[0] == '\0');
    Beenden(br, &a, &id, J8, ant, sizeof ant);
    /* die naechste Kette ohne art ist wieder eine C-Kette */
    PRUEFE(Senden(br, KOp(id++, "kette_oeffnen", KETTE3, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "bereitstellen"));
    PRUEFE(Senden(br, KSchreiben(id++, KETTE3, "lib.rs", 0, "SGFs"), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH"));
    PRUEFE(Senden(br, KSchreiben(id++, KETTE3, "a.c", 0, "SGFs"), ant, sizeof ant) == 0 && Enthaelt(ant, "\"groesse\":3"));
    PRUEFE(Senden(br, KStart(id++, J6, "rustc", KETTE3, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH"));
    PRUEFE(Senden(br, KStart(id++, J6, "gcc", KETTE3, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "laeuft"));
    Beenden(br, &a, &id, J6, ant, sizeof ant);
    PRUEFE(Senden(br, KOp(id++, "kette_schliessen", KETTE3, ""), ant, sizeof ant) == 0);
    /* Oeffnen scheitert: es bleibt keine halbe Rust-Kette uebrig */
    a.oeffnen_code = PSB_E_SETUP;
    PRUEFE(Senden(br, KOp(id++, "kette_oeffnen", KETTE4, ",\"art\":\"rust\""), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_SETUP"));
    a.oeffnen_code = PSB_OK;
    PRUEFE(Senden(br, KStart(id++, J7, "rustc", KETTE4, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    PRUEFE(Senden(br, KStart(id++, J7, "rustc", NULL, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH"));
    PRUEFE(Senden(br, KStart(id++, J7, "hallo", NULL, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "laeuft"));
    Beenden(br, &a, &id, J7, ant, sizeof ant);
    /* art gehoert nur zum Oeffnen; eine falsche Art trennt */
    PRUEFE((Senden(br, KOp(id++, "kette_oeffnen", KETTE4, ",\"art\":\"c\""), ant, sizeof ant) & PSB_F_TRENNEN) != 0 &&
           Enthaelt(ant, "E_SCHEMA"));
    psb_broker_frei(br);
    DateienFrei(&a);

    /* ohne rustc in der Allowlist startet in der Rust-Kette nichts */
    g_mit_rustc = 0;
    memset(&a, 0, sizeof a);
    br = Betrieb(&a, &id);
    PRUEFE(br != NULL);
    if (br != NULL) {
        PRUEFE(Senden(br, KOp(id++, "kette_oeffnen", KETTE, ",\"art\":\"rust\""), ant, sizeof ant) == 0);
        PRUEFE(Senden(br, KStart(id++, J3, "rustc", KETTE, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH") &&
               Enthaelt(ant, "Allowlist"));
        PRUEFE(Senden(br, KStart(id++, J3, "gcc", KETTE, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH"));
        PRUEFE(a.gestartet == 0);
        psb_broker_frei(br);
    }
    DateienFrei(&a);
    printf("P-11: Rust-Kette geprueft\n");
}

static const char *ShellStart(int id, const char *job, const char *extra)
{
    snprintf(g_anfrage, sizeof g_anfrage,
             "{\"v\":3,\"id\":%d,\"op\":\"start\",\"args\":{\"job_id\":\"%s\",\"approval_id\":\"17\","
             "\"profil\":\"shell\",\"kopie_id\":\"%s\",\"skript_b64\":\"ZWNobyBoYWxsbw==\"%s,"
             "\"warten\":\"hauptprozess\"}}",
             id, job, KETTE4, extra);
    return g_anfrage;
}

static void GrosseAusgabe(Attrappe *a, size_t n)
{
    psb_ergebnis e;
    unsigned char *aus = (unsigned char *)calloc(1, n);
    memset(&e, 0, sizeof e);
    e.alle_beendet = 1;
    e.ausgabe_erzeugt = n;
    psb_broker_job_fertig(a->br, &e, aus, n);
}

static void TestShell(void)
{
    static Attrappe a, b;
    char ant[8192], f[256];
    const char *zeile;
    psb_broker *br;
    psb_broker_konfig k;
    psb_backend be;
    int id = 1, zeilen;
    /* ohne Abschnitt in der Konfiguration: hello nennt den Grund, kein Start, keine Journalzeile */
    memset(&a, 0, sizeof a);
    br = Betrieb(&a, &id);
    PRUEFE(br != NULL);
    if (br == NULL) {
        return;
    }
    zeilen = a.zeilen;
    PRUEFE(Senden(br, ShellStart(id++, J3, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_SETUP") &&
           Enthaelt(ant, "Profil shell nicht verfuegbar: nicht konfiguriert"));
    PRUEFE(a.gestartet == 0 && a.zeilen == zeilen);
    psb_broker_frei(br);

    g_mit_shell = 1;
    memset(&a, 0, sizeof a);
    br = Betrieb(&a, &id);
    PRUEFE(br != NULL);
    if (br == NULL) {
        g_mit_shell = 0;
        return;
    }
    /* cmd ist kein Name der Allowlist: im Profil nachweis startet es nie */
    PRUEFE(Senden(br, Start(id++, J3, "cmd", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "Allowlist"));
    /* Grenzen: die des Profils shell, nicht die des Profils nachweis (8 Prozesse, 60 s) */
    PRUEFE(Senden(br, ShellStart(id++, J3, ",\"grenzen\":{\"prozesse\":65}"), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_LIMIT"));
    PRUEFE(Senden(br, ShellStart(id++, J3, ",\"grenzen\":{\"wandzeit_ms\":600001}"), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_LIMIT"));
    PRUEFE(a.gestartet == 0);
    /* offene Kette: keine Shell, sie liefe mit denselben Rechten auf dem Ordner der Kette */
    PRUEFE(Senden(br, KOp(id++, "kette_oeffnen", KETTE, ""), ant, sizeof ant) == 0);
    PRUEFE(Senden(br, ShellStart(id++, J3, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_STATE"));
    PRUEFE(Senden(br, KOp(id++, "kette_schliessen", KETTE, ""), ant, sizeof ant) == 0);
    PRUEFE(a.gestartet == 0);
    /* Start: nur Skript und Arbeitskopie, kein Programm des Aufrufers */
    PRUEFE(Senden(br, ShellStart(id++, J3, ",\"grenzen\":{\"prozesse\":64}"), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "laeuft"));
    PRUEFE(a.gestartet == 1 && a.letzter.profil == PSB_PROFIL_SHELL && a.letzter.argc == 0 &&
           a.letzter.skript_n == 10 && a.letzter.prozesse == 64 && a.letzter.wandzeit_ms == 600000 &&
           a.letzter.speicher_job_mb == 4096 && a.letzter.kette_id == NULL);
    a.journal[a.journal_n] = '\0';
    zeile = strstr(a.journal, J3);
    PRUEFE(zeile != NULL && Enthaelt(zeile, "\"programm\":\"cmd\",\"warten\":\"hauptprozess\",\"profil\":\"shell\","
                                            "\"kopie_id\":\"") &&
           Enthaelt(zeile, KETTE4) && Enthaelt(zeile, "\"skript_sha256\":\""));
    PRUEFE(!Enthaelt(a.journal, "ZWNo") && !Enthaelt(a.journal, "echo"));
    /* ein zweiter Auftrag, gleich welchen Profils, wartet nicht: BUSY */
    PRUEFE(Senden(br, Start(id++, J4, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "BUSY"));
    PRUEFE(Senden(br, ShellStart(id++, J4, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "BUSY"));
    /* Ausgabe: Grenze des Profils (128 KB) */
    GrosseAusgabe(&a, 200000);
    PRUEFE(Senden(br, Op(id++, "status", J3, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "\"ausgabe_gespeichert\":131072"));
    PRUEFE(Senden(br, Op(id++, "output", J3, ",\"offset\":131000,\"laenge\":32768"), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"gespeichert\":131072"));
    PRUEFE(Senden(br, Op(id++, "release", J3, ""), ant, sizeof ant) == 0);
    /* danach gilt im Profil nachweis wieder die alte Grenze */
    PRUEFE(Senden(br, Start(id++, J4, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "laeuft"));
    PRUEFE(a.letzter.profil == PSB_PROFIL_NACHWEIS && a.letzter.skript == NULL && a.letzter.kopie_id == NULL &&
           a.letzter.prozesse == 8);
    GrosseAusgabe(&a, 200000);
    PRUEFE(Senden(br, Op(id++, "status", J4, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "\"ausgabe_gespeichert\":65536"));
    PRUEFE(Senden(br, Op(id++, "release", J4, ""), ant, sizeof ant) == 0);
    /* Absturz waehrend der Shell: der Neustart liest die Zeile und geht in recovery, auch wenn das Profil fehlt */
    PRUEFE(Senden(br, ShellStart(id++, J5, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "laeuft"));
    psb_broker_frei(br);
    g_mit_shell = 0;
    memset(&b, 0, sizeof b);
    br = Neustart(&a, &b, &id, ant, sizeof ant);
    PRUEFE(br != NULL && Enthaelt(ant, "\"modus\":\"recovery\"") && Enthaelt(ant, J5));
    psb_broker_frei(br);
    /* veraenderte Zeile: anderes Programm im Profil shell */
    a.journal[a.journal_n] = '\0';
    {
        char *p = strstr(a.journal, "\"programm\":\"cmd\"");
        PRUEFE(p != NULL);
        if (p != NULL) {
            p[12] = 'x';
            memset(&b, 0, sizeof b);
            PRUEFE(Neu(&b, a.journal, a.journal_n, f, sizeof f) == NULL && Enthaelt(f, "Profil shell"));
        }
    }
    /* verfuegbar ohne vollstaendige Grenzen: der Broker startet nicht */
    g_mit_shell = 1;
    k = Konfig();
    g_mit_shell = 0;
    k.shell.platte_mb = 0;
    be = Backend(&b);
    PRUEFE(psb_broker_neu(&k, &be, 0, NULL, 0, f, sizeof f) == NULL && Enthaelt(f, "shell"));
    printf("P-12: Profil shell geprueft\n");
}

int main(int argc, char **argv)
{
    char ordner[1024];
    int n;
    if (argc != 2) {
        fprintf(stderr, "Aufruf: test_psb <broker/protocol/beispiele>\n");
        return 2;
    }
    PRUEFE(Pfad(ordner, sizeof ordner, argv[1], "/anfragen/gueltig", ""));
    n = OrdnerDurchlaufen(ordner, AnfrageGueltig);
    printf("P-01: %d gueltige Anfragen\n", n);
    PRUEFE(n >= 10);
    n = OrdnerDurchlaufen(ordner, VektorMerken);
    PRUEFE(n >= 10);
    PRUEFE(Pfad(ordner, sizeof ordner, argv[1], "/anfragen/ungueltig", ""));
    n = OrdnerDurchlaufen(ordner, AnfrageUngueltig);
    printf("P-01: %d ungueltige Anfragen\n", n);
    PRUEFE(n >= 70);
    PRUEFE(Pfad(ordner, sizeof ordner, argv[1], "/antworten/gueltig", ""));
    n = OrdnerDurchlaufen(ordner, AntwortGueltig);
    printf("P-01: %d Antworten byte-gleich\n", n);
    PRUEFE(n >= 15);

    PRUEFE(Pfad(ordner, sizeof ordner, argv[1], "/anfragen/gueltig_rust", ""));
    n = OrdnerDurchlaufen(ordner, AnfrageGueltigRust);
    printf("P-11: %d gueltige Anfragen der Rust-Kette\n", n);
    PRUEFE(n == 5 && g_rust_vektoren == 5);
    PRUEFE(OrdnerDurchlaufen(ordner, VektorMerken) == 5);
    PRUEFE(Pfad(ordner, sizeof ordner, argv[1], "/anfragen/ungueltig", ""));
    g_rust_vektoren = 0;
    OrdnerDurchlaufen(ordner, AnfrageUngueltigRust);
    printf("P-11: %d ungueltige Anfragen der Rust-Kette nennen das Feld\n", g_rust_vektoren);
    PRUEFE(g_rust_vektoren >= 30);

    TestGrundlagen();
    TestSitzung();
    TestSlot();
    TestJournal();
    TestJournalKaputt();
    TestIntegritaet();
    TestKette();
    TestRustRegeln();
    TestRustKette();
    TestShell();
    TestMutationen(200000);

    printf("%d Pruefungen, %d Fehler\n", g_geprueft, g_fehler);
    for (n = 0; n < g_vektoren_anzahl; ++n) {
        free(g_vektoren[n]);
    }
    return g_fehler == 0 ? 0 : 1;
}
