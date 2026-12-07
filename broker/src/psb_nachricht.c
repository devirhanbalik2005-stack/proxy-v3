/*
 * psb_nachricht.c - psb/1: Anfragen lesen, Antworten bauen (AP 3, Paket 3).
 *
 * JSON wird mit Jansson 2.15.1 gelesen (PE-3: kein eigener Parser). Jansson lehnt bereits ab:
 * ungueltiges UTF-8 (auch ueberlange Kodierungen und Surrogate), \u0000 (ohne JSON_ALLOW_NUL),
 * doppelte Schluessel (JSON_REJECT_DUPLICATES), Text nach dem Wert, andere Werte als Objekt oder
 * Array auf oberster Ebene (ohne JSON_DECODE_ANY), zu grosse Ganzzahlen und Verschachtelung ueber
 * 2048 Ebenen. Hier folgt die Schemapruefung: genau die erlaubten Schluessel, Typen und Bereiche.
 * Zahlen mit Bruchteil oder Exponent sind in Jansson JSON_REAL und damit keine Ganzzahl.
 */
#include "psb.h"

#include <jansson.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void Detail(char *d, size_t n, const char *fmt, ...)
{
    va_list ap;
    if (d == NULL || n == 0) {
        return;
    }
    va_start(ap, fmt);
    vsnprintf(d, n, fmt, ap);
    va_end(ap);
}

const char *psb_code_name(psb_code c)
{
    switch (c) {
    case PSB_OK: return "OK";
    case PSB_E_FRAME: return "E_FRAME";
    case PSB_E_SCHEMA: return "E_SCHEMA";
    case PSB_E_SEQUENCE: return "E_SEQUENCE";
    case PSB_E_VERSION: return "E_VERSION";
    case PSB_E_AUTH: return "E_AUTH";
    case PSB_BUSY: return "BUSY";
    case PSB_E_DUPLICATE: return "E_DUPLICATE";
    case PSB_E_UNKNOWN_JOB: return "E_UNKNOWN_JOB";
    case PSB_E_STATE: return "E_STATE";
    case PSB_E_LIMIT: return "E_LIMIT";
    case PSB_E_PATH: return "E_PATH";
    case PSB_E_START: return "E_START";
    case PSB_E_RECOVERY: return "E_RECOVERY";
    case PSB_E_SETUP: return "E_SETUP";
    case PSB_E_INTERNAL: return "E_INTERNAL";
    }
    return "E_INTERNAL";
}

int psb_code_trennt(psb_code c)
{
    return c == PSB_E_FRAME || c == PSB_E_SCHEMA || c == PSB_E_SEQUENCE || c == PSB_E_VERSION ||
           c == PSB_E_AUTH || c == PSB_E_INTERNAL;
}

const char *psb_ende_name(psb_ende e)
{
    switch (e) {
    case PSB_ENDE_NORMAL: return "normal";
    case PSB_ENDE_WANDZEIT: return "wandzeit";
    case PSB_ENDE_CPUZEIT: return "cpuzeit";
    case PSB_ENDE_ABBRUCH: return "abbruch";
    case PSB_ENDE_FEHLER: return "fehler";
    }
    return "fehler";
}

const char *psb_abbruch_name(psb_abbruch a)
{
    switch (a) {
    case PSB_ABBRUCH_KEINER: return "keiner";
    case PSB_ABBRUCH_AUFTRAG: return "auftrag";
    case PSB_ABBRUCH_VERBINDUNG: return "verbindung";
    case PSB_ABBRUCH_BEENDEN: return "beenden";
    }
    return "keiner";
}

/* ------------------------------------------------------------------------------------------ */
/* Rahmen                                                                                     */
/* ------------------------------------------------------------------------------------------ */
psb_code psb_rahmen_laenge(const unsigned char kopf[4], uint32_t *laenge)
{
    uint32_t l = (uint32_t)kopf[0] | ((uint32_t)kopf[1] << 8) | ((uint32_t)kopf[2] << 16) | ((uint32_t)kopf[3] << 24);
    *laenge = l;
    return (l < PSB_MIN_NACHRICHT || l > PSB_MAX_NACHRICHT) ? PSB_E_FRAME : PSB_OK;
}

void psb_rahmen_kopf(uint32_t laenge, unsigned char kopf[4])
{
    kopf[0] = (unsigned char)(laenge & 0xFFu);
    kopf[1] = (unsigned char)((laenge >> 8) & 0xFFu);
    kopf[2] = (unsigned char)((laenge >> 16) & 0xFFu);
    kopf[3] = (unsigned char)((laenge >> 24) & 0xFFu);
}

/* ------------------------------------------------------------------------------------------ */
/* Formate                                                                                    */
/* ------------------------------------------------------------------------------------------ */
static int IstHexKlein(char c)
{
    return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f');
}

int psb_job_id_gueltig(const char *s, size_t n)
{
    size_t i;
    if (s == NULL || n != PSB_JOB_ID_ZEICHEN) {
        return 0;
    }
    for (i = 0; i < n; ++i) {
        if (i == 8 || i == 13 || i == 18 || i == 23) {
            if (s[i] != '-') {
                return 0;
            }
        } else if (!IstHexKlein(s[i])) {
            return 0;
        }
    }
    return 1;
}

int psb_approval_id_gueltig(const char *s, size_t n)
{
    size_t i;
    if (s == NULL || n == 0 || n > PSB_APPROVAL_ZEICHEN) {
        return 0;
    }
    for (i = 0; i < n; ++i) {
        char c = s[i];
        if (!((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '.' ||
              c == '_' || c == ':' || c == '-')) {
            return 0;
        }
    }
    return 1;
}

int psb_programmname_gueltig(const char *s, size_t n)
{
    size_t i;
    if (s == NULL || n == 0 || n > PSB_PROGRAMM_ZEICHEN) {
        return 0;
    }
    for (i = 0; i < n; ++i) {
        char c = s[i];
        if (!((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_' || c == '-')) {
            return 0;
        }
    }
    return 1;
}

int psb_hex64_gueltig(const char *s, size_t n)
{
    size_t i;
    if (s == NULL || n != 64) {
        return 0;
    }
    for (i = 0; i < n; ++i) {
        if (!IstHexKlein(s[i])) {
            return 0;
        }
    }
    return 1;
}

static int OhneSteuerzeichen(const char *s, size_t n)
{
    size_t i;
    for (i = 0; i < n; ++i) {
        unsigned char c = (unsigned char)s[i];
        if (c < 0x20 || c == 0x7F) {
            return 0;
        }
    }
    return 1;
}

static int DruckbaresAscii(const char *s, size_t n)
{
    size_t i;
    for (i = 0; i < n; ++i) {
        unsigned char c = (unsigned char)s[i];
        if (c < 0x20 || c > 0x7E) {
            return 0;
        }
    }
    return 1;
}

void psb_hex(const unsigned char *d, size_t n, char *ziel)
{
    static const char ziffern[] = "0123456789abcdef";
    size_t i;
    for (i = 0; i < n; ++i) {
        ziel[2 * i] = ziffern[d[i] >> 4];
        ziel[2 * i + 1] = ziffern[d[i] & 0x0F];
    }
    ziel[2 * n] = '\0';
}

size_t psb_base64(const unsigned char *d, size_t n, char *ziel)
{
    static const char abc[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    size_t i = 0, o = 0;
    while (i + 3 <= n) {
        uint32_t w = ((uint32_t)d[i] << 16) | ((uint32_t)d[i + 1] << 8) | (uint32_t)d[i + 2];
        ziel[o++] = abc[(w >> 18) & 63u];
        ziel[o++] = abc[(w >> 12) & 63u];
        ziel[o++] = abc[(w >> 6) & 63u];
        ziel[o++] = abc[w & 63u];
        i += 3;
    }
    if (n - i == 1) {
        uint32_t w = (uint32_t)d[i] << 16;
        ziel[o++] = abc[(w >> 18) & 63u];
        ziel[o++] = abc[(w >> 12) & 63u];
        ziel[o++] = '=';
        ziel[o++] = '=';
    } else if (n - i == 2) {
        uint32_t w = ((uint32_t)d[i] << 16) | ((uint32_t)d[i + 1] << 8);
        ziel[o++] = abc[(w >> 18) & 63u];
        ziel[o++] = abc[(w >> 12) & 63u];
        ziel[o++] = abc[(w >> 6) & 63u];
        ziel[o++] = '=';
    }
    ziel[o] = '\0';
    return o;
}

/* ------------------------------------------------------------------------------------------ */
/* Schemapruefung                                                                             */
/* ------------------------------------------------------------------------------------------ */
typedef struct {
    const char *name;
    int pflicht;
} Feld;

/* Jeder Schluessel muss in der Liste stehen, jeder Pflichtschluessel vorhanden sein. Doppelte
 * Schluessel hat Jansson bereits abgelehnt. */
static int FelderPruefen(json_t *o, const Feld *f, size_t n, const char *wo, char *d, size_t dn)
{
    const char *schluessel;
    json_t *wert;
    size_t i;
    if (!json_is_object(o)) {
        Detail(d, dn, "%s: kein Objekt", wo);
        return 0;
    }
    json_object_foreach(o, schluessel, wert) {
        int bekannt = 0;
        (void)wert;
        for (i = 0; i < n; ++i) {
            if (strcmp(schluessel, f[i].name) == 0) {
                bekannt = 1;
                break;
            }
        }
        if (!bekannt) {
            Detail(d, dn, "%s: unbekannter Schluessel", wo);
            return 0;
        }
    }
    for (i = 0; i < n; ++i) {
        if (f[i].pflicht && json_object_get(o, f[i].name) == NULL) {
            Detail(d, dn, "%s.%s: fehlt", wo, f[i].name);
            return 0;
        }
    }
    return 1;
}

static int Ganzzahl(json_t *o, const char *name, unsigned long long min, unsigned long long max,
                    unsigned long long *aus, const char *wo, char *d, size_t dn)
{
    json_t *v = json_object_get(o, name);
    json_int_t w;
    if (!json_is_integer(v)) {
        Detail(d, dn, "%s.%s: keine Ganzzahl", wo, name);
        return 0;
    }
    w = json_integer_value(v);
    if (w < 0 || (unsigned long long)w < min || (unsigned long long)w > max) {
        Detail(d, dn, "%s.%s: ausserhalb %llu..%llu", wo, name, min, max);
        return 0;
    }
    *aus = (unsigned long long)w;
    return 1;
}

static int U32(json_t *o, const char *name, uint32_t min, uint32_t max, uint32_t *aus, const char *wo, char *d,
               size_t dn)
{
    unsigned long long w = 0;
    if (!Ganzzahl(o, name, min, max, &w, wo, d, dn)) {
        return 0;
    }
    *aus = (uint32_t)w;
    return 1;
}

/* Text holen; Laenge in Bytes. */
static int Text(json_t *o, const char *name, const char **s, size_t *n, const char *wo, char *d, size_t dn)
{
    json_t *v = json_object_get(o, name);
    if (!json_is_string(v)) {
        Detail(d, dn, "%s.%s: kein Text", wo, name);
        return 0;
    }
    *s = json_string_value(v);
    *n = json_string_length(v);
    return 1;
}

static int JobId(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    const char *s = NULL;
    size_t n = 0;
    if (!Text(o, "job_id", &s, &n, "args", d, dn)) {
        return 0;
    }
    if (!psb_job_id_gueltig(s, n)) {
        Detail(d, dn, "args.job_id: ungueltig");
        return 0;
    }
    memcpy(a->job_id, s, n + 1);
    return 1;
}

static int ArgsHello(json_t *o, psb_anfrage *a, char *d, size_t dn, psb_code *code)
{
    static const Feld f[] = {{"proto_min", 1}, {"proto_max", 1}, {"client", 1}, {"token", 1}};
    const char *s = NULL;
    size_t n = 0;
    if (!FelderPruefen(o, f, 4, "args", d, dn) || !U32(o, "proto_min", 1, 65535, &a->proto_min, "args", d, dn) ||
        !U32(o, "proto_max", 1, 65535, &a->proto_max, "args", d, dn)) {
        return 0;
    }
    if (a->proto_min > a->proto_max) {
        Detail(d, dn, "args: proto_min > proto_max");
        return 0;
    }
    if (!Text(o, "client", &s, &n, "args", d, dn)) {
        return 0;
    }
    if (n == 0 || n > PSB_CLIENT_ZEICHEN || !DruckbaresAscii(s, n)) {
        Detail(d, dn, "args.client: ungueltig");
        return 0;
    }
    memcpy(a->client, s, n + 1);
    if (!Text(o, "token", &s, &n, "args", d, dn)) {
        return 0;
    }
    if (!psb_hex64_gueltig(s, n)) {
        Detail(d, dn, "args.token: ungueltig");
        return 0;
    }
    memcpy(a->token, s, n + 1);
    if (a->proto_min > PSB_VERSION || a->proto_max < PSB_VERSION) {
        Detail(d, dn, "Protokollbereich %u..%u enthaelt %d nicht", (unsigned)a->proto_min, (unsigned)a->proto_max,
               PSB_VERSION);
        *code = PSB_E_VERSION;
        return 0;
    }
    return 1;
}

static int Grenze(json_t *g, const char *name, uint32_t max, psb_opt *aus, char *d, size_t dn)
{
    if (json_object_get(g, name) == NULL) {
        aus->gesetzt = 0;
        return 1;
    }
    if (!U32(g, name, 1, max, &aus->wert, "args.grenzen", d, dn)) {
        return 0;
    }
    aus->gesetzt = 1;
    return 1;
}

static int ArgsStart(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"job_id", 1},  {"approval_id", 1}, {"programm", 1},
                             {"argv", 1},    {"grenzen", 0},     {"warten", 1}};
    static const Feld fg[] = {{"wandzeit_ms", 0}, {"cpu_ms", 0}, {"prozesse", 0}, {"speicher_prozess_mb", 0},
                              {"speicher_job_mb", 0}};
    const char *s = NULL;
    size_t n = 0, i;
    json_t *argv, *g, *el;
    if (!FelderPruefen(o, f, 6, "args", d, dn) || !JobId(o, a, d, dn)) {
        return 0;
    }
    if (!Text(o, "approval_id", &s, &n, "args", d, dn)) {
        return 0;
    }
    if (!psb_approval_id_gueltig(s, n)) {
        Detail(d, dn, "args.approval_id: ungueltig");
        return 0;
    }
    memcpy(a->approval_id, s, n + 1);
    if (!Text(o, "programm", &s, &n, "args", d, dn)) {
        return 0;
    }
    if (!psb_programmname_gueltig(s, n)) {
        Detail(d, dn, "args.programm: kein Allowlist-Name");
        return 0;
    }
    memcpy(a->programm, s, n + 1);
    argv = json_object_get(o, "argv");
    if (!json_is_array(argv) || json_array_size(argv) > PSB_MAX_ARGV) {
        Detail(d, dn, "args.argv: kein Array mit hoechstens %d Eintraegen", PSB_MAX_ARGV);
        return 0;
    }
    json_array_foreach(argv, i, el) {
        if (!json_is_string(el) || json_string_length(el) > PSB_MAX_ARG_BYTES) {
            Detail(d, dn, "args.argv[%u]: kein Text bis %u Bytes", (unsigned)i, PSB_MAX_ARG_BYTES);
            return 0;
        }
        n = json_string_length(el);
        a->argv[i] = (char *)malloc(n + 1);
        if (a->argv[i] == NULL) {
            Detail(d, dn, "kein Speicher");
            return 0;
        }
        memcpy(a->argv[i], json_string_value(el), n + 1);
        a->argc = (int)i + 1;
    }
    g = json_object_get(o, "grenzen");
    if (g != NULL) {
        if (!FelderPruefen(g, fg, 5, "args.grenzen", d, dn) ||
            !Grenze(g, "wandzeit_ms", 3600000u, &a->grenzen.wandzeit_ms, d, dn) ||
            !Grenze(g, "cpu_ms", 3600000u, &a->grenzen.cpu_ms, d, dn) ||
            !Grenze(g, "prozesse", 64u, &a->grenzen.prozesse, d, dn) ||
            !Grenze(g, "speicher_prozess_mb", 65536u, &a->grenzen.speicher_prozess_mb, d, dn) ||
            !Grenze(g, "speicher_job_mb", 262144u, &a->grenzen.speicher_job_mb, d, dn)) {
            return 0;
        }
    }
    if (!Text(o, "warten", &s, &n, "args", d, dn)) {
        return 0;
    }
    if (n == 12 && memcmp(s, "hauptprozess", 12) == 0) {
        a->warten_job = 0;
    } else if (n == 3 && memcmp(s, "job", 3) == 0) {
        a->warten_job = 1;
    } else {
        Detail(d, dn, "args.warten: unbekannt");
        return 0;
    }
    return 1;
}

static int ArgsJob(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"job_id", 1}};
    return FelderPruefen(o, f, 1, "args", d, dn) && JobId(o, a, d, dn);
}

static int ArgsWait(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"job_id", 1}, {"timeout_ms", 1}};
    return FelderPruefen(o, f, 2, "args", d, dn) && JobId(o, a, d, dn) &&
           U32(o, "timeout_ms", 1, PSB_MAX_WARTEN_MS, &a->timeout_ms, "args", d, dn);
}

static int ArgsOutput(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"job_id", 1}, {"offset", 1}, {"laenge", 1}};
    return FelderPruefen(o, f, 3, "args", d, dn) && JobId(o, a, d, dn) &&
           U32(o, "offset", 0, PSB_MAX_AUSGABE, &a->offset, "args", d, dn) &&
           U32(o, "laenge", 1, PSB_MAX_STUECK, &a->laenge, "args", d, dn);
}

static int ArgsRecover(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"job_id", 1}, {"grund", 1}};
    const char *s = NULL;
    size_t n = 0;
    if (!FelderPruefen(o, f, 2, "args", d, dn) || !JobId(o, a, d, dn) || !Text(o, "grund", &s, &n, "args", d, dn)) {
        return 0;
    }
    if (n == 0 || n > PSB_GRUND_BYTES || !OhneSteuerzeichen(s, n)) {
        Detail(d, dn, "args.grund: 1..%u Bytes ohne Steuerzeichen", PSB_GRUND_BYTES);
        return 0;
    }
    memcpy(a->grund, s, n + 1);
    return 1;
}

void psb_anfrage_frei(psb_anfrage *a)
{
    int i;
    if (a == NULL) {
        return;
    }
    for (i = 0; i < PSB_MAX_ARGV; ++i) {
        free(a->argv[i]);
    }
    memset(a, 0, sizeof *a);
}

psb_code psb_anfrage_lesen(const unsigned char *daten, size_t n, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld huelle[] = {{"v", 1}, {"id", 1}, {"op", 1}, {"args", 1}};
    static const struct {
        const char *name;
        psb_op op;
    } ops[] = {{"hello", PSB_OP_HELLO},   {"start", PSB_OP_START},   {"status", PSB_OP_STATUS},
               {"wait", PSB_OP_WAIT},     {"cancel", PSB_OP_CANCEL}, {"output", PSB_OP_OUTPUT},
               {"release", PSB_OP_RELEASE}, {"recover", PSB_OP_RECOVER}};
    json_error_t fehler;
    json_t *wurzel, *v, *args;
    psb_code code = PSB_E_SCHEMA;
    unsigned long long id = 0;
    const char *s = NULL;
    size_t sn = 0, i;
    int ok = 0;

    memset(a, 0, sizeof *a);
    Detail(d, dn, "ungueltig");
    if (daten == NULL || n < PSB_MIN_NACHRICHT || n > PSB_MAX_NACHRICHT) {
        Detail(d, dn, "Laenge ausserhalb %u..%u", PSB_MIN_NACHRICHT, PSB_MAX_NACHRICHT);
        return PSB_E_FRAME;
    }
    wurzel = json_loadb((const char *)daten, n, JSON_REJECT_DUPLICATES, &fehler);
    if (wurzel == NULL) {
        /* fehler.text kann Teile der Eingabe enthalten (nicht ASCII): nur Position melden */
        Detail(d, dn, "JSON ungueltig bei Byte %ld", (long)fehler.position);
        return PSB_E_SCHEMA;
    }
    if (!json_is_object(wurzel)) {
        Detail(d, dn, "oberste Ebene ist kein Objekt");
        goto ende;
    }
    /* Version zuerst: eine andere Version darf eine andere Huelle haben. */
    v = json_object_get(wurzel, "v");
    if (v != NULL && json_is_integer(v) && json_integer_value(v) != PSB_VERSION) {
        Detail(d, dn, "Version %lld nicht unterstuetzt", (long long)json_integer_value(v));
        code = PSB_E_VERSION;
        goto ende;
    }
    if (!FelderPruefen(wurzel, huelle, 4, "Anfrage", d, dn)) {
        goto ende;
    }
    if (!json_is_integer(v)) {
        Detail(d, dn, "v: keine Ganzzahl");
        goto ende;
    }
    if (!Ganzzahl(wurzel, "id", 1, PSB_MAX_ID, &id, "Anfrage", d, dn)) {
        goto ende;
    }
    a->id = id;
    if (!Text(wurzel, "op", &s, &sn, "Anfrage", d, dn)) {
        goto ende;
    }
    for (i = 0; i < sizeof ops / sizeof ops[0]; ++i) {
        if (strlen(ops[i].name) == sn && memcmp(ops[i].name, s, sn) == 0) {
            a->op = ops[i].op;
            break;
        }
    }
    if (a->op == 0) {
        Detail(d, dn, "op: unbekannt");
        goto ende;
    }
    args = json_object_get(wurzel, "args");
    if (!json_is_object(args)) {
        Detail(d, dn, "args: kein Objekt");
        goto ende;
    }
    switch (a->op) {
    case PSB_OP_HELLO: ok = ArgsHello(args, a, d, dn, &code); break;
    case PSB_OP_START: ok = ArgsStart(args, a, d, dn); break;
    case PSB_OP_STATUS:
    case PSB_OP_CANCEL:
    case PSB_OP_RELEASE: ok = ArgsJob(args, a, d, dn); break;
    case PSB_OP_WAIT: ok = ArgsWait(args, a, d, dn); break;
    case PSB_OP_OUTPUT: ok = ArgsOutput(args, a, d, dn); break;
    case PSB_OP_RECOVER: ok = ArgsRecover(args, a, d, dn); break;
    }
ende:
    json_decref(wurzel);
    if (!ok) {
        psb_anfrage_frei(a);
        return code;
    }
    Detail(d, dn, "in Ordnung");
    return PSB_OK;
}

/* ------------------------------------------------------------------------------------------ */
/* Antworten                                                                                  */
/* ------------------------------------------------------------------------------------------ */
/* Haengt an obj an und gibt bei Fehler 0 zurueck. json_object_set_new uebernimmt wert immer. */
static int Setze(json_t *obj, const char *k, json_t *wert)
{
    return wert != NULL && json_object_set_new(obj, k, wert) == 0;
}

/* Gibt huelle frei. */
static int Ausgeben(json_t *huelle, unsigned char **aus, size_t *aus_n)
{
    const size_t flags = JSON_COMPACT | JSON_ENSURE_ASCII;
    size_t n, m;
    char *p;
    *aus = NULL;
    *aus_n = 0;
    if (huelle == NULL) {
        return 0;
    }
    n = json_dumpb(huelle, NULL, 0, flags);
    if (n == 0 || n > PSB_MAX_NACHRICHT) {
        json_decref(huelle);
        return 0;
    }
    p = (char *)malloc(n);
    if (p == NULL) {
        json_decref(huelle);
        return 0;
    }
    m = json_dumpb(huelle, p, n, flags);
    json_decref(huelle);
    if (m != n) {
        free(p);
        return 0;
    }
    *aus = (unsigned char *)p;
    *aus_n = n;
    return 1;
}

static json_t *Huelle(uint64_t id, int ok)
{
    json_t *h = json_object();
    if (h == NULL || !Setze(h, "v", json_integer(PSB_VERSION)) || !Setze(h, "id", json_integer((json_int_t)id)) ||
        !Setze(h, "ok", json_boolean(ok))) {
        json_decref(h);
        return NULL;
    }
    return h;
}

static int AntwortOk(uint64_t id, json_t *result, unsigned char **aus, size_t *aus_n)
{
    json_t *h;
    if (result == NULL) {
        *aus = NULL;
        *aus_n = 0;
        return 0;
    }
    h = Huelle(id, 1);
    if (h == NULL || !Setze(h, "result", result)) {
        if (h == NULL) {
            json_decref(result);
        }
        json_decref(h);
        *aus = NULL;
        *aus_n = 0;
        return 0;
    }
    return Ausgeben(h, aus, aus_n);
}

int psb_antwort_fehler(uint64_t id, psb_code code, const char *detail, uint32_t win32, unsigned char **aus,
                       size_t *aus_n)
{
    char sauber[PSB_DETAIL_ZEICHEN + 1];
    size_t i = 0;
    json_t *h, *e;
    if (detail != NULL) {
        for (; detail[i] != '\0' && i < PSB_DETAIL_ZEICHEN; ++i) {
            unsigned char c = (unsigned char)detail[i];
            sauber[i] = (c >= 0x20 && c <= 0x7E) ? (char)c : '?';
        }
    }
    sauber[i] = '\0';
    h = Huelle(id, 0);
    e = json_object();
    if (h == NULL || e == NULL || !Setze(e, "code", json_string(psb_code_name(code))) ||
        !Setze(e, "detail", json_string(sauber)) || !Setze(e, "win32", json_integer((json_int_t)win32)) ||
        !Setze(h, "error", e)) {
        json_decref(h);
        *aus = NULL;
        *aus_n = 0;
        return 0;
    }
    return Ausgeben(h, aus, aus_n);
}

int psb_antwort_hello(uint64_t id, const psb_hello_info *hi, unsigned char **aus, size_t *aus_n)
{
    json_t *r = json_object(), *liste = json_array();
    int i, ok;
    ok = r != NULL && liste != NULL && Setze(r, "proto", json_integer(PSB_VERSION)) &&
         Setze(r, "broker", json_string(PSB_BROKER_VERSION)) &&
         Setze(r, "konfig_sha256", json_string(hi->konfig_sha256)) &&
         Setze(r, "modus", json_string(hi->recovery ? "recovery" : "bereit"));
    if (ok && hi->recovery) {
        ok = Setze(r, "offener_job", json_string(hi->offener_job)) &&
             Setze(r, "offener_zustand", json_string(hi->offener_beendet ? "beendet" : "gestartet"));
    }
    for (i = 0; ok && i < hi->programme_n; ++i) {
        ok = json_array_append_new(liste, json_string(hi->programme[i])) == 0;
    }
    if (!ok || !Setze(r, "programme", liste)) {
        if (!ok) {
            json_decref(liste);
        }
        json_decref(r);
        *aus = NULL;
        *aus_n = 0;
        return 0;
    }
    return AntwortOk(id, r, aus, aus_n);
}

static json_t *Ergebnis(const psb_ergebnis *e)
{
    json_t *o = json_object();
    if (o == NULL || !Setze(o, "ende", json_string(psb_ende_name(e->ende))) ||
        !Setze(o, "abbruch", json_string(psb_abbruch_name(e->abbruch))) ||
        !Setze(o, "exit_code", json_integer((json_int_t)e->exit_code)) ||
        !Setze(o, "wall_ms", json_integer((json_int_t)e->wall_ms)) ||
        !Setze(o, "user_ms", json_integer((json_int_t)e->user_ms)) ||
        !Setze(o, "kernel_ms", json_integer((json_int_t)e->kernel_ms)) ||
        !Setze(o, "prozesse_gesamt", json_integer((json_int_t)e->prozesse_gesamt)) ||
        !Setze(o, "cpu_grenze", json_boolean(e->cpu_grenze)) ||
        !Setze(o, "prozess_grenze", json_boolean(e->prozess_grenze)) ||
        !Setze(o, "speicher_grenze", json_boolean(e->speicher_grenze)) ||
        !Setze(o, "abnormale_enden", json_integer((json_int_t)e->abnormale_enden)) ||
        !Setze(o, "restprozesse_beendet", json_boolean(e->restprozesse_beendet)) ||
        !Setze(o, "alle_beendet", json_boolean(e->alle_beendet)) ||
        !Setze(o, "wartefehler", json_integer((json_int_t)e->wartefehler)) ||
        !Setze(o, "ausgabe_erzeugt", json_integer((json_int_t)e->ausgabe_erzeugt)) ||
        !Setze(o, "ausgabe_gespeichert", json_integer((json_int_t)e->ausgabe_gespeichert)) ||
        !Setze(o, "ausgabe_gekuerzt", json_boolean(e->ausgabe_gekuerzt)) ||
        !Setze(o, "ausgabe_sha256", json_string(e->ausgabe_sha256))) {
        json_decref(o);
        return NULL;
    }
    return o;
}

int psb_antwort_zustand(uint64_t id, const char *job_id, const char *zustand, const psb_ergebnis *ergebnis,
                        unsigned char **aus, size_t *aus_n)
{
    json_t *r = json_object();
    if (r == NULL || !Setze(r, "job_id", json_string(job_id)) || !Setze(r, "zustand", json_string(zustand)) ||
        (ergebnis != NULL && !Setze(r, "ergebnis", Ergebnis(ergebnis)))) {
        json_decref(r);
        *aus = NULL;
        *aus_n = 0;
        return 0;
    }
    return AntwortOk(id, r, aus, aus_n);
}

int psb_antwort_output(uint64_t id, const char *job_id, uint32_t offset, const unsigned char *daten, size_t n,
                       uint32_t gespeichert, int gekuerzt, const char *sha256, unsigned char **aus, size_t *aus_n)
{
    char *b64;
    json_t *r;
    *aus = NULL;
    *aus_n = 0;
    if (n > PSB_MAX_STUECK) {
        return 0;
    }
    b64 = (char *)malloc(4 * ((n + 2) / 3) + 1);
    if (b64 == NULL) {
        return 0;
    }
    psb_base64(daten, n, b64);
    r = json_object();
    if (r == NULL || !Setze(r, "job_id", json_string(job_id)) || !Setze(r, "offset", json_integer(offset)) ||
        !Setze(r, "daten_b64", json_string(b64)) || !Setze(r, "gespeichert", json_integer(gespeichert)) ||
        !Setze(r, "gekuerzt", json_boolean(gekuerzt)) || !Setze(r, "sha256", json_string(sha256))) {
        free(b64);
        json_decref(r);
        return 0;
    }
    free(b64);
    return AntwortOk(id, r, aus, aus_n);
}

int psb_antwort_recover(uint64_t id, const char *job_id, unsigned char **aus, size_t *aus_n)
{
    json_t *r = json_object();
    if (r == NULL || !Setze(r, "job_id", json_string(job_id)) || !Setze(r, "modus", json_string("bereit"))) {
        json_decref(r);
        *aus = NULL;
        *aus_n = 0;
        return 0;
    }
    return AntwortOk(id, r, aus, aus_n);
}
