/*
 * sb_kern.c - AK2a-Sandbox-Kern, herausgeloest aus sandbox_poc.c V5 (siehe broker/PROVENANCE.md).
 *
 * Paket 2: Quoting nach CommandLineToArgvW (B-3) und Warten ueber den Job-Completion-Port (B-5).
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
/* PoC: ArgAn, Z. 204. Paket 2 (B-3): ersetzt durch die Regeln, nach denen CommandLineToArgvW und die
 * C-Laufzeit eine Befehlszeile zerlegen. Der PoC lehnte '"' ab und behandelte Tab und Backslash-Folgen
 * nicht; jetzt wird jedes Argument so kodiert, dass es unveraendert zurueckgelesen wird. */
static int ZeichenAn(wchar_t *z, size_t n, size_t *pos, wchar_t c)
{
    if (*pos + 1 >= n) {
        return 0;
    }
    z[(*pos)++] = c;
    z[*pos] = L'\0';
    return 1;
}

static int BackslashesAn(wchar_t *z, size_t n, size_t *pos, size_t anzahl)
{
    size_t i;
    for (i = 0; i < anzahl; ++i) {
        if (!ZeichenAn(z, n, pos, L'\\')) {
            return 0;
        }
    }
    return 1;
}

int sb_arg_an(wchar_t *zeile, size_t n, const wchar_t *arg)
{
    size_t pos, anfang, i;
    int ok = 1;
    if (zeile == NULL || arg == NULL || n == 0) {
        return 0;
    }
    pos = wcslen(zeile);
    if (pos >= n) {
        return 0;
    }
    anfang = pos;
    if (pos > 0) {
        ok = ZeichenAn(zeile, n, &pos, L' ');
    }
    if (ok && arg[0] != L'\0' && wcspbrk(arg, L" \t\n\v\"") == NULL) {
        for (i = 0; ok && arg[i] != L'\0'; ++i) {
            ok = ZeichenAn(zeile, n, &pos, arg[i]);
        }
    } else if (ok) {
        ok = ZeichenAn(zeile, n, &pos, L'"');
        for (i = 0; ok; ++i) {
            size_t bs = 0;
            while (arg[i] == L'\\') {
                ++bs;
                ++i;
            }
            if (arg[i] == L'\0') {
                ok = BackslashesAn(zeile, n, &pos, bs * 2);   /* vor dem schliessenden '"' */
                break;
            }
            if (arg[i] == L'"') {
                ok = BackslashesAn(zeile, n, &pos, bs * 2 + 1) && ZeichenAn(zeile, n, &pos, L'"');
            } else {
                ok = BackslashesAn(zeile, n, &pos, bs) && ZeichenAn(zeile, n, &pos, arg[i]);
            }
        }
        ok = ok && ZeichenAn(zeile, n, &pos, L'"');
    }
    if (!ok) {
        zeile[anfang] = L'\0';   /* nichts halb Angehaengtes zuruecklassen */
    }
    return ok;
}

int sb_programm_an(wchar_t *zeile, size_t n, const wchar_t *programm)
{
    size_t pos, anfang, i;
    int ok = 1, quoten;
    if (zeile == NULL || programm == NULL || programm[0] == L'\0' || n == 0 ||
        wcschr(programm, L'"') != NULL) {
        return 0;
    }
    pos = wcslen(zeile);
    if (pos != 0 || pos >= n) {
        return 0;                /* der Programmpfad steht immer am Anfang */
    }
    anfang = pos;
    quoten = (wcspbrk(programm, L" \t") != NULL);
    if (quoten) {
        ok = ZeichenAn(zeile, n, &pos, L'"');
    }
    for (i = 0; ok && programm[i] != L'\0'; ++i) {
        ok = ZeichenAn(zeile, n, &pos, programm[i]);
    }
    if (ok && quoten) {
        ok = ZeichenAn(zeile, n, &pos, L'"');
    }
    if (!ok) {
        zeile[anfang] = L'\0';
    }
    return ok;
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
    {
        /* E-6 / SB-6: harte CPU-Obergrenze, damit ein Lauf (auch mit Kernel-Last) den Rechner nicht
         * auslastet. Scheitert das Setzen, entsteht kein Job (fail closed). */
        JOBOBJECT_CPU_RATE_CONTROL_INFORMATION rate;
        memset(&rate, 0, sizeof rate);
        rate.ControlFlags = JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP;
        rate.CpuRate = SB_CPU_RATE;
        if (!SetInformationJobObject(job, JobObjectCpuRateControlInformation, &rate, sizeof rate)) {
            DWORD fehler = GetLastError();
            CloseHandle(job);
            SetLastError(fehler);
            return NULL;
        }
    }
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

int sb_umgebung_bauen_shell(const sb_kontext *k, wchar_t *block, size_t n, const wchar_t *pfade)
{
    wchar_t sysroot[MAX_PATH];
    int l;
    DWORD r = GetEnvironmentVariableW(L"SystemRoot", sysroot, MAX_PATH);
    if (r == 0 || r >= MAX_PATH || pfade == NULL || pfade[0] == L'\0' || k->lokal[0] == L'\0' ||
        k->actemp[0] == L'\0' || n < 2) {
        return 0;
    }
    /* %lc mit 0 waere kein verlaesslicher Trenner: Zeilenumbruch schreiben, dann ersetzen. In keinem Wert kann
     * er vorkommen (sb_pfad_gueltig lehnt Zeichen unter 0x20 ab, die uebrigen Pfade kommen von Windows). */
    l = swprintf(block, n, L"LOCALAPPDATA=%ls\nPATH=%ls;%ls\\System32;%ls\nSystemRoot=%ls\nTEMP=%ls\nTMP=%ls\n", k->lokal,
                 pfade, sysroot, sysroot, sysroot, k->actemp, k->actemp);
    if (l < 0 || (size_t)l + 1 > n) {
        return 0;
    }
    for (r = 0; r < (DWORD)l; ++r) {
        if (block[r] == L'\n') {
            block[r] = L'\0';
        }
    }
    return 1;   /* swprintf hat nach dem letzten Eintrag abgeschlossen: doppeltes Nullzeichen */
}

/* Gleiche Regel wie psb_umgebungswert_gueltig im Protokoll; hier unabhaengig davon (fail closed). Ohne '='
 * und ohne Nullzeichen kann ein Wert keinen weiteren Eintrag im Block erzeugen. */
static int CargoWertGueltig(const wchar_t *s)
{
    size_t i;
    if (s == NULL || s[0] == L'\0' || s[0] == L'/') {
        return 0;
    }
    for (i = 0; s[i] != L'\0'; ++i) {
        wchar_t c = s[i];
        if (i >= SB_CARGO_WERT_ZEICHEN ||
            !((c >= L'a' && c <= L'z') || (c >= L'A' && c <= L'Z') || (c >= L'0' && c <= L'9') || c == L'.' ||
              c == L'_' || c == L'+' || c == L'/' || c == L'-') ||
            (c == L'.' && i > 0 && s[i - 1] == L'.')) {
            return 0;
        }
    }
    return 1;
}

int sb_umgebung_bauen_rust(const sb_kontext *k, wchar_t *block, size_t n, const wchar_t *cargo_pkg_version,
                           const wchar_t *cargo_manifest_dir)
{
    int a, b;
    if (n == 0 || !CargoWertGueltig(cargo_pkg_version) || !CargoWertGueltig(cargo_manifest_dir)) {
        return 0;
    }
    /* sortiert: CARGO_M < CARGO_P < LOCALAPPDATA (erster Eintrag von Modus 0) */
    a = swprintf(block, n, L"CARGO_MANIFEST_DIR=%ls", cargo_manifest_dir);
    if (a < 0 || (size_t)a + 1 >= n) {
        return 0;
    }
    b = swprintf(block + a + 1, n - (size_t)a - 1, L"CARGO_PKG_VERSION=%ls", cargo_pkg_version);
    if (b < 0 || (size_t)a + (size_t)b + 2 >= n) {
        return 0;
    }
    return sb_umgebung_bauen(k, block + a + b + 2, n - (size_t)a - (size_t)b - 2, NULL, 0);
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

int sb_faehigkeit_gueltig(PSID sid)
{
    static const SID_IDENTIFIER_AUTHORITY app = SECURITY_APP_PACKAGE_AUTHORITY;
    return sid != NULL && IsValidSid(sid) &&
           memcmp(GetSidIdentifierAuthority(sid)->Value, app.Value, sizeof app.Value) == 0 &&
           *GetSidSubAuthorityCount(sid) == 10 && *GetSidSubAuthority(sid, 0) == 3 &&
           *GetSidSubAuthority(sid, 1) == 1024;
}

/* PoC: ImContainerStarten, Z. 602. Startet angehalten, weist dem Job zu, setzt fort.
 * Befehlszeile und Umgebungsblock liegen je Aufruf auf dem Heap (B-2). */
static int ImContainerStarten(const sb_kontext *k, const sb_auftrag *a, HANDLE job, HANDLE std_ein,
                              HANDLE std_aus, PROCESS_INFORMATION *pi, DWORD *fehler, const char **stelle)
{
    SECURITY_CAPABILITIES sc;
    SID_AND_ATTRIBUTES kennung;
    STARTUPINFOEXW si;
    SIZE_T groesse = 0;
    LPPROC_THREAD_ATTRIBUTE_LIST liste = NULL;
    HANDLE erben[2];
    /* S-1 (ADR-012): Kein Prozess im Container darf Kindprozesse erzeugen. Die Richtlinie wird als
     * Token-Eigenschaft an alle Nachfahren vererbt und gilt auch fuer Debugger-Starts. Gemessen in der
     * CI: Start eines Kindes scheitert mit 367 (ERROR_CHILD_PROCESS_BLOCKED), M0/M2K. */
    DWORD kind_richtlinie = PROCESS_CREATION_CHILD_PROCESS_RESTRICTED;
    wchar_t *zeile = NULL;
    wchar_t *umgebung = NULL;
    /* ADR-048: nur das Profil shell und das Testfeld lassen Kindprozesse zu */
    const int kinder = a->profil == SB_PROFIL_SHELL || a->kinder_erlaubt_nur_test;
    int i, ok = 0;

    *fehler = 0;
    *stelle = "Befehlszeile";
    zeile = (wchar_t *)calloc(SB_ZEILE_ZEICHEN, sizeof(wchar_t));
    umgebung = (wchar_t *)calloc(SB_UMGEBUNG_ZEICHEN, sizeof(wchar_t));
    if (zeile == NULL || umgebung == NULL) {
        *fehler = ERROR_NOT_ENOUGH_MEMORY;
        goto ende;
    }
    if (k->sid == NULL || !sb_programm_an(zeile, SB_ZEILE_ZEICHEN, a->programm)) {
        *fehler = ERROR_INVALID_PARAMETER;
        goto ende;
    }
    for (i = 0; i < SB_MAX_ARGUMENTE && a->argumente[i] != NULL; ++i) {
        if (!sb_arg_an(zeile, SB_ZEILE_ZEICHEN, a->argumente[i])) {
            *fehler = ERROR_INVALID_PARAMETER;
            goto ende;
        }
    }
    if (i == SB_MAX_ARGUMENTE) {
        *fehler = ERROR_INVALID_PARAMETER;   /* Liste nicht mit NULL beendet */
        goto ende;
    }
    *stelle = "Umgebungsblock (eigener Code, kein Windows-Aufruf)";
    if (a->profil == SB_PROFIL_SHELL) {
        i = a->umgebung == 0 && a->cargo_pkg_version == NULL && a->cargo_manifest_dir == NULL &&
            sb_umgebung_bauen_shell(k, umgebung, SB_UMGEBUNG_ZEICHEN, a->shell_pfade);
    } else if (a->cargo_pkg_version == NULL && a->cargo_manifest_dir == NULL) {
        i = sb_umgebung_bauen(k, umgebung, SB_UMGEBUNG_ZEICHEN, a->ordner, a->umgebung);
    } else {
        i = a->umgebung == 0 && sb_umgebung_bauen_rust(k, umgebung, SB_UMGEBUNG_ZEICHEN, a->cargo_pkg_version,
                                                       a->cargo_manifest_dir);
    }
    if (!i) {
        *fehler = ERROR_ENVVAR_NOT_FOUND;
        goto ende;
    }
    *stelle = "Attributliste";
    memset(&sc, 0, sizeof sc);
    sc.AppContainerSid = k->sid;
    sc.Capabilities = NULL;        /* keine Faehigkeiten: kein Netz, keine Bibliotheken */
    sc.CapabilityCount = 0;
    if (a->profil == SB_PROFIL_SHELL && a->faehigkeit != NULL) {
        kennung.Sid = a->faehigkeit;   /* nur die Kennung der Arbeitskopie */
        kennung.Attributes = SE_GROUP_ENABLED;
        sc.Capabilities = &kennung;
        sc.CapabilityCount = 1;
    }

    InitializeProcThreadAttributeList(NULL, 3, 0, &groesse);
    liste = (LPPROC_THREAD_ATTRIBUTE_LIST)HeapAlloc(GetProcessHeap(), 0, groesse);
    if (liste == NULL) {
        *fehler = ERROR_NOT_ENOUGH_MEMORY;
        goto ende;
    }
    if (!InitializeProcThreadAttributeList(liste, 3, 0, &groesse)) {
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
                                   (std_ein == std_aus) ? sizeof(HANDLE) : sizeof erben, NULL, NULL) ||
        (!kinder &&
         !UpdateProcThreadAttribute(liste, 0, PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, &kind_richtlinie,
                                    sizeof kind_richtlinie, NULL, NULL))) {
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
                           /* ohne Konsole: conhost waere ein Kind und der Start scheitert (0xC0000142, M0) */
                           (kinder ? CREATE_NO_WINDOW : DETACHED_PROCESS),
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

/* ------------------------------------------------------------------------------------------ */
/* SB-4, SB-5, SB-7: Belegung messen, Ordner leeren ohne Reparse Points zu folgen              */
/* ------------------------------------------------------------------------------------------ */
#define SB_LANG_ZEICHEN 32768u   /* \\?\-Pfade */
#define SB_BAUM_TIEFE   64
/* FileDispositionInfoEx (Windows 10 1809+); aeltere MinGW-Kopfdateien kennen den Namen nicht. */
#define SB_DISPOSITION_EX ((FILE_INFO_BY_HANDLE_CLASS)21)

static int PfadIn(const wchar_t *innen, const wchar_t *aussen)
{
    size_t la, li;
    if (innen == NULL || aussen == NULL) {
        return 0;
    }
    la = wcslen(aussen);
    li = wcslen(innen);
    if (la == 0 || li < la || _wcsnicmp(innen, aussen, la) != 0) {
        return 0;
    }
    return li == la || innen[la] == L'\\';
}

static void FehlerText(char *f, size_t fn, const char *was, const wchar_t *pfad, DWORD code)
{
    if (f != NULL && fn > 0) {
        snprintf(f, fn, "%s (Fehler %lu): %.120ls", was, (unsigned long)code, pfad);
    }
}

/* Haengt "\\name" an; 0 = zu lang. */
static int Anhaengen(wchar_t *pfad, size_t *len, const wchar_t *name)
{
    size_t n = wcslen(name);
    if (*len + 1 + n + 1 > SB_LANG_ZEICHEN) {
        return 0;
    }
    pfad[(*len)++] = L'\\';
    memcpy(pfad + *len, name, (n + 1) * sizeof(wchar_t));
    *len += n;
    return 1;
}

static int IstPunkt(const wchar_t *n)
{
    return wcscmp(n, L".") == 0 || wcscmp(n, L"..") == 0;
}

static int Belegung(wchar_t *pfad, size_t len, int tiefe, unsigned long long *summe)
{
    WIN32_FIND_DATAW d;
    HANDLE h;
    int ok = 1;
    if (tiefe > SB_BAUM_TIEFE || !Anhaengen(pfad, &len, L"*")) {
        return 0;
    }
    h = FindFirstFileExW(pfad, FindExInfoBasic, &d, FindExSearchNameMatch, NULL, FIND_FIRST_EX_LARGE_FETCH);
    len -= 2;
    pfad[len] = L'\0';
    if (h == INVALID_HANDLE_VALUE) {
        DWORD f = GetLastError();
        return f == ERROR_FILE_NOT_FOUND || f == ERROR_PATH_NOT_FOUND || f == ERROR_ACCESS_DENIED;
    }
    do {
        size_t l2 = len;
        if (IstPunkt(d.cFileName)) {
            continue;
        }
        if (d.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) {
            continue;   /* nicht folgen */
        }
        if (d.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) {
            if (!Anhaengen(pfad, &l2, d.cFileName) || !Belegung(pfad, l2, tiefe + 1, summe)) {
                ok = 0;
            }
            pfad[len] = L'\0';
        } else {
            *summe += ((unsigned long long)d.nFileSizeHigh << 32) | d.nFileSizeLow;
        }
    } while (ok && FindNextFileW(h, &d));
    FindClose(h);
    return ok;
}

static wchar_t *LangerPfad(const wchar_t *ordner, size_t *len)
{
    wchar_t *p;
    size_t n = wcslen(ordner);
    if (n + 5 > SB_LANG_ZEICHEN) {
        return NULL;
    }
    p = (wchar_t *)calloc(SB_LANG_ZEICHEN, sizeof(wchar_t));
    if (p == NULL) {
        return NULL;
    }
    if (wcsncmp(ordner, L"\\\\?\\", 4) == 0) {
        memcpy(p, ordner, (n + 1) * sizeof(wchar_t));
        *len = n;
    } else {
        memcpy(p, L"\\\\?\\", 4 * sizeof(wchar_t));
        memcpy(p + 4, ordner, (n + 1) * sizeof(wchar_t));
        *len = n + 4;
    }
    return p;
}

int sb_belegung(const wchar_t *ordner, unsigned long long *summe)
{
    size_t len = 0;
    wchar_t *p;
    int ok;
    *summe = 0;
    if (ordner == NULL || ordner[0] == L'\0') {
        return 1;
    }
    p = LangerPfad(ordner, &len);
    if (p == NULL) {
        return 0;
    }
    ok = Belegung(p, len, 0, summe);
    free(p);
    return ok;
}

/* Loescht genau diesen Eintrag (Datei, leerer Ordner oder Reparse Point selbst). */
static int EintragLoeschen(const wchar_t *pfad, char *f, size_t fn)
{
    FILE_DISPOSITION_INFO_EX dx;
    FILE_DISPOSITION_INFO d;
    FILE_BASIC_INFO b;
    HANDLE h;
    int versuch;
    for (versuch = 0; versuch < 20; ++versuch) {
        h = CreateFileW(pfad, DELETE | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES,
                        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING,
                        FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS, NULL);
        if (h == INVALID_HANDLE_VALUE) {
            DWORD e = GetLastError();
            if (e == ERROR_FILE_NOT_FOUND || e == ERROR_PATH_NOT_FOUND) {
                return 1;
            }
            if (e != ERROR_SHARING_VIOLATION && e != ERROR_ACCESS_DENIED) {
                FehlerText(f, fn, "Eintrag nicht oeffenbar", pfad, e);
                return 0;
            }
            Sleep(100);
            continue;
        }
        memset(&dx, 0, sizeof dx);
        dx.Flags = FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS |
                   FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE;
        if (SetFileInformationByHandle(h, SB_DISPOSITION_EX, &dx, sizeof dx)) {
            CloseHandle(h);
            return 1;
        }
        /* aeltere Dateisysteme: Schreibschutz entfernen, dann klassisch loeschen */
        memset(&b, 0, sizeof b);
        if (GetFileInformationByHandleEx(h, FileBasicInfo, &b, sizeof b) &&
            (b.FileAttributes & FILE_ATTRIBUTE_READONLY)) {
            b.FileAttributes &= ~(DWORD)FILE_ATTRIBUTE_READONLY;
            if (b.FileAttributes == 0) {
                b.FileAttributes = FILE_ATTRIBUTE_NORMAL;
            }
            SetFileInformationByHandle(h, FileBasicInfo, &b, sizeof b);
        }
        d.DeleteFile = TRUE;
        if (SetFileInformationByHandle(h, FileDispositionInfo, &d, sizeof d)) {
            CloseHandle(h);
            return 1;
        }
        {
            DWORD e = GetLastError();
            CloseHandle(h);
            if (e != ERROR_SHARING_VIOLATION && e != ERROR_ACCESS_DENIED && e != ERROR_DIR_NOT_EMPTY) {
                FehlerText(f, fn, "Eintrag nicht loeschbar", pfad, e);
                return 0;
            }
        }
        Sleep(100);
    }
    FehlerText(f, fn, "Eintrag nach 20 Versuchen nicht loeschbar", pfad, GetLastError());
    return 0;
}

/* Verschiebt einen zu tiefen Ordner direkt unter die Wurzel (die ersten wurzel_n Zeichen von pfad). Sonst koennte ein
 * Skript mit einem tiefen Baum einen Rest hinterlassen, der jeden weiteren Start sperrt. */
static int NachOben(const wchar_t *pfad, size_t wurzel_n, char *f, size_t fn)
{
    wchar_t *ziel = (wchar_t *)calloc(SB_LANG_ZEICHEN, sizeof(wchar_t));
    unsigned i;
    DWORD e = ERROR_NOT_ENOUGH_MEMORY;
    if (ziel != NULL && wurzel_n + 32 < SB_LANG_ZEICHEN) {
        memcpy(ziel, pfad, wurzel_n * sizeof(wchar_t));
        for (i = 0; i < 100000u; ++i) {
            swprintf(ziel + wurzel_n, 32, L"\\~psb-tief-%u", i);
            if (MoveFileExW(pfad, ziel, 0)) {
                free(ziel);
                return 1;
            }
            e = GetLastError();
            if (e != ERROR_ALREADY_EXISTS && e != ERROR_FILE_EXISTS) {
                break;
            }
        }
    }
    free(ziel);
    FehlerText(f, fn, "Ordner unter 64 Ebenen nicht verschiebbar", pfad, e);
    return 0;
}

/* *verschoben = 1: unter der Wurzel liegen neue Eintraege, ein weiterer Durchgang ist noetig. */
static int Leeren(wchar_t *pfad, size_t len, int tiefe, size_t wurzel_n, int *verschoben, const wchar_t *ausser, char *f,
                  size_t fn)
{
    WIN32_FIND_DATAW d;
    HANDLE h;
    int ok = 1;
    if (!Anhaengen(pfad, &len, L"*")) {
        FehlerText(f, fn, "Pfad zu lang", pfad, 0);
        return 0;
    }
    h = FindFirstFileExW(pfad, FindExInfoBasic, &d, FindExSearchNameMatch, NULL, FIND_FIRST_EX_LARGE_FETCH);
    len -= 2;
    pfad[len] = L'\0';
    if (h == INVALID_HANDLE_VALUE) {
        DWORD e = GetLastError();
        if (e == ERROR_FILE_NOT_FOUND || e == ERROR_PATH_NOT_FOUND) {
            return 1;
        }
        FehlerText(f, fn, "Ordner nicht lesbar", pfad, e);
        return 0;
    }
    do {
        size_t l2 = len;
        if (IstPunkt(d.cFileName) || (ausser != NULL && tiefe == 0 && _wcsicmp(d.cFileName, ausser) == 0)) {
            continue;
        }
        if (!Anhaengen(pfad, &l2, d.cFileName)) {
            FehlerText(f, fn, "Pfad zu lang", pfad, 0);
            ok = 0;
            break;
        }
        /* Ein Reparse Point (Junction, Symlink, Mount Point) wird nie betreten, nur selbst geloescht. */
        if ((d.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) && !(d.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT)) {
            if (tiefe >= SB_BAUM_TIEFE) {
                ok = NachOben(pfad, wurzel_n, f, fn);
                *verschoben = 1;
                pfad[len] = L'\0';
                continue;
            }
            if (!Leeren(pfad, l2, tiefe + 1, wurzel_n, verschoben, NULL, f, fn)) {
                ok = 0;
            }
        }
        if (ok && !EintragLoeschen(pfad, f, fn)) {
            ok = 0;
        }
        pfad[len] = L'\0';
    } while (ok && FindNextFileW(h, &d));
    FindClose(h);
    return ok;
}

int sb_baum_leeren(const wchar_t *ordner, const wchar_t *ausser, int selbst, char *fehler, size_t fehler_n)
{
    size_t len = 0;
    wchar_t *p;
    int ok, verschoben;
    DWORD attr;
    if (ordner == NULL || ordner[0] == L'\0') {
        return 1;
    }
    p = LangerPfad(ordner, &len);
    if (p == NULL) {
        FehlerText(fehler, fehler_n, "Pfad zu lang", ordner, 0);
        return 0;
    }
    attr = GetFileAttributesW(p);
    if (attr == INVALID_FILE_ATTRIBUTES) {
        DWORD e = GetLastError();
        free(p);
        if (e == ERROR_FILE_NOT_FOUND || e == ERROR_PATH_NOT_FOUND) {
            return 1;
        }
        FehlerText(fehler, fehler_n, "Ordner nicht pruefbar", ordner, e);
        return 0;
    }
    if (attr & FILE_ATTRIBUTE_REPARSE_POINT) {
        /* Der Ordner selbst ist ein Link: nie betreten, hoechstens den Link entfernen. */
        ok = selbst ? EintragLoeschen(p, fehler, fehler_n) : 0;
        if (!selbst) {
            FehlerText(fehler, fehler_n, "Ordner ist ein Reparse Point", ordner, 0);
        }
        free(p);
        return ok;
    }
    if ((attr & FILE_ATTRIBUTE_DIRECTORY) == 0) {
        ok = selbst ? EintragLoeschen(p, fehler, fehler_n) : 0;
        if (!selbst) {
            FehlerText(fehler, fehler_n, "kein Ordner", ordner, 0);
        }
        free(p);
        return ok;
    }
    do {
        verschoben = 0;
        ok = Leeren(p, len, 0, len, &verschoben, ausser, fehler, fehler_n);
    } while (ok && verschoben);
    if (ok && selbst) {
        ok = EintragLoeschen(p, fehler, fehler_n);
    }
    free(p);
    return ok;
}

/* ------------------------------------------------------------------------------------------ */
/* Paket 2: Lauf mit Job-Completion-Port (B-5)                                                */
/* ------------------------------------------------------------------------------------------ */
#define SB_PRUEF_TAKT_MS   250u      /* Gegenpruefung, weil Port-Meldungen nicht garantiert sind */
#define SB_ENDE_FRIST_MS   10000u    /* so lange nach TerminateJobObject auf das Ende warten (PoC: 10 s) */

#define SB_PLATTE_ORDNER 3   /* gezaehlte Ordner; leer = keiner. Den dritten gibt es nur im Profil shell */

struct sb_lauf {
    HANDLE job;
    HANDLE port;
    HANDLE prozess;
    HANDLE haupt_thread;
    HANDLE lese_thread;
    HANDLE lesen;
    DWORD pid;
    DWORD wandzeit_ms;
    DWORD cpu_ms;
    sb_warten warten;
    ULONGLONG start_ms;
    Leser leser;
    /* SB-5: gemessene Ordner (leer = keiner) und Grenze in Bytes, 0 = keine */
    wchar_t platte_ordner[SB_PLATTE_ORDNER][MAX_PATH];
    unsigned long long platte;
    ULONGLONG platte_naechste;
};

/* Eigene Schluessel am Port: der Job meldet mit (ULONG_PTR)lauf, ein Abbruch mit SCHLUESSEL_ABBRUCH. */
#define SCHLUESSEL_JOB(l)     ((ULONG_PTR)(l))
#define SCHLUESSEL_ABBRUCH(l) ((ULONG_PTR)&(l)->port)

static void LaufSchliessen(sb_lauf *l)
{
    if (l->haupt_thread != NULL) CloseHandle(l->haupt_thread);
    if (l->prozess != NULL) CloseHandle(l->prozess);
    if (l->lese_thread != NULL) CloseHandle(l->lese_thread);
    if (l->lesen != NULL) CloseHandle(l->lesen);
    if (l->job != NULL) CloseHandle(l->job);     /* KILL_ON_JOB_CLOSE: beendet alles, was noch laeuft */
    if (l->port != NULL) CloseHandle(l->port);
    free(l);
}

/* ADR-048: Skripte schreiben, wohin sie duerfen. Deshalb zaehlt der ganze Paketordner des Containers, nicht nur
 * <AC>\Temp, dazu die Arbeitskopie und der Laufordner. Auch was vorher darin lag, zaehlt mit: sonst koennte jeder
 * Lauf neben Temp einen Rest ablegen, den der naechste nicht mehr sieht. */
static int ShellPlatte(sb_lauf *l, const sb_kontext *k, const sb_auftrag *a)
{
    const wchar_t *weitere[2];
    size_t l_ac;
    int i, n = 1;
    memset(l->platte_ordner, 0, sizeof l->platte_ordner);
    if (k->acordner[0] == L'\0' || a->ordner == NULL) {
        return 0;
    }
    wcscpy(l->platte_ordner[0], k->acordner);
    l_ac = wcslen(k->acordner);
    if (l_ac > 6 && _wcsicmp(k->acordner + l_ac - 3, L"\\AC") == 0) {
        l->platte_ordner[0][l_ac - 3] = L'\0';   /* ...\Packages\<Name> */
    }
    weitere[0] = a->ordner;
    weitere[1] = a->platte_auch;
    for (i = 0; i < 2; ++i) {
        if (weitere[i] == NULL || PfadIn(weitere[i], l->platte_ordner[0])) {
            continue;
        }
        if (wcslen(weitere[i]) >= MAX_PATH) {
            return 0;
        }
        wcscpy(l->platte_ordner[n++], weitere[i]);
    }
    return 1;
}

int sb_lauf_starten(const sb_kontext *k, const sb_auftrag *a, sb_lauf **aus, sb_ergebnis *e)
{
    SECURITY_ATTRIBUTES sa;
    HANDLE schreiben = NULL, nul = NULL;
    PROCESS_INFORMATION pi;
    JOBOBJECT_ASSOCIATE_COMPLETION_PORT acp;
    sb_lauf *l;
    size_t ausgabe_grenze;

    memset(e, 0, sizeof *e);
    memset(&pi, 0, sizeof pi);
    *aus = NULL;
    if (a->warten != SB_WARTEN_HAUPTPROZESS && a->warten != SB_WARTEN_JOB) {
        e->startfehler = ERROR_INVALID_PARAMETER;
        e->startstelle = "Auftrag (Wartemodus)";
        return 0;
    }
    ausgabe_grenze = a->ausgabe_grenze != 0 ? a->ausgabe_grenze : SB_AUSGABE_GRENZE;
    if ((a->profil != SB_PROFIL_NACHWEIS && a->profil != SB_PROFIL_SHELL) ||
        ausgabe_grenze > (a->profil == SB_PROFIL_SHELL ? SB_AUSGABE_MAX_SHELL : SB_AUSGABE_GRENZE)) {
        e->startfehler = ERROR_INVALID_PARAMETER;
        e->startstelle = "Auftrag (Profil)";
        return 0;
    }
    if (a->faehigkeit != NULL && (a->profil != SB_PROFIL_SHELL || !sb_faehigkeit_gueltig(a->faehigkeit))) {
        e->startfehler = ERROR_INVALID_PARAMETER;
        e->startstelle = "Auftrag (Faehigkeit)";
        return 0;
    }
    l = (sb_lauf *)calloc(1, sizeof *l);
    e->ausgabe = (char *)calloc(1, ausgabe_grenze + 1);
    if (l == NULL || e->ausgabe == NULL) {
        free(l);
        e->startfehler = ERROR_NOT_ENOUGH_MEMORY;
        return 0;
    }
    l->wandzeit_ms = a->wandzeit_ms;
    l->cpu_ms = a->cpu_ms;
    l->warten = a->warten;
    /* SB-5: <AC>\Temp und der Arbeitsordner; liegt der Arbeitsordner in <AC>\Temp, zaehlt er dort mit. */
    l->platte = a->platte;
    if (a->platte > 0) {
        if (k->actemp[0] != L'\0' && wcslen(k->actemp) < MAX_PATH) {
            wcscpy(l->platte_ordner[0], k->actemp);
        }
        if (a->ordner != NULL && wcslen(a->ordner) < MAX_PATH && !PfadIn(a->ordner, k->actemp)) {
            wcscpy(l->platte_ordner[1], a->ordner);
        }
    }
    if (a->platte > 0 && a->profil == SB_PROFIL_SHELL && !ShellPlatte(l, k, a)) {
        free(l);
        e->startfehler = ERROR_INVALID_PARAMETER;
        e->startstelle = "Auftrag (Plattengrenze)";
        return 0;
    }
    sa.nLength = sizeof sa;
    sa.lpSecurityDescriptor = NULL;
    sa.bInheritHandle = TRUE;
    e->startstelle = "Pipe";
    if (!CreatePipe(&l->lesen, &schreiben, &sa, 0) || !SetHandleInformation(l->lesen, HANDLE_FLAG_INHERIT, 0) ||
        !EingabeNul(&nul)) {
        e->startfehler = GetLastError();
        goto fehler;
    }
    e->startstelle = "Job";
    l->job = sb_job_erzeugen(a);
    if (l->job == NULL) {
        e->startfehler = GetLastError();
        goto fehler;
    }
    /* Der Port muss VOR AssignProcessToJobObject am Job haengen, sonst fehlen fruehe Meldungen. */
    e->startstelle = "Completion-Port";
    l->port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1);
    if (l->port == NULL) {
        e->startfehler = GetLastError();
        goto fehler;
    }
    acp.CompletionKey = (PVOID)SCHLUESSEL_JOB(l);
    acp.CompletionPort = l->port;
    if (!SetInformationJobObject(l->job, JobObjectAssociateCompletionPortInformation, &acp, sizeof acp)) {
        e->startfehler = GetLastError();
        goto fehler;
    }
    e->startstelle = NULL;
    if (!ImContainerStarten(k, a, l->job, nul, schreiben, &pi, &e->startfehler, &e->startstelle)) {
        goto fehler;
    }
    l->start_ms = GetTickCount64();
    l->prozess = pi.hProcess;
    l->haupt_thread = pi.hThread;
    l->pid = pi.dwProcessId;
    e->gestartet = 1;
    CloseHandle(schreiben);
    CloseHandle(nul);

    l->leser.lesen = l->lesen;
    l->leser.puffer = e->ausgabe;
    l->leser.grenze = ausgabe_grenze;
    l->lese_thread = CreateThread(NULL, 0, LeserThread, &l->leser, 0, NULL);
    *aus = l;
    return 1;

fehler:
    if (schreiben != NULL) CloseHandle(schreiben);
    if (nul != NULL && nul != INVALID_HANDLE_VALUE) CloseHandle(nul);
    LaufSchliessen(l);
    return 0;
}

int sb_lauf_abbrechen(sb_lauf *lauf)
{
    if (lauf == NULL || lauf->port == NULL) {
        return 0;
    }
    return PostQueuedCompletionStatus(lauf->port, 0, SCHLUESSEL_ABBRUCH(lauf), NULL) ? 1 : 0;
}

static DWORD AktiveProzesse(HANDLE job, DWORD *fehler)
{
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION acc;
    memset(&acc, 0, sizeof acc);
    if (!QueryInformationJobObject(job, JobObjectBasicAccountingInformation, &acc, sizeof acc, NULL)) {
        *fehler = GetLastError();
        return 1;   /* im Zweifel: laeuft noch */
    }
    return acc.ActiveProcesses;
}

/* SB-5/SB-6: Grenzen, die Windows nicht selbst durchsetzt; je Takt geprueft. */
static void GrenzenPruefen(sb_lauf *l, sb_ergebnis *e, int *laeuft, ULONGLONG *frist)
{
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION acc;
    ULONGLONG jetzt = GetTickCount64();
    memset(&acc, 0, sizeof acc);
    if (l->cpu_ms > 0 &&
        QueryInformationJobObject(l->job, JobObjectBasicAccountingInformation, &acc, sizeof acc, NULL)) {
        unsigned long long summe =
            (unsigned long long)acc.TotalUserTime.QuadPart + (unsigned long long)acc.TotalKernelTime.QuadPart;
        if (summe >= (unsigned long long)l->cpu_ms * 10000ULL) {
            e->cpu_grenze_erreicht = 1;
            e->ende = SB_ENDE_CPUZEIT;
            TerminateJobObject(l->job, SB_EXIT_CPUZEIT);
            *laeuft = 0;
            *frist = jetzt + SB_ENDE_FRIST_MS;
            return;
        }
    }
    if (l->platte > 0 && jetzt >= l->platte_naechste) {
        unsigned long long summe = 0, teil = 0;
        int i, ok = 1;
        for (i = 0; ok && i < SB_PLATTE_ORDNER; ++i) {
            ok = sb_belegung(l->platte_ordner[i], &teil);
            summe += teil;
        }
        l->platte_naechste = jetzt + SB_PLATTE_TAKT_MS;
        if (summe > e->platte_max) {
            e->platte_max = summe;
        }
        if (!ok || summe > l->platte) {
            /* nicht messbar zaehlt wie ueberschritten (fail closed) */
            e->platte_grenze_erreicht = 1;
            e->ende = SB_ENDE_PLATTE;
            TerminateJobObject(l->job, SB_EXIT_PLATTE);
            *laeuft = 0;
            *frist = jetzt + SB_ENDE_FRIST_MS;
        }
    }
}

void sb_lauf_warten(sb_lauf *l, sb_ergebnis *e)
{
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION acc;
    ULONGLONG frist = l->start_ms + l->wandzeit_ms, jetzt;
    int laeuft = 1, haupt_beendet = 0;

    e->ende = SB_ENDE_UNBEKANNT;
    for (;;) {
        DWORD warte = SB_PRUEF_TAKT_MS, bytes = 0, fehler = 0;
        ULONG_PTR schluessel = 0;
        LPOVERLAPPED ov = NULL;
        BOOL ok;

        jetzt = GetTickCount64();
        if (laeuft && jetzt >= frist) {
            /* Wandzeit wie im PoC: Job beenden, dann bis zu 10 s auf das Ende warten. */
            e->wandzeit_ueberschritten = 1;
            e->ende = SB_ENDE_WANDZEIT;
            TerminateJobObject(l->job, SB_EXIT_WANDZEIT);
            laeuft = 0;
            frist = jetzt + SB_ENDE_FRIST_MS;
            continue;
        }
        if (!laeuft && jetzt >= frist) {
            break;   /* Ende-Frist abgelaufen; KILL_ON_JOB_CLOSE raeumt beim Schliessen auf */
        }
        if (frist - jetzt < warte) {
            warte = (DWORD)(frist - jetzt);
        }

        ok = GetQueuedCompletionStatus(l->port, &bytes, &schluessel, &ov, warte);
        if (!ok && ov == NULL) {
            fehler = GetLastError();
            if (fehler != WAIT_TIMEOUT) {
                e->wartefehler = fehler;
                if (laeuft) {
                    e->ende = SB_ENDE_FEHLER;
                    TerminateJobObject(l->job, SB_EXIT_FEHLER);
                    laeuft = 0;
                    frist = GetTickCount64() + SB_ENDE_FRIST_MS;
                } else {
                    break;
                }
            }
        } else if (schluessel == SCHLUESSEL_ABBRUCH(l)) {
            if (laeuft) {
                e->ende = SB_ENDE_ABBRUCH;
                TerminateJobObject(l->job, SB_EXIT_ABBRUCH);
                laeuft = 0;
                frist = GetTickCount64() + SB_ENDE_FRIST_MS;
            }
        } else if (schluessel == SCHLUESSEL_JOB(l)) {
            DWORD pid = (DWORD)(ULONG_PTR)ov;
            switch (bytes) {
            case JOB_OBJECT_MSG_END_OF_JOB_TIME:
                e->cpu_grenze_erreicht = 1;
                if (laeuft) {
                    e->ende = SB_ENDE_CPUZEIT;   /* Windows beendet den Job selbst */
                }
                break;
            case JOB_OBJECT_MSG_ACTIVE_PROCESS_LIMIT:
                e->prozess_grenze_erreicht = 1;
                break;
            case JOB_OBJECT_MSG_PROCESS_MEMORY_LIMIT:
            case JOB_OBJECT_MSG_JOB_MEMORY_LIMIT:
                e->speicher_grenze_erreicht = 1;
                break;
            case JOB_OBJECT_MSG_ABNORMAL_EXIT_PROCESS:
                ++e->abnormale_enden;
                if (pid == l->pid) {
                    haupt_beendet = 1;
                }
                break;
            case JOB_OBJECT_MSG_EXIT_PROCESS:
                if (pid == l->pid) {
                    haupt_beendet = 1;
                }
                break;
            default:
                break;   /* NEW_PROCESS, ACTIVE_PROCESS_ZERO: unten ueber die Abrechnung geprueft */
            }
        }

        if (laeuft) {
            GrenzenPruefen(l, e, &laeuft, &frist);
        }

        /* Gegenpruefung unabhaengig von den Meldungen */
        if (!haupt_beendet && WaitForSingleObject(l->prozess, 0) == WAIT_OBJECT_0) {
            haupt_beendet = 1;
        }
        fehler = 0;
        if (AktiveProzesse(l->job, &fehler) == 0) {
            e->alle_beendet = 1;
            if (laeuft) {
                laeuft = 0;
                if (e->ende == SB_ENDE_UNBEKANNT) {
                    e->ende = SB_ENDE_NORMAL;
                }
            }
            break;
        }
        if (fehler != 0 && e->wartefehler == 0) {
            e->wartefehler = fehler;
        }
        if (laeuft && haupt_beendet && l->warten == SB_WARTEN_HAUPTPROZESS) {
            /* PoC-Verhalten: Hauptprozess zu Ende, Restprozesse (z. B. T8-Kinder) beenden. */
            e->restprozesse_beendet = 1;
            if (e->ende == SB_ENDE_UNBEKANNT) {
                e->ende = SB_ENDE_NORMAL;
            }
            TerminateJobObject(l->job, SB_EXIT_AUFRAEUMEN);
            laeuft = 0;
            frist = GetTickCount64() + SB_ENDE_FRIST_MS;
        }
    }

    GetExitCodeProcess(l->prozess, &e->exitcode);
    memset(&acc, 0, sizeof acc);
    if (QueryInformationJobObject(l->job, JobObjectBasicAccountingInformation, &acc, sizeof acc, NULL)) {
        e->cpu_100ns = (unsigned long long)acc.TotalUserTime.QuadPart;
        e->kernel_100ns = (unsigned long long)acc.TotalKernelTime.QuadPart;
        e->prozesse_gesamt = acc.TotalProcesses;
        e->prozesse_am_ende_aktiv = acc.ActiveProcesses;
    }
    /* Fallback fuer eine verlorene END_OF_JOB_TIME-Meldung. Zaehlt wie JOB_TIME nur User-Zeit (SB-6). */
    if (l->cpu_ms > 0 && e->cpu_100ns >= (unsigned long long)l->cpu_ms * 10000ULL) {
        e->cpu_grenze_erreicht = 1;
        if (e->ende == SB_ENDE_NORMAL) {
            e->ende = SB_ENDE_CPUZEIT;
        }
    }
    if (e->ende == SB_ENDE_UNBEKANNT) {
        e->ende = SB_ENDE_FEHLER;   /* Ende nicht feststellbar */
    }
    TerminateJobObject(l->job, SB_EXIT_AUFRAEUMEN);   /* wie im PoC: nichts darf weiterlaufen */
    if (l->lese_thread != NULL) {
        if (WaitForSingleObject(l->lese_thread, 15000) == WAIT_TIMEOUT) {
            CancelSynchronousIo(l->lese_thread);
            WaitForSingleObject(l->lese_thread, 5000);
        }
    }
    e->ausgabe_laenge = l->leser.gespeichert;
    e->ausgabe_gesamt = l->leser.gesamt;
    e->ausgabe_gekuerzt = (l->leser.gesamt > l->leser.gespeichert);
}

void sb_lauf_frei(sb_lauf *lauf)
{
    if (lauf != NULL) {
        LaufSchliessen(lauf);
    }
}

/* PoC: Ausfuehren, Z. 710. Jetzt: starten, warten ueber den Completion-Port, freigeben. */
void sb_ausfuehren(const sb_kontext *k, const sb_auftrag *a, sb_ergebnis *e)
{
    sb_lauf *l = NULL;
    if (sb_lauf_starten(k, a, &l, e)) {
        sb_lauf_warten(l, e);
        sb_lauf_frei(l);
    }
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
