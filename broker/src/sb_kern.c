/*
 * sb_kern.c - AK2a-Sandbox-Kern, herausgeloest aus sandbox_poc.c V5 (siehe broker/PROVENANCE.md).
 *
 * Paket 1 (M1): gleiches Verhalten wie im PoC. Geaendert sind nur
 *   - der globale Zustand -> sb_kontext (B-1),
 *   - der statische Umgebungspuffer -> je Aufruf auf dem Heap (B-2),
 *   - die Protokollausgabe -> Rueckruf im Kontext statt stdout/Datei,
 *   - zusaetzlich gemeldet: TotalKernelTime (keine Durchsetzung, Grundlage fuer SB-6).
 * Die Fundstellen im Original stehen jeweils als "PoC: <Funktion>, Z. <Zeile>".
 */
#include "sb_kern.h"

#include <userenv.h>
#include <objbase.h>   /* CoTaskMemFree (GetAppContainerFolderPath) */
#include <sddl.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

/* ------------------------------------------------------------------------------------------ */
/* Protokoll                                                                                  */
/* ------------------------------------------------------------------------------------------ */
static void Log(const sb_kontext *k, const char *fmt, ...)
{
    char text[2048];
    va_list ap;
    if (k == NULL || k->log == NULL) {
        return;
    }
    va_start(ap, fmt);
    vsnprintf(text, sizeof text, fmt, ap);
    va_end(ap);
    k->log(k->log_ziel, text);
}

/* Breitzeichen -> ASCII fuer Protokolle (Nicht-ASCII wird '?'). PoC: A, Z. 153. */
static const char *A(const wchar_t *w, char *puffer, size_t groesse)
{
    size_t i = 0;
    if (groesse == 0) {
        return "";
    }
    for (; w != NULL && w[i] != L'\0' && i + 1 < groesse; ++i) {
        puffer[i] = (w[i] >= 0x20 && w[i] < 0x7F) ? (char)w[i] : '?';
    }
    puffer[i] = '\0';
    return puffer;
}

/* PoC: Pfad, Z. 184. */
static int Pfad(wchar_t *ziel, size_t n, const wchar_t *a, const wchar_t *b)
{
    int r = swprintf(ziel, n, L"%ls\\%ls", a, b);
    return (r > 0 && (size_t)r < n);
}

/* Kopiert eine Zeichenkette nur, wenn sie samt Nullzeichen passt und nicht leer ist. */
static int Kopie(wchar_t *ziel, size_t n, const wchar_t *quelle)
{
    size_t l;
    if (quelle == NULL) {
        return 0;
    }
    l = wcslen(quelle);
    if (l == 0 || l >= n) {
        return 0;
    }
    memcpy(ziel, quelle, (l + 1) * sizeof(wchar_t));
    return 1;
}

/* ------------------------------------------------------------------------------------------ */
/* Kontext                                                                                    */
/* ------------------------------------------------------------------------------------------ */
int sb_kontext_init(sb_kontext *k, const wchar_t *container_name, const wchar_t *toolchain,
                    sb_log_fn log, void *log_ziel)
{
    if (k == NULL) {
        return 0;
    }
    memset(k, 0, sizeof *k);
    k->log = log;
    k->log_ziel = log_ziel;
    if (!Kopie(k->container_name, SB_NAME_ZEICHEN + 1, container_name) ||
        !Kopie(k->toolchain, MAX_PATH, toolchain)) {
        k->container_name[0] = L'\0';
        k->toolchain[0] = L'\0';
        return 0;
    }
    return 1;
}

void sb_kontext_frei(sb_kontext *k)
{
    if (k != NULL && k->sid != NULL) {
        FreeSid(k->sid);
        k->sid = NULL;
    }
}

/* ------------------------------------------------------------------------------------------ */
/* AppContainer-SID und Profil (nur lesend)                                                   */
/* ------------------------------------------------------------------------------------------ */
/* PoC: SidAbleiten, Z. 262. Die erwartete SID ist kein fester Wert mehr, sondern ein Parameter. */
int sb_sid_ableiten(sb_kontext *k, const wchar_t *erwartete_sid)
{
    LPWSTR text = NULL;
    char a[256];
    HRESULT hr;
    int gleich;
    if (k == NULL || k->container_name[0] == L'\0') {
        return 0;
    }
    sb_kontext_frei(k);
    hr = DeriveAppContainerSidFromAppContainerName(k->container_name, &k->sid);
    if (FAILED(hr) || k->sid == NULL) {
        Log(k, "T0 DeriveAppContainerSidFromAppContainerName fehlgeschlagen (HRESULT 0x%08lX)",
            (unsigned long)hr);
        k->sid = NULL;
        return 0;
    }
    if (!ConvertSidToStringSidW(k->sid, &text)) {
        Log(k, "T0 ConvertSidToStringSidW fehlgeschlagen (%lu)", (unsigned long)GetLastError());
        return 0;
    }
    Log(k, "T0 SID laut Windows:   %s", A(text, a, sizeof a));
    if (erwartete_sid == NULL) {
        LocalFree(text);
        return 1;
    }
    Log(k, "T0 SID laut Vorgabe:   %s", A(erwartete_sid, a, sizeof a));
    gleich = (wcscmp(text, erwartete_sid) == 0);
    LocalFree(text);
    return gleich;
}

/* PoC: ProfilRegistriert, Z. 293. Der PoC fragte mit der festen erwarteten SID; hier wird die
 * abgeleitete SID verwendet (sb_sid_ableiten muss vorher erfolgreich gewesen sein). */
int sb_profil_registriert(sb_kontext *k, HRESULT *hr_aus)
{
    PWSTR ordner = NULL;
    LPWSTR sidtext = NULL;
    HRESULT hr;
    *hr_aus = E_INVALIDARG;
    if (k == NULL || k->sid == NULL) {
        return -1;
    }
    if (!ConvertSidToStringSidW(k->sid, &sidtext)) {
        *hr_aus = HRESULT_FROM_WIN32(GetLastError());
        return -1;
    }
    hr = GetAppContainerFolderPath(sidtext, &ordner);
    LocalFree(sidtext);
    *hr_aus = hr;
    if (SUCCEEDED(hr)) {
        char a[600];
        Log(k, "T0 Profilordner: %s", A(ordner, a, sizeof a));
        if (!Kopie(k->acordner, MAX_PATH, ordner)) {
            k->acordner[0] = L'\0';
        }
        CoTaskMemFree(ordner);
        return 1;
    }
    if (hr == HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND) || hr == HRESULT_FROM_WIN32(ERROR_PATH_NOT_FOUND) ||
        hr == HRESULT_FROM_WIN32(ERROR_NOT_FOUND)) {
        return 0;
    }
    return -1;
}

/* PoC: UmgebungsWerteErmitteln, Z. 334.
 * Windows bildet im Container LOCALAPPDATA = <uebergebenes LOCALAPPDATA>\Packages\<Name>\AC und
 * TEMP = TMP = <das>\Temp. Deshalb muss der Block die BASIS enthalten. */
int sb_umgebungswerte_ermitteln(sb_kontext *k)
{
    wchar_t endung[MAX_PATH], eigenes[MAX_PATH];
    char a1[600], a2[600];
    size_t lo, le;
    DWORD attr, r;
    k->lokal[0] = L'\0';
    k->actemp[0] = L'\0';
    if (k->acordner[0] == L'\0') {
        Log(k, "UMGEBUNG: Profilordner unbekannt (GetAppContainerFolderPath nicht erfolgreich)");
        return 0;
    }
    if (swprintf(endung, MAX_PATH, L"\\Packages\\%ls\\AC", k->container_name) < 0) {
        return 0;
    }
    lo = wcslen(k->acordner);
    le = wcslen(endung);
    if (lo <= le || _wcsicmp(k->acordner + lo - le, endung) != 0) {
        Log(k, "UMGEBUNG: Profilordner %s endet nicht auf %s - Basis fuer LOCALAPPDATA nicht ableitbar",
            A(k->acordner, a1, sizeof a1), A(endung, a2, sizeof a2));
        return 0;
    }
    memcpy(k->lokal, k->acordner, (lo - le) * sizeof(wchar_t));
    k->lokal[lo - le] = L'\0';
    if (!Pfad(k->actemp, MAX_PATH, k->acordner, L"Temp")) {
        k->lokal[0] = L'\0';
        return 0;
    }
    attr = GetFileAttributesW(k->actemp);
    if (attr == INVALID_FILE_ATTRIBUTES || (attr & FILE_ATTRIBUTE_DIRECTORY) == 0) {
        Log(k, "UMGEBUNG: TEMP-Ordner des Containers %s fehlt (Fehler %lu). Er entsteht mit dem Profil;",
            A(k->actemp, a1, sizeof a1), (unsigned long)GetLastError());
        Log(k, "          ohne ihn kann gcc keine Zwischendateien anlegen. Nichts wird angelegt - Profil pruefen.");
        k->lokal[0] = L'\0';
        k->actemp[0] = L'\0';
        return 0;
    }
    Log(k, "UMGEBUNG: LOCALAPPDATA im Block = %s", A(k->lokal, a1, sizeof a1));
    Log(k, "UMGEBUNG: TEMP/TMP erwartet     = %s (vorhanden)", A(k->actemp, a1, sizeof a1));
    r = GetEnvironmentVariableW(L"LOCALAPPDATA", eigenes, MAX_PATH);
    if (r > 0 && r < MAX_PATH && _wcsicmp(eigenes, k->lokal) != 0) {
        Log(k, "UMGEBUNG: Hinweis - LOCALAPPDATA des Aufrufers ist %s (abweichend; verwendet wird die Ableitung)",
            A(eigenes, a1, sizeof a1));
    }
    return 1;
}

/* ------------------------------------------------------------------------------------------ */
/* Befehlszeile, Umgebung, Job                                                                */
/* ------------------------------------------------------------------------------------------ */
/* PoC: ArgAn, Z. 204. Unveraendert; korrektes Quoting nach CommandLineToArgvW folgt in M3 (B-3). */
int sb_arg_an(wchar_t *zeile, size_t n, const wchar_t *arg)
{
    size_t len = wcslen(zeile);
    int r;
    if (wcschr(arg, L'"') != NULL) {
        return 0;
    }
    if (wcschr(arg, L' ') != NULL && arg[0] != L'\0' && arg[wcslen(arg) - 1] == L'\\') {
        return 0;   /* "...\" wuerde das schliessende Anfuehrungszeichen maskieren */
    }
    if (len >= n) {
        return 0;
    }
    r = swprintf(zeile + len, n - len, (wcschr(arg, L' ') != NULL) ? L"%ls\"%ls\"" : L"%ls%ls",
                 (len > 0) ? L" " : L"", arg);
    return (r > 0 && (size_t)r < n - len);
}

/* PoC: JobErzeugen, Z. 506. */
HANDLE sb_job_erzeugen(const sb_auftrag *a)
{
    HANDLE job = CreateJobObjectW(NULL, NULL);
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION ext;
    JOBOBJECT_BASIC_UI_RESTRICTIONS ui;
    if (job == NULL) {
        return NULL;
    }
    memset(&ext, 0, sizeof ext);
    ext.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE |
                                           JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION |
                                           JOB_OBJECT_LIMIT_ACTIVE_PROCESS |
                                           JOB_OBJECT_LIMIT_PROCESS_MEMORY |
                                           JOB_OBJECT_LIMIT_JOB_MEMORY;
    ext.BasicLimitInformation.ActiveProcessLimit = a->prozesse;
    ext.ProcessMemoryLimit = a->speicher_prozess;
    ext.JobMemoryLimit = a->speicher_job;
    if (a->cpu_ms > 0) {
        ext.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_TIME;
        ext.BasicLimitInformation.PerJobUserTimeLimit.QuadPart = (LONGLONG)a->cpu_ms * 10000LL;
    }
    if (!SetInformationJobObject(job, JobObjectExtendedLimitInformation, &ext, sizeof ext)) {
        DWORD f = GetLastError();
        CloseHandle(job);
        SetLastError(f);
        return NULL;
    }
    memset(&ui, 0, sizeof ui);
    ui.UIRestrictionsClass = JOB_OBJECT_UILIMIT_DESKTOP | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS |
                             JOB_OBJECT_UILIMIT_EXITWINDOWS | JOB_OBJECT_UILIMIT_GLOBALATOMS |
                             JOB_OBJECT_UILIMIT_HANDLES | JOB_OBJECT_UILIMIT_READCLIPBOARD |
                             JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS | JOB_OBJECT_UILIMIT_WRITECLIPBOARD;
    if (!SetInformationJobObject(job, JobObjectBasicUIRestrictions, &ui, sizeof ui)) {
        DWORD f = GetLastError();
        CloseHandle(job);
        SetLastError(f);
        return NULL;
    }
    return job;
}

/* PoC: UmgebungBauen, Z. 552.
 *   modus 0 (Standard): LOCALAPPDATA=<Basis>, PATH, SystemRoot, TEMP=TMP=<AC>\Temp
 *   modus 1 (nur Diagnose, Block wie V2): PATH, SystemRoot, TEMP=TMP=<ordner>\tmp
 *   modus 3 (nur Diagnose, Block wie V3): LOCALAPPDATA=<AC>, PATH, SystemRoot, TEMP=TMP=<ordner>\tmp */
int sb_umgebung_bauen(const sb_kontext *k, wchar_t *block, size_t n, const wchar_t *ordner, int modus)
{
    wchar_t sysroot[MAX_PATH];
    size_t pos = 0;
    const wchar_t *eintraege[5];
    wchar_t e_path[1024], e_root[MAX_PATH + 16], e_temp[MAX_PATH + 16], e_tmp[MAX_PATH + 16],
        e_lad[MAX_PATH + 16];
    int i, anzahl = 0;
    DWORD r;
    if (modus != 0 && modus != 1 && modus != 3) {
        return 0;
    }
    r = GetEnvironmentVariableW(L"SystemRoot", sysroot, MAX_PATH);
    if (r == 0 || r >= MAX_PATH) {
        return 0;
    }
    if (swprintf(e_path, 1024, L"PATH=%ls\\bin;%ls\\System32;%ls", k->toolchain, sysroot, sysroot) < 0 ||
        swprintf(e_root, MAX_PATH + 16, L"SystemRoot=%ls", sysroot) < 0) {
        return 0;
    }
    if (modus == 0) {
        if (k->lokal[0] == L'\0' || k->actemp[0] == L'\0' ||
            swprintf(e_lad, MAX_PATH + 16, L"LOCALAPPDATA=%ls", k->lokal) < 0 ||
            swprintf(e_temp, MAX_PATH + 16, L"TEMP=%ls", k->actemp) < 0 ||
            swprintf(e_tmp, MAX_PATH + 16, L"TMP=%ls", k->actemp) < 0) {
            return 0;
        }
    } else {
        if (ordner == NULL ||
            swprintf(e_temp, MAX_PATH + 16, L"TEMP=%ls\\tmp", ordner) < 0 ||
            swprintf(e_tmp, MAX_PATH + 16, L"TMP=%ls\\tmp", ordner) < 0) {
            return 0;
        }
        if (modus == 3 && (k->acordner[0] == L'\0' ||
                           swprintf(e_lad, MAX_PATH + 16, L"LOCALAPPDATA=%ls", k->acordner) < 0)) {
            return 0;
        }
    }
    if (modus == 0 || modus == 3) {
        eintraege[anzahl++] = e_lad;              /* sortiert: L < P < S < TE < TM */
    }
    eintraege[anzahl++] = e_path;
    eintraege[anzahl++] = e_root;
    eintraege[anzahl++] = e_temp;
    eintraege[anzahl++] = e_tmp;
    for (i = 0; i < anzahl; ++i) {
        size_t l = wcslen(eintraege[i]) + 1;
        if (pos + l + 1 > n) {
            return 0;
        }
        memcpy(block + pos, eintraege[i], l * sizeof(wchar_t));
        pos += l;
    }
    block[pos] = L'\0';
    return 1;
}

void sb_auftrag_grundwerte(sb_auftrag *a, const wchar_t *ordner)
{
    memset(a, 0, sizeof *a);
    a->ordner = ordner;
    a->wandzeit_ms = 120000;
    a->cpu_ms = 60000;
    a->prozesse = 8;
    a->speicher_prozess = 512 * SB_MB;
    a->speicher_job = 1024 * SB_MB;
}

/* ------------------------------------------------------------------------------------------ */
/* Ausfuehrung im AppContainer mit Job Object                                                 */
/* ------------------------------------------------------------------------------------------ */
typedef struct {
    HANDLE lesen;
    char *puffer;
    size_t grenze;
    size_t gespeichert;
    unsigned long long gesamt;
} Leser;

/* PoC: LeserThread, Z. 489. */
static DWORD WINAPI LeserThread(LPVOID p)
{
    Leser *l = (Leser *)p;
    char tmp[4096];
    DWORD n = 0;
    while (ReadFile(l->lesen, tmp, sizeof tmp, &n, NULL) && n > 0) {
        size_t frei = l->grenze - l->gespeichert;
        size_t k = (n < frei) ? n : frei;
        if (k > 0) {
            memcpy(l->puffer + l->gespeichert, tmp, k);
            l->gespeichert += k;
        }
        l->gesamt += n;
    }
    return 0;
}

/* PoC: ImContainerStarten, Z. 602. Startet angehalten, weist dem Job zu, setzt fort.
 * Der Umgebungsblock liegt jetzt je Aufruf auf dem Heap statt in einem statischen Puffer (B-2). */
static int ImContainerStarten(const sb_kontext *k, const sb_auftrag *a, HANDLE job, HANDLE std_ein,
                              HANDLE std_aus, PROCESS_INFORMATION *pi, DWORD *fehler, const char **stelle)
{
    SECURITY_CAPABILITIES sc;
    STARTUPINFOEXW si;
    SIZE_T groesse = 0;
    LPPROC_THREAD_ATTRIBUTE_LIST liste = NULL;
    HANDLE erben[2];
    wchar_t *zeile = NULL;
    wchar_t *umgebung = NULL;
    int i, ok = 0;

    *fehler = 0;
    *stelle = "Befehlszeile";
    zeile = (wchar_t *)calloc(SB_ZEILE_ZEICHEN, sizeof(wchar_t));
    umgebung = (wchar_t *)calloc(SB_UMGEBUNG_ZEICHEN, sizeof(wchar_t));
    if (zeile == NULL || umgebung == NULL) {
        *fehler = ERROR_NOT_ENOUGH_MEMORY;
        goto ende;
    }
    if (k->sid == NULL || !sb_arg_an(zeile, SB_ZEILE_ZEICHEN, a->programm)) {
        *fehler = ERROR_INVALID_PARAMETER;
        goto ende;
    }
    for (i = 0; i < SB_MAX_ARGUMENTE && a->argumente[i] != NULL; ++i) {
        if (!sb_arg_an(zeile, SB_ZEILE_ZEICHEN, a->argumente[i])) {
            *fehler = ERROR_INVALID_PARAMETER;
            goto ende;
        }
    }
    *stelle = "Umgebungsblock (eigener Code, kein Windows-Aufruf)";
    if (!sb_umgebung_bauen(k, umgebung, SB_UMGEBUNG_ZEICHEN, a->ordner, a->umgebung)) {
        *fehler = ERROR_ENVVAR_NOT_FOUND;
        goto ende;
    }
    *stelle = "Attributliste";
    memset(&sc, 0, sizeof sc);
    sc.AppContainerSid = k->sid;
    sc.Capabilities = NULL;        /* keine Faehigkeiten: kein Netz, keine Bibliotheken */
    sc.CapabilityCount = 0;

    InitializeProcThreadAttributeList(NULL, 2, 0, &groesse);
    liste = (LPPROC_THREAD_ATTRIBUTE_LIST)HeapAlloc(GetProcessHeap(), 0, groesse);
    if (liste == NULL) {
        *fehler = ERROR_NOT_ENOUGH_MEMORY;
        goto ende;
    }
    if (!InitializeProcThreadAttributeList(liste, 2, 0, &groesse)) {
        *fehler = GetLastError();
        HeapFree(GetProcessHeap(), 0, liste);
        liste = NULL;
        goto ende;
    }
    erben[0] = std_ein;
    erben[1] = std_aus;
    /* Nur genau diese Handles werden vererbt; doppelte Eintraege lehnt Windows ab */
    if (!UpdateProcThreadAttribute(liste, 0, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &sc, sizeof sc,
                                   NULL, NULL) ||
        !UpdateProcThreadAttribute(liste, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, erben,
                                   (std_ein == std_aus) ? sizeof(HANDLE) : sizeof erben, NULL, NULL)) {
        *fehler = GetLastError();
        goto ende;
    }
    memset(&si, 0, sizeof si);
    si.StartupInfo.cb = sizeof si;
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.StartupInfo.hStdInput = std_ein;
    si.StartupInfo.hStdOutput = std_aus;
    si.StartupInfo.hStdError = std_aus;
    si.lpAttributeList = liste;

    *stelle = "CreateProcessW";
    if (CreateProcessW(a->programm, zeile, NULL, NULL, TRUE,
                       EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT |
                           CREATE_NO_WINDOW,
                       umgebung, a->ordner, &si.StartupInfo, pi)) {
        *stelle = "AssignProcessToJobObject";
        if (AssignProcessToJobObject(job, pi->hProcess)) {
            *stelle = "ResumeThread";
            if (ResumeThread(pi->hThread) != (DWORD)-1) {
                ok = 1;
                *stelle = "";
            } else {
                *fehler = GetLastError();
            }
        } else {
            *fehler = GetLastError();
        }
        if (!ok) {
            TerminateProcess(pi->hProcess, SB_EXIT_AUFRAEUMEN);
            CloseHandle(pi->hThread);
            CloseHandle(pi->hProcess);
        }
    } else {
        *fehler = GetLastError();
    }
ende:
    if (liste != NULL) {
        DeleteProcThreadAttributeList(liste);
        HeapFree(GetProcessHeap(), 0, liste);
    }
    free(umgebung);
    free(zeile);
    return ok;
}

/* PoC: EingabeNul, Z. 699. */
static int EingabeNul(HANDLE *h)
{
    SECURITY_ATTRIBUTES sa;
    sa.nLength = sizeof sa;
    sa.lpSecurityDescriptor = NULL;
    sa.bInheritHandle = TRUE;
    *h = CreateFileW(L"NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, &sa, OPEN_EXISTING, 0, NULL);
    return (*h != INVALID_HANDLE_VALUE);
}

/* PoC: Ausfuehren, Z. 710. */
void sb_ausfuehren(const sb_kontext *k, const sb_auftrag *a, sb_ergebnis *e)
{
    SECURITY_ATTRIBUTES sa;
    HANDLE lesen = NULL, schreiben = NULL, nul = NULL, job = NULL, thread = NULL;
    PROCESS_INFORMATION pi;
    Leser leser;
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION acc;

    memset(e, 0, sizeof *e);
    memset(&leser, 0, sizeof leser);
    memset(&pi, 0, sizeof pi);
    e->ausgabe = (char *)calloc(1, SB_AUSGABE_GRENZE + 1);
    if (e->ausgabe == NULL) {
        e->startfehler = ERROR_NOT_ENOUGH_MEMORY;
        return;
    }
    sa.nLength = sizeof sa;
    sa.lpSecurityDescriptor = NULL;
    sa.bInheritHandle = TRUE;
    if (!CreatePipe(&lesen, &schreiben, &sa, 0) || !SetHandleInformation(lesen, HANDLE_FLAG_INHERIT, 0) ||
        !EingabeNul(&nul)) {
        e->startfehler = GetLastError();
        goto ende;
    }
    job = sb_job_erzeugen(a);
    if (job == NULL) {
        e->startfehler = GetLastError();
        goto ende;
    }
    if (!ImContainerStarten(k, a, job, nul, schreiben, &pi, &e->startfehler, &e->startstelle)) {
        goto ende;
    }
    e->gestartet = 1;
    CloseHandle(schreiben);
    schreiben = NULL;
    CloseHandle(nul);
    nul = NULL;

    leser.lesen = lesen;
    leser.puffer = e->ausgabe;
    leser.grenze = SB_AUSGABE_GRENZE;
    thread = CreateThread(NULL, 0, LeserThread, &leser, 0, NULL);

    if (WaitForSingleObject(pi.hProcess, a->wandzeit_ms) == WAIT_TIMEOUT) {
        e->wandzeit_ueberschritten = 1;
        TerminateJobObject(job, SB_EXIT_WANDZEIT);
        WaitForSingleObject(pi.hProcess, 10000);
    }
    GetExitCodeProcess(pi.hProcess, &e->exitcode);
    memset(&acc, 0, sizeof acc);
    if (QueryInformationJobObject(job, JobObjectBasicAccountingInformation, &acc, sizeof acc, NULL)) {
        e->cpu_100ns = (unsigned long long)acc.TotalUserTime.QuadPart;
        e->kernel_100ns = (unsigned long long)acc.TotalKernelTime.QuadPart;
        e->prozesse_gesamt = acc.TotalProcesses;
        e->prozesse_am_ende_aktiv = acc.ActiveProcesses;
    }
    TerminateJobObject(job, SB_EXIT_AUFRAEUMEN);   /* Restprozesse (z. B. T8-Kinder) beenden */
    if (thread != NULL) {
        if (WaitForSingleObject(thread, 15000) == WAIT_TIMEOUT) {
            CancelSynchronousIo(thread);
            WaitForSingleObject(thread, 5000);
        }
        CloseHandle(thread);
    }
    e->ausgabe_laenge = leser.gespeichert;
    e->ausgabe_gesamt = leser.gesamt;
    e->ausgabe_gekuerzt = (leser.gesamt > leser.gespeichert);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
ende:
    if (schreiben != NULL) CloseHandle(schreiben);
    if (lesen != NULL) CloseHandle(lesen);
    if (nul != NULL && nul != INVALID_HANDLE_VALUE) CloseHandle(nul);
    if (job != NULL) CloseHandle(job);
}

void sb_ergebnis_frei(sb_ergebnis *e)
{
    free(e->ausgabe);
    e->ausgabe = NULL;
}

/* PoC: IstErhoeht, Z. 219. */
int sb_ist_erhoeht(void)
{
    HANDLE token = NULL;
    TOKEN_ELEVATION el;
    DWORD n = 0;
    int erhoeht = 1;   /* im Zweifel: als erhoeht behandeln (sicherer Abbruch) */
    if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) {
        if (GetTokenInformation(token, TokenElevation, &el, sizeof el, &n)) {
            erhoeht = (el.TokenIsElevated != 0);
        }
        CloseHandle(token);
    }
    return erhoeht;
}
