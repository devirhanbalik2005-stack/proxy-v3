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
    case PSB_E_MODUS: return "E_MODUS";
    case PSB_E_INTEGRITAET: return "E_INTEGRITAET";
    case PSB_E_FREIGABE: return "E_FREIGABE";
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
    case PSB_ENDE_PLATTE: return "platte";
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

int psb_hex32_gueltig(const char *s, size_t n)
{
    size_t i;
    if (s == NULL || n != PSB_ID_ZEICHEN) {
        return 0;
    }
    for (i = 0; i < n; ++i) {
        if (!IstHexKlein(s[i])) {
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

/* Geraetenamen von Windows (auch mit Endung, ohne Ruecksicht auf Gross-/Kleinschreibung). */
static int IstGeraetename(const char *s, size_t n)
{
    static const char *const namen[] = {"con", "prn", "aux", "nul", "conin$", "conout$", "clock$"};
    char k[8];
    size_t i, stamm = 0;
    while (stamm < n && s[stamm] != '.') {
        ++stamm;
    }
    if (stamm == 0 || stamm >= sizeof k) {
        return 0;
    }
    for (i = 0; i < stamm; ++i) {
        char c = s[i];
        k[i] = (c >= 'A' && c <= 'Z') ? (char)(c - 'A' + 'a') : c;
    }
    k[stamm] = '\0';
    for (i = 0; i < sizeof namen / sizeof namen[0]; ++i) {
        if (strcmp(k, namen[i]) == 0) {
            return 1;
        }
    }
    if (stamm == 4 && (memcmp(k, "com", 3) == 0 || memcmp(k, "lpt", 3) == 0) && k[3] >= '0' && k[3] <= '9') {
        return 1;
    }
    return 0;
}

/* Segmente [A-Za-z0-9_][A-Za-z0-9._+-]{0,63}, getrennt durch '/', 1..segmente_max Segmente, bis 128 Bytes;
 * kein Segment endet auf '.', kein Geraetename. */
int psb_dateiname_gueltig(const char *s, size_t n, int segmente_max)
{
    size_t i = 0;
    int segmente = 0;
    if (s == NULL || n == 0 || n > PSB_NAME_BYTES || segmente_max < 1 || segmente_max > PSB_NAME_SEGMENTE) {
        return 0;
    }
    while (i < n) {
        size_t a = i;
        char c = s[i];
        if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_')) {
            return 0;
        }
        for (++i; i < n && s[i] != '/'; ++i) {
            c = s[i];
            if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' ||
                  c == '.' || c == '+' || c == '-')) {
                return 0;
            }
        }
        if (i - a > PSB_NAME_SEGMENT_BYTES || s[i - 1] == '.' || IstGeraetename(s + a, i - a)) {
            return 0;
        }
        if (++segmente > segmente_max) {
            return 0;
        }
        if (i < n) {
            ++i;   /* '/' */
            if (i == n) {
                return 0;   /* endet mit '/' */
            }
        }
    }
    return 1;
}

static int EndungIn(const char *seg, size_t n, const char *const *liste)
{
    size_t i, k;
    for (i = 0; liste[i] != NULL; ++i) {
        size_t l = strlen(liste[i]);
        if (n <= l) {
            continue;
        }
        for (k = 0; k < l; ++k) {
            char c = seg[n - l + k];
            if (c >= 'A' && c <= 'Z') {
                c = (char)(c - 'A' + 'a');
            }
            if (c != liste[i][k]) {
                break;
            }
        }
        if (k == l) {
            return 1;
        }
    }
    return 0;
}

static const char *const ENDUNGEN_EINGABE[] = {".c", ".h", ".cc", ".cpp", ".cxx", ".hh", ".hpp", ".hxx", ".inc", NULL};
static const char *const ENDUNGEN_ERZEUGT[] = {".s", ".o", NULL};
/* T-1b (ADR-046): eigene Listen, nie mit den Listen fuer C vereinigt */
static const char *const ENDUNGEN_RUST_EINGABE[] = {".rs", NULL};
static const char *const ENDUNGEN_RUST_ERZEUGT[] = {".rmeta", NULL};

int psb_endung_eingabe_art(psb_kettenart art, const char *seg, size_t n)
{
    if (seg == NULL) {
        return 0;
    }
    switch (art) {
    case PSB_KETTE_C: return EndungIn(seg, n, ENDUNGEN_EINGABE);
    case PSB_KETTE_RUST: return EndungIn(seg, n, ENDUNGEN_RUST_EINGABE);
    }
    return 0;
}

int psb_endung_kette_art(psb_kettenart art, const char *seg, size_t n)
{
    if (psb_endung_eingabe_art(art, seg, n)) {
        return 1;
    }
    if (seg == NULL) {
        return 0;
    }
    switch (art) {
    case PSB_KETTE_C: return EndungIn(seg, n, ENDUNGEN_ERZEUGT);
    case PSB_KETTE_RUST: return EndungIn(seg, n, ENDUNGEN_RUST_ERZEUGT);
    }
    return 0;
}

int psb_endung_eingabe(const char *seg, size_t n)
{
    return psb_endung_eingabe_art(PSB_KETTE_C, seg, n);
}

int psb_endung_kette(const char *seg, size_t n)
{
    return psb_endung_kette_art(PSB_KETTE_C, seg, n);
}

int psb_programm_passt(int kette, psb_kettenart art, const char *programm)
{
    int rust = programm != NULL && strcmp(programm, PSB_PROGRAMM_RUST) == 0;
    return programm != NULL && rust == (kette && art == PSB_KETTE_RUST);
}

int psb_umgebungswert_gueltig(const char *s, size_t n)
{
    size_t i;
    if (s == NULL || n == 0 || n > PSB_UMGEBUNGSWERT_BYTES || s[0] == '/') {
        return 0;
    }
    for (i = 0; i < n; ++i) {
        char c = s[i];
        if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '.' || c == '_' ||
              c == '+' || c == '/' || c == '-')) {
            return 0;
        }
        if (c == '.' && i > 0 && s[i - 1] == '.') {
            return 0;
        }
    }
    return 1;
}

int psb_eingabename_gueltig(const char *s, size_t n)
{
    return psb_eingabename_art(PSB_KETTE_C, s, n);
}

int psb_eingabename_art(psb_kettenart art, const char *s, size_t n)
{
    size_t i, letztes = 0;
    if (!psb_dateiname_gueltig(s, n, PSB_NAME_SEGMENTE)) {
        return 0;
    }
    for (i = 0; i < n; ++i) {
        if (s[i] == '/') {
            letztes = i + 1;
        }
    }
    for (i = 0; i < letztes; ++i) {
        if (s[i] == '.') {
            return 0;   /* Zwischenordner ohne Punkt (kein "x.dll" als Ordner) */
        }
    }
    return psb_endung_eingabe_art(art, s + letztes, n - letztes);
}

static int B64Wert(char c)
{
    if (c >= 'A' && c <= 'Z') {
        return c - 'A';
    }
    if (c >= 'a' && c <= 'z') {
        return c - 'a' + 26;
    }
    if (c >= '0' && c <= '9') {
        return c - '0' + 52;
    }
    if (c == '+') {
        return 62;
    }
    if (c == '/') {
        return 63;
    }
    return -1;
}

int psb_base64_lesen(const char *s, size_t n, unsigned char *ziel, size_t *ziel_n)
{
    size_t i, o = 0;
    *ziel_n = 0;
    if (n % 4 != 0) {
        return 0;
    }
    for (i = 0; i < n; i += 4) {
        int w[4], k, pad = 0;
        uint32_t v;
        for (k = 0; k < 4; ++k) {
            if (s[i + k] == '=' && i + 4 == n && k >= 2) {
                w[k] = 0;
                ++pad;
            } else {
                if (pad > 0) {
                    return 0;   /* Zeichen nach '=' */
                }
                w[k] = B64Wert(s[i + k]);
                if (w[k] < 0) {
                    return 0;
                }
            }
        }
        v = ((uint32_t)w[0] << 18) | ((uint32_t)w[1] << 12) | ((uint32_t)w[2] << 6) | (uint32_t)w[3];
        /* kanonisch: ungenutzte Bits muessen 0 sein */
        if ((pad == 1 && (v & 0xFFu) != 0) || (pad == 2 && (v & 0xFFFFu) != 0)) {
            return 0;
        }
        ziel[o++] = (unsigned char)(v >> 16);
        if (pad < 2) {
            ziel[o++] = (unsigned char)((v >> 8) & 0xFFu);
        }
        if (pad < 1) {
            ziel[o++] = (unsigned char)(v & 0xFFu);
        }
    }
    *ziel_n = o;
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

static int Hex64(json_t *o, const char *name, char *ziel, const char *wo, char *d, size_t dn)
{
    const char *s = NULL;
    size_t n = 0;
    if (!Text(o, name, &s, &n, wo, d, dn)) {
        return 0;
    }
    if (!psb_hex64_gueltig(s, n)) {
        Detail(d, dn, "%s.%s: keine 64 Hex-Zeichen (klein)", wo, name);
        return 0;
    }
    memcpy(ziel, s, n + 1);
    return 1;
}

static int Hex32(json_t *o, const char *name, char *ziel, const char *wo, char *d, size_t dn)
{
    const char *s = NULL;
    size_t n = 0;
    if (!Text(o, name, &s, &n, wo, d, dn)) {
        return 0;
    }
    if (!psb_hex32_gueltig(s, n)) {
        Detail(d, dn, "%s.%s: keine 32 Hex-Zeichen (klein)", wo, name);
        return 0;
    }
    memcpy(ziel, s, n + 1);
    return 1;
}

static int ApprovalId(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    const char *s = NULL;
    size_t n = 0;
    if (!Text(o, "approval_id", &s, &n, "args", d, dn)) {
        return 0;
    }
    if (!psb_approval_id_gueltig(s, n)) {
        Detail(d, dn, "args.approval_id: ungueltig");
        return 0;
    }
    memcpy(a->approval_id, s, n + 1);
    return 1;
}

/* Freigabe-Bindung: approval_id, nonce, befund_sha256 */
static int Bindung(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    return ApprovalId(o, a, d, dn) && Hex32(o, "nonce", a->nonce, "args", d, dn) &&
           Hex64(o, "befund_sha256", a->befund_sha256, "args", d, dn);
}

static int ArgsHello(json_t *o, psb_anfrage *a, char *d, size_t dn, psb_code *code)
{
    static const Feld f[] = {{"proto_min", 1}, {"proto_max", 1}, {"client", 1}, {"token", 1}, {"anker", 0}};
    static const Feld fa[] = {{"broker_id", 1}, {"n", 1}, {"sha256", 1}};
    const char *s = NULL;
    size_t n = 0;
    json_t *anker;
    if (!FelderPruefen(o, f, 5, "args", d, dn) || !U32(o, "proto_min", 1, 65535, &a->proto_min, "args", d, dn) ||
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
    anker = json_object_get(o, "anker");
    if (anker != NULL) {
        unsigned long long an = 0;
        if (!FelderPruefen(anker, fa, 3, "args.anker", d, dn) ||
            !Hex32(anker, "broker_id", a->anker_broker_id, "args.anker", d, dn) ||
            !Ganzzahl(anker, "n", 1, PSB_MAX_ID, &an, "args.anker", d, dn) ||
            !Hex64(anker, "sha256", a->anker_sha256, "args.anker", d, dn)) {
            return 0;
        }
        a->anker_n = an;
        a->anker_gesetzt = 1;
    }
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

static int KetteId(json_t *o, psb_anfrage *a, char *d, size_t dn);

/* T-1b: ein Wert von args.umgebung */
static int Umgebungswert(json_t *u, const char *name, char ziel[PSB_UMGEBUNGSWERT_BYTES + 1], char *d, size_t dn)
{
    const char *s = NULL;
    size_t n = 0;
    if (!Text(u, name, &s, &n, "args.umgebung", d, dn)) {
        return 0;
    }
    if (!psb_umgebungswert_gueltig(s, n)) {
        Detail(d, dn, "args.umgebung.%s: 1..%u Zeichen [A-Za-z0-9._+/-], relativ, ohne ..", name,
               PSB_UMGEBUNGSWERT_BYTES);
        return 0;
    }
    memcpy(ziel, s, n + 1);
    return 1;
}

/* T-1b: genau diese zwei Namen, beide Pflicht; jeder andere Name ist ein Schemafehler. */
static int Umgebung(json_t *u, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"CARGO_MANIFEST_DIR", 1}, {"CARGO_PKG_VERSION", 1}};
    if (!FelderPruefen(u, f, 2, "args.umgebung", d, dn) ||
        !Umgebungswert(u, "CARGO_MANIFEST_DIR", a->cargo_manifest_dir, d, dn) ||
        !Umgebungswert(u, "CARGO_PKG_VERSION", a->cargo_pkg_version, d, dn)) {
        return 0;
    }
    a->umgebung_gesetzt = 1;
    return 1;
}

/* ADR-048: args.profil. Pflicht, genau zwei Werte, keine Vorgabe. */
static int Profil(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    const char *s = NULL;
    size_t n = 0;
    if (!json_is_object(o)) {
        Detail(d, dn, "args: kein Objekt");
        return 0;
    }
    if (json_object_get(o, "profil") == NULL) {
        Detail(d, dn, "args.profil: fehlt");
        return 0;
    }
    if (!Text(o, "profil", &s, &n, "args", d, dn)) {
        return 0;
    }
    if (n == 8 && memcmp(s, "nachweis", 8) == 0) {
        a->profil = PSB_PROFIL_NACHWEIS;
    } else if (n == 5 && memcmp(s, "shell", 5) == 0) {
        a->profil = PSB_PROFIL_SHELL;
    } else {
        Detail(d, dn, "args.profil: unbekannt");
        return 0;
    }
    return 1;
}

/* Skript des Profils shell: 1..PSB_MAX_STUECK Bytes, ohne Nullbyte (cmd.exe laese dahinter anders weiter). */
static int Skript(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    const char *s = NULL;
    size_t n = 0;
    if (!Text(o, "skript_b64", &s, &n, "args", d, dn)) {
        return 0;
    }
    if (n == 0 || n > 4 * ((PSB_MAX_STUECK + 2) / 3)) {
        Detail(d, dn, "args.skript_b64: 1..%u Bytes", PSB_MAX_STUECK);
        return 0;
    }
    a->daten = (unsigned char *)malloc(3 * (n / 4) + 1);
    if (a->daten == NULL) {
        Detail(d, dn, "kein Speicher");
        return 0;
    }
    if (!psb_base64_lesen(s, n, a->daten, &a->daten_n) || a->daten_n == 0 || a->daten_n > PSB_MAX_STUECK) {
        Detail(d, dn, "args.skript_b64: kein kanonisches Base64 mit 1..%u Bytes", PSB_MAX_STUECK);
        return 0;
    }
    if (memchr(a->daten, 0, a->daten_n) != NULL) {
        Detail(d, dn, "args.skript_b64: Nullbyte im Skript");
        return 0;
    }
    return 1;
}

static int ArgsStart(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"job_id", 1}, {"approval_id", 1}, {"profil", 1},   {"programm", 1}, {"argv", 1},
                             {"grenzen", 0}, {"warten", 1},      {"kette_id", 0}, {"umgebung", 0}};
    static const Feld fs[] = {{"job_id", 1},     {"approval_id", 1}, {"profil", 1}, {"kopie_id", 1},
                              {"skript_b64", 1}, {"grenzen", 0},     {"warten", 1}};
    static const Feld fg[] = {{"wandzeit_ms", 0}, {"cpu_ms", 0}, {"prozesse", 0}, {"speicher_prozess_mb", 0},
                              {"speicher_job_mb", 0}};
    const char *s = NULL;
    size_t n = 0, i;
    json_t *argv, *g, *el;
    int shell;
    if (!Profil(o, a, d, dn)) {
        return 0;
    }
    shell = a->profil == PSB_PROFIL_SHELL;
    if (!(shell ? FelderPruefen(o, fs, 7, "args", d, dn) : FelderPruefen(o, f, 9, "args", d, dn)) ||
        !JobId(o, a, d, dn)) {
        return 0;
    }
    if (json_object_get(o, "kette_id") != NULL && !KetteId(o, a, d, dn)) {
        return 0;
    }
    if (json_object_get(o, "umgebung") != NULL && !Umgebung(json_object_get(o, "umgebung"), a, d, dn)) {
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
    if (shell) {
        if (!Text(o, "kopie_id", &s, &n, "args", d, dn)) {
            return 0;
        }
        if (!psb_job_id_gueltig(s, n)) {
            Detail(d, dn, "args.kopie_id: ungueltig");
            return 0;
        }
        memcpy(a->kopie_id, s, n + 1);
        if (!Skript(o, a, d, dn)) {
            return 0;
        }
        goto grenzen;
    }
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
grenzen:
    g = json_object_get(o, "grenzen");
    if (g != NULL) {
        if (!FelderPruefen(g, fg, 5, "args.grenzen", d, dn) ||
            !Grenze(g, "wandzeit_ms", 3600000u, &a->grenzen.wandzeit_ms, d, dn) ||
            !Grenze(g, "cpu_ms", 3600000u, &a->grenzen.cpu_ms, d, dn) ||
            !Grenze(g, "prozesse", shell ? PSB_MAX_PROZESSE_SHELL : PSB_MAX_PROZESSE, &a->grenzen.prozesse, d, dn) ||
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
           U32(o, "offset", 0, PSB_MAX_AUSGABE_SHELL, &a->offset, "args", d, dn) &&
           U32(o, "laenge", 1, PSB_MAX_STUECK, &a->laenge, "args", d, dn);
}

static int ArgsRecover(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"job_id", 1}, {"grund", 1}, {"approval_id", 1}, {"nonce", 1}, {"befund_sha256", 1}};
    const char *s = NULL;
    size_t n = 0;
    if (!FelderPruefen(o, f, 5, "args", d, dn) || !JobId(o, a, d, dn) || !Bindung(o, a, d, dn) ||
        !Text(o, "grund", &s, &n, "args", d, dn)) {
        return 0;
    }
    if (n == 0 || n > PSB_GRUND_BYTES || !OhneSteuerzeichen(s, n)) {
        Detail(d, dn, "args.grund: 1..%u Bytes ohne Steuerzeichen", PSB_GRUND_BYTES);
        return 0;
    }
    memcpy(a->grund, s, n + 1);
    return 1;
}

static int ArgsJournalLesen(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"ab", 1}};
    unsigned long long ab = 0;
    if (!FelderPruefen(o, f, 1, "args", d, dn) || !Ganzzahl(o, "ab", 1, PSB_MAX_ID, &ab, "args", d, dn)) {
        return 0;
    }
    a->ab = ab;
    return 1;
}

static int ArgsAbgleichEnde(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"n", 1}, {"sha256", 1}};
    unsigned long long n = 0;
    if (!FelderPruefen(o, f, 2, "args", d, dn) || !Ganzzahl(o, "n", 1, PSB_MAX_ID, &n, "args", d, dn) ||
        !Hex64(o, "sha256", a->ziel_sha256, "args", d, dn)) {
        return 0;
    }
    a->ziel_n = n;
    return 1;
}

static int ArgsIntegritaetMelden(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"befund_sha256", 1}};
    return FelderPruefen(o, f, 1, "args", d, dn) && Hex64(o, "befund_sha256", a->befund_sha256, "args", d, dn);
}

static int ArgsBindung(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"approval_id", 1}, {"nonce", 1}, {"befund_sha256", 1}};
    return FelderPruefen(o, f, 3, "args", d, dn) && Bindung(o, a, d, dn);
}

/* AP 4: Kette */
static int KetteId(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    const char *s = NULL;
    size_t n = 0;
    if (!Text(o, "kette_id", &s, &n, "args", d, dn)) {
        return 0;
    }
    if (!psb_job_id_gueltig(s, n)) {
        Detail(d, dn, "args.kette_id: ungueltig");
        return 0;
    }
    memcpy(a->kette_id, s, n + 1);
    a->kette_gesetzt = 1;
    return 1;
}

static int Name(json_t *o, psb_anfrage *a, int segmente_max, char *d, size_t dn)
{
    const char *s = NULL;
    size_t n = 0;
    if (!Text(o, "name", &s, &n, "args", d, dn)) {
        return 0;
    }
    if (!psb_dateiname_gueltig(s, n, segmente_max)) {
        Detail(d, dn, "args.name: ungueltig");
        return 0;
    }
    memcpy(a->name, s, n + 1);
    return 1;
}

static int ArgsKette(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"kette_id", 1}};
    return FelderPruefen(o, f, 1, "args", d, dn) && KetteId(o, a, d, dn);
}

/* T-1b: kette_oeffnen mit optionaler Art. Nur "rust"; ohne Angabe gilt C wie bisher. */
static int ArgsKetteOeffnen(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"kette_id", 1}, {"art", 0}};
    const char *s = NULL;
    size_t n = 0;
    if (!FelderPruefen(o, f, 2, "args", d, dn) || !KetteId(o, a, d, dn)) {
        return 0;
    }
    if (json_object_get(o, "art") == NULL) {
        return 1;
    }
    if (!Text(o, "art", &s, &n, "args", d, dn)) {
        return 0;
    }
    if (n != 4 || memcmp(s, "rust", 4) != 0) {
        Detail(d, dn, "args.art: unbekannt");
        return 0;
    }
    a->kettenart = PSB_KETTE_RUST;
    return 1;
}

static int ArgsDateiSchreiben(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"kette_id", 1}, {"name", 1}, {"offset", 1}, {"daten_b64", 1}};
    const char *s = NULL;
    size_t n = 0;
    unsigned long long off = 0;
    if (!FelderPruefen(o, f, 4, "args", d, dn) || !KetteId(o, a, d, dn) || !Name(o, a, PSB_NAME_SEGMENTE, d, dn) ||
        !Ganzzahl(o, "offset", 0, PSB_DATEI_MAX_BYTES, &off, "args", d, dn) ||
        !Text(o, "daten_b64", &s, &n, "args", d, dn)) {
        return 0;
    }
    a->datei_offset = off;
    if (n == 0 || n > 4 * ((PSB_MAX_STUECK + 2) / 3)) {
        Detail(d, dn, "args.daten_b64: 1..%u Bytes je Stueck", PSB_MAX_STUECK);
        return 0;
    }
    a->daten = (unsigned char *)malloc(3 * (n / 4) + 1);
    if (a->daten == NULL) {
        Detail(d, dn, "kein Speicher");
        return 0;
    }
    if (!psb_base64_lesen(s, n, a->daten, &a->daten_n) || a->daten_n == 0 || a->daten_n > PSB_MAX_STUECK) {
        Detail(d, dn, "args.daten_b64: kein kanonisches Base64 mit 1..%u Bytes", PSB_MAX_STUECK);
        return 0;
    }
    return 1;
}

static int ArgsDateiLesen(json_t *o, psb_anfrage *a, char *d, size_t dn)
{
    static const Feld f[] = {{"kette_id", 1}, {"name", 1}, {"offset", 1}, {"laenge", 1}};
    unsigned long long off = 0;
    if (!FelderPruefen(o, f, 4, "args", d, dn) || !KetteId(o, a, d, dn) || !Name(o, a, 1, d, dn) ||
        !Ganzzahl(o, "offset", 0, PSB_DATEI_MAX_BYTES, &off, "args", d, dn) ||
        !U32(o, "laenge", 1, PSB_MAX_STUECK, &a->laenge, "args", d, dn)) {
        return 0;
    }
    a->datei_offset = off;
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
    free(a->daten);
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
               {"release", PSB_OP_RELEASE}, {"recover", PSB_OP_RECOVER},
               {"journal_lesen", PSB_OP_JOURNAL_LESEN}, {"abgleich_ende", PSB_OP_ABGLEICH_ENDE},
               {"integritaet_melden", PSB_OP_INTEGRITAET_MELDEN}, {"journal_anlegen", PSB_OP_JOURNAL_ANLEGEN},
               {"integritaet_aufheben", PSB_OP_INTEGRITAET_AUFHEBEN}, {"kette_oeffnen", PSB_OP_KETTE_OEFFNEN},
               {"datei_schreiben", PSB_OP_DATEI_SCHREIBEN}, {"datei_lesen", PSB_OP_DATEI_LESEN},
               {"kette_schliessen", PSB_OP_KETTE_SCHLIESSEN}};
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
    case PSB_OP_JOURNAL_LESEN: ok = ArgsJournalLesen(args, a, d, dn); break;
    case PSB_OP_ABGLEICH_ENDE: ok = ArgsAbgleichEnde(args, a, d, dn); break;
    case PSB_OP_INTEGRITAET_MELDEN: ok = ArgsIntegritaetMelden(args, a, d, dn); break;
    case PSB_OP_JOURNAL_ANLEGEN:
    case PSB_OP_INTEGRITAET_AUFHEBEN: ok = ArgsBindung(args, a, d, dn); break;
    case PSB_OP_KETTE_OEFFNEN: ok = ArgsKetteOeffnen(args, a, d, dn); break;
    case PSB_OP_KETTE_SCHLIESSEN: ok = ArgsKette(args, a, d, dn); break;
    case PSB_OP_DATEI_SCHREIBEN: ok = ArgsDateiSchreiben(args, a, d, dn); break;
    case PSB_OP_DATEI_LESEN: ok = ArgsDateiLesen(args, a, d, dn); break;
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

static const char NULL_HASH64[] = "0000000000000000000000000000000000000000000000000000000000000000";

static json_t *Huelle(uint64_t id, const psb_jpos *j, int ok)
{
    json_t *h = json_object(), *jo = json_object();
    if (h == NULL || jo == NULL || !Setze(h, "v", json_integer(PSB_VERSION)) ||
        !Setze(h, "id", json_integer((json_int_t)id)) || !Setze(h, "ok", json_boolean(ok)) ||
        !Setze(jo, "n", json_integer((json_int_t)(j != NULL ? j->n : 0))) ||
        !Setze(jo, "sha256", json_string(j != NULL && j->n > 0 ? j->sha256 : NULL_HASH64))) {
        json_decref(h);
        json_decref(jo);
        return NULL;
    }
    if (!Setze(h, "journal", jo)) {
        json_decref(h);
        return NULL;
    }
    return h;
}

static int AntwortOk(uint64_t id, const psb_jpos *j, json_t *result, unsigned char **aus, size_t *aus_n)
{
    json_t *h;
    if (result == NULL) {
        *aus = NULL;
        *aus_n = 0;
        return 0;
    }
    h = Huelle(id, j, 1);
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

int psb_antwort_fehler(uint64_t id, const psb_jpos *j, psb_code code, const char *detail, uint32_t win32,
                       unsigned char **aus, size_t *aus_n)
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
    h = Huelle(id, j, 0);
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

size_t psb_befund_text(const psb_befund *b, char *ziel, size_t n)
{
    int r = snprintf(ziel, n,
                     "psb-befund/2\nzustand=%s\ngrund=%s\nkonfig_sha256=%s\nort=%s\nbroker_id=%s\njournal_n=%llu\n"
                     "journal_sha256=%s\nanker_broker_id=%s\nanker_n=%llu\nanker_sha256=%s\noffener_job=%s\n",
                     b->zustand, b->grund, b->konfig_sha256, b->ort, b->broker_id, (unsigned long long)b->journal_n,
                     b->journal_sha256, b->anker_broker_id, (unsigned long long)b->anker_n, b->anker_sha256,
                     b->offener_job);
    return (r > 0 && (size_t)r < n) ? (size_t)r : 0;
}

static json_t *BefundJson(const psb_befund *b)
{
    json_t *o = json_object();
    if (o == NULL || !Setze(o, "zustand", json_string(b->zustand)) || !Setze(o, "grund", json_string(b->grund)) ||
        !Setze(o, "konfig_sha256", json_string(b->konfig_sha256)) || !Setze(o, "ort", json_string(b->ort)) ||
        !Setze(o, "broker_id", json_string(b->broker_id)) ||
        !Setze(o, "journal_n", json_integer((json_int_t)b->journal_n)) ||
        !Setze(o, "journal_sha256", json_string(b->journal_sha256)) ||
        !Setze(o, "anker_broker_id", json_string(b->anker_broker_id)) ||
        !Setze(o, "anker_n", json_integer((json_int_t)b->anker_n)) ||
        !Setze(o, "anker_sha256", json_string(b->anker_sha256)) ||
        !Setze(o, "offener_job", json_string(b->offener_job))) {
        json_decref(o);
        return NULL;
    }
    return o;
}

/* Gemeinsamer Teil von hello und Modus-Antworten: modus, broker_id, offener Auftrag, Befund. */
static int ModusFelder(json_t *r, const psb_hello_info *hi)
{
    int recovery = strcmp(hi->modus, "recovery") == 0;
    if (!Setze(r, "modus", json_string(hi->modus)) ||
        !Setze(r, "broker_id", json_string(hi->broker_id[0] != '\0' ? hi->broker_id : "-"))) {
        return 0;
    }
    if (recovery && (!Setze(r, "offener_job", json_string(hi->offener_job)) ||
                     !Setze(r, "offener_zustand", json_string(hi->offener_beendet ? "beendet" : "gestartet")))) {
        return 0;
    }
    return Setze(r, "befund", BefundJson(hi->befund)) && Setze(r, "befund_sha256", json_string(hi->befund_sha256));
}

static json_t *ShellJson(const psb_shell *s)
{
    json_t *o = json_object(), *g = json_object();
    if (o == NULL || g == NULL || s == NULL || !Setze(g, "wandzeit_ms", json_integer(s->wandzeit_ms)) ||
        !Setze(g, "cpu_ms", json_integer(s->cpu_ms)) || !Setze(g, "prozesse", json_integer(s->prozesse)) ||
        !Setze(g, "speicher_prozess_mb", json_integer(s->speicher_prozess_mb)) ||
        !Setze(g, "speicher_job_mb", json_integer(s->speicher_job_mb)) ||
        !Setze(g, "platte_mb", json_integer(s->platte_mb)) || !Setze(g, "ausgabe_kb", json_integer(s->ausgabe_kb)) ||
        !Setze(o, "verfuegbar", json_boolean(s->verfuegbar)) || !Setze(o, "grund", json_string(s->grund))) {
        json_decref(o);
        json_decref(g);
        return NULL;
    }
    if (!Setze(o, "grenzen", g)) {
        json_decref(o);
        return NULL;
    }
    return o;
}

int psb_antwort_hello(uint64_t id, const psb_jpos *j, const psb_hello_info *hi, unsigned char **aus, size_t *aus_n)
{
    json_t *r = json_object(), *liste = json_array();
    int i, ok;
    ok = r != NULL && liste != NULL && Setze(r, "proto", json_integer(PSB_VERSION)) &&
         Setze(r, "broker", json_string(PSB_BROKER_VERSION)) &&
         Setze(r, "konfig_sha256", json_string(hi->konfig_sha256)) && ModusFelder(r, hi);
    for (i = 0; ok && i < hi->programme_n; ++i) {
        ok = json_array_append_new(liste, json_string(hi->programme[i])) == 0;
    }
    ok = ok && Setze(r, "shell", ShellJson(hi->shell));
    if (!ok || !Setze(r, "programme", liste)) {
        if (!ok) {
            json_decref(liste);
        }
        json_decref(r);
        *aus = NULL;
        *aus_n = 0;
        return 0;
    }
    return AntwortOk(id, j, r, aus, aus_n);
}

int psb_antwort_modus(uint64_t id, const psb_jpos *j, const psb_hello_info *hi, unsigned char **aus, size_t *aus_n)
{
    json_t *r = json_object();
    if (r == NULL || !ModusFelder(r, hi)) {
        json_decref(r);
        *aus = NULL;
        *aus_n = 0;
        return 0;
    }
    return AntwortOk(id, j, r, aus, aus_n);
}

int psb_antwort_zeilen(uint64_t id, const psb_jpos *j, uint64_t ab, const char *const *zeilen, const size_t *laengen,
                       size_t anzahl, unsigned char **aus, size_t *aus_n)
{
    json_t *r = json_object(), *liste = json_array();
    size_t i;
    int ok = r != NULL && liste != NULL && Setze(r, "ab", json_integer((json_int_t)ab));
    for (i = 0; ok && i < anzahl; ++i) {
        ok = json_array_append_new(liste, json_stringn(zeilen[i], laengen[i])) == 0;
    }
    if (!ok || !Setze(r, "zeilen", liste)) {
        if (!ok) {
            json_decref(liste);
        }
        json_decref(r);
        *aus = NULL;
        *aus_n = 0;
        return 0;
    }
    return AntwortOk(id, j, r, aus, aus_n);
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

int psb_antwort_zustand(uint64_t id, const psb_jpos *j, const char *job_id, const char *zustand,
                        const psb_ergebnis *ergebnis, unsigned char **aus, size_t *aus_n)
{
    json_t *r = json_object();
    if (r == NULL || !Setze(r, "job_id", json_string(job_id)) || !Setze(r, "zustand", json_string(zustand)) ||
        (ergebnis != NULL && !Setze(r, "ergebnis", Ergebnis(ergebnis)))) {
        json_decref(r);
        *aus = NULL;
        *aus_n = 0;
        return 0;
    }
    return AntwortOk(id, j, r, aus, aus_n);
}

int psb_antwort_output(uint64_t id, const psb_jpos *j, const char *job_id, uint32_t offset,
                       const unsigned char *daten, size_t n, uint32_t gespeichert, int gekuerzt, const char *sha256,
                       unsigned char **aus, size_t *aus_n)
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
    return AntwortOk(id, j, r, aus, aus_n);
}

int psb_antwort_recover(uint64_t id, const psb_jpos *j, const char *job_id, unsigned char **aus, size_t *aus_n)
{
    json_t *r = json_object();
    if (r == NULL || !Setze(r, "job_id", json_string(job_id)) || !Setze(r, "modus", json_string("bereit"))) {
        json_decref(r);
        *aus = NULL;
        *aus_n = 0;
        return 0;
    }
    return AntwortOk(id, j, r, aus, aus_n);
}

/* ------------------------------------------------------------------------------------------ */
/* AP 4: Kette                                                                                */
/* ------------------------------------------------------------------------------------------ */
int psb_antwort_kette(uint64_t id, const psb_jpos *j, const char *kette_id, const char *phase, unsigned char **aus,
                      size_t *aus_n)
{
    json_t *r = json_object();
    if (r == NULL || !Setze(r, "kette_id", json_string(kette_id)) || !Setze(r, "phase", json_string(phase))) {
        json_decref(r);
        *aus = NULL;
        *aus_n = 0;
        return 0;
    }
    return AntwortOk(id, j, r, aus, aus_n);
}

int psb_antwort_geschrieben(uint64_t id, const psb_jpos *j, const char *kette_id, const char *name, uint64_t groesse,
                            unsigned char **aus, size_t *aus_n)
{
    json_t *r = json_object();
    if (r == NULL || !Setze(r, "kette_id", json_string(kette_id)) || !Setze(r, "name", json_string(name)) ||
        !Setze(r, "groesse", json_integer((json_int_t)groesse))) {
        json_decref(r);
        *aus = NULL;
        *aus_n = 0;
        return 0;
    }
    return AntwortOk(id, j, r, aus, aus_n);
}

int psb_antwort_datei(uint64_t id, const psb_jpos *j, const char *kette_id, const char *name, uint64_t offset,
                      const unsigned char *daten, size_t n, uint64_t groesse, const char *sha256, unsigned char **aus,
                      size_t *aus_n)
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
    if (r == NULL || !Setze(r, "kette_id", json_string(kette_id)) || !Setze(r, "name", json_string(name)) ||
        !Setze(r, "offset", json_integer((json_int_t)offset)) || !Setze(r, "daten_b64", json_string(b64)) ||
        !Setze(r, "groesse", json_integer((json_int_t)groesse)) || !Setze(r, "sha256", json_string(sha256))) {
        free(b64);
        json_decref(r);
        return 0;
    }
    free(b64);
    return AntwortOk(id, j, r, aus, aus_n);
}
