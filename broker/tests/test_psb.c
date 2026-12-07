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
 *        einer Nachricht, die nicht dem Schema entspricht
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
    const char *zwei[] = {"hallo", "gcc_15-2"}, *eins[] = {"hallo"};
    int ok = -1;
    memset(&hi, 0, sizeof hi);
    hi.konfig_sha256 = SHA_LEER;
    if (strcmp(name, "hello__bereit.json") == 0) {
        hi.programme_n = 2;
        hi.programme = zwei;
        ok = psb_antwort_hello(1, &hi, &ist, &m);
    } else if (strcmp(name, "hello__recovery.json") == 0) {
        hi.recovery = 1;
        hi.offener_job = JOB;
        hi.programme_n = 1;
        hi.programme = eins;
        ok = psb_antwort_hello(1, &hi, &ist, &m);
    } else if (strcmp(name, "start__laeuft.json") == 0) {
        ok = psb_antwort_zustand(2, JOB, "laeuft", NULL, &ist, &m);
    } else if (strcmp(name, "status__laeuft.json") == 0) {
        ok = psb_antwort_zustand(3, JOB, "laeuft", NULL, &ist, &m);
    } else if (strcmp(name, "status__beendet.json") == 0) {
        ok = psb_antwort_zustand(3, JOB, "beendet", &e, &ist, &m);
    } else if (strcmp(name, "wait__bricht_ab.json") == 0) {
        ok = psb_antwort_zustand(4, JOB, "bricht_ab", NULL, &ist, &m);
    } else if (strcmp(name, "wait__beendet_abbruch.json") == 0) {
        e.ende = PSB_ENDE_ABBRUCH;
        e.abbruch = PSB_ABBRUCH_VERBINDUNG;
        e.exit_code = 0xDEAD0003u;
        e.ausgabe_erzeugt = 70000;
        e.ausgabe_gespeichert = 65536;
        e.ausgabe_gekuerzt = 1;
        memcpy(e.ausgabe_sha256, SHA_LEER, 65);
        ok = psb_antwort_zustand(4, JOB, "beendet", &e, &ist, &m);
    } else if (strcmp(name, "cancel__bricht_ab.json") == 0) {
        ok = psb_antwort_zustand(5, JOB, "bricht_ab", NULL, &ist, &m);
    } else if (strcmp(name, "output__teil.json") == 0) {
        ok = psb_antwort_output(6, JOB, 0, (const unsigned char *)"Hallo", 5, 5, 0, SHA_HALLO, &ist, &m);
    } else if (strcmp(name, "output__leer.json") == 0) {
        ok = psb_antwort_output(6, JOB, 5, (const unsigned char *)"", 0, 5, 0, SHA_HALLO, &ist, &m);
    } else if (strcmp(name, "release__freigegeben.json") == 0) {
        ok = psb_antwort_zustand(7, JOB, "freigegeben", NULL, &ist, &m);
    } else if (strcmp(name, "recover__bereit.json") == 0) {
        ok = psb_antwort_recover(2, JOB, &ist, &m);
    } else if (strcmp(name, "fehler__busy.json") == 0) {
        ok = psb_antwort_fehler(2, PSB_BUSY, "Slot belegt", 0, &ist, &m);
    } else if (strcmp(name, "fehler__schema_id0.json") == 0) {
        ok = psb_antwort_fehler(0, PSB_E_SCHEMA, "args.job_id: ungueltig", 0, &ist, &m);
    } else if (strcmp(name, "fehler__start_win32.json") == 0) {
        ok = psb_antwort_fehler(2, PSB_E_START, "CreateProcessW", 5, &ist, &m);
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
} Attrappe;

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
    a->letzte_argc = s->argc;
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

static psb_backend Backend(Attrappe *a)
{
    psb_backend b;
    b.ctx = a;
    b.journal_anhaengen = A_Journal;
    b.sha256 = A_Sha;
    b.zeit = A_Zeit;
    b.starten = A_Starten;
    b.abbrechen = A_Abbrechen;
    b.warten = A_Warten;
    return b;
}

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

static const char *Hello(int id, const char *token)
{
    snprintf(g_anfrage, sizeof g_anfrage,
             "{\"v\":1,\"id\":%d,\"op\":\"hello\",\"args\":{\"proto_min\":1,\"proto_max\":1,\"client\":\"t\","
             "\"token\":\"%s\"}}",
             id, token);
    return g_anfrage;
}

static const char *Start(int id, const char *job, const char *programm, const char *extra)
{
    snprintf(g_anfrage, sizeof g_anfrage,
             "{\"v\":1,\"id\":%d,\"op\":\"start\",\"args\":{\"job_id\":\"%s\",\"approval_id\":\"17\","
             "\"programm\":\"%s\",\"argv\":[\"a\",\"b c\"]%s,\"warten\":\"hauptprozess\"}}",
             id, job, programm, extra);
    return g_anfrage;
}

static const char *Op(int id, const char *op, const char *job, const char *extra)
{
    snprintf(g_anfrage, sizeof g_anfrage, "{\"v\":1,\"id\":%d,\"op\":\"%s\",\"args\":{\"job_id\":\"%s\"%s}}", id, op,
             job, extra);
    return g_anfrage;
}

static int Enthaelt(const char *s, const char *teil)
{
    return strstr(s, teil) != NULL;
}

static psb_broker *Neu(Attrappe *a, const char *journal, size_t n, char *fehler, size_t fn)
{
    psb_broker_konfig k = Konfig();
    psb_backend b = Backend(a);
    a->br = psb_broker_neu(&k, &b, journal, n, fehler, fn);
    return a->br;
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
static void TestSitzung(void)
{
    static Attrappe a;
    char f[256], ant[8192];
    char falsch[65];
    psb_broker *br;
    memset(&a, 0, sizeof a);
    br = Neu(&a, NULL, 0, f, sizeof f);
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
    /* richtig */
    psb_sitzung_neu(br);
    PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0);
    PRUEFE(Enthaelt(ant, "\"ok\":true") && Enthaelt(ant, "\"modus\":\"bereit\"") &&
           Enthaelt(ant, "\"programme\":[\"hallo\",\"gcc\"]"));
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
    PRUEFE(Senden(br, "{\"v\":1,\"id\":1,\"op\":\"hello\",\"args\":{}}", ant, sizeof ant) == PSB_F_TRENNEN);
    PRUEFE(Enthaelt(ant, "\"id\":0") && Enthaelt(ant, "E_SCHEMA"));
    /* Version */
    psb_sitzung_neu(br);
    PRUEFE(Senden(br, "{\"v\":2,\"id\":1,\"op\":\"hello\",\"args\":{}}", ant, sizeof ant) == PSB_F_TRENNEN);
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
    char f[256], ant[8192];
    psb_broker *br;
    int id = 1;
    memset(&a, 0, sizeof a);
    br = Neu(&a, NULL, 0, f, sizeof f);
    PRUEFE(br != NULL);
    if (br == NULL) {
        return;
    }
    PRUEFE(Senden(br, Hello(id++, TOKEN), ant, sizeof ant) == 0);
    /* E_PATH, E_LIMIT vor jedem Journal-Eintrag */
    PRUEFE(Senden(br, Start(id++, JOB, "cmd", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_PATH"));
    PRUEFE(Senden(br, Start(id++, JOB, "hallo", ",\"grenzen\":{\"prozesse\":9}"), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_LIMIT"));
    PRUEFE(Senden(br, Start(id++, JOB, "hallo", ",\"grenzen\":{\"speicher_job_mb\":100,\"speicher_prozess_mb\":200}"),
                  ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_LIMIT"));
    PRUEFE(a.zeilen == 1);   /* nur "oeffnen" */
    /* unbekannter Auftrag */
    PRUEFE(Senden(br, Op(id++, "status", JOB, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_UNKNOWN_JOB"));
    /* Start: wirksame Grenzen = Obergrenzen, ausser den gesetzten */
    PRUEFE(Senden(br, Start(id++, JOB, "hallo", ",\"grenzen\":{\"prozesse\":2}"), ant, sizeof ant) == 0);
    PRUEFE(Enthaelt(ant, "\"zustand\":\"laeuft\""));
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
           Enthaelt(ant, "\"ausgabe_gespeichert\":5"));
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
           Enthaelt(ant, "\"zustand\":\"freigegeben\""));
    PRUEFE(psb_broker_slot(br) == PSB_SLOT_FREI);
    /* dieselbe job_id nie wieder */
    PRUEFE(Senden(br, Start(id++, JOB, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_DUPLICATE"));
    /* recover ausserhalb recovery */
    PRUEFE(Senden(br, Op(id++, "recover", JOB, ",\"grund\":\"x\""), ant, sizeof ant) == 0 &&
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
        psb_broker_abbrechen(br, PSB_ABBRUCH_VERBINDUNG);
        PRUEFE(a.abgebrochen == 1 && psb_broker_slot(br) == PSB_SLOT_BRICHT_AB);
        A_Warten(&a, 10);
        PRUEFE(psb_broker_slot(br) == PSB_SLOT_BEENDET);
        psb_sitzung_neu(br);
        id = 1;
        PRUEFE(Senden(br, Hello(id++, TOKEN), ant, sizeof ant) == 0);
        PRUEFE(Senden(br, Op(id++, "status", job3, ""), ant, sizeof ant) == 0 &&
               Enthaelt(ant, "\"abbruch\":\"verbindung\""));
        PRUEFE(Enthaelt(a.journal, "\"abbruch\":\"verbindung\""));
    }
    psb_broker_frei(br);
}

/* ------------------------------------------------------------------------------------------ */
/* P-06 Journal                                                                               */
/* ------------------------------------------------------------------------------------------ */
static void TestJournal(void)
{
    static Attrappe a, b, c;
    char f[256], ant[8192];
    psb_broker *br;
    char *kopie;
    size_t n;
    memset(&a, 0, sizeof a);
    br = Neu(&a, NULL, 0, f, sizeof f);
    PRUEFE(br != NULL);
    if (br == NULL) {
        return;
    }
    PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0);
    PRUEFE(Senden(br, Start(2, JOB, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "laeuft"));
    /* "Absturz": der Broker verschwindet ohne ende/release */
    psb_broker_frei(br);

    /* Neustart mit demselben Journal: recovery */
    memset(&b, 0, sizeof b);
    memcpy(b.journal, a.journal, a.journal_n);
    b.journal_n = a.journal_n;
    br = Neu(&b, a.journal, a.journal_n, f, sizeof f);
    PRUEFE(br != NULL && strcmp(f, "recovery") == 0);
    if (br == NULL) {
        return;
    }
    PRUEFE(psb_broker_slot(br) == PSB_SLOT_RECOVERY);
    PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0);
    PRUEFE(Enthaelt(ant, "\"modus\":\"recovery\"") && Enthaelt(ant, "\"offener_job\":\"3f2b8c1e") &&
           Enthaelt(ant, "\"offener_zustand\":\"gestartet\""));
    /* nichts ausser recover, und nie automatisch wiederholen */
    PRUEFE(Senden(br, Start(2, JOB2, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_RECOVERY"));
    PRUEFE(Senden(br, Op(3, "status", JOB, ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_RECOVERY"));
    PRUEFE(b.gestartet == 0);
    PRUEFE(Senden(br, Op(4, "recover", JOB2, ",\"grund\":\"x\""), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "E_UNKNOWN_JOB"));
    PRUEFE(Senden(br, Op(5, "recover", JOB, ",\"grund\":\"geprueft\""), ant, sizeof ant) == 0 &&
           Enthaelt(ant, "\"modus\":\"bereit\""));
    PRUEFE(psb_broker_slot(br) == PSB_SLOT_FREI);
    PRUEFE(Senden(br, Start(6, JOB, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_DUPLICATE"));
    PRUEFE(Senden(br, Start(7, JOB2, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "laeuft"));
    PRUEFE(b.gestartet == 1);
    b.fertig_bei_warten = 1;
    PRUEFE(Senden(br, Op(8, "wait", JOB2, ",\"timeout_ms\":5"), ant, sizeof ant) == 0 && Enthaelt(ant, "beendet"));
    psb_broker_frei(br);   /* Absturz nach ende, vor release */

    /* Neustart: recovery mit offener_zustand beendet; die Kette ueber alle Zeilen ist gueltig */
    memset(&c, 0, sizeof c);
    br = Neu(&c, b.journal, b.journal_n, f, sizeof f);
    PRUEFE(br != NULL);
    if (br != NULL) {
        PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0 && Enthaelt(ant, "\"offener_zustand\":\"beendet\""));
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
    /* gueltige erste Zeile wird angenommen (Gegenprobe zu den beiden vorigen) */
    {
        const char *z = "{\"n\":1,\"vor\":\"0000000000000000000000000000000000000000000000000000000000000000\","
                        "\"zeit\":\"2026-12-08T00:00:00.000Z\",\"art\":\"oeffnen\",\"konfig_sha256\":\"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\",\"broker\":\"0.3.0\"}\n";
        memset(&c, 0, sizeof c);
        br = Neu(&c, z, strlen(z), f, sizeof f);
        PRUEFE(br != NULL);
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
    char f[256], ant[8192];
    psb_broker *br;
    /* "oeffnen" scheitert: kein Broker */
    memset(&a, 0, sizeof a);
    a.journal_kaputt_ab = 1;
    PRUEFE(Neu(&a, NULL, 0, f, sizeof f) == NULL);
    /* "start" scheitert: E_INTERNAL, beenden, kein Prozess */
    memset(&a, 0, sizeof a);
    a.journal_kaputt_ab = 2;
    br = Neu(&a, NULL, 0, f, sizeof f);
    PRUEFE(br != NULL);
    if (br != NULL) {
        PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0);
        PRUEFE(Senden(br, Start(2, JOB, "hallo", ""), ant, sizeof ant) == (PSB_F_TRENNEN | PSB_F_BEENDEN));
        PRUEFE(Enthaelt(ant, "E_INTERNAL") && a.gestartet == 0 && psb_broker_kaputt(br));
        psb_broker_frei(br);
    }
    /* "ende" scheitert: Broker kaputt, wait meldet E_INTERNAL und beendet */
    memset(&a, 0, sizeof a);
    a.journal_kaputt_ab = 3;
    br = Neu(&a, NULL, 0, f, sizeof f);
    PRUEFE(br != NULL);
    if (br != NULL) {
        PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0);
        PRUEFE(Senden(br, Start(2, JOB, "hallo", ""), ant, sizeof ant) == 0 && a.gestartet == 1);
        a.fertig_bei_warten = 1;
        PRUEFE(Senden(br, Op(3, "wait", JOB, ",\"timeout_ms\":5"), ant, sizeof ant) == (PSB_F_TRENNEN | PSB_F_BEENDEN));
        PRUEFE(Enthaelt(ant, "E_INTERNAL"));
        PRUEFE(Senden(br, Op(4, "status", JOB, ""), ant, sizeof ant) == (PSB_F_TRENNEN | PSB_F_BEENDEN));
        psb_broker_frei(br);
    }
    /* Start scheitert im Backend: Journal ende(startfehler)+release, Slot frei, job_id gesperrt */
    memset(&a, 0, sizeof a);
    a.start_code = PSB_E_START;
    br = Neu(&a, NULL, 0, f, sizeof f);
    PRUEFE(br != NULL);
    if (br != NULL) {
        PRUEFE(Senden(br, Hello(1, TOKEN), ant, sizeof ant) == 0);
        PRUEFE(Senden(br, Start(2, JOB, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "\"code\":\"E_START\"") &&
               Enthaelt(ant, "\"win32\":5"));
        PRUEFE(psb_broker_slot(br) == PSB_SLOT_FREI && Enthaelt(a.journal, "startfehler") &&
               Enthaelt(a.journal, "\"art\":\"release\""));
        a.start_code = PSB_E_PATH;
        PRUEFE(Senden(br, Start(3, JOB, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "E_DUPLICATE"));
        PRUEFE(Senden(br, Start(4, JOB2, "hallo", ""), ant, sizeof ant) == 0 && Enthaelt(ant, "\"code\":\"E_PATH\""));
        psb_broker_frei(br);
    }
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
            PRUEFE(a.op >= PSB_OP_HELLO && a.op <= PSB_OP_RECOVER);
            PRUEFE(a.op == PSB_OP_HELLO || psb_job_id_gueltig(a.job_id, strlen(a.job_id)));
            PRUEFE(a.argc >= 0 && a.argc <= PSB_MAX_ARGV);
            psb_anfrage_frei(&a);
        }
    }
    printf("P-08: %ld Mutationen, davon %ld wieder gueltig\n", runden, angenommen);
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

    TestGrundlagen();
    TestSitzung();
    TestSlot();
    TestJournal();
    TestJournalKaputt();
    TestMutationen(200000);

    printf("%d Pruefungen, %d Fehler\n", g_geprueft, g_fehler);
    for (n = 0; n < g_vektoren_anzahl; ++n) {
        free(g_vektoren[n]);
    }
    return g_fehler == 0 ? 0 : 1;
}
