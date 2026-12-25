/* rm_ausgabe.c - Messwerte als JSON-Zeilen, Umrechnung von Zaehlern; fuer alle Systeme gleich. */
#include "rm.h"

#include <ctype.h>
#include <inttypes.h>
#include <string.h>

void rm_fehlt(RmFehltListe *l, const char *wert, const char *grund)
{
    if (l->anzahl < RM_MAX_FEHLT) {
        RmFehlt *f = &l->eintrag[l->anzahl++];
        snprintf(f->wert, sizeof f->wert, "%s", wert);
        snprintf(f->grund, sizeof f->grund, "%s", grund);
    }
}

RmZahl rm_anteil(RmZaehler vorher, RmZaehler jetzt)
{
    if (!vorher.da || !jetzt.da || jetzt.ganz <= vorher.ganz || jetzt.arbeit < vorher.arbeit) {
        return RM_KEINE_ZAHL;
    }
    {
        double p = 100.0 * (double)(jetzt.arbeit - vorher.arbeit) / (double)(jetzt.ganz - vorher.ganz);
        return RM_ZAHL(p > 100.0 ? 100.0 : p);
    }
}

void rm_prozess_dazu(RmMessung *m, const RmProzessStaende *alt, RmProzessStaende *neu,
                     const RmProzess *p, uint64_t beginn, RmMenge cpu_us, uint64_t zeit_us)
{
    RmProzess *z;
    unsigned i;
    if (m->prozesse >= RM_MAX_PROZESSE) {
        return;
    }
    z = &m->prozess[m->prozesse++];
    *z = *p;
    z->cpu = RM_KEINE_ZAHL;
    if (!cpu_us.da) {
        return;
    }
    for (i = 0; i < alt->anzahl; ++i) {
        const RmProzessStand *v = &alt->p[i];
        if (v->pid == p->pid && v->beginn == beginn && zeit_us > v->zeit_us && cpu_us.wert >= v->cpu_us) {
            z->cpu = RM_ZAHL(100.0 * (double)(cpu_us.wert - v->cpu_us) / (double)(zeit_us - v->zeit_us));
        }
    }
    if (neu->anzahl < RM_MAX_PROZESSE) {
        neu->p[neu->anzahl++] = (RmProzessStand){p->pid, beginn, cpu_us.wert, zeit_us};
    }
}

bool rm_name_passt(const RmNamen *namen, const char *name, size_t laenge)
{
    unsigned i;
    for (i = 0; i < namen->anzahl; ++i) {
        const char *a = namen->name[i];
        size_t k = 0;
        while (k < laenge && a[k] != '\0' &&
               tolower((unsigned char)a[k]) == tolower((unsigned char)name[k])) {
            ++k;
        }
        if (name[k] == '\0' && (a[k] == '\0' || k == laenge)) {
            return true;
        }
    }
    return false;
}

void rm_json_text(FILE *d, const char *text)
{
    const unsigned char *z = (const unsigned char *)text;
    fputc('"', d);
    for (; *z != '\0'; ++z) {
        if (*z == '"' || *z == '\\') {
            fputc('\\', d);
            fputc(*z, d);
        } else if (*z < 0x20) {
            fprintf(d, "\\u%04x", (unsigned)*z);
        } else {
            fputc(*z, d);
        }
    }
    fputc('"', d);
}

void rm_json_zahl(FILE *d, RmZahl z)
{
    /* z.wert != z.wert: keine Zahl (NaN) */
    if (!z.da || z.wert != z.wert || z.wert > 1e15 || z.wert < -1e15) {
        fputs("null", d);
    } else {
        fprintf(d, "%.1f", z.wert);
    }
}

void rm_json_menge(FILE *d, RmMenge m)
{
    if (m.da) {
        fprintf(d, "%" PRIu64, m.wert);
    } else {
        fputs("null", d);
    }
}

void rm_json_messung(FILE *d, uint64_t t_us, const RmMessung *m)
{
    unsigned i;
    fprintf(d, "{\"art\":\"messung\",\"t_us\":%" PRIu64 ",\"cpu\":", t_us);
    rm_json_zahl(d, m->cpu);
    fputs(",\"kerne\":[", d);
    for (i = 0; i < m->kerne; ++i) {
        fputs(i == 0 ? "" : ",", d);
        rm_json_zahl(d, m->kern[i]);
    }
    fputs("],\"ram_belegt_bytes\":", d);
    rm_json_menge(d, m->ram_belegt);
    fputs(",\"ram_frei_bytes\":", d);
    rm_json_menge(d, m->ram_frei);
    fputs(",\"gpu\":[", d);
    for (i = 0; i < m->gpus; ++i) {
        fprintf(d, "%s{\"nr\":%u,\"last\":", i == 0 ? "" : ",", i);
        rm_json_zahl(d, m->gpu[i].last);
        fputs(",\"vram_bytes\":", d);
        rm_json_menge(d, m->gpu[i].vram_bytes);
        fputs(",\"temperatur_c\":", d);
        rm_json_zahl(d, m->gpu[i].temperatur_c);
        fputs(",\"leistung_w\":", d);
        rm_json_zahl(d, m->gpu[i].leistung_w);
        fputc('}', d);
    }
    fputs("],\"prozesse\":[", d);
    for (i = 0; i < m->prozesse; ++i) {
        const RmProzess *p = &m->prozess[i];
        fprintf(d, "%s{\"pid\":%" PRIu32 ",\"name\":", i == 0 ? "" : ",", p->pid);
        rm_json_text(d, p->name);
        fputs(",\"ram_bytes\":", d);
        rm_json_menge(d, p->ram_bytes);
        fputs(",\"cpu\":", d);
        rm_json_zahl(d, p->cpu);
        fputc('}', d);
    }
    fputs("]}\n", d);
}
