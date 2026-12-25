/* rm_macos.c - Messwerte ueber die Mach- und libproc-Schnittstellen (macOS). */
#include "rm.h"

#include <libproc.h>
#include <mach/mach.h>
#include <mach/mach_host.h>
#include <mach/mach_time.h>
#include <mach/processor_info.h>
#include <stdlib.h>
#include <string.h>
#include <sys/sysctl.h>

#define MAX_PIDS 16384

struct RmSystem {
    unsigned kerne;
    RmMenge ram;
    mach_timebase_info_data_t takt;
    RmZaehler gesamt;
    RmZaehler kern[RM_MAX_KERNE];
    RmProzessStaende prozesse;
    pid_t pids[MAX_PIDS];
};

/* Zaehler je Kern und zusammen; 0 bei Fehler. */
static unsigned zaehler(RmZaehler *gesamt, RmZaehler *kern, unsigned max)
{
    natural_t n = 0, i;
    processor_info_array_t info = NULL;
    mach_msg_type_number_t laenge = 0;
    mach_port_t host = mach_host_self();
    kern_return_t r = host_processor_info(host, PROCESSOR_CPU_LOAD_INFO, &n, &info, &laenge);
    mach_port_deallocate(mach_task_self(), host);
    *gesamt = (RmZaehler){false, 0, 0};
    if (r != KERN_SUCCESS) {
        return 0;
    }
    for (i = 0; i < n && i < max; ++i) {
        const integer_t *z = info + (size_t)i * CPU_STATE_MAX;
        uint64_t ruhe = (uint32_t)z[CPU_STATE_IDLE];
        uint64_t arbeit = (uint64_t)(uint32_t)z[CPU_STATE_USER] + (uint32_t)z[CPU_STATE_SYSTEM] +
                          (uint32_t)z[CPU_STATE_NICE];
        kern[i] = (RmZaehler){true, arbeit, arbeit + ruhe};
        gesamt->da = true;
        gesamt->arbeit += arbeit;
        gesamt->ganz += arbeit + ruhe;
    }
    vm_deallocate(mach_task_self(), (vm_address_t)info, (vm_size_t)laenge * sizeof *info);
    return n < max ? n : max;
}

const char *rm_system_name(void)
{
    return "macos";
}

RmSystem *rm_system_oeffnen(RmFehltListe *fehlt)
{
    RmSystem *s = calloc(1, sizeof *s);
    uint64_t ram = 0;
    size_t l = sizeof ram;
    if (s == NULL) {
        return NULL;
    }
    s->kerne = zaehler(&s->gesamt, s->kern, RM_MAX_KERNE);
    if (s->kerne == 0 || mach_timebase_info(&s->takt) != KERN_SUCCESS) {
        free(s);
        return NULL;
    }
    if (sysctlbyname("hw.memsize", &ram, &l, NULL, 0) == 0) {
        s->ram = RM_MENGE(ram);
    }
    rm_fehlt(fehlt, "CPU, Temperatur und Leistung", "nur mit erhoehten Rechten (powermetrics)");
    rm_fehlt(fehlt, "Grafikspeicher je Prozess", "wird nicht gemessen");
    return s;
}

void rm_system_schliessen(RmSystem *s)
{
    free(s);
}

unsigned rm_system_kerne(const RmSystem *s)
{
    return s->kerne;
}

RmMenge rm_system_ram(const RmSystem *s)
{
    return s->ram;
}

static void speicher(const RmSystem *s, RmMessung *m)
{
    vm_statistics64_data_t v;
    mach_msg_type_number_t n = HOST_VM_INFO64_COUNT;
    vm_size_t seite = 0;
    mach_port_t host = mach_host_self();
    if (host_page_size(host, &seite) == KERN_SUCCESS &&
        host_statistics64(host, HOST_VM_INFO64, (host_info64_t)&v, &n) == KERN_SUCCESS) {
        /* belegt wie in der Aktivitaetsanzeige: Programme, fest und komprimiert */
        uint64_t belegt = ((uint64_t)v.internal_page_count - v.purgeable_count + v.wire_count +
                           v.compressor_page_count) * seite;
        if (s->ram.da && belegt <= s->ram.wert) {
            m->ram_belegt = RM_MENGE(belegt);
            m->ram_frei = RM_MENGE(s->ram.wert - belegt);
        }
    }
    mach_port_deallocate(mach_task_self(), host);
}

static void prozesse(RmSystem *s, const RmNamen *namen, RmMessung *m)
{
    static RmProzessStaende neu;
    int n = proc_listallpids(s->pids, (int)sizeof s->pids), i;
    neu.anzahl = 0;
    for (i = 0; i < n && i < MAX_PIDS; ++i) {
        RmProzess p = {0, "", {false, 0}, {false, 0.0}};
        struct proc_taskinfo t;
        struct proc_bsdinfo b;
        uint64_t beginn = 0, zeit;
        RmMenge cpu = RM_KEINE_MENGE;
        if (proc_name(s->pids[i], p.name, sizeof p.name) <= 0 ||
            !rm_name_passt(namen, p.name, sizeof p.name)) {
            continue;
        }
        p.pid = (uint32_t)s->pids[i];
        if (proc_pidinfo(s->pids[i], PROC_PIDTBSDINFO, 0, &b, sizeof b) == (int)sizeof b) {
            beginn = b.pbi_start_tvsec * 1000000u + b.pbi_start_tvusec;
        }
        zeit = rm_monoton_us();
        /* fremde Benutzer: kein Zugriff, die Werte bleiben leer */
        if (proc_pidinfo(s->pids[i], PROC_PIDTASKINFO, 0, &t, sizeof t) == (int)sizeof t) {
            p.ram_bytes = RM_MENGE(t.pti_resident_size);
            cpu = RM_MENGE((t.pti_total_user + t.pti_total_system) / 1000u * s->takt.numer / s->takt.denom);
        }
        rm_prozess_dazu(m, &s->prozesse, &neu, &p, beginn, cpu, zeit);
    }
    s->prozesse = neu;
}

void rm_system_messen(RmSystem *s, const RmNamen *namen, RmMessung *m)
{
    static RmZaehler kern[RM_MAX_KERNE];
    RmZaehler gesamt;
    unsigned i, n = zaehler(&gesamt, kern, RM_MAX_KERNE);
    m->kerne = s->kerne;
    m->cpu = rm_anteil(s->gesamt, gesamt);
    s->gesamt = gesamt;
    for (i = 0; i < s->kerne; ++i) {
        RmZaehler jetzt = i < n ? kern[i] : (RmZaehler){false, 0, 0};
        m->kern[i] = rm_anteil(s->kern[i], jetzt);
        s->kern[i] = jetzt;
    }
    speicher(s, m);
    prozesse(s, namen, m);
}

RmMenge rm_eigene_ram_spitze(void)
{
    struct mach_task_basic_info i;
    mach_msg_type_number_t n = MACH_TASK_BASIC_INFO_COUNT;
    if (task_info(mach_task_self(), MACH_TASK_BASIC_INFO, (task_info_t)&i, &n) != KERN_SUCCESS) {
        return RM_KEINE_MENGE;
    }
    return RM_MENGE(i.resident_size_max);
}
