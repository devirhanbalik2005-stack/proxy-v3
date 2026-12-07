/*
 * psb_broker.c - Sitzung, Slot und Journal des Sandbox-Brokers (AP 3, Paket 3).
 *
 * Ohne Windows-Abhaengigkeit; alles Betriebssystemnahe kommt ueber psb_backend (psb_win.c bzw. eine
 * Attrappe in den Tests). Regeln: broker/protocol/PROTOCOL.md.
 *
 * Grundsaetze
 *   - Genau ein Slot. Ein zweiter Start wird mit BUSY abgelehnt, nie parallel ausgefuehrt.
 *   - Das Journal ist die Quelle fuer die Wiederherstellung. "start" steht auf der Platte, bevor der
 *     Prozess entsteht. Ein start ohne release/recover fuehrt nach einem Neustart in den Modus
 *     recovery; der Auftrag wird nie automatisch wiederholt, seine job_id bleibt gesperrt.
 *   - Jeder Fehler beim Schreiben des Journals beendet den Broker (Zustand der Datei unbekannt).
 */
#include "psb.h"

#include <jansson.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct psb_broker {
    psb_broker_konfig k;
    psb_backend b;
    /* Journal */
    uint64_t journal_n;                      /* Nummer der letzten Zeile */
    char journal_vor[65];                    /* SHA-256 der letzten Zeile */
    char (*job_ids)[PSB_JOB_ID_ZEICHEN + 1]; /* alle jemals gestarteten job_id */
    size_t job_ids_n, job_ids_kap;
    /* Slot */
    psb_slot slot;
    char job_id[PSB_JOB_ID_ZEICHEN + 1];
    psb_abbruch abbruch_grund;
    psb_ergebnis erg;
    unsigned char *ausgabe;
    size_t ausgabe_n;
    int recovery_beendet;                    /* recovery: offener Auftrag hat ein "ende" */
    /* Sitzung */
    int hallo;
    uint64_t naechste_id;
    int kaputt;
};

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

static const char NULL_HASH[] = "0000000000000000000000000000000000000000000000000000000000000000";

/* ------------------------------------------------------------------------------------------ */
/* job_id-Menge                                                                               */
/* ------------------------------------------------------------------------------------------ */
static int JobIdBekannt(const psb_broker *br, const char *id)
{
    size_t i;
    for (i = 0; i < br->job_ids_n; ++i) {
        if (memcmp(br->job_ids[i], id, PSB_JOB_ID_ZEICHEN) == 0) {
            return 1;
        }
    }
    return 0;
}

static int JobIdMerken(psb_broker *br, const char *id)
{
    if (br->job_ids_n == br->job_ids_kap) {
        size_t neu = br->job_ids_kap == 0 ? 64 : br->job_ids_kap * 2;
        void *p = realloc(br->job_ids, neu * sizeof br->job_ids[0]);
        if (p == NULL) {
            return 0;
        }
        br->job_ids = (char (*)[PSB_JOB_ID_ZEICHEN + 1])p;
        br->job_ids_kap = neu;
    }
    memcpy(br->job_ids[br->job_ids_n], id, PSB_JOB_ID_ZEICHEN);
    br->job_ids[br->job_ids_n][PSB_JOB_ID_ZEICHEN] = '\0';
    ++br->job_ids_n;
    return 1;
}

/* ------------------------------------------------------------------------------------------ */
/* Journal schreiben                                                                          */
/* ------------------------------------------------------------------------------------------ */
static json_t *ZeileNeu(psb_broker *br, const char *art)
{
    char zeit[32];
    json_t *z = json_object();
    memset(zeit, 0, sizeof zeit);
    br->b.zeit(br->b.ctx, zeit);
    zeit[sizeof zeit - 1] = '\0';
    if (z == NULL || json_object_set_new(z, "n", json_integer((json_int_t)(br->journal_n + 1))) != 0 ||
        json_object_set_new(z, "vor", json_string(br->journal_vor)) != 0 ||
        json_object_set_new(z, "zeit", json_string(zeit)) != 0 ||
        json_object_set_new(z, "art", json_string(art)) != 0) {
        json_decref(z);
        return NULL;
    }
    return z;
}

static int Feld(json_t *z, const char *k, json_t *v)
{
    return z != NULL && v != NULL && json_object_set_new(z, k, v) == 0;
}

/* Schreibt die Zeile (gibt z frei). Bei jedem Fehler gilt der Broker als kaputt. */
static int ZeileSchreiben(psb_broker *br, json_t *z)
{
    unsigned char hash[32];
    char *text;
    size_t n;
    int ok;
    if (z == NULL) {
        br->kaputt = 1;
        return 0;
    }
    text = json_dumps(z, JSON_COMPACT | JSON_ENSURE_ASCII);
    json_decref(z);
    if (text == NULL) {
        br->kaputt = 1;
        return 0;
    }
    n = strlen(text);
    ok = n > 0 && n <= PSB_JOURNAL_MAX_ZEILE && br->b.journal_anhaengen(br->b.ctx, text, n);
    if (ok) {
        br->b.sha256(br->b.ctx, text, n, hash);
        psb_hex(hash, 32, br->journal_vor);
        ++br->journal_n;
    } else {
        br->kaputt = 1;
    }
    free(text);
    return ok;
}

/* ------------------------------------------------------------------------------------------ */
/* Journal pruefen (beim Start)                                                               */
/* ------------------------------------------------------------------------------------------ */
typedef struct {
    const char *name;
} JFeld;

static int JFelder(json_t *o, const JFeld *f, size_t n)
{
    const char *k;
    json_t *v;
    size_t i;
    if (json_object_size(o) != n) {
        return 0;
    }
    json_object_foreach(o, k, v) {
        int bekannt = 0;
        (void)v;
        for (i = 0; i < n; ++i) {
            if (strcmp(k, f[i].name) == 0) {
                bekannt = 1;
            }
        }
        if (!bekannt) {
            return 0;
        }
    }
    return 1;
}

static const char *JText(json_t *o, const char *k, size_t *n)
{
    json_t *v = json_object_get(o, k);
    if (!json_is_string(v)) {
        return NULL;
    }
    *n = json_string_length(v);
    return json_string_value(v);
}

static int JEnum(json_t *o, const char *k, const char *const *werte)
{
    size_t n = 0;
    const char *s = JText(o, k, &n);
    int i;
    if (s == NULL) {
        return 0;
    }
    for (i = 0; werte[i] != NULL; ++i) {
        if (strlen(werte[i]) == n && memcmp(werte[i], s, n) == 0) {
            return 1;
        }
    }
    return 0;
}

static int JZeitGueltig(json_t *o)
{
    size_t n = 0, i;
    const char *s = JText(o, "zeit", &n);
    static const char muster[] = "0000-00-00T00:00:00.000Z";
    if (s == NULL || n != sizeof muster - 1) {
        return 0;
    }
    for (i = 0; i < n; ++i) {
        if (muster[i] == '0' ? (s[i] < '0' || s[i] > '9') : s[i] != muster[i]) {
            return 0;
        }
    }
    return 1;
}

/* Prueft eine Zeile und wendet sie auf den Zustand an. offen: job_id des offenen Auftrags oder "". */
static int JZeile(psb_broker *br, const char *zeile, size_t n, char *offen, int *offen_beendet, char *f, size_t fn)
{
    static const JFeld f_oeffnen[] = {{"n"}, {"vor"}, {"zeit"}, {"art"}, {"konfig_sha256"}, {"broker"}};
    static const JFeld f_start[] = {{"n"}, {"vor"}, {"zeit"}, {"art"}, {"job_id"}, {"approval_id"}, {"programm"},
                                    {"warten"}};
    static const JFeld f_ende[] = {{"n"}, {"vor"}, {"zeit"}, {"art"}, {"job_id"}, {"ende"}, {"abbruch"},
                                   {"exit_code"}, {"ausgabe_sha256"}};
    static const JFeld f_release[] = {{"n"}, {"vor"}, {"zeit"}, {"art"}, {"job_id"}};
    static const JFeld f_recover[] = {{"n"}, {"vor"}, {"zeit"}, {"art"}, {"job_id"}, {"grund"}};
    static const char *const enden[] = {"normal", "wandzeit", "cpuzeit", "abbruch", "fehler", "startfehler", NULL};
    static const char *const abbrueche[] = {"keiner", "auftrag", "verbindung", "beenden", NULL};
    static const char *const warten[] = {"hauptprozess", "job", NULL};
    json_error_t je;
    json_t *z, *v;
    const char *s, *art, *job = NULL;
    size_t sn = 0, an = 0, jn = 0;
    unsigned char hash[32];
    int ok = 0;
    unsigned long long nr = br->journal_n + 1;

    z = json_loadb(zeile, n, JSON_REJECT_DUPLICATES, &je);
    if (z == NULL || !json_is_object(z)) {
        Detail(f, fn, "Journal Zeile %llu: kein gueltiges JSON-Objekt", nr);
        goto ende;
    }
    v = json_object_get(z, "n");
    if (!json_is_integer(v) || json_integer_value(v) < 1 || (unsigned long long)json_integer_value(v) != nr) {
        Detail(f, fn, "Journal Zeile %llu: Nummer passt nicht", nr);
        goto ende;
    }
    s = JText(z, "vor", &sn);
    if (s == NULL || sn != 64 || memcmp(s, br->journal_vor, 64) != 0) {
        Detail(f, fn, "Journal Zeile %llu: Hash-Kette unterbrochen", nr);
        goto ende;
    }
    if (!JZeitGueltig(z)) {
        Detail(f, fn, "Journal Zeile %llu: Zeit ungueltig", nr);
        goto ende;
    }
    art = JText(z, "art", &an);
    if (art == NULL) {
        Detail(f, fn, "Journal Zeile %llu: art fehlt", nr);
        goto ende;
    }
    if (strcmp(art, "oeffnen") != 0) {
        job = JText(z, "job_id", &jn);
        if (job == NULL || !psb_job_id_gueltig(job, jn)) {
            Detail(f, fn, "Journal Zeile %llu: job_id ungueltig", nr);
            goto ende;
        }
    }
    if (strcmp(art, "oeffnen") == 0) {
        const char *b;
        size_t bn = 0;
        s = JText(z, "konfig_sha256", &sn);
        b = JText(z, "broker", &bn);
        if (!JFelder(z, f_oeffnen, 6) || s == NULL || !psb_hex64_gueltig(s, sn) || b == NULL || bn == 0 || bn > 31) {
            Detail(f, fn, "Journal Zeile %llu: oeffnen ungueltig", nr);
            goto ende;
        }
    } else if (strcmp(art, "start") == 0) {
        const char *ap, *pr;
        size_t apn = 0, prn = 0;
        ap = JText(z, "approval_id", &apn);
        pr = JText(z, "programm", &prn);
        if (!JFelder(z, f_start, 8) || ap == NULL || !psb_approval_id_gueltig(ap, apn) || pr == NULL ||
            !psb_programmname_gueltig(pr, prn) || !JEnum(z, "warten", warten)) {
            Detail(f, fn, "Journal Zeile %llu: start ungueltig", nr);
            goto ende;
        }
        if (offen[0] != '\0') {
            Detail(f, fn, "Journal Zeile %llu: start, obwohl ein Auftrag offen ist", nr);
            goto ende;
        }
        if (JobIdBekannt(br, job)) {
            Detail(f, fn, "Journal Zeile %llu: job_id doppelt", nr);
            goto ende;
        }
        if (!JobIdMerken(br, job)) {
            Detail(f, fn, "kein Speicher");
            goto ende;
        }
        memcpy(offen, job, PSB_JOB_ID_ZEICHEN + 1);
        *offen_beendet = 0;
    } else if (strcmp(art, "ende") == 0) {
        json_t *ec = json_object_get(z, "exit_code");
        s = JText(z, "ausgabe_sha256", &sn);
        if (!JFelder(z, f_ende, 9) || !JEnum(z, "ende", enden) || !JEnum(z, "abbruch", abbrueche) ||
            !json_is_integer(ec) || json_integer_value(ec) < 0 || json_integer_value(ec) > 0xFFFFFFFFLL ||
            s == NULL || !psb_hex64_gueltig(s, sn)) {
            Detail(f, fn, "Journal Zeile %llu: ende ungueltig", nr);
            goto ende;
        }
        if (strcmp(offen, job) != 0 || *offen_beendet) {
            Detail(f, fn, "Journal Zeile %llu: ende ohne passenden offenen Auftrag", nr);
            goto ende;
        }
        *offen_beendet = 1;
    } else if (strcmp(art, "release") == 0) {
        if (!JFelder(z, f_release, 5)) {
            Detail(f, fn, "Journal Zeile %llu: release ungueltig", nr);
            goto ende;
        }
        if (strcmp(offen, job) != 0 || !*offen_beendet) {
            Detail(f, fn, "Journal Zeile %llu: release ohne beendeten Auftrag", nr);
            goto ende;
        }
        offen[0] = '\0';
        *offen_beendet = 0;
    } else if (strcmp(art, "recover") == 0) {
        s = JText(z, "grund", &sn);
        if (!JFelder(z, f_recover, 6) || s == NULL || sn == 0 || sn > PSB_GRUND_BYTES) {
            Detail(f, fn, "Journal Zeile %llu: recover ungueltig", nr);
            goto ende;
        }
        if (strcmp(offen, job) != 0) {
            Detail(f, fn, "Journal Zeile %llu: recover ohne offenen Auftrag", nr);
            goto ende;
        }
        offen[0] = '\0';
        *offen_beendet = 0;
    } else {
        Detail(f, fn, "Journal Zeile %llu: unbekannte art", nr);
        goto ende;
    }
    br->b.sha256(br->b.ctx, zeile, n, hash);
    psb_hex(hash, 32, br->journal_vor);
    br->journal_n = nr;
    ok = 1;
ende:
    json_decref(z);
    return ok;
}

static int JournalPruefen(psb_broker *br, const char *text, size_t n, char *f, size_t fn)
{
    char offen[PSB_JOB_ID_ZEICHEN + 1];
    int offen_beendet = 0;
    size_t pos = 0;
    offen[0] = '\0';
    if (n > PSB_JOURNAL_MAX_BYTES) {
        Detail(f, fn, "Journal groesser als %u Bytes", (unsigned)PSB_JOURNAL_MAX_BYTES);
        return 0;
    }
    if (n > 0 && text[n - 1] != '\n') {
        Detail(f, fn, "Journal: letzte Zeile unvollstaendig (Absturz beim Schreiben?) - manuelle Pruefung noetig");
        return 0;
    }
    while (pos < n) {
        const char *nl = (const char *)memchr(text + pos, '\n', n - pos);
        size_t len = (size_t)(nl - (text + pos));
        if (len == 0 || len > PSB_JOURNAL_MAX_ZEILE) {
            Detail(f, fn, "Journal Zeile %llu: leer oder zu lang", (unsigned long long)(br->journal_n + 1));
            return 0;
        }
        if (!JZeile(br, text + pos, len, offen, &offen_beendet, f, fn)) {
            return 0;
        }
        pos += len + 1;
    }
    if (offen[0] != '\0') {
        br->slot = PSB_SLOT_RECOVERY;
        memcpy(br->job_id, offen, sizeof offen);
        br->recovery_beendet = offen_beendet;
    }
    return 1;
}

/* ------------------------------------------------------------------------------------------ */
/* Anlegen                                                                                    */
/* ------------------------------------------------------------------------------------------ */
psb_broker *psb_broker_neu(const psb_broker_konfig *k, const psb_backend *b, const char *journal, size_t n,
                           char *fehler, size_t fehler_n)
{
    psb_broker *br;
    json_t *z;
    int i;
    Detail(fehler, fehler_n, "unbekannter Fehler");
    if (k == NULL || b == NULL || b->journal_anhaengen == NULL || b->sha256 == NULL || b->zeit == NULL ||
        b->starten == NULL || b->abbrechen == NULL || b->warten == NULL || (journal == NULL && n != 0) ||
        !psb_hex64_gueltig(k->konfig_sha256, strlen(k->konfig_sha256)) || k->programme_n < 1 ||
        k->programme_n > PSB_MAX_PROGRAMME) {
        Detail(fehler, fehler_n, "Broker-Konfiguration unvollstaendig");
        return NULL;
    }
    for (i = 0; i < k->programme_n; ++i) {
        if (!psb_programmname_gueltig(k->programme[i], strlen(k->programme[i]))) {
            Detail(fehler, fehler_n, "Programmname %d ungueltig", i);
            return NULL;
        }
    }
    br = (psb_broker *)calloc(1, sizeof *br);
    if (br == NULL) {
        Detail(fehler, fehler_n, "kein Speicher");
        return NULL;
    }
    br->k = *k;
    br->b = *b;
    memcpy(br->journal_vor, NULL_HASH, sizeof NULL_HASH);
    br->slot = PSB_SLOT_FREI;
    if (!JournalPruefen(br, journal, n, fehler, fehler_n)) {
        psb_broker_frei(br);
        return NULL;
    }
    z = ZeileNeu(br, "oeffnen");
    if (!Feld(z, "konfig_sha256", json_string(k->konfig_sha256)) ||
        !Feld(z, "broker", json_string(PSB_BROKER_VERSION))) {
        json_decref(z);
        Detail(fehler, fehler_n, "kein Speicher");
        psb_broker_frei(br);
        return NULL;
    }
    if (!ZeileSchreiben(br, z)) {
        Detail(fehler, fehler_n, "Journal nicht schreibbar");
        psb_broker_frei(br);
        return NULL;
    }
    psb_sitzung_neu(br);
    Detail(fehler, fehler_n, br->slot == PSB_SLOT_RECOVERY ? "recovery" : "bereit");
    return br;
}

void psb_broker_frei(psb_broker *br)
{
    if (br == NULL) {
        return;
    }
    free(br->job_ids);
    free(br->ausgabe);
    memset(br->k.token, 0, sizeof br->k.token);
    free(br);
}

void psb_sitzung_neu(psb_broker *br)
{
    br->hallo = 0;
    br->naechste_id = 1;
}

psb_slot psb_broker_slot(const psb_broker *br)
{
    return br->slot;
}

int psb_broker_kaputt(const psb_broker *br)
{
    return br->kaputt;
}

/* ------------------------------------------------------------------------------------------ */
/* Auftrag beendet / abbrechen                                                                */
/* ------------------------------------------------------------------------------------------ */
int psb_broker_job_fertig(psb_broker *br, const psb_ergebnis *e, unsigned char *ausgabe, size_t ausgabe_n)
{
    unsigned char hash[32];
    json_t *z;
    if (br->slot != PSB_SLOT_LAEUFT && br->slot != PSB_SLOT_BRICHT_AB) {
        free(ausgabe);
        br->kaputt = 1;   /* darf nicht vorkommen: Zustand unklar, also beenden */
        return 0;
    }
    if (ausgabe_n > PSB_MAX_AUSGABE) {
        ausgabe_n = PSB_MAX_AUSGABE;
    }
    br->erg = *e;
    br->erg.abbruch = e->ende == PSB_ENDE_ABBRUCH ? br->abbruch_grund : PSB_ABBRUCH_KEINER;
    if (br->erg.ende == PSB_ENDE_ABBRUCH && br->erg.abbruch == PSB_ABBRUCH_KEINER) {
        br->erg.abbruch = PSB_ABBRUCH_BEENDEN;
    }
    br->b.sha256(br->b.ctx, ausgabe != NULL ? (const void *)ausgabe : (const void *)"", ausgabe_n, hash);
    psb_hex(hash, 32, br->erg.ausgabe_sha256);
    br->erg.ausgabe_gespeichert = (uint32_t)ausgabe_n;
    free(br->ausgabe);
    br->ausgabe = ausgabe;
    br->ausgabe_n = ausgabe_n;
    br->slot = PSB_SLOT_BEENDET;
    z = ZeileNeu(br, "ende");
    if (!Feld(z, "job_id", json_string(br->job_id)) || !Feld(z, "ende", json_string(psb_ende_name(br->erg.ende))) ||
        !Feld(z, "abbruch", json_string(psb_abbruch_name(br->erg.abbruch))) ||
        !Feld(z, "exit_code", json_integer((json_int_t)br->erg.exit_code)) ||
        !Feld(z, "ausgabe_sha256", json_string(br->erg.ausgabe_sha256))) {
        json_decref(z);
        br->kaputt = 1;
        return 0;
    }
    return ZeileSchreiben(br, z);
}

void psb_broker_abbrechen(psb_broker *br, psb_abbruch grund)
{
    if (br->slot == PSB_SLOT_LAEUFT) {
        br->abbruch_grund = grund;
        br->slot = PSB_SLOT_BRICHT_AB;
        br->b.abbrechen(br->b.ctx);
    }
}

/* ------------------------------------------------------------------------------------------ */
/* Operationen                                                                                */
/* ------------------------------------------------------------------------------------------ */
typedef struct {
    psb_code code;
    char detail[PSB_DETAIL_ZEICHEN + 1];
    uint32_t win32;
} Fehler;

static int Fehl(Fehler *f, psb_code c, const char *detail)
{
    f->code = c;
    Detail(f->detail, sizeof f->detail, "%s", detail);
    f->win32 = 0;
    return 0;
}

static int HexWert(char c)
{
    return c <= '9' ? c - '0' : c - 'a' + 10;
}

/* Vergleich in konstanter Zeit (Laenge fest, Format bereits geprueft). */
static int TokenGleich(const psb_broker *br, const char *hex)
{
    unsigned diff = 0;
    int i;
    for (i = 0; i < 32; ++i) {
        unsigned b = (unsigned)((HexWert(hex[2 * i]) << 4) | HexWert(hex[2 * i + 1]));
        diff |= b ^ br->k.token[i];
    }
    return diff == 0;
}

static const char *SlotName(psb_slot s)
{
    switch (s) {
    case PSB_SLOT_LAEUFT: return "laeuft";
    case PSB_SLOT_BRICHT_AB: return "bricht_ab";
    case PSB_SLOT_BEENDET: return "beendet";
    default: return "frei";
    }
}

static int SlotJob(const psb_broker *br, const psb_anfrage *a, Fehler *f)
{
    if ((br->slot != PSB_SLOT_LAEUFT && br->slot != PSB_SLOT_BRICHT_AB && br->slot != PSB_SLOT_BEENDET) ||
        strcmp(br->job_id, a->job_id) != 0) {
        return Fehl(f, PSB_E_UNKNOWN_JOB, "job_id ist nicht der Auftrag im Slot");
    }
    return 1;
}

static int AntwortZustand(psb_broker *br, uint64_t id, unsigned char **aus, size_t *aus_n)
{
    return psb_antwort_zustand(id, br->job_id, SlotName(br->slot), br->slot == PSB_SLOT_BEENDET ? &br->erg : NULL,
                               aus, aus_n);
}

static int Wirksam(const psb_opt *o, uint32_t max, uint32_t *aus)
{
    *aus = o->gesetzt ? o->wert : max;
    return *aus >= 1 && *aus <= max;
}

/* Journal "ende" (startfehler) und "release" nach einem gescheiterten Start. */
static int StartGescheitert(psb_broker *br)
{
    static const char leer_sha[] = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    json_t *z = ZeileNeu(br, "ende");
    if (!Feld(z, "job_id", json_string(br->job_id)) || !Feld(z, "ende", json_string("startfehler")) ||
        !Feld(z, "abbruch", json_string("keiner")) || !Feld(z, "exit_code", json_integer(0)) ||
        !Feld(z, "ausgabe_sha256", json_string(leer_sha))) {
        json_decref(z);
        br->kaputt = 1;
        return 0;
    }
    if (!ZeileSchreiben(br, z)) {
        return 0;
    }
    z = ZeileNeu(br, "release");
    if (!Feld(z, "job_id", json_string(br->job_id))) {
        json_decref(z);
        br->kaputt = 1;
        return 0;
    }
    if (!ZeileSchreiben(br, z)) {
        return 0;
    }
    br->slot = PSB_SLOT_FREI;
    br->job_id[0] = '\0';
    return 1;
}

static int OpStart(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    psb_start_auftrag s;
    psb_code c;
    json_t *z;
    int i, bekannt = 0;
    if (br->slot != PSB_SLOT_FREI) {
        return Fehl(f, PSB_BUSY, "Slot belegt");
    }
    if (JobIdBekannt(br, a->job_id)) {
        return Fehl(f, PSB_E_DUPLICATE, "job_id wurde bereits verwendet");
    }
    for (i = 0; i < br->k.programme_n; ++i) {
        if (strcmp(br->k.programme[i], a->programm) == 0) {
            bekannt = 1;
        }
    }
    if (!bekannt) {
        return Fehl(f, PSB_E_PATH, "Programm nicht in der Allowlist");
    }
    memset(&s, 0, sizeof s);
    if (!Wirksam(&a->grenzen.wandzeit_ms, br->k.max_wandzeit_ms, &s.wandzeit_ms) ||
        !Wirksam(&a->grenzen.cpu_ms, br->k.max_cpu_ms, &s.cpu_ms) ||
        !Wirksam(&a->grenzen.prozesse, br->k.max_prozesse, &s.prozesse) ||
        !Wirksam(&a->grenzen.speicher_prozess_mb, br->k.max_speicher_prozess_mb, &s.speicher_prozess_mb) ||
        !Wirksam(&a->grenzen.speicher_job_mb, br->k.max_speicher_job_mb, &s.speicher_job_mb)) {
        return Fehl(f, PSB_E_LIMIT, "Grenze ueber der Obergrenze der Konfiguration");
    }
    if (s.speicher_job_mb < s.speicher_prozess_mb) {
        return Fehl(f, PSB_E_LIMIT, "speicher_job_mb kleiner als speicher_prozess_mb");
    }
    s.job_id = a->job_id;
    s.programm = a->programm;
    s.argc = a->argc;
    s.argv = a->argv;
    s.warten_job = a->warten_job;

    /* Zuerst das Journal: ein Absturz ab hier fuehrt beim naechsten Start in den Modus recovery. */
    z = ZeileNeu(br, "start");
    if (!Feld(z, "job_id", json_string(a->job_id)) || !Feld(z, "approval_id", json_string(a->approval_id)) ||
        !Feld(z, "programm", json_string(a->programm)) ||
        !Feld(z, "warten", json_string(a->warten_job ? "job" : "hauptprozess"))) {
        json_decref(z);
        br->kaputt = 1;
        return Fehl(f, PSB_E_INTERNAL, "Journal: Zeile nicht erzeugbar");
    }
    if (!ZeileSchreiben(br, z)) {
        return Fehl(f, PSB_E_INTERNAL, "Journal nicht schreibbar");
    }
    if (!JobIdMerken(br, a->job_id)) {
        br->kaputt = 1;
        return Fehl(f, PSB_E_INTERNAL, "kein Speicher");
    }
    memcpy(br->job_id, a->job_id, sizeof br->job_id);
    br->slot = PSB_SLOT_LAEUFT;
    br->abbruch_grund = PSB_ABBRUCH_KEINER;
    memset(&br->erg, 0, sizeof br->erg);
    free(br->ausgabe);
    br->ausgabe = NULL;
    br->ausgabe_n = 0;

    f->win32 = 0;
    f->detail[0] = '\0';
    c = br->b.starten(br->b.ctx, &s, &f->win32, f->detail, sizeof f->detail);
    if (c != PSB_OK) {
        uint32_t w = f->win32;
        char d[sizeof f->detail];
        memcpy(d, f->detail, sizeof d);
        if (!StartGescheitert(br)) {
            return Fehl(f, PSB_E_INTERNAL, "Journal nicht schreibbar");
        }
        f->code = (c == PSB_E_PATH || c == PSB_E_LIMIT || c == PSB_E_SETUP) ? c : PSB_E_START;
        memcpy(f->detail, d, sizeof d);
        f->win32 = w;
        return 0;
    }
    if (!AntwortZustand(br, a->id, aus, aus_n)) {
        return Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
    }
    return 1;
}

static int OpOutput(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    size_t n;
    if (!SlotJob(br, a, f)) {
        return 0;
    }
    if (br->slot != PSB_SLOT_BEENDET) {
        return Fehl(f, PSB_E_STATE, "Auftrag laeuft noch");
    }
    if (a->offset > br->ausgabe_n) {
        return Fehl(f, PSB_E_LIMIT, "offset hinter dem Ende der Ausgabe");
    }
    n = br->ausgabe_n - a->offset;
    if (n > a->laenge) {
        n = a->laenge;
    }
    if (!psb_antwort_output(a->id, br->job_id, a->offset, br->ausgabe != NULL ? br->ausgabe + a->offset : NULL, n,
                            (uint32_t)br->ausgabe_n, br->erg.ausgabe_gekuerzt, br->erg.ausgabe_sha256, aus, aus_n)) {
        return Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
    }
    return 1;
}

static int OpRelease(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    json_t *z;
    if (!SlotJob(br, a, f)) {
        return 0;
    }
    if (br->slot != PSB_SLOT_BEENDET) {
        return Fehl(f, PSB_E_STATE, "nur ein beendeter Auftrag kann freigegeben werden");
    }
    z = ZeileNeu(br, "release");
    if (!Feld(z, "job_id", json_string(br->job_id))) {
        json_decref(z);
        br->kaputt = 1;
        return Fehl(f, PSB_E_INTERNAL, "Journal: Zeile nicht erzeugbar");
    }
    if (!ZeileSchreiben(br, z)) {
        return Fehl(f, PSB_E_INTERNAL, "Journal nicht schreibbar");
    }
    br->slot = PSB_SLOT_FREI;
    free(br->ausgabe);
    br->ausgabe = NULL;
    br->ausgabe_n = 0;
    if (!psb_antwort_zustand(a->id, a->job_id, "freigegeben", NULL, aus, aus_n)) {
        br->job_id[0] = '\0';
        return Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
    }
    br->job_id[0] = '\0';
    return 1;
}

static int OpRecover(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    json_t *z;
    if (br->slot != PSB_SLOT_RECOVERY) {
        return Fehl(f, PSB_E_STATE, "nicht im Modus recovery");
    }
    if (strcmp(br->job_id, a->job_id) != 0) {
        return Fehl(f, PSB_E_UNKNOWN_JOB, "job_id ist nicht der offene Auftrag");
    }
    z = ZeileNeu(br, "recover");
    if (!Feld(z, "job_id", json_string(a->job_id)) || !Feld(z, "grund", json_string(a->grund))) {
        json_decref(z);
        br->kaputt = 1;
        return Fehl(f, PSB_E_INTERNAL, "Journal: Zeile nicht erzeugbar");
    }
    if (!ZeileSchreiben(br, z)) {
        return Fehl(f, PSB_E_INTERNAL, "Journal nicht schreibbar");
    }
    br->slot = PSB_SLOT_FREI;
    br->job_id[0] = '\0';
    br->recovery_beendet = 0;
    if (!psb_antwort_recover(a->id, a->job_id, aus, aus_n)) {
        return Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
    }
    return 1;
}

static int Ausfuehren(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    if (a->op == PSB_OP_HELLO) {
        const char *namen[PSB_MAX_PROGRAMME];
        psb_hello_info hi;
        int i;
        if (!TokenGleich(br, a->token)) {
            return Fehl(f, PSB_E_AUTH, "Token falsch");
        }
        br->hallo = 1;
        for (i = 0; i < br->k.programme_n; ++i) {
            namen[i] = br->k.programme[i];
        }
        memset(&hi, 0, sizeof hi);
        hi.konfig_sha256 = br->k.konfig_sha256;
        hi.recovery = br->slot == PSB_SLOT_RECOVERY;
        hi.offener_job = br->job_id;
        hi.offener_beendet = br->recovery_beendet;
        hi.programme_n = br->k.programme_n;
        hi.programme = namen;
        return psb_antwort_hello(a->id, &hi, aus, aus_n) ? 1 : Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
    }
    if (a->op == PSB_OP_RECOVER) {
        return OpRecover(br, a, f, aus, aus_n);
    }
    if (br->slot == PSB_SLOT_RECOVERY) {
        return Fehl(f, PSB_E_RECOVERY, "Broker im Modus recovery: zuerst recover");
    }
    switch (a->op) {
    case PSB_OP_START:
        return OpStart(br, a, f, aus, aus_n);
    case PSB_OP_STATUS:
        if (!SlotJob(br, a, f)) {
            return 0;
        }
        break;
    case PSB_OP_WAIT:
        if (!SlotJob(br, a, f)) {
            return 0;
        }
        if (br->slot == PSB_SLOT_LAEUFT || br->slot == PSB_SLOT_BRICHT_AB) {
            br->b.warten(br->b.ctx, a->timeout_ms);
            if (br->kaputt) {
                return Fehl(f, PSB_E_INTERNAL, "Journal nicht schreibbar");
            }
        }
        break;
    case PSB_OP_CANCEL:
        if (!SlotJob(br, a, f)) {
            return 0;
        }
        if (br->slot == PSB_SLOT_BEENDET) {
            return Fehl(f, PSB_E_STATE, "Auftrag ist bereits beendet");
        }
        psb_broker_abbrechen(br, PSB_ABBRUCH_AUFTRAG);
        break;
    case PSB_OP_OUTPUT:
        return OpOutput(br, a, f, aus, aus_n);
    case PSB_OP_RELEASE:
        return OpRelease(br, a, f, aus, aus_n);
    default:
        return Fehl(f, PSB_E_INTERNAL, "unbekannte Operation");
    }
    return AntwortZustand(br, a->id, aus, aus_n) ? 1 : Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
}

static int FehlerAntwort(uint64_t id, const Fehler *f, unsigned char **aus, size_t *aus_n)
{
    int flags = psb_code_trennt(f->code) ? PSB_F_TRENNEN : 0;
    if (f->code == PSB_E_AUTH || f->code == PSB_E_INTERNAL) {
        flags |= PSB_F_TRENNEN | PSB_F_BEENDEN;
    }
    if (!psb_antwort_fehler(id, f->code, f->detail, f->win32, aus, aus_n)) {
        flags |= PSB_F_TRENNEN | PSB_F_BEENDEN;
    }
    return flags;
}

int psb_rahmenfehler(psb_broker *br, const char *detail, unsigned char **antwort, size_t *antwort_n)
{
    Fehler f;
    (void)br;
    Fehl(&f, PSB_E_FRAME, detail);
    return FehlerAntwort(0, &f, antwort, antwort_n) | PSB_F_TRENNEN;
}

int psb_verarbeiten(psb_broker *br, const unsigned char *daten, size_t n, unsigned char **antwort, size_t *antwort_n)
{
    psb_anfrage a;
    Fehler f;
    int flags = 0;
    *antwort = NULL;
    *antwort_n = 0;
    memset(&f, 0, sizeof f);
    if (br->kaputt) {
        Fehl(&f, PSB_E_INTERNAL, "Broker im Fehlerzustand");
        return FehlerAntwort(0, &f, antwort, antwort_n);
    }
    f.code = psb_anfrage_lesen(daten, n, &a, f.detail, sizeof f.detail);
    if (f.code != PSB_OK) {
        return FehlerAntwort(0, &f, antwort, antwort_n) | PSB_F_TRENNEN;
    }
    if (a.id != br->naechste_id) {
        Fehl(&f, PSB_E_SEQUENCE, "id ausserhalb der Folge");
    } else if (!br->hallo && a.op != PSB_OP_HELLO) {
        Fehl(&f, PSB_E_SEQUENCE, "hello fehlt");
    } else if (br->hallo && a.op == PSB_OP_HELLO) {
        Fehl(&f, PSB_E_SEQUENCE, "hello doppelt");
    } else {
        ++br->naechste_id;
        if (Ausfuehren(br, &a, &f, antwort, antwort_n)) {
            psb_anfrage_frei(&a);
            return br->kaputt ? (PSB_F_TRENNEN | PSB_F_BEENDEN) : 0;
        }
    }
    if (br->kaputt && f.code != PSB_E_INTERNAL) {
        Fehl(&f, PSB_E_INTERNAL, "Journal nicht schreibbar");
    }
    flags = FehlerAntwort(a.id, &f, antwort, antwort_n);
    psb_anfrage_frei(&a);
    return flags;
}
