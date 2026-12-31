/*
 * psb_broker.c - Sitzung, Slot, Journal und Integritaet des Sandbox-Brokers (psb/2, AP 3 S3-1).
 *
 * Ohne Windows-Abhaengigkeit; alles Betriebssystemnahe kommt ueber psb_backend (psb_win.c bzw. eine
 * Attrappe in den Tests). Regeln: broker/protocol/PROTOCOL.md.
 *
 * Grundsaetze
 *   - Genau ein Slot. Ein zweiter Start wird mit BUSY abgelehnt, nie parallel ausgefuehrt.
 *   - Das Journal ist die Quelle fuer die Wiederherstellung. "start" steht auf der Platte, bevor der
 *     Prozess entsteht. Ein start ohne release/recover fuehrt in den Modus recovery; der Auftrag wird
 *     nie automatisch wiederholt, seine job_id bleibt gesperrt.
 *   - Jeder Fehler beim Schreiben des Journals beendet den Broker (Zustand der Datei unbekannt).
 *   - psb/2 (S3-1): Der Broker schreibt nach dem Start nichts, bevor das Harness abgeglichen hat
 *     (Modus abgleich). Ein fehlendes Journal wird nie automatisch angelegt (Modus ohne_journal, Genesis
 *     nur ueber journal_anlegen mit Freigabe). Passt der Anker des Harness nicht, geht der Broker in den
 *     Modus integritaet; nur eine an den Befund gebundene Freigabe fuehrt dort heraus.
 */
#include "psb.h"

#include <jansson.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef enum { M_OHNE_JOURNAL = 1, M_ABGLEICH, M_INTEGRITAET, M_BETRIEB } Modus;

struct psb_broker {
    psb_broker_konfig k;
    psb_backend b;
    /* Journal */
    int journal_da;                          /* Datei vorhanden (auch leer) */
    int journal_version;                     /* 0 = keine Zeile, 1 = psb/1 (oeffnen zuerst), 2 = genesis */
    uint64_t journal_n;                      /* Nummer der letzten Zeile */
    char journal_vor[65];                    /* SHA-256 der letzten Zeile */
    char broker_id[PSB_ID_ZEICHEN + 1];      /* aus der Genesis-Zeile, "" = keine */
    char *jtext;                             /* ganzer Journaltext (fuer journal_lesen und Zeilen-Hashes) */
    size_t jtext_n, jtext_kap;
    size_t *zeile_ab;                        /* Anfang von Zeile i+1 in jtext */
    unsigned char (*zeile_hash)[32];         /* SHA-256 von Zeile i+1 */
    size_t zeilen_kap;
    char (*job_ids)[PSB_JOB_ID_ZEICHEN + 1]; /* alle jemals gestarteten job_id (auch aus archivierten Journalen) */
    size_t job_ids_n, job_ids_kap;
    char (*nonces)[PSB_ID_ZEICHEN + 1];      /* alle verwendeten Nonces */
    size_t nonces_n, nonces_kap;
    /* Modus und Integritaet */
    Modus modus;
    char grund[PSB_GRUND_CODE_ZEICHEN + 1];
    char ort[PSB_ORT_ZEICHEN + 1];
    /* Anker des Harness (letztes hello oder abgleich_ende) */
    int anker_gesetzt;
    char anker_broker_id[PSB_ID_ZEICHEN + 1];
    uint64_t anker_n;
    char anker_sha256[65];
    /* Slot */
    psb_slot slot;
    char job_id[PSB_JOB_ID_ZEICHEN + 1];
    psb_abbruch abbruch_grund;
    psb_ergebnis erg;
    unsigned char *ausgabe;
    size_t ausgabe_n;
    size_t ausgabe_max;                      /* Obergrenze nach dem Profil des laufenden Auftrags */
    int recovery_beendet;                    /* recovery: offener Auftrag hat ein "ende" */
    /* AP 4: Kette (hoechstens eine; nicht im Journal, an den Broker-Prozess gebunden) */
    int kette;                               /* 0 = keine, 1 = bereitstellen, 2 = schritte */
    int kette_verwaist;                      /* aus einer frueheren Verbindung: vor jeder Nutzung verwerfen */
    char kette_id[PSB_JOB_ID_ZEICHEN + 1];
    psb_kettenart kettenart;                 /* T-1b: Art der offenen Kette, ohne Kette PSB_KETTE_C */
    char (*ketten)[PSB_JOB_ID_ZEICHEN + 1];  /* alle je geoeffneten kette_id (dieser Prozess) */
    size_t ketten_n, ketten_kap;
    uint32_t kette_dateien;
    uint64_t kette_bytes;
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

static void Kopie(char *ziel, size_t n, const char *s)
{
    snprintf(ziel, n, "%s", s);
}

static psb_jpos JPos(const psb_broker *br)
{
    psb_jpos j;
    j.n = br->journal_n;
    memcpy(j.sha256, br->journal_n > 0 ? br->journal_vor : NULL_HASH, 65);
    return j;
}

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
/* Nonces                                                                                     */
/* ------------------------------------------------------------------------------------------ */
static int NonceBekannt(const psb_broker *br, const char *nonce)
{
    size_t i;
    for (i = 0; i < br->nonces_n; ++i) {
        if (memcmp(br->nonces[i], nonce, PSB_ID_ZEICHEN) == 0) {
            return 1;
        }
    }
    return 0;
}

static int NonceMerken(psb_broker *br, const char *nonce)
{
    if (br->nonces_n == br->nonces_kap) {
        size_t neu = br->nonces_kap == 0 ? 16 : br->nonces_kap * 2;
        void *p = realloc(br->nonces, neu * sizeof br->nonces[0]);
        if (p == NULL) {
            return 0;
        }
        br->nonces = (char (*)[PSB_ID_ZEICHEN + 1])p;
        br->nonces_kap = neu;
    }
    memcpy(br->nonces[br->nonces_n], nonce, PSB_ID_ZEICHEN);
    br->nonces[br->nonces_n][PSB_ID_ZEICHEN] = '\0';
    ++br->nonces_n;
    return 1;
}

/* ------------------------------------------------------------------------------------------ */
/* Journal im Speicher (Text, Zeilenanfaenge, Zeilen-Hashes)                                  */
/* ------------------------------------------------------------------------------------------ */
static void JournalVergessen(psb_broker *br)
{
    br->journal_n = 0;
    memcpy(br->journal_vor, NULL_HASH, sizeof NULL_HASH);
    br->jtext_n = 0;
    br->journal_version = 0;
    br->broker_id[0] = '\0';
}

/* Merkt eine Zeile (Text ohne '\n') als Zeile journal_n + 1 und setzt Kette und Zaehler. */
static int ZeileMerken(psb_broker *br, const char *zeile, size_t n)
{
    unsigned char hash[32];
    if (br->jtext_n + n + 1 > br->jtext_kap) {
        size_t neu = br->jtext_kap == 0 ? 4096 : br->jtext_kap;
        void *p;
        while (neu < br->jtext_n + n + 1) {
            neu *= 2;
        }
        p = realloc(br->jtext, neu);
        if (p == NULL) {
            return 0;
        }
        br->jtext = (char *)p;
        br->jtext_kap = neu;
    }
    if (br->journal_n + 1 > br->zeilen_kap) {
        size_t neu = br->zeilen_kap == 0 ? 64 : br->zeilen_kap * 2;
        void *p = realloc(br->zeile_ab, neu * sizeof br->zeile_ab[0]), *q;
        if (p == NULL) {
            return 0;
        }
        br->zeile_ab = (size_t *)p;
        q = realloc(br->zeile_hash, neu * sizeof br->zeile_hash[0]);
        if (q == NULL) {
            return 0;
        }
        br->zeile_hash = (unsigned char (*)[32])q;
        br->zeilen_kap = neu;
    }
    br->b.sha256(br->b.ctx, zeile, n, hash);
    br->zeile_ab[br->journal_n] = br->jtext_n;
    memcpy(br->zeile_hash[br->journal_n], hash, 32);
    memcpy(br->jtext + br->jtext_n, zeile, n);
    br->jtext[br->jtext_n + n] = '\n';
    br->jtext_n += n + 1;
    psb_hex(hash, 32, br->journal_vor);
    ++br->journal_n;
    return 1;
}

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
    char *text;
    size_t n;
    int ok;
    if (z == NULL || br->journal_version != 2) {
        json_decref(z);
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
    ok = n > 0 && n <= PSB_JOURNAL_MAX_ZEILE && br->jtext_n + n + 1 <= PSB_JOURNAL_MAX_BYTES &&
         br->b.journal_anhaengen(br->b.ctx, text, n) && ZeileMerken(br, text, n);
    if (!ok) {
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

/* Prueft eine Zeile und wendet sie auf den Zustand an. offen: job_id des offenen Auftrags oder "".
 * Kennt beide Formate: psb/1 (erste Zeile oeffnen, nur zur Pruefung vor einer Migration) und psb/2
 * (erste Zeile genesis). */
static int JZeile(psb_broker *br, const char *zeile, size_t n, char *offen, int *offen_beendet, char *f, size_t fn)
{
    static const JFeld f_genesis[] = {{"n"}, {"vor"}, {"zeit"}, {"art"}, {"proto"}, {"broker_id"}, {"approval_id"},
                                      {"nonce"}, {"befund_sha256"}, {"konfig_sha256"}, {"broker"},
                                      {"vorgaenger_n"}, {"vorgaenger_sha256"}};
    static const JFeld f_oeffnen[] = {{"n"}, {"vor"}, {"zeit"}, {"art"}, {"konfig_sha256"}, {"broker"}};
    static const JFeld f_start[] = {{"n"}, {"vor"}, {"zeit"}, {"art"}, {"job_id"}, {"approval_id"}, {"programm"},
                                    {"warten"}};
    /* ADR-048: Start im Profil shell. Zeilen des Profils nachweis bleiben, wie sie sind. */
    static const JFeld f_start_shell[] = {{"n"}, {"vor"}, {"zeit"}, {"art"}, {"job_id"}, {"approval_id"}, {"programm"},
                                          {"warten"}, {"profil"}, {"kopie_id"}, {"skript_sha256"}};
    static const char *const profile[] = {PSB_PROFIL_SHELL_NAME, NULL};
    static const JFeld f_ende[] = {{"n"}, {"vor"}, {"zeit"}, {"art"}, {"job_id"}, {"ende"}, {"abbruch"},
                                   {"exit_code"}, {"ausgabe_sha256"}};
    static const JFeld f_release[] = {{"n"}, {"vor"}, {"zeit"}, {"art"}, {"job_id"}};
    static const JFeld f_recover1[] = {{"n"}, {"vor"}, {"zeit"}, {"art"}, {"job_id"}, {"grund"}};
    static const JFeld f_recover2[] = {{"n"}, {"vor"}, {"zeit"}, {"art"}, {"job_id"}, {"grund"}, {"approval_id"},
                                       {"nonce"}, {"befund_sha256"}};
    static const JFeld f_aufgehoben[] = {{"n"}, {"vor"}, {"zeit"}, {"art"}, {"approval_id"}, {"nonce"},
                                         {"befund_sha256"}, {"anker_n"}, {"anker_sha256"}};
    static const char *const enden[] = {"normal", "wandzeit", "cpuzeit", "abbruch", "fehler", "startfehler", "platte", NULL};
    static const char *const abbrueche[] = {"keiner", "auftrag", "verbindung", "beenden", NULL};
    static const char *const warten[] = {"hauptprozess", "job", NULL};
    json_error_t je;
    json_t *z, *v;
    const char *s, *art, *job = NULL;
    size_t sn = 0, an = 0, jn = 0;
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
    if (nr == 1) {
        br->journal_version = strcmp(art, "genesis") == 0 ? 2 : (strcmp(art, "oeffnen") == 0 ? 1 : 0);
        if (br->journal_version == 0) {
            Detail(f, fn, "Journal Zeile 1: weder genesis (psb/2) noch oeffnen (psb/1)");
            goto ende;
        }
    } else if (strcmp(art, "genesis") == 0) {
        Detail(f, fn, "Journal Zeile %llu: genesis nur in Zeile 1", nr);
        goto ende;
    }
    if (strcmp(art, "start") == 0 || strcmp(art, "ende") == 0 || strcmp(art, "release") == 0 ||
        strcmp(art, "recover") == 0) {
        job = JText(z, "job_id", &jn);
        if (job == NULL || !psb_job_id_gueltig(job, jn)) {
            Detail(f, fn, "Journal Zeile %llu: job_id ungueltig", nr);
            goto ende;
        }
    }
    if (strcmp(art, "genesis") == 0) {
        json_t *pv = json_object_get(z, "proto"), *vn = json_object_get(z, "vorgaenger_n");
        const char *id, *non, *bef, *ks, *b, *vs, *ap;
        size_t idn = 0, nonn = 0, befn = 0, ksn = 0, bn = 0, vsn = 0, apn = 0;
        id = JText(z, "broker_id", &idn);
        non = JText(z, "nonce", &nonn);
        bef = JText(z, "befund_sha256", &befn);
        ks = JText(z, "konfig_sha256", &ksn);
        b = JText(z, "broker", &bn);
        vs = JText(z, "vorgaenger_sha256", &vsn);
        ap = JText(z, "approval_id", &apn);
        if (!JFelder(z, f_genesis, 13) || !json_is_integer(pv) || json_integer_value(pv) != PSB_JOURNAL_FORMAT ||
            !psb_hex32_gueltig(id, idn) || !psb_hex32_gueltig(non, nonn) || !psb_hex64_gueltig(bef, befn) ||
            !psb_hex64_gueltig(ks, ksn) || b == NULL || bn == 0 || bn > 31 || !psb_hex64_gueltig(vs, vsn) ||
            !json_is_integer(vn) || json_integer_value(vn) < 0 || !psb_approval_id_gueltig(ap, apn)) {
            Detail(f, fn, "Journal Zeile %llu: genesis ungueltig", nr);
            goto ende;
        }
        memcpy(br->broker_id, id, PSB_ID_ZEICHEN + 1);
        if (!NonceMerken(br, non)) {
            Detail(f, fn, "kein Speicher");
            goto ende;
        }
    } else if (strcmp(art, "oeffnen") == 0) {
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
        if (json_object_get(z, "profil") != NULL) {
            const char *ki, *sk;
            size_t kin = 0, skn = 0;
            ki = JText(z, "kopie_id", &kin);
            sk = JText(z, "skript_sha256", &skn);
            if (!JFelder(z, f_start_shell, 11) || !JEnum(z, "profil", profile) || pr == NULL ||
                strcmp(pr, PSB_PROGRAMM_SHELL) != 0 || ki == NULL || !psb_job_id_gueltig(ki, kin) || sk == NULL ||
                !psb_hex64_gueltig(sk, skn)) {
                Detail(f, fn, "Journal Zeile %llu: start im Profil shell ungueltig", nr);
                goto ende;
            }
        } else if (!JFelder(z, f_start, 8)) {
            Detail(f, fn, "Journal Zeile %llu: start ungueltig", nr);
            goto ende;
        }
        if (ap == NULL || !psb_approval_id_gueltig(ap, apn) || pr == NULL ||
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
        if (br->journal_version == 1) {
            if (!JFelder(z, f_recover1, 6)) {
                Detail(f, fn, "Journal Zeile %llu: recover ungueltig", nr);
                goto ende;
            }
        } else {
            const char *ap, *non, *bef;
            size_t apn = 0, nonn = 0, befn = 0;
            ap = JText(z, "approval_id", &apn);
            non = JText(z, "nonce", &nonn);
            bef = JText(z, "befund_sha256", &befn);
            if (!JFelder(z, f_recover2, 9) || !psb_approval_id_gueltig(ap, apn) || !psb_hex32_gueltig(non, nonn) ||
                !psb_hex64_gueltig(bef, befn) || NonceBekannt(br, non) || !NonceMerken(br, non)) {
                Detail(f, fn, "Journal Zeile %llu: recover ungueltig", nr);
                goto ende;
            }
        }
        if (s == NULL || sn == 0 || sn > PSB_GRUND_BYTES) {
            Detail(f, fn, "Journal Zeile %llu: recover ungueltig", nr);
            goto ende;
        }
        if (strcmp(offen, job) != 0) {
            Detail(f, fn, "Journal Zeile %llu: recover ohne offenen Auftrag", nr);
            goto ende;
        }
        offen[0] = '\0';
        *offen_beendet = 0;
    } else if (strcmp(art, "integritaet_aufgehoben") == 0 && br->journal_version == 2) {
        const char *ap, *non, *bef, *as;
        size_t apn = 0, nonn = 0, befn = 0, asn = 0;
        json_t *anv = json_object_get(z, "anker_n");
        ap = JText(z, "approval_id", &apn);
        non = JText(z, "nonce", &nonn);
        bef = JText(z, "befund_sha256", &befn);
        as = JText(z, "anker_sha256", &asn);
        if (!JFelder(z, f_aufgehoben, 9) || !psb_approval_id_gueltig(ap, apn) || !psb_hex32_gueltig(non, nonn) ||
            !psb_hex64_gueltig(bef, befn) || !psb_hex64_gueltig(as, asn) || !json_is_integer(anv) ||
            json_integer_value(anv) < 0 || NonceBekannt(br, non) || !NonceMerken(br, non)) {
            Detail(f, fn, "Journal Zeile %llu: integritaet_aufgehoben ungueltig", nr);
            goto ende;
        }
    } else {
        Detail(f, fn, "Journal Zeile %llu: unbekannte art", nr);
        goto ende;
    }
    if (!ZeileMerken(br, zeile, n)) {
        Detail(f, fn, "kein Speicher");
        goto ende;
    }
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
psb_broker *psb_broker_neu(const psb_broker_konfig *k, const psb_backend *b, int vorhanden, const char *journal,
                           size_t n, char *fehler, size_t fehler_n)
{
    psb_broker *br;
    int i;
    Detail(fehler, fehler_n, "unbekannter Fehler");
    if (k == NULL || b == NULL || b->journal_anhaengen == NULL || b->journal_anlegen == NULL || b->ort == NULL ||
        b->zufall == NULL || b->sha256 == NULL || b->zeit == NULL || b->starten == NULL || b->abbrechen == NULL ||
        b->warten == NULL || (journal == NULL && n != 0) || (!vorhanden && n != 0) ||
        !psb_hex64_gueltig(k->konfig_sha256, strlen(k->konfig_sha256)) || k->programme_n < 1 ||
        k->programme_n > PSB_MAX_PROGRAMME) {
        Detail(fehler, fehler_n, "Broker-Konfiguration unvollstaendig");
        return NULL;
    }
    if (k->shell.verfuegbar &&
        (k->shell.grund[0] != '\0' || k->shell.wandzeit_ms == 0 || k->shell.cpu_ms == 0 || k->shell.prozesse == 0 ||
         k->shell.prozesse > PSB_MAX_PROZESSE_SHELL || k->shell.speicher_prozess_mb == 0 ||
         k->shell.speicher_job_mb < k->shell.speicher_prozess_mb || k->shell.platte_mb == 0 ||
         k->shell.ausgabe_kb == 0 || k->shell.ausgabe_kb > PSB_MAX_AUSGABE_SHELL / 1024)) {
        Detail(fehler, fehler_n, "Profil shell: Grenzen unvollstaendig");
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
    if (!br->k.shell.verfuegbar) {
        char grund[PSB_DETAIL_ZEICHEN + 1];
        size_t j;
        memcpy(grund, k->shell.grund, sizeof grund);
        grund[PSB_DETAIL_ZEICHEN] = '\0';
        for (j = 0; grund[j] != '\0'; ++j) {
            grund[j] = grund[j] >= 0x20 && grund[j] < 0x7F ? grund[j] : '?';   /* Pfade koennen Umlaute enthalten */
        }
        memset(&br->k.shell, 0, sizeof br->k.shell);
        strcpy(br->k.shell.grund, grund[0] != '\0' ? grund : "nicht konfiguriert");
    }
    br->b = *b;
    JournalVergessen(br);
    br->slot = PSB_SLOT_FREI;
    memset(br->ort, 0, sizeof br->ort);
    br->b.ort(br->b.ctx, br->ort);
    br->ort[PSB_ORT_ZEICHEN] = '\0';
    if (br->ort[0] == '\0') {
        Kopie(br->ort, sizeof br->ort, "-");
    }
    if (!JournalPruefen(br, journal, n, fehler, fehler_n)) {
        psb_broker_frei(br);
        return NULL;
    }
    br->journal_da = vorhanden;
    Kopie(br->grund, sizeof br->grund, "-");
    if (!vorhanden) {
        br->modus = M_OHNE_JOURNAL;
    } else if (br->journal_n == 0) {
        br->modus = M_INTEGRITAET;
        Kopie(br->grund, sizeof br->grund, "journal_leer");
    } else if (br->journal_version == 1) {
        br->modus = M_INTEGRITAET;
        Kopie(br->grund, sizeof br->grund, "journal_v1");
    } else {
        br->modus = M_ABGLEICH;   /* nichts schreiben, bevor das Harness abgeglichen hat */
    }
    psb_sitzung_neu(br);
    Detail(fehler, fehler_n, "%s", psb_broker_modus(br));
    return br;
}

void psb_broker_frei(psb_broker *br)
{
    if (br == NULL) {
        return;
    }
    free(br->job_ids);
    free(br->ketten);
    free(br->nonces);
    free(br->jtext);
    free(br->zeile_ab);
    free(br->zeile_hash);
    free(br->ausgabe);
    memset(br->k.token, 0, sizeof br->k.token);
    free(br);
}

void psb_sitzung_neu(psb_broker *br)
{
    br->hallo = 0;
    br->naechste_id = 1;
    if (br->kette != 0) {
        br->kette_verwaist = 1;   /* die neue Verbindung darf die alte Kette nicht weiterfuehren */
    }
}

psb_slot psb_broker_slot(const psb_broker *br)
{
    return br->slot;
}

int psb_broker_kaputt(const psb_broker *br)
{
    return br->kaputt;
}

const char *psb_broker_modus(const psb_broker *br)
{
    switch (br->modus) {
    case M_OHNE_JOURNAL: return "ohne_journal";
    case M_ABGLEICH: return "abgleich";
    case M_INTEGRITAET: return "integritaet";
    case M_BETRIEB: return br->slot == PSB_SLOT_RECOVERY ? "recovery" : "bereit";
    }
    return "integritaet";
}

/* ------------------------------------------------------------------------------------------ */
/* Befund                                                                                     */
/* ------------------------------------------------------------------------------------------ */
static void BefundBilden(const psb_broker *br, psb_befund *bf)
{
    memset(bf, 0, sizeof *bf);
    Kopie(bf->zustand, sizeof bf->zustand, psb_broker_modus(br));
    Kopie(bf->grund, sizeof bf->grund, br->modus == M_INTEGRITAET ? br->grund : "-");
    Kopie(bf->konfig_sha256, sizeof bf->konfig_sha256, br->k.konfig_sha256);
    Kopie(bf->ort, sizeof bf->ort, br->ort);
    Kopie(bf->broker_id, sizeof bf->broker_id, br->broker_id[0] != '\0' ? br->broker_id : "-");
    bf->journal_n = br->journal_n;
    Kopie(bf->journal_sha256, sizeof bf->journal_sha256, br->journal_n > 0 ? br->journal_vor : NULL_HASH);
    if (br->anker_gesetzt) {
        Kopie(bf->anker_broker_id, sizeof bf->anker_broker_id, br->anker_broker_id);
        bf->anker_n = br->anker_n;
        Kopie(bf->anker_sha256, sizeof bf->anker_sha256, br->anker_sha256);
    } else {
        Kopie(bf->anker_broker_id, sizeof bf->anker_broker_id, "-");
        bf->anker_n = 0;
        Kopie(bf->anker_sha256, sizeof bf->anker_sha256, "-");
    }
    Kopie(bf->offener_job, sizeof bf->offener_job, br->slot == PSB_SLOT_RECOVERY ? br->job_id : "-");
}

/* Hash des aktuellen Befunds als Hex. 1 = berechnet. */
static int BefundHash(const psb_broker *br, psb_befund *bf, char hex[65])
{
    char text[1024];
    unsigned char h[32];
    size_t n;
    BefundBilden(br, bf);
    n = psb_befund_text(bf, text, sizeof text);
    if (n == 0) {
        return 0;
    }
    br->b.sha256(br->b.ctx, text, n, h);
    psb_hex(h, 32, hex);
    return 1;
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
    if (ausgabe_n > br->ausgabe_max) {
        ausgabe_n = br->ausgabe_max;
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
    psb_jpos j = JPos(br);
    return psb_antwort_zustand(id, &j, br->job_id, SlotName(br->slot), br->slot == PSB_SLOT_BEENDET ? &br->erg : NULL,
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

static int VerwaisteVerwerfen(psb_broker *br, Fehler *f);

#define SHELL_KEIN_PROFIL "Profil shell nicht verfuegbar: "

/* Zusaetzliche Journalfelder des Profils shell: welche Arbeitskopie, welches Skript. */
static int JournalShell(psb_broker *br, json_t *z, const psb_anfrage *a)
{
    unsigned char hash[32];
    char hex[65];
    br->b.sha256(br->b.ctx, a->daten, a->daten_n, hash);
    psb_hex(hash, 32, hex);
    return Feld(z, "profil", json_string(PSB_PROFIL_SHELL_NAME)) && Feld(z, "kopie_id", json_string(a->kopie_id)) &&
           Feld(z, "skript_sha256", json_string(hex));
}

static int OpStart(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    psb_start_auftrag s;
    psb_code c;
    json_t *z;
    const char *programm;
    uint32_t max_wandzeit, max_cpu, max_prozesse, max_speicher_p, max_speicher_j;
    int i, bekannt = 0;
    if (br->slot != PSB_SLOT_FREI) {
        return Fehl(f, PSB_BUSY, "Slot belegt");
    }
    if (JobIdBekannt(br, a->job_id)) {
        return Fehl(f, PSB_E_DUPLICATE, "job_id wurde bereits verwendet");
    }
    /* AP 4: Kette. Eine verwaiste Kette wird zuerst verworfen; danach muss kette_id genau die offene
     * Kette nennen (oder fehlen, wenn keine offen ist). */
    if (!VerwaisteVerwerfen(br, f)) {
        return 0;
    }
    if (a->kette_gesetzt ? (br->kette == 0 || strcmp(a->kette_id, br->kette_id) != 0) : br->kette != 0) {
        return Fehl(f, PSB_E_STATE, a->kette_gesetzt ? "kette_id ist nicht die offene Kette"
                                                     : "Kette offen: start nur mit ihrer kette_id");
    }
    programm = a->programm;
    max_wandzeit = br->k.max_wandzeit_ms;
    max_cpu = br->k.max_cpu_ms;
    max_prozesse = br->k.max_prozesse;
    max_speicher_p = br->k.max_speicher_prozess_mb;
    max_speicher_j = br->k.max_speicher_job_mb;
    if (a->profil == PSB_PROFIL_SHELL) {
        /* ADR-048: keine Allowlist, dafuer genau ein Startprogramm; eigene Grenzen; nie bei offener Kette */
        if (!br->k.shell.verfuegbar) {
            char t[sizeof SHELL_KEIN_PROFIL + PSB_DETAIL_ZEICHEN];
            memcpy(t, SHELL_KEIN_PROFIL, sizeof SHELL_KEIN_PROFIL - 1);
            strcpy(t + sizeof SHELL_KEIN_PROFIL - 1, br->k.shell.grund);
            return Fehl(f, PSB_E_SETUP, t);
        }
        programm = PSB_PROGRAMM_SHELL;
        max_wandzeit = br->k.shell.wandzeit_ms;
        max_cpu = br->k.shell.cpu_ms;
        max_prozesse = br->k.shell.prozesse;
        max_speicher_p = br->k.shell.speicher_prozess_mb;
        max_speicher_j = br->k.shell.speicher_job_mb;
        goto grenzen;
    }
    if (a->profil != PSB_PROFIL_NACHWEIS) {
        return Fehl(f, PSB_E_SCHEMA, "args.profil: unbekannt");   /* schon beim Lesen abgelehnt */
    }
    for (i = 0; i < br->k.programme_n; ++i) {
        if (strcmp(br->k.programme[i], a->programm) == 0) {
            bekannt = 1;
        }
    }
    if (!bekannt) {
        return Fehl(f, PSB_E_PATH, "Programm nicht in der Allowlist");
    }
    /* T-1b (ADR-046): rustc startet nur in der Rust-Kette, dort startet nichts anderes; die zwei
     * Umgebungswerte gibt es nur dort. */
    if (!psb_programm_passt(a->kette_gesetzt, br->kettenart, a->programm)) {
        return Fehl(f, PSB_E_PATH, br->kettenart == PSB_KETTE_RUST ? "in der Rust-Kette startet nur rustc"
                                                                   : "rustc startet nur in der Rust-Kette");
    }
    if (a->umgebung_gesetzt && (!a->kette_gesetzt || br->kettenart != PSB_KETTE_RUST)) {
        return Fehl(f, PSB_E_STATE, "umgebung nur in der Rust-Kette");
    }
grenzen:
    memset(&s, 0, sizeof s);
    if (!Wirksam(&a->grenzen.wandzeit_ms, max_wandzeit, &s.wandzeit_ms) ||
        !Wirksam(&a->grenzen.cpu_ms, max_cpu, &s.cpu_ms) ||
        !Wirksam(&a->grenzen.prozesse, max_prozesse, &s.prozesse) ||
        !Wirksam(&a->grenzen.speicher_prozess_mb, max_speicher_p, &s.speicher_prozess_mb) ||
        !Wirksam(&a->grenzen.speicher_job_mb, max_speicher_j, &s.speicher_job_mb)) {
        return Fehl(f, PSB_E_LIMIT, "Grenze ueber der Obergrenze der Konfiguration");
    }
    if (s.speicher_job_mb < s.speicher_prozess_mb) {
        return Fehl(f, PSB_E_LIMIT, "speicher_job_mb kleiner als speicher_prozess_mb");
    }
    s.job_id = a->job_id;
    s.programm = programm;
    s.profil = a->profil;
    if (a->profil == PSB_PROFIL_SHELL) {
        s.kopie_id = a->kopie_id;
        s.skript = a->daten;
        s.skript_n = a->daten_n;
    }
    s.argc = a->argc;
    s.argv = a->argv;
    s.warten_job = a->warten_job;
    s.kette_id = a->kette_gesetzt ? br->kette_id : NULL;
    s.kettenart = br->kettenart;
    if (a->umgebung_gesetzt) {
        s.cargo_pkg_version = a->cargo_pkg_version;
        s.cargo_manifest_dir = a->cargo_manifest_dir;
    }

    /* Zuerst das Journal: ein Absturz ab hier fuehrt beim naechsten Start in den Modus recovery. */
    z = ZeileNeu(br, "start");
    if (!Feld(z, "job_id", json_string(a->job_id)) || !Feld(z, "approval_id", json_string(a->approval_id)) ||
        !Feld(z, "programm", json_string(programm)) ||
        !Feld(z, "warten", json_string(a->warten_job ? "job" : "hauptprozess")) ||
        (a->profil == PSB_PROFIL_SHELL && !JournalShell(br, z, a))) {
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
    if (a->kette_gesetzt) {
        br->kette = 2;   /* ab dem ersten Schritt keine Eingaben mehr */
    }
    br->slot = PSB_SLOT_LAEUFT;
    br->ausgabe_max = a->profil == PSB_PROFIL_SHELL ? (size_t)br->k.shell.ausgabe_kb * 1024 : PSB_MAX_AUSGABE;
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
    psb_jpos j;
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
    j = JPos(br);
    if (!psb_antwort_output(a->id, &j, br->job_id, a->offset, br->ausgabe != NULL ? br->ausgabe + a->offset : NULL, n,
                            (uint32_t)br->ausgabe_n, br->erg.ausgabe_gekuerzt, br->erg.ausgabe_sha256, aus, aus_n)) {
        return Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
    }
    return 1;
}

static int OpRelease(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    json_t *z;
    psb_jpos j;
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
    j = JPos(br);
    if (!psb_antwort_zustand(a->id, &j, a->job_id, "freigegeben", NULL, aus, aus_n)) {
        br->job_id[0] = '\0';
        return Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
    }
    br->job_id[0] = '\0';
    return 1;
}

/* ------------------------------------------------------------------------------------------ */
/* psb/2: Anker, Abgleich, Integritaet, Genesis, gebundene Freigaben                          */
/* ------------------------------------------------------------------------------------------ */
static void Integritaet(psb_broker *br, const char *grund)
{
    br->modus = M_INTEGRITAET;
    Kopie(br->grund, sizeof br->grund, grund);
}

static void ZeilenHashHex(const psb_broker *br, uint64_t nr, char hex[65])
{
    psb_hex(br->zeile_hash[nr - 1], 32, hex);
}

/* hello: Anker des Harness uebernehmen und gegen das Journal pruefen (S3-1 A, B, X1-X4). */
static void AnkerPruefen(psb_broker *br, const psb_anfrage *a)
{
    char h[65];
    br->anker_gesetzt = a->anker_gesetzt;
    if (a->anker_gesetzt) {
        memcpy(br->anker_broker_id, a->anker_broker_id, sizeof br->anker_broker_id);
        br->anker_n = a->anker_n;
        memcpy(br->anker_sha256, a->anker_sha256, sizeof br->anker_sha256);
    }
    if (br->modus == M_INTEGRITAET) {
        return;   /* bleibt, bis eine Freigabe ihn aufhebt */
    }
    if (br->modus == M_OHNE_JOURNAL) {
        if (a->anker_gesetzt) {
            Integritaet(br, "journal_fehlt");   /* X1: Anker vorhanden, Journal geloescht */
        }
        return;
    }
    if (!a->anker_gesetzt) {
        /* Abgleich ab Zeile 1 nur, solange noch kein Anker gesetzt wurde (Genesis nicht verankert, G2);
         * ob das stimmt, prueft das Harness an der Freigabe. Im Betrieb hat das Harness immer einen Anker. */
        if (br->modus == M_BETRIEB) {
            Integritaet(br, "anker_fehlt");
        }
        return;
    }
    if (strcmp(a->anker_broker_id, br->broker_id) != 0) {
        Integritaet(br, "broker_id_abweichend");
        return;
    }
    if (a->anker_n > br->journal_n) {
        Integritaet(br, "journal_kuerzer_als_anker");
        return;
    }
    ZeilenHashHex(br, a->anker_n, h);
    if (strcmp(h, a->anker_sha256) != 0) {
        Integritaet(br, "hash_abweichend");
    }
}

static int HelloInfo(psb_broker *br, psb_hello_info *hi, psb_befund *bf, char bh[65], const char **namen)
{
    int i;
    if (!BefundHash(br, bf, bh)) {
        return 0;
    }
    for (i = 0; i < br->k.programme_n; ++i) {
        namen[i] = br->k.programme[i];
    }
    memset(hi, 0, sizeof *hi);
    hi->konfig_sha256 = br->k.konfig_sha256;
    hi->modus = psb_broker_modus(br);
    hi->broker_id = br->broker_id;
    hi->offener_job = br->job_id;
    hi->offener_beendet = br->recovery_beendet;
    hi->programme_n = br->k.programme_n;
    hi->programme = namen;
    hi->shell = &br->k.shell;
    hi->befund = bf;
    hi->befund_sha256 = bh;
    return 1;
}

static int AntwortModus(psb_broker *br, uint64_t id, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    const char *namen[PSB_MAX_PROGRAMME];
    psb_hello_info hi;
    psb_befund bf;
    char bh[65];
    psb_jpos j = JPos(br);
    if (!HelloInfo(br, &hi, &bf, bh, namen) || !psb_antwort_modus(id, &j, &hi, aus, aus_n)) {
        return Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
    }
    return 1;
}

/* Freigabe pruefen: Befund-Hash wie jetzt berechnet, Nonce nie verwendet. */
static int BindungPruefen(psb_broker *br, const psb_anfrage *a, Fehler *f)
{
    psb_befund bf;
    char bh[65];
    if (!BefundHash(br, &bf, bh)) {
        return Fehl(f, PSB_E_INTERNAL, "Befund nicht berechenbar");
    }
    if (strcmp(bh, a->befund_sha256) != 0) {
        return Fehl(f, PSB_E_FREIGABE, "befund_sha256 passt nicht zum aktuellen Befund");
    }
    if (NonceBekannt(br, a->nonce)) {
        return Fehl(f, PSB_E_FREIGABE, "nonce bereits verwendet");
    }
    return 1;
}

static int ModusFehler(const psb_broker *br, Fehler *f)
{
    if (br->modus == M_INTEGRITAET) {
        return Fehl(f, PSB_E_INTEGRITAET, "Broker im Integritaetsmodus");
    }
    if (br->modus == M_OHNE_JOURNAL) {
        return Fehl(f, PSB_E_MODUS, "kein Journal: zuerst journal_anlegen mit Freigabe");
    }
    if (br->modus == M_ABGLEICH) {
        return Fehl(f, PSB_E_MODUS, "Abgleich nicht abgeschlossen");
    }
    return Fehl(f, PSB_E_STATE, "Operation im aktuellen Modus nicht erlaubt");
}

static int OpJournalLesen(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    const char *zeilen[256];
    size_t laengen[256], anzahl = 0, summe = 0;
    uint64_t nr;
    psb_jpos j = JPos(br);
    if (br->journal_n == 0) {
        return ModusFehler(br, f);
    }
    if (a->ab > br->journal_n + 1) {
        return Fehl(f, PSB_E_LIMIT, "ab hinter dem Ende des Journals");
    }
    for (nr = a->ab; nr <= br->journal_n && anzahl < 256; ++nr) {
        size_t anfang = br->zeile_ab[nr - 1];
        size_t ende = nr < br->journal_n ? br->zeile_ab[nr] : br->jtext_n;
        size_t len = ende - anfang - 1;
        if (anzahl > 0 && summe + len > PSB_LESEN_MAX_BYTES) {
            break;
        }
        zeilen[anzahl] = br->jtext + anfang;
        laengen[anzahl] = len;
        summe += len;
        ++anzahl;
    }
    if (!psb_antwort_zeilen(a->id, &j, a->ab, zeilen, laengen, anzahl, aus, aus_n)) {
        return Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
    }
    return 1;
}

static int OeffnenSchreiben(psb_broker *br)
{
    json_t *z = ZeileNeu(br, "oeffnen");
    if (!Feld(z, "konfig_sha256", json_string(br->k.konfig_sha256)) ||
        !Feld(z, "broker", json_string(PSB_BROKER_VERSION))) {
        json_decref(z);
        br->kaputt = 1;
        return 0;
    }
    return ZeileSchreiben(br, z);
}

static int OpAbgleichEnde(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    if (br->modus != M_ABGLEICH) {
        return ModusFehler(br, f);
    }
    if (a->ziel_n != br->journal_n || strcmp(a->ziel_sha256, br->journal_vor) != 0) {
        return Fehl(f, PSB_E_FREIGABE, "Anker ist nicht das Ende des Journals");
    }
    br->anker_gesetzt = 1;
    memcpy(br->anker_broker_id, br->broker_id, sizeof br->anker_broker_id);
    br->anker_n = br->journal_n;
    memcpy(br->anker_sha256, br->journal_vor, sizeof br->anker_sha256);
    br->modus = M_BETRIEB;
    if (!OeffnenSchreiben(br)) {
        return Fehl(f, PSB_E_INTERNAL, "Journal nicht schreibbar");
    }
    return AntwortModus(br, a->id, f, aus, aus_n);
}

static int OpIntegritaetMelden(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    psb_befund bf;
    char bh[65];
    if (br->modus != M_ABGLEICH) {
        return ModusFehler(br, f);
    }
    if (!BefundHash(br, &bf, bh)) {
        return Fehl(f, PSB_E_INTERNAL, "Befund nicht berechenbar");
    }
    if (strcmp(bh, a->befund_sha256) != 0) {
        return Fehl(f, PSB_E_FREIGABE, "befund_sha256 passt nicht zum aktuellen Befund");
    }
    Integritaet(br, "harness_befund");
    return AntwortModus(br, a->id, f, aus, aus_n);
}

/* Genesis (S3-1 A): nur im Modus ohne_journal ohne Anker oder im Integritaetsmodus (neu beginnen: das
 * alte Journal wird archiviert, nie geloescht). Immer mit gebundener Freigabe. */
static int OpJournalAnlegen(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    unsigned char zufall[PSB_ID_ZEICHEN / 2];
    char neue_id[PSB_ID_ZEICHEN + 1], vor_sha[65], *text;
    uint64_t vor_n;
    int archivieren;
    json_t *z;
    size_t n;
    if (br->modus != M_INTEGRITAET && !(br->modus == M_OHNE_JOURNAL && !br->anker_gesetzt)) {
        return Fehl(f, PSB_E_STATE, "journal_anlegen nur ohne Journal (ohne Anker) oder im Integritaetsmodus");
    }
    if (br->slot == PSB_SLOT_LAEUFT || br->slot == PSB_SLOT_BRICHT_AB || br->slot == PSB_SLOT_BEENDET) {
        return Fehl(f, PSB_BUSY, "Slot belegt");
    }
    if (!BindungPruefen(br, a, f)) {
        return 0;
    }
    if (!br->b.zufall(br->b.ctx, zufall, sizeof zufall)) {
        return Fehl(f, PSB_E_INTERNAL, "kein Zufall verfuegbar");
    }
    psb_hex(zufall, sizeof zufall, neue_id);
    archivieren = br->journal_da;
    vor_n = br->journal_n;
    memcpy(vor_sha, br->journal_n > 0 ? br->journal_vor : NULL_HASH, sizeof vor_sha);
    /* Die Zeile wird gegen ein leeres Journal gebaut */
    JournalVergessen(br);
    br->journal_version = 2;
    z = ZeileNeu(br, "genesis");
    if (!Feld(z, "proto", json_integer(PSB_JOURNAL_FORMAT)) || !Feld(z, "broker_id", json_string(neue_id)) ||
        !Feld(z, "approval_id", json_string(a->approval_id)) || !Feld(z, "nonce", json_string(a->nonce)) ||
        !Feld(z, "befund_sha256", json_string(a->befund_sha256)) ||
        !Feld(z, "konfig_sha256", json_string(br->k.konfig_sha256)) ||
        !Feld(z, "broker", json_string(PSB_BROKER_VERSION)) ||
        !Feld(z, "vorgaenger_n", json_integer((json_int_t)vor_n)) ||
        !Feld(z, "vorgaenger_sha256", json_string(vor_sha))) {
        json_decref(z);
        br->kaputt = 1;
        return Fehl(f, PSB_E_INTERNAL, "Journal: Zeile nicht erzeugbar");
    }
    text = json_dumps(z, JSON_COMPACT | JSON_ENSURE_ASCII);
    json_decref(z);
    n = text != NULL ? strlen(text) : 0;
    if (text == NULL || n == 0 || n > PSB_JOURNAL_MAX_ZEILE ||
        !br->b.journal_anlegen(br->b.ctx, archivieren, text, n) || !ZeileMerken(br, text, n) ||
        !NonceMerken(br, a->nonce)) {
        free(text);
        br->kaputt = 1;   /* Zustand der Dateien unklar: beenden, Neustart prueft neu */
        return Fehl(f, PSB_E_INTERNAL, "Journal nicht anlegbar");
    }
    free(text);
    memcpy(br->broker_id, neue_id, sizeof br->broker_id);
    br->journal_da = 1;
    br->anker_gesetzt = 0;
    br->slot = PSB_SLOT_FREI;   /* ein offener Auftrag des alten Journals bleibt als job_id gesperrt */
    br->job_id[0] = '\0';
    br->recovery_beendet = 0;
    br->modus = M_ABGLEICH;
    return AntwortModus(br, a->id, f, aus, aus_n);
}

/* Integritaet aufheben (uebernehmen): der aktuelle Stand wird mit Freigabe angenommen. */
static int OpIntegritaetAufheben(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus,
                                 size_t *aus_n)
{
    json_t *z;
    if (br->modus != M_INTEGRITAET) {
        return Fehl(f, PSB_E_STATE, "nicht im Integritaetsmodus");
    }
    if (br->journal_version != 2) {
        return Fehl(f, PSB_E_STATE, "Journal ist nicht psb/2: nur journal_anlegen (neu beginnen) moeglich");
    }
    if (!BindungPruefen(br, a, f)) {
        return 0;
    }
    z = ZeileNeu(br, "integritaet_aufgehoben");
    if (!Feld(z, "approval_id", json_string(a->approval_id)) || !Feld(z, "nonce", json_string(a->nonce)) ||
        !Feld(z, "befund_sha256", json_string(a->befund_sha256)) ||
        !Feld(z, "anker_n", json_integer((json_int_t)(br->anker_gesetzt ? br->anker_n : 0))) ||
        !Feld(z, "anker_sha256", json_string(br->anker_gesetzt ? br->anker_sha256 : NULL_HASH))) {
        json_decref(z);
        br->kaputt = 1;
        return Fehl(f, PSB_E_INTERNAL, "Journal: Zeile nicht erzeugbar");
    }
    if (!ZeileSchreiben(br, z) || !NonceMerken(br, a->nonce)) {
        br->kaputt = 1;
        return Fehl(f, PSB_E_INTERNAL, "Journal nicht schreibbar");
    }
    br->anker_gesetzt = 0;
    Kopie(br->grund, sizeof br->grund, "-");
    br->modus = M_ABGLEICH;
    return AntwortModus(br, a->id, f, aus, aus_n);
}

static int OpRecover(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    json_t *z;
    psb_jpos j;
    if (br->modus != M_BETRIEB) {
        return ModusFehler(br, f);
    }
    if (br->slot != PSB_SLOT_RECOVERY) {
        return Fehl(f, PSB_E_STATE, "nicht im Modus recovery");
    }
    if (strcmp(br->job_id, a->job_id) != 0) {
        return Fehl(f, PSB_E_UNKNOWN_JOB, "job_id ist nicht der offene Auftrag");
    }
    if (!BindungPruefen(br, a, f)) {
        return 0;
    }
    z = ZeileNeu(br, "recover");
    if (!Feld(z, "job_id", json_string(a->job_id)) || !Feld(z, "grund", json_string(a->grund)) ||
        !Feld(z, "approval_id", json_string(a->approval_id)) || !Feld(z, "nonce", json_string(a->nonce)) ||
        !Feld(z, "befund_sha256", json_string(a->befund_sha256))) {
        json_decref(z);
        br->kaputt = 1;
        return Fehl(f, PSB_E_INTERNAL, "Journal: Zeile nicht erzeugbar");
    }
    if (!ZeileSchreiben(br, z) || !NonceMerken(br, a->nonce)) {
        br->kaputt = 1;
        return Fehl(f, PSB_E_INTERNAL, "Journal nicht schreibbar");
    }
    br->slot = PSB_SLOT_FREI;
    br->job_id[0] = '\0';
    br->recovery_beendet = 0;
    j = JPos(br);
    if (!psb_antwort_recover(a->id, &j, a->job_id, aus, aus_n)) {
        return Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
    }
    return 1;
}

/* ------------------------------------------------------------------------------------------ */
/* AP 4: Kette (Arbeitsordner ueber mehrere Auftraege fuer GCC-Einzelschritte)                */
/* ------------------------------------------------------------------------------------------ */
static int KetteBekannt(const psb_broker *br, const char *id)
{
    size_t i;
    for (i = 0; i < br->ketten_n; ++i) {
        if (memcmp(br->ketten[i], id, PSB_JOB_ID_ZEICHEN) == 0) {
            return 1;
        }
    }
    return 0;
}

static int KetteMerken(psb_broker *br, const char *id)
{
    if (br->ketten_n == br->ketten_kap) {
        size_t neu = br->ketten_kap == 0 ? 16 : br->ketten_kap * 2;
        void *p = realloc(br->ketten, neu * sizeof br->ketten[0]);
        if (p == NULL) {
            return 0;
        }
        br->ketten = (char (*)[PSB_JOB_ID_ZEICHEN + 1])p;
        br->ketten_kap = neu;
    }
    memcpy(br->ketten[br->ketten_n], id, PSB_JOB_ID_ZEICHEN);
    br->ketten[br->ketten_n][PSB_JOB_ID_ZEICHEN] = '\0';
    ++br->ketten_n;
    return 1;
}

static void KetteVergessen(psb_broker *br)
{
    br->kette = 0;
    br->kette_verwaist = 0;
    br->kette_id[0] = '\0';
    br->kettenart = PSB_KETTE_C;
    br->kette_dateien = 0;
    br->kette_bytes = 0;
}

/* Verwaiste Kette (fruehere Verbindung) bei freiem Slot verwerfen. 1 = keine Kette mehr offen. */
static int VerwaisteVerwerfen(psb_broker *br, Fehler *f)
{
    psb_code c;
    if (br->kette == 0 || !br->kette_verwaist) {
        return 1;
    }
    f->win32 = 0;
    f->detail[0] = '\0';
    c = br->b.kette_schliessen(br->b.ctx, &f->win32, f->detail, sizeof f->detail);
    KetteVergessen(br);   /* auch bei Fehler: das naechste Aufraeumen entfernt den Rest (fail closed) */
    if (c != PSB_OK) {
        f->code = PSB_E_SETUP;
        return 0;
    }
    return 1;
}

/* Gemeinsame Pruefung: Kette offen, gleiche Kennung, nicht verwaist, Slot frei. */
static int KettePruefen(psb_broker *br, const psb_anfrage *a, Fehler *f)
{
    if (br->kette == 0) {
        return Fehl(f, PSB_E_STATE, "keine Kette offen");
    }
    if (strcmp(br->kette_id, a->kette_id) != 0) {
        return Fehl(f, PSB_E_STATE, "kette_id ist nicht die offene Kette");
    }
    if (br->kette_verwaist) {
        return Fehl(f, PSB_E_STATE, "Kette aus einer frueheren Verbindung: verworfen");
    }
    if (br->slot != PSB_SLOT_FREI) {
        return Fehl(f, PSB_BUSY, "Slot belegt");
    }
    return 1;
}

static int BackendFehler(Fehler *f, psb_code c)
{
    f->code = (c == PSB_E_PATH || c == PSB_E_LIMIT || c == PSB_E_SETUP || c == PSB_E_STATE) ? c : PSB_E_SETUP;
    if (f->detail[0] == '\0') {
        Detail(f->detail, sizeof f->detail, "%s", "Backend");
    }
    return 0;
}

static int OpKetteOeffnen(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    psb_jpos j;
    psb_code c;
    if (br->slot != PSB_SLOT_FREI) {
        return Fehl(f, PSB_BUSY, "Slot belegt");
    }
    if (!VerwaisteVerwerfen(br, f)) {
        return 0;
    }
    if (br->kette != 0) {
        return Fehl(f, PSB_E_STATE, "eine Kette ist bereits offen");
    }
    if (KetteBekannt(br, a->kette_id)) {
        return Fehl(f, PSB_E_DUPLICATE, "kette_id wurde bereits verwendet");
    }
    if (!KetteMerken(br, a->kette_id)) {
        br->kaputt = 1;
        return Fehl(f, PSB_E_INTERNAL, "kein Speicher");
    }
    f->win32 = 0;
    f->detail[0] = '\0';
    c = br->b.kette_oeffnen(br->b.ctx, a->kette_id, &f->win32, f->detail, sizeof f->detail);
    if (c != PSB_OK) {
        return BackendFehler(f, c);
    }
    KetteVergessen(br);
    br->kette = 1;
    br->kettenart = a->kettenart;
    memcpy(br->kette_id, a->kette_id, sizeof br->kette_id);
    j = JPos(br);
    if (!psb_antwort_kette(a->id, &j, br->kette_id, "bereitstellen", aus, aus_n)) {
        return Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
    }
    return 1;
}

static int OpDateiSchreiben(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    psb_jpos j;
    psb_code c;
    uint64_t groesse = 0;
    if (!KettePruefen(br, a, f)) {
        return 0;
    }
    if (br->kette != 1) {
        return Fehl(f, PSB_E_STATE, "Dateien nur vor dem ersten Schritt");
    }
    if (!psb_eingabename_art(br->kettenart, a->name, strlen(a->name))) {
        return Fehl(f, PSB_E_PATH, br->kettenart == PSB_KETTE_RUST
                                       ? "in der Rust-Kette nur Rust-Quellen (.rs)"
                                       : "nur Quellen und Header (.c .h .cc .cpp .cxx .hh .hpp .hxx .inc)");
    }
    if (a->datei_offset == 0 && br->kette_dateien >= PSB_KETTE_MAX_DATEIEN) {
        return Fehl(f, PSB_E_LIMIT, "zu viele Dateien in der Kette");
    }
    if (br->kette_bytes + a->daten_n > PSB_KETTE_MAX_BYTES || a->datei_offset + a->daten_n > PSB_DATEI_MAX_BYTES) {
        return Fehl(f, PSB_E_LIMIT, "Kette oder Datei zu gross");
    }
    f->win32 = 0;
    f->detail[0] = '\0';
    c = br->b.datei_schreiben(br->b.ctx, a->name, a->datei_offset, a->daten, a->daten_n, &groesse, &f->win32,
                              f->detail, sizeof f->detail);
    if (c != PSB_OK) {
        return BackendFehler(f, c);
    }
    if (a->datei_offset == 0) {
        ++br->kette_dateien;
    }
    br->kette_bytes += a->daten_n;
    j = JPos(br);
    if (!psb_antwort_geschrieben(a->id, &j, br->kette_id, a->name, groesse, aus, aus_n)) {
        return Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
    }
    return 1;
}

static int OpDateiLesen(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    psb_jpos j;
    psb_code c;
    unsigned char *d = NULL;
    size_t n = 0;
    uint64_t groesse = 0;
    char sha[65];
    int ok;
    if (!KettePruefen(br, a, f)) {
        return 0;
    }
    f->win32 = 0;
    f->detail[0] = '\0';
    sha[0] = '\0';
    c = br->b.datei_lesen(br->b.ctx, a->name, a->datei_offset, a->laenge, &d, &n, &groesse, sha, &f->win32,
                          f->detail, sizeof f->detail);
    if (c != PSB_OK) {
        free(d);
        return BackendFehler(f, c);
    }
    if (n > a->laenge || a->datei_offset > groesse || !psb_hex64_gueltig(sha, strlen(sha))) {
        free(d);
        return Fehl(f, PSB_E_INTERNAL, "Backend: Antwort unstimmig");
    }
    j = JPos(br);
    ok = psb_antwort_datei(a->id, &j, br->kette_id, a->name, a->datei_offset, d, n, groesse, sha, aus, aus_n);
    free(d);
    return ok ? 1 : Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
}

static int OpKetteSchliessen(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    psb_jpos j;
    psb_code c;
    if (!KettePruefen(br, a, f)) {
        return 0;
    }
    f->win32 = 0;
    f->detail[0] = '\0';
    c = br->b.kette_schliessen(br->b.ctx, &f->win32, f->detail, sizeof f->detail);
    KetteVergessen(br);   /* auch bei Fehler geschlossen; Reste entfernt das naechste Aufraeumen (fail closed) */
    if (c != PSB_OK) {
        return BackendFehler(f, c);
    }
    j = JPos(br);
    if (!psb_antwort_kette(a->id, &j, a->kette_id, "geschlossen", aus, aus_n)) {
        return Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
    }
    return 1;
}

static int Ausfuehren(psb_broker *br, const psb_anfrage *a, Fehler *f, unsigned char **aus, size_t *aus_n)
{
    if (a->op == PSB_OP_HELLO) {
        const char *namen[PSB_MAX_PROGRAMME];
        psb_hello_info hi;
        psb_befund bf;
        char bh[65];
        psb_jpos j;
        if (!TokenGleich(br, a->token)) {
            return Fehl(f, PSB_E_AUTH, "Token falsch");
        }
        br->hallo = 1;
        AnkerPruefen(br, a);
        j = JPos(br);
        if (!HelloInfo(br, &hi, &bf, bh, namen) || !psb_antwort_hello(a->id, &j, &hi, aus, aus_n)) {
            return Fehl(f, PSB_E_INTERNAL, "Antwort nicht erzeugbar");
        }
        return 1;
    }
    switch (a->op) {
    case PSB_OP_JOURNAL_LESEN: return OpJournalLesen(br, a, f, aus, aus_n);
    case PSB_OP_ABGLEICH_ENDE: return OpAbgleichEnde(br, a, f, aus, aus_n);
    case PSB_OP_INTEGRITAET_MELDEN: return OpIntegritaetMelden(br, a, f, aus, aus_n);
    case PSB_OP_JOURNAL_ANLEGEN: return OpJournalAnlegen(br, a, f, aus, aus_n);
    case PSB_OP_INTEGRITAET_AUFHEBEN: return OpIntegritaetAufheben(br, a, f, aus, aus_n);
    case PSB_OP_RECOVER: return OpRecover(br, a, f, aus, aus_n);
    default: break;
    }
    if (br->modus != M_BETRIEB) {
        return ModusFehler(br, f);
    }
    if (br->slot == PSB_SLOT_RECOVERY) {
        return Fehl(f, PSB_E_RECOVERY, "Broker im Modus recovery: zuerst recover");
    }
    switch (a->op) {
    case PSB_OP_START:
        return OpStart(br, a, f, aus, aus_n);
    case PSB_OP_KETTE_OEFFNEN:
        return OpKetteOeffnen(br, a, f, aus, aus_n);
    case PSB_OP_DATEI_SCHREIBEN:
        return OpDateiSchreiben(br, a, f, aus, aus_n);
    case PSB_OP_DATEI_LESEN:
        return OpDateiLesen(br, a, f, aus, aus_n);
    case PSB_OP_KETTE_SCHLIESSEN:
        return OpKetteSchliessen(br, a, f, aus, aus_n);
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

static int FehlerAntwort(const psb_broker *br, uint64_t id, const Fehler *f, unsigned char **aus, size_t *aus_n)
{
    int flags = psb_code_trennt(f->code) ? PSB_F_TRENNEN : 0;
    psb_jpos j = JPos(br);
    if (f->code == PSB_E_AUTH || f->code == PSB_E_INTERNAL) {
        flags |= PSB_F_TRENNEN | PSB_F_BEENDEN;
    }
    if (!psb_antwort_fehler(id, &j, f->code, f->detail, f->win32, aus, aus_n)) {
        flags |= PSB_F_TRENNEN | PSB_F_BEENDEN;
    }
    return flags;
}

int psb_rahmenfehler(psb_broker *br, const char *detail, unsigned char **antwort, size_t *antwort_n)
{
    Fehler f;
    Fehl(&f, PSB_E_FRAME, detail);
    return FehlerAntwort(br, 0, &f, antwort, antwort_n) | PSB_F_TRENNEN;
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
        return FehlerAntwort(br, 0, &f, antwort, antwort_n);
    }
    f.code = psb_anfrage_lesen(daten, n, &a, f.detail, sizeof f.detail);
    if (f.code != PSB_OK) {
        return FehlerAntwort(br, 0, &f, antwort, antwort_n) | PSB_F_TRENNEN;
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
    flags = FehlerAntwort(br, a.id, &f, antwort, antwort_n);
    psb_anfrage_frei(&a);
    return flags;
}
