/*
 * rm_windows.c - Messwerte ueber die Leistungszaehler (PDH, sprachunabhaengig) und die Windows-API.
 * Alles ohne Administratorrechte. Prozesse werden nur mit PROCESS_QUERY_LIMITED_INFORMATION
 * geoeffnet; verweigert Windows das, bleiben ihre Werte leer.
 */
#include "rm_windows.h"

#include <windows.h>

#include <fcntl.h>
#include <io.h>
#include <pdh.h>
#include <pdhmsg.h>
#include <psapi.h>
#include <stdlib.h>
#include <string.h>
#include <tlhelp32.h>
#include <wchar.h>

typedef struct {
    unsigned gruppe, nummer;
    double wert;
    bool gut;
} KernWert;

struct RmSystem {
    unsigned kerne;
    RmMenge ram;
    PDH_HQUERY abfrage;
    PDH_HCOUNTER zaehler;
    bool erste; /* der erste Abruf hat noch keinen Vorgaenger */
    RmProzessStaende prozesse;
    KernWert kern[RM_MAX_KERNE];
    PDH_FMT_COUNTERVALUE_ITEM_W *puffer;
    DWORD puffer_bytes;
};

static HANDLE g_ende = NULL;

static BOOL WINAPI ende(DWORD art)
{
    (void)art;
    SetEvent(g_ende);
    /* Beim Schliessen des Fensters bleibt Windows kurz stehen, solange diese Funktion laeuft */
    if (art == CTRL_CLOSE_EVENT || art == CTRL_LOGOFF_EVENT || art == CTRL_SHUTDOWN_EVENT) {
        Sleep(3000);
    }
    return TRUE;
}

void rm_signale_abfangen(void)
{
    if (g_ende == NULL) {
        g_ende = CreateEventW(NULL, TRUE, FALSE, NULL);
    }
    if (g_ende != NULL) {
        SetConsoleCtrlHandler(ende, TRUE);
    }
}

int64_t rm_utc_us(void)
{
    FILETIME f;
    ULARGE_INTEGER u;
    GetSystemTimePreciseAsFileTime(&f);
    u.LowPart = f.dwLowDateTime;
    u.HighPart = f.dwHighDateTime;
    /* 100 ns seit 1601 */
    return (int64_t)(u.QuadPart / 10u) - 11644473600000000LL;
}

uint64_t rm_monoton_us(void)
{
    LARGE_INTEGER z, takt;
    QueryPerformanceCounter(&z);
    QueryPerformanceFrequency(&takt);
    return (uint64_t)(z.QuadPart / takt.QuadPart) * 1000000u +
           (uint64_t)(z.QuadPart % takt.QuadPart) * 1000000u / (uint64_t)takt.QuadPart;
}

/* Hat die Gegenseite die Standardeingabe geschlossen? Eingaben werden gelesen und verworfen. */
static bool eingabe_zu(void)
{
    HANDLE h = GetStdHandle(STD_INPUT_HANDLE);
    DWORD da = 0, n = 0;
    char puffer[256];
    if (h == NULL || h == INVALID_HANDLE_VALUE) {
        return true;
    }
    if (GetFileType(h) != FILE_TYPE_PIPE) {
        return false;
    }
    while (PeekNamedPipe(h, NULL, 0, NULL, &da, NULL)) {
        if (da == 0) {
            return false;
        }
        if (!ReadFile(h, puffer, da < sizeof puffer ? da : (DWORD)sizeof puffer, &n, NULL) || n == 0) {
            return true;
        }
    }
    return true;
}

RmEnde rm_warten(uint64_t bis_us, bool eingabe)
{
    for (;;) {
        uint64_t jetzt = rm_monoton_us();
        DWORD ms;
        if (g_ende != NULL && WaitForSingleObject(g_ende, 0) == WAIT_OBJECT_0) {
            return RM_ENDE_SIGNAL;
        }
        if (eingabe && eingabe_zu()) {
            return RM_ENDE_EINGABE;
        }
        if (jetzt >= bis_us) {
            return RM_WEITER;
        }
        ms = bis_us - jetzt > 250000u ? 250u : (DWORD)((bis_us - jetzt + 999u) / 1000u);
        if (g_ende != NULL) {
            WaitForSingleObject(g_ende, ms);
        } else {
            Sleep(ms);
        }
    }
}

FILE *rm_datei_neu(const char *pfad)
{
    wchar_t *w;
    HANDLE h = INVALID_HANDLE_VALUE;
    int f, n = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, pfad, -1, NULL, 0);
    FILE *d = NULL;
    w = n > 0 ? malloc((size_t)n * sizeof *w) : NULL;
    if (w == NULL) {
        return NULL;
    }
    if (MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, pfad, -1, w, n) == n) {
        h = CreateFileW(w, GENERIC_WRITE, FILE_SHARE_READ, NULL, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, NULL);
    }
    free(w);
    if (h == INVALID_HANDLE_VALUE) {
        return NULL;
    }
    f = _open_osfhandle((intptr_t)h, _O_WRONLY | _O_BINARY);
    if (f < 0) {
        CloseHandle(h);
        return NULL;
    }
    d = _fdopen(f, "wb");
    if (d == NULL) {
        _close(f);
    }
    return d;
}

static uint64_t dauer_us(FILETIME f)
{
    ULARGE_INTEGER u;
    u.LowPart = f.dwLowDateTime;
    u.HighPart = f.dwHighDateTime;
    return u.QuadPart / 10u;
}

void rm_eigenverbrauch(RmMenge *cpu_us, RmMenge *ram_bytes)
{
    FILETIME a, b, kern, nutzer;
    PROCESS_MEMORY_COUNTERS p;
    *cpu_us = RM_KEINE_MENGE;
    *ram_bytes = RM_KEINE_MENGE;
    if (GetProcessTimes(GetCurrentProcess(), &a, &b, &kern, &nutzer)) {
        *cpu_us = RM_MENGE(dauer_us(kern) + dauer_us(nutzer));
    }
    if (GetProcessMemoryInfo(GetCurrentProcess(), &p, sizeof p)) {
        *ram_bytes = RM_MENGE(p.PeakWorkingSetSize);
    }
}

void *rm_bibliothek_oeffnen(const char *pfad)
{
    if (pfad == NULL) {
        /* Nur aus dem Systemordner, wohin der Treiber sie legt; nie aus dem aktuellen Ordner */
        return (void *)LoadLibraryExW(L"nvml.dll", NULL, LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
    return (void *)LoadLibraryA(pfad);
}

bool rm_bibliothek_funktion(void *b, const char *name, void *ziel, size_t groesse)
{
    FARPROC f = GetProcAddress((HMODULE)b, name);
    if (f == NULL || groesse != sizeof f) {
        return false;
    }
    memcpy(ziel, &f, sizeof f);
    return true;
}

void rm_bibliothek_schliessen(void *b)
{
    FreeLibrary((HMODULE)b);
}

const char *rm_system_name(void)
{
    return "windows";
}

RmSystem *rm_system_oeffnen(RmFehltListe *fehlt)
{
    RmSystem *s = calloc(1, sizeof *s);
    MEMORYSTATUSEX ram;
    DWORD kerne = GetActiveProcessorCount(ALL_PROCESSOR_GROUPS);
    if (s == NULL) {
        return NULL;
    }
    s->kerne = kerne > RM_MAX_KERNE ? RM_MAX_KERNE : (unsigned)kerne;
    s->erste = true;
    ram.dwLength = sizeof ram;
    if (GlobalMemoryStatusEx(&ram)) {
        s->ram = RM_MENGE(ram.ullTotalPhys);
    }
    if (PdhOpenQueryW(NULL, 0, &s->abfrage) != ERROR_SUCCESS) {
        s->abfrage = NULL;
    }
    if (s->abfrage == NULL ||
        PdhAddEnglishCounterW(s->abfrage, L"\\Processor Information(*)\\% Processor Time", 0, &s->zaehler) !=
            ERROR_SUCCESS) {
        rm_fehlt(fehlt, "CPU gesamt und je Kern", "die Leistungszaehler von Windows sind nicht verfuegbar");
        s->zaehler = NULL;
    }
    rm_fehlt(fehlt, "CPU, Temperatur und Leistung", "nur mit Zusatztreiber oder Administratorrechten");
    rm_fehlt(fehlt, "Grafikspeicher je Prozess", "NVML meldet ihn unter Windows nicht");
    return s;
}

void rm_system_schliessen(RmSystem *s)
{
    if (s->abfrage != NULL) {
        PdhCloseQuery(s->abfrage);
    }
    free(s->puffer);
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

bool rm_windows_kern(const wchar_t *name, unsigned *gruppe, unsigned *nummer)
{
    wchar_t *p = NULL, *q = NULL;
    unsigned long g = wcstoul(name, &p, 10), n;
    if (p == name || *p != L',') {
        return false;
    }
    n = wcstoul(p + 1, &q, 10);
    if (q == p + 1 || *q != L'\0') {
        return false;
    }
    *gruppe = (unsigned)g;
    *nummer = (unsigned)n;
    return true;
}

static int nach_nummer(const void *a, const void *b)
{
    const KernWert *x = a, *y = b;
    if (x->gruppe != y->gruppe) {
        return x->gruppe < y->gruppe ? -1 : 1;
    }
    return x->nummer < y->nummer ? -1 : x->nummer > y->nummer;
}

static void cpu(RmSystem *s, RmMessung *m)
{
    DWORD bytes, n = 0, i;
    unsigned kerne = 0;
    PDH_STATUS r;
    if (s->zaehler == NULL || PdhCollectQueryData(s->abfrage) != ERROR_SUCCESS) {
        return;
    }
    if (s->erste) {
        s->erste = false;
        return;
    }
    bytes = s->puffer_bytes;
    r = PdhGetFormattedCounterArrayW(s->zaehler, PDH_FMT_DOUBLE, &bytes, &n, s->puffer);
    if ((DWORD)r == PDH_MORE_DATA) {
        void *p = realloc(s->puffer, bytes);
        if (p == NULL) {
            return;
        }
        s->puffer = p;
        s->puffer_bytes = bytes;
        r = PdhGetFormattedCounterArrayW(s->zaehler, PDH_FMT_DOUBLE, &bytes, &n, s->puffer);
    }
    if (r != ERROR_SUCCESS) {
        return;
    }
    for (i = 0; i < n; ++i) {
        const PDH_FMT_COUNTERVALUE_ITEM_W *z = &s->puffer[i];
        bool gut = z->FmtValue.CStatus == PDH_CSTATUS_VALID_DATA ||
                   z->FmtValue.CStatus == PDH_CSTATUS_NEW_DATA;
        double w = z->FmtValue.doubleValue;
        unsigned gruppe = 0, nummer = 0;
        w = w < 0.0 ? 0.0 : w > 100.0 ? 100.0 : w;
        if (wcscmp(z->szName, L"_Total") == 0) {
            m->cpu = gut ? RM_ZAHL(w) : RM_KEINE_ZAHL;
        } else if (rm_windows_kern(z->szName, &gruppe, &nummer) && kerne < RM_MAX_KERNE) {
            s->kern[kerne++] = (KernWert){gruppe, nummer, w, gut};
        }
    }
    qsort(s->kern, kerne, sizeof s->kern[0], nach_nummer);
    for (i = 0; i < kerne && i < s->kerne; ++i) {
        m->kern[i] = s->kern[i].gut ? RM_ZAHL(s->kern[i].wert) : RM_KEINE_ZAHL;
    }
}

static void prozesse(RmSystem *s, const RmNamen *namen, RmMessung *m)
{
    static RmProzessStaende neu;
    HANDLE liste = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    PROCESSENTRY32W e;
    BOOL weiter;
    neu.anzahl = 0;
    e.dwSize = sizeof e;
    if (liste == INVALID_HANDLE_VALUE) {
        return;
    }
    for (weiter = Process32FirstW(liste, &e); weiter; weiter = Process32NextW(liste, &e)) {
        RmProzess p = {0, "", {false, 0}, {false, 0.0}};
        FILETIME a, b, kern, nutzer;
        PROCESS_MEMORY_COUNTERS speicher;
        RmMenge zeit = RM_KEINE_MENGE;
        uint64_t beginn = 0, jetzt;
        HANDLE h;
        size_t l;
        if (WideCharToMultiByte(CP_UTF8, 0, e.szExeFile, -1, p.name, (int)sizeof p.name, NULL, NULL) <= 0) {
            continue;
        }
        l = strlen(p.name);
        if (l > 4 && _stricmp(p.name + l - 4, ".exe") == 0) {
            p.name[l - 4] = '\0';
        }
        if (!rm_name_passt(namen, p.name, sizeof p.name)) {
            continue;
        }
        p.pid = e.th32ProcessID;
        jetzt = rm_monoton_us();
        h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, e.th32ProcessID);
        if (h != NULL) {
            if (GetProcessMemoryInfo(h, &speicher, sizeof speicher)) {
                p.ram_bytes = RM_MENGE(speicher.WorkingSetSize);
            }
            if (GetProcessTimes(h, &a, &b, &kern, &nutzer)) {
                beginn = dauer_us(a);
                zeit = RM_MENGE(dauer_us(kern) + dauer_us(nutzer));
            }
            CloseHandle(h);
        }
        rm_prozess_dazu(m, &s->prozesse, &neu, &p, beginn, zeit, jetzt);
    }
    CloseHandle(liste);
    s->prozesse = neu;
}

void rm_system_messen(RmSystem *s, const RmNamen *namen, RmMessung *m)
{
    MEMORYSTATUSEX ram;
    m->kerne = s->kerne;
    cpu(s, m);
    ram.dwLength = sizeof ram;
    if (GlobalMemoryStatusEx(&ram) && ram.ullAvailPhys <= ram.ullTotalPhys) {
        m->ram_frei = RM_MENGE(ram.ullAvailPhys);
        m->ram_belegt = RM_MENGE(ram.ullTotalPhys - ram.ullAvailPhys);
    }
    prozesse(s, namen, m);
}
