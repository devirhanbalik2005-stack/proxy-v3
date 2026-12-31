/*
 * sb_konfig.c - Konfiguration des Sandbox-Brokers laden und streng pruefen (AP 3, Paket 2, M2).
 * Format und Regeln: include/sb_konfig.h. Grundsatz: alles, was nicht ausdruecklich erlaubt ist,
 * wird abgelehnt; bei einer Ablehnung bleibt keine halbe Konfiguration zurueck.
 */
#include "sb_konfig.h"

#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

static void Meldung(char *fehler, size_t n, const char *fmt, ...)
{
    va_list ap;
    if (fehler == NULL || n == 0) {
        return;
    }
    va_start(ap, fmt);
    vsnprintf(fehler, n, fmt, ap);
    va_end(ap);
}

/* ------------------------------------------------------------------------------------------ */
/* Einzelregeln                                                                               */
/* ------------------------------------------------------------------------------------------ */
static int IstGeraetename(const wchar_t *seg, size_t len)
{
    static const wchar_t *const namen[] = {L"CON", L"PRN", L"AUX", L"NUL", L"CONIN$", L"CONOUT$"};
    size_t basis = 0, i;
    while (basis < len && seg[basis] != L'.') {
        ++basis;
    }
    for (i = 0; i < sizeof namen / sizeof namen[0]; ++i) {
        size_t l = wcslen(namen[i]);
        if (basis == l && _wcsnicmp(seg, namen[i], l) == 0) {
            return 1;
        }
    }
    /* COM0-9, LPT0-9 und die hochgestellten Ziffern 1-3 */
    if (basis == 4 && (_wcsnicmp(seg, L"COM", 3) == 0 || _wcsnicmp(seg, L"LPT", 3) == 0)) {
        wchar_t c = seg[3];
        if ((c >= L'0' && c <= L'9') || c == 0x00B9 || c == 0x00B2 || c == 0x00B3) {
            return 1;
        }
    }
    return 0;
}

int sb_pfad_gueltig(const wchar_t *pfad)
{
    size_t len, i, seg_anfang;
    if (pfad == NULL) {
        return 0;
    }
    len = wcslen(pfad);
    if (len < 4 || len > SB_PFAD_MAX) {          /* mindestens X:\a; Laufwerkswurzel allein nicht */
        return 0;
    }
    if (!((pfad[0] >= L'A' && pfad[0] <= L'Z') || (pfad[0] >= L'a' && pfad[0] <= L'z')) ||
        pfad[1] != L':' || pfad[2] != L'\\') {
        return 0;
    }
    seg_anfang = 3;
    for (i = 3; i <= len; ++i) {
        wchar_t c = pfad[i];
        if (c == L'\\' || c == L'\0') {
            size_t sl = i - seg_anfang;
            const wchar_t *seg = pfad + seg_anfang;
            if (sl == 0) {
                return 0;                        /* leeres Segment oder abschliessendes '\' */
            }
            if ((sl == 1 && seg[0] == L'.') || (sl == 2 && seg[0] == L'.' && seg[1] == L'.')) {
                return 0;
            }
            if (seg[sl - 1] == L'.' || seg[sl - 1] == L' ') {
                return 0;                        /* Windows wuerde es still entfernen */
            }
            if (IstGeraetename(seg, sl)) {
                return 0;
            }
            seg_anfang = i + 1;
            continue;
        }
        if (c < 0x20 || c == L'/' || c == L'<' || c == L'>' || c == L':' || c == L'"' || c == L'|' ||
            c == L'?' || c == L'*') {
            return 0;
        }
    }
    return 1;
}

int sb_containername_gueltig(const wchar_t *name)
{
    size_t len, i;
    if (name == NULL) {
        return 0;
    }
    len = wcslen(name);
    if (len == 0 || len > SB_NAME_ZEICHEN) {
        return 0;
    }
    for (i = 0; i < len; ++i) {
        wchar_t c = name[i];
        if (!((c >= L'a' && c <= L'z') || (c >= L'0' && c <= L'9') || c == L'.' || c == L'-')) {
            return 0;
        }
    }
    return !(name[0] == L'.' || name[0] == L'-' || name[len - 1] == L'.' || name[len - 1] == L'-');
}

int sb_appcontainer_sid_gueltig(const wchar_t *sid)
{
    static const wchar_t praefix[] = L"S-1-15-2-";
    const wchar_t *p;
    int gruppen = 0;
    if (sid == NULL || wcslen(sid) > SB_SID_ZEICHEN || wcsncmp(sid, praefix, 9) != 0) {
        return 0;
    }
    p = sid + 9;
    for (;;) {
        unsigned long long wert = 0;
        int ziffern = 0;
        while (*p >= L'0' && *p <= L'9') {
            wert = wert * 10ULL + (unsigned long long)(*p - L'0');
            if (++ziffern > 10) {
                return 0;
            }
            ++p;
        }
        if (ziffern == 0 || wert > 0xFFFFFFFFULL || (ziffern > 1 && p[-ziffern] == L'0')) {
            return 0;
        }
        ++gruppen;
        if (*p == L'\0') {
            break;
        }
        if (*p != L'-') {
            return 0;
        }
        ++p;
    }
    return gruppen == 7;
}

/* Nur Dezimalziffern, ohne Vorzeichen und ohne fuehrende Null, hoechstens 10 Stellen. */
static int Zahl(const wchar_t *w, unsigned long long min, unsigned long long max, unsigned long long *aus)
{
    unsigned long long wert = 0;
    size_t i, len = wcslen(w);
    if (len == 0 || len > 10 || (len > 1 && w[0] == L'0')) {
        return 0;
    }
    for (i = 0; i < len; ++i) {
        if (w[i] < L'0' || w[i] > L'9') {
            return 0;
        }
        wert = wert * 10ULL + (unsigned long long)(w[i] - L'0');
    }
    if (wert < min || wert > max) {
        return 0;
    }
    *aus = wert;
    return 1;
}

/* ------------------------------------------------------------------------------------------ */
/* Text lesen                                                                                 */
/* ------------------------------------------------------------------------------------------ */
enum {
    S_VERSION, S_NAME, S_SID, S_TOOLCHAIN, S_ARBEIT, S_ZUSTAND, S_WANDZEIT, S_CPU, S_PROZESSE, S_SPEICHER_P,
    S_SPEICHER_J, S_PLATTE,
    /* ADR-048: Profil shell, alle oder keiner */
    S_SH_KOPIE, S_SH_PFADE, S_SH_WANDZEIT, S_SH_CPU, S_SH_PROZESSE, S_SH_SPEICHER_P, S_SH_SPEICHER_J, S_SH_PLATTE,
    S_SH_AUSGABE, S_ANZAHL
};
#define S_PFLICHT S_SH_KOPIE   /* alle davor sind immer Pflicht */

static const wchar_t *const SCHLUESSEL[S_ANZAHL] = {
    L"version", L"container_name", L"erwartete_sid", L"toolchain", L"arbeit_basis", L"zustand_basis",
    L"wandzeit_ms", L"cpu_ms", L"prozesse", L"speicher_prozess_mb", L"speicher_job_mb", L"platte_mb",
    L"shell.kopie_basis", L"shell.pfade", L"shell.wandzeit_ms", L"shell.cpu_ms", L"shell.prozesse",
    L"shell.speicher_prozess_mb", L"shell.speicher_job_mb", L"shell.platte_mb", L"shell.ausgabe_kb"};

/* ------------------------------------------------------------------------------------------ */
/* Allowlist (PE-6)                                                                           */
/* ------------------------------------------------------------------------------------------ */
/* Programme, die selbst beliebige andere Programme oder Skripte ausfuehren. Diese Liste ist ein
 * Sicherheitsnetz gegen offensichtliche Fehler in der Allowlist, keine vollstaendige Aufzaehlung:
 * massgeblich bleibt, dass ein Mensch jeden Eintrag der Allowlist bewusst setzt. */
static const wchar_t *const VERBOTEN[] = {
    L"cmd.exe", L"command.com", L"powershell.exe", L"powershell_ise.exe", L"pwsh.exe", L"wscript.exe",
    L"cscript.exe", L"mshta.exe", L"rundll32.exe", L"regsvr32.exe", L"bash.exe", L"sh.exe", L"dash.exe",
    L"zsh.exe", L"fish.exe", L"wsl.exe", L"wslhost.exe", L"wslconfig.exe", L"conhost.exe", L"explorer.exe",
    L"msiexec.exe", L"forfiles.exe", L"wmic.exe", L"schtasks.exe", L"at.exe", L"certutil.exe",
    L"bitsadmin.exe", L"msbuild.exe", L"installutil.exe", L"regasm.exe", L"regsvcs.exe", L"hh.exe",
    L"cmstp.exe", L"mmc.exe", L"control.exe", L"pcalua.exe", L"scriptrunner.exe", L"runas.exe",
    L"python.exe", L"pythonw.exe", L"py.exe", L"pyw.exe", L"node.exe", L"perl.exe", L"ruby.exe", L"php.exe",
    L"java.exe", L"javaw.exe", L"tclsh.exe", L"wish.exe", L"lua.exe", L"busybox.exe", L"env.exe",
    L"xargs.exe", L"nohup.exe", L"timeout.exe", L"start.exe", L"winrs.exe", L"psexec.exe", L"make.exe",
    L"mingw32-make.exe", L"cmake.exe", L"ninja.exe", L"git.exe", L"ssh.exe", L"find.exe", L"awk.exe",
    L"gawk.exe", L"sed.exe"};

int sb_programm_verboten(const wchar_t *pfad)
{
    const wchar_t *name;
    size_t i;
    if (pfad == NULL) {
        return 1;
    }
    name = wcsrchr(pfad, L'\\');
    name = name != NULL ? name + 1 : pfad;
    for (i = 0; i < sizeof VERBOTEN / sizeof VERBOTEN[0]; ++i) {
        if (_wcsicmp(name, VERBOTEN[i]) == 0) {
            return 1;
        }
    }
    return 0;
}

int sb_pfad_in(const wchar_t *innen, const wchar_t *aussen)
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

int sb_konfig_programm(const sb_konfig *k, const wchar_t *name)
{
    int i;
    for (i = 0; k != NULL && name != NULL && i < k->programme_n; ++i) {
        if (wcscmp(k->programm_name[i], name) == 0) {
            return i;
        }
    }
    return -1;
}

static int ProgrammnameGueltig(const wchar_t *n)
{
    size_t l = wcslen(n), i;
    if (l == 0 || l > SB_PROGRAMMNAME_ZEICHEN) {
        return 0;
    }
    for (i = 0; i < l; ++i) {
        if (!((n[i] >= L'a' && n[i] <= L'z') || (n[i] >= L'0' && n[i] <= L'9') || n[i] == L'_' || n[i] == L'-')) {
            return 0;
        }
    }
    return 1;
}

static int Kopie(wchar_t *ziel, size_t n, const wchar_t *quelle);

static int ProgrammZeile(sb_konfig *k, const wchar_t *name, const wchar_t *wert, unsigned zeilennr, char *fehler,
                         size_t fn)
{
    size_t l;
    if (!ProgrammnameGueltig(name)) {
        Meldung(fehler, fn, "Zeile %u: Programmname nur [a-z0-9_-], 1..%d Zeichen", zeilennr,
                SB_PROGRAMMNAME_ZEICHEN);
        return 0;
    }
    if (sb_konfig_programm(k, name) >= 0) {
        Meldung(fehler, fn, "Zeile %u: Programm doppelt", zeilennr);
        return 0;
    }
    if (k->programme_n >= SB_MAX_PROGRAMME) {
        Meldung(fehler, fn, "Zeile %u: mehr als %d Programme", zeilennr, SB_MAX_PROGRAMME);
        return 0;
    }
    if (*wert == L'\0') {
        Meldung(fehler, fn, "Zeile %u: Wert fehlt", zeilennr);
        return 0;
    }
    l = wcslen(wert);
    if (!sb_pfad_gueltig(wert) || l < 5 || _wcsicmp(wert + l - 4, L".exe") != 0) {
        Meldung(fehler, fn, "Zeile %u: Programm muss ein absoluter Pfad auf eine .exe sein", zeilennr);
        return 0;
    }
    if (sb_programm_verboten(wert)) {
        Meldung(fehler, fn, "Zeile %u: Shells und Skript-Hosts sind nicht erlaubt", zeilennr);
        return 0;
    }
    if (!Kopie(k->programm_name[k->programme_n], SB_PROGRAMMNAME_ZEICHEN + 1, name) ||
        !Kopie(k->programm_pfad[k->programme_n], MAX_PATH, wert)) {
        Meldung(fehler, fn, "Zeile %u: Programm zu lang", zeilennr);
        return 0;
    }
    ++k->programme_n;
    return 1;
}

static int IstLeer(wchar_t c)
{
    return c == L' ' || c == L'\t';
}

static int Kopie(wchar_t *ziel, size_t n, const wchar_t *quelle)
{
    size_t l = wcslen(quelle);
    if (l == 0 || l >= n) {
        return 0;
    }
    memcpy(ziel, quelle, (l + 1) * sizeof(wchar_t));
    return 1;
}

/* Zerlegt shell.pfade und ruft fuer jeden Ordner die Pruefung auf. verboten: Ordner, mit denen sich keiner
 * ueberschneiden darf (NULL = nur die Form pruefen). */
static int ShellPfade(const wchar_t *wert, const wchar_t *const *verboten, int verboten_n)
{
    wchar_t p[MAX_PATH];
    int anzahl = 0, i;
    if (wcslen(wert) >= SB_SHELL_PFADE_ZEICHEN) {
        return 0;
    }
    for (;;) {
        size_t l = wcscspn(wert, L";");
        if (l == 0 || l >= MAX_PATH || ++anzahl > SB_SHELL_MAX_PFADE) {
            return 0;
        }
        wmemcpy(p, wert, l);
        p[l] = L'\0';
        if (!sb_pfad_gueltig(p)) {
            return 0;
        }
        for (i = 0; i < verboten_n; ++i) {
            if (sb_pfad_in(p, verboten[i]) || sb_pfad_in(verboten[i], p)) {
                return 0;
            }
        }
        if (wert[l] == L'\0') {
            return 1;
        }
        wert += l + 1;
    }
}

/* ADR-048: Schluessel shell.* */
static int ShellWert(sb_shell_konfig *sh, int s, const wchar_t *wert)
{
    unsigned long long zahl = 0;
    switch (s) {
    case S_SH_KOPIE:
        return sb_pfad_gueltig(wert) && Kopie(sh->kopie_basis, MAX_PATH, wert);
    case S_SH_PFADE:
        return ShellPfade(wert, NULL, 0) && Kopie(sh->pfade, SB_SHELL_PFADE_ZEICHEN, wert);
    case S_SH_WANDZEIT:
        sh->wandzeit_ms = Zahl(wert, 1000ULL, 3600000ULL, &zahl) ? (DWORD)zahl : 0;
        return sh->wandzeit_ms != 0;
    case S_SH_CPU:
        sh->cpu_ms = Zahl(wert, 1000ULL, 3600000ULL, &zahl) ? (DWORD)zahl : 0;
        return sh->cpu_ms != 0;
    case S_SH_PROZESSE:
        sh->prozesse = Zahl(wert, 2ULL, SB_SHELL_MAX_PROZESSE, &zahl) ? (DWORD)zahl : 0;
        return sh->prozesse != 0;
    case S_SH_SPEICHER_P:
        sh->speicher_prozess = Zahl(wert, 16ULL, 65536ULL, &zahl) ? (SIZE_T)zahl * SB_MB : 0;
        return sh->speicher_prozess != 0;
    case S_SH_SPEICHER_J:
        sh->speicher_job = Zahl(wert, 16ULL, 262144ULL, &zahl) ? (SIZE_T)zahl * SB_MB : 0;
        return sh->speicher_job != 0;
    case S_SH_PLATTE:
        sh->platte = Zahl(wert, 16ULL, 1048576ULL, &zahl) ? zahl * 1024ULL * 1024ULL : 0;
        return sh->platte != 0;
    default: /* S_SH_AUSGABE */
        sh->ausgabe = Zahl(wert, 16ULL, 1024ULL, &zahl) ? (size_t)zahl * 1024 : 0;
        return sh->ausgabe != 0;
    }
}

/* ADR-048: Abschnitt shell.* als Ganzes. gesehen: Schluessel ab S_PFLICHT. */
static int ShellPruefen(sb_konfig *k, const int *gesehen, char *fehler, size_t fn)
{
    const wchar_t *schreibbar[3];
    int i, anzahl = 0;
    for (i = S_PFLICHT; i < S_ANZAHL; ++i) {
        anzahl += gesehen[i];
    }
    if (anzahl == 0) {
        return 1;
    }
    for (i = S_PFLICHT; i < S_ANZAHL; ++i) {
        if (!gesehen[i]) {
            Meldung(fehler, fn, "Schluessel %ls fehlt (shell.* nur ganz oder gar nicht)", SCHLUESSEL[i]);
            return 0;
        }
    }
    if (k->shell.speicher_job < k->shell.speicher_prozess) {
        Meldung(fehler, fn, "shell.speicher_job_mb ist kleiner als shell.speicher_prozess_mb");
        return 0;
    }
    schreibbar[0] = k->arbeit_basis;
    schreibbar[1] = k->zustand_basis;
    schreibbar[2] = k->toolchain;
    for (i = 0; i < 3; ++i) {
        if (sb_pfad_in(k->shell.kopie_basis, schreibbar[i]) || sb_pfad_in(schreibbar[i], k->shell.kopie_basis)) {
            Meldung(fehler, fn, "shell.kopie_basis ueberschneidet sich mit arbeit_basis, zustand_basis oder toolchain");
            return 0;
        }
    }
    for (i = 0; i < k->programme_n; ++i) {
        if (sb_pfad_in(k->programm_pfad[i], k->shell.kopie_basis)) {
            Meldung(fehler, fn, "Programm %ls liegt in shell.kopie_basis", k->programm_name[i]);
            return 0;
        }
    }
    schreibbar[2] = k->shell.kopie_basis;
    if (!ShellPfade(k->shell.pfade, schreibbar, 3)) {
        Meldung(fehler, fn, "shell.pfade ueberschneidet sich mit arbeit_basis, zustand_basis oder shell.kopie_basis");
        return 0;
    }
    k->shell.vorhanden = 1;
    return 1;
}

static int Zeile(sb_konfig *k, int *gesehen, wchar_t *z, unsigned zeilennr, char *fehler, size_t fn)
{
    wchar_t *gleich, *schluessel, *wert, *ende;
    unsigned long long zahl = 0;
    int s;
    while (IstLeer(*z)) {
        ++z;
    }
    if (*z == L'\0' || *z == L'#') {
        return 1;
    }
    gleich = wcschr(z, L'=');
    if (gleich == NULL) {
        Meldung(fehler, fn, "Zeile %u: '=' fehlt", zeilennr);
        return 0;
    }
    *gleich = L'\0';
    schluessel = z;
    ende = gleich;
    while (ende > schluessel && IstLeer(ende[-1])) {
        *--ende = L'\0';
    }
    wert = gleich + 1;
    while (IstLeer(*wert)) {
        ++wert;
    }
    ende = wert + wcslen(wert);
    while (ende > wert && IstLeer(ende[-1])) {
        *--ende = L'\0';
    }
    if (wcsncmp(schluessel, L"programm.", 9) == 0) {
        return ProgrammZeile(k, schluessel + 9, wert, zeilennr, fehler, fn);
    }
    for (s = 0; s < S_ANZAHL; ++s) {
        if (wcscmp(schluessel, SCHLUESSEL[s]) == 0) {
            break;
        }
    }
    if (s == S_ANZAHL) {
        Meldung(fehler, fn, "Zeile %u: unbekannter Schluessel", zeilennr);
        return 0;
    }
    if (gesehen[s]) {
        Meldung(fehler, fn, "Zeile %u: Schluessel doppelt", zeilennr);
        return 0;
    }
    gesehen[s] = 1;
    if (*wert == L'\0') {
        Meldung(fehler, fn, "Zeile %u: Wert fehlt", zeilennr);
        return 0;
    }
    if (s >= S_PFLICHT) {
        if (!ShellWert(&k->shell, s, wert)) {
            Meldung(fehler, fn, "Zeile %u: %ls ungueltig oder ausserhalb des Bereichs", zeilennr, SCHLUESSEL[s]);
            return 0;
        }
        return 1;
    }
    switch (s) {
    case S_VERSION:
        if (!Zahl(wert, SB_KONFIG_VERSION, SB_KONFIG_VERSION, &zahl)) {
            Meldung(fehler, fn, "Zeile %u: version muss %d sein", zeilennr, SB_KONFIG_VERSION);
            return 0;
        }
        return 1;
    case S_NAME:
        if (!sb_containername_gueltig(wert) || !Kopie(k->container_name, SB_NAME_ZEICHEN + 1, wert)) {
            Meldung(fehler, fn, "Zeile %u: container_name ungueltig", zeilennr);
            return 0;
        }
        return 1;
    case S_SID:
        if (!sb_appcontainer_sid_gueltig(wert) || !Kopie(k->erwartete_sid, SB_SID_ZEICHEN + 1, wert)) {
            Meldung(fehler, fn, "Zeile %u: erwartete_sid ist keine AppContainer-SID", zeilennr);
            return 0;
        }
        return 1;
    case S_TOOLCHAIN:
    case S_ARBEIT:
    case S_ZUSTAND:
        if (!sb_pfad_gueltig(wert) ||
            !Kopie(s == S_TOOLCHAIN ? k->toolchain : (s == S_ARBEIT ? k->arbeit_basis : k->zustand_basis),
                   MAX_PATH, wert)) {
            Meldung(fehler, fn, "Zeile %u: %ls ist kein gueltiger absoluter Pfad", zeilennr,
                    SCHLUESSEL[s]);
            return 0;
        }
        return 1;
    case S_WANDZEIT:
    case S_CPU:
        if (!Zahl(wert, 1000ULL, 3600000ULL, &zahl)) {
            Meldung(fehler, fn, "Zeile %u: %ls ausserhalb 1000..3600000", zeilennr, SCHLUESSEL[s]);
            return 0;
        }
        if (s == S_WANDZEIT) {
            k->wandzeit_ms = (DWORD)zahl;
        } else {
            k->cpu_ms = (DWORD)zahl;
        }
        return 1;
    case S_PROZESSE:
        if (!Zahl(wert, 1ULL, 64ULL, &zahl)) {
            Meldung(fehler, fn, "Zeile %u: prozesse ausserhalb 1..64", zeilennr);
            return 0;
        }
        k->prozesse = (DWORD)zahl;
        return 1;
    case S_SPEICHER_P:
        if (!Zahl(wert, 16ULL, 65536ULL, &zahl)) {
            Meldung(fehler, fn, "Zeile %u: speicher_prozess_mb ausserhalb 16..65536", zeilennr);
            return 0;
        }
        k->speicher_prozess = (SIZE_T)zahl * SB_MB;
        return 1;
    case S_SPEICHER_J:
        if (!Zahl(wert, 16ULL, 262144ULL, &zahl)) {
            Meldung(fehler, fn, "Zeile %u: speicher_job_mb ausserhalb 16..262144", zeilennr);
            return 0;
        }
        k->speicher_job = (SIZE_T)zahl * SB_MB;
        return 1;
    default: /* S_PLATTE (SB-5) */
        if (!Zahl(wert, 16ULL, 1048576ULL, &zahl)) {
            Meldung(fehler, fn, "Zeile %u: platte_mb ausserhalb 16..1048576", zeilennr);
            return 0;
        }
        k->platte = (unsigned long long)zahl * 1024ULL * 1024ULL;
        return 1;
    }
}

int sb_konfig_aus_text(const char *text, size_t laenge, sb_konfig *k, char *fehler, size_t fehler_n)
{
    wchar_t *w = NULL, *z;
    int n, i, ok = 0;
    int gesehen[S_ANZAHL];
    unsigned zeilennr = 0;
    if (k == NULL) {
        return 0;
    }
    memset(k, 0, sizeof *k);
    memset(gesehen, 0, sizeof gesehen);
    Meldung(fehler, fehler_n, "unbekannter Fehler");
    if (text == NULL || laenge == 0 || laenge > SB_KONFIG_MAX_BYTES) {
        Meldung(fehler, fehler_n, "Konfiguration leer oder groesser als %u Bytes", (unsigned)SB_KONFIG_MAX_BYTES);
        return 0;
    }
    if (memchr(text, '\0', laenge) != NULL) {
        Meldung(fehler, fehler_n, "Konfiguration enthaelt ein Nullbyte");
        return 0;
    }
    if (laenge >= 3 && (unsigned char)text[0] == 0xEF && (unsigned char)text[1] == 0xBB &&
        (unsigned char)text[2] == 0xBF) {
        text += 3;   /* UTF-8-BOM */
        laenge -= 3;
        if (laenge == 0) {
            Meldung(fehler, fehler_n, "Konfiguration leer");
            return 0;
        }
    }
    n = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text, (int)laenge, NULL, 0);
    if (n <= 0) {
        Meldung(fehler, fehler_n, "Konfiguration ist kein gueltiges UTF-8");
        return 0;
    }
    w = (wchar_t *)calloc((size_t)n + 1, sizeof(wchar_t));
    if (w == NULL) {
        Meldung(fehler, fehler_n, "kein Speicher");
        return 0;
    }
    if (MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text, (int)laenge, w, n) != n) {
        Meldung(fehler, fehler_n, "Konfiguration ist kein gueltiges UTF-8");
        goto ende;
    }
    w[n] = L'\0';
    z = w;
    for (;;) {
        wchar_t *nl = wcschr(z, L'\n');
        size_t zl;
        ++zeilennr;
        if (nl != NULL) {
            *nl = L'\0';
        }
        zl = wcslen(z);
        if (zl > 0 && z[zl - 1] == L'\r') {
            z[--zl] = L'\0';
        }
        if (zl > SB_KONFIG_MAX_ZEILE) {
            Meldung(fehler, fehler_n, "Zeile %u: laenger als %d Zeichen", zeilennr, SB_KONFIG_MAX_ZEILE);
            goto ende;
        }
        if (wcschr(z, L'\r') != NULL) {
            Meldung(fehler, fehler_n, "Zeile %u: einzelnes CR", zeilennr);
            goto ende;
        }
        if (!Zeile(k, gesehen, z, zeilennr, fehler, fehler_n)) {
            goto ende;
        }
        if (nl == NULL) {
            break;
        }
        z = nl + 1;
    }
    for (i = 0; i < S_PFLICHT; ++i) {
        if (!gesehen[i]) {
            Meldung(fehler, fehler_n, "Schluessel %ls fehlt", SCHLUESSEL[i]);
            goto ende;
        }
    }
    if (k->speicher_job < k->speicher_prozess) {
        Meldung(fehler, fehler_n, "speicher_job_mb ist kleiner als speicher_prozess_mb");
        goto ende;
    }
    if (k->programme_n == 0) {
        Meldung(fehler, fehler_n, "kein Programm in der Allowlist (programm.<name> = ...)");
        goto ende;
    }
    if (sb_pfad_in(k->zustand_basis, k->arbeit_basis) || sb_pfad_in(k->arbeit_basis, k->zustand_basis)) {
        Meldung(fehler, fehler_n, "zustand_basis und arbeit_basis duerfen sich nicht enthalten");
        goto ende;
    }
    for (i = 0; i < k->programme_n; ++i) {
        if (sb_pfad_in(k->programm_pfad[i], k->arbeit_basis) || sb_pfad_in(k->programm_pfad[i], k->zustand_basis)) {
            Meldung(fehler, fehler_n, "Programm %ls liegt in arbeit_basis oder zustand_basis", k->programm_name[i]);
            goto ende;
        }
    }
    if (!ShellPruefen(k, gesehen, fehler, fehler_n)) {
        goto ende;
    }
    ok = 1;
    Meldung(fehler, fehler_n, "in Ordnung");
ende:
    free(w);
    if (!ok) {
        memset(k, 0, sizeof *k);
    }
    return ok;
}

int sb_konfig_aus_datei(const wchar_t *pfad, sb_konfig *k, char *fehler, size_t fehler_n)
{
    char *inhalt = NULL;
    size_t n = 0;
    int ok = sb_konfig_aus_datei_inhalt(pfad, k, fehler, fehler_n, &inhalt, &n);
    free(inhalt);
    return ok;
}

int sb_konfig_aus_datei_inhalt(const wchar_t *pfad, sb_konfig *k, char *fehler, size_t fehler_n, char **inhalt,
                               size_t *inhalt_n)
{
    HANDLE h;
    BY_HANDLE_FILE_INFORMATION info;
    FILE_ATTRIBUTE_TAG_INFO tag;
    LARGE_INTEGER groesse;
    char *puffer = NULL;
    DWORD gelesen = 0;
    int ok = 0;
    if (inhalt != NULL && inhalt_n != NULL) {
        *inhalt = NULL;
        *inhalt_n = 0;
    }
    if (k != NULL) {
        memset(k, 0, sizeof *k);
    }
    if (k == NULL || !sb_pfad_gueltig(pfad)) {
        Meldung(fehler, fehler_n, "Pfad der Konfiguration ungueltig");
        return 0;
    }
    /* FILE_FLAG_OPEN_REPARSE_POINT: einem Link wird nicht gefolgt, er wird unten erkannt. */
    h = CreateFileW(pfad, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING,
                    FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        Meldung(fehler, fehler_n, "Konfiguration nicht lesbar (Fehler %lu)", (unsigned long)GetLastError());
        return 0;
    }
    if (GetFileType(h) != FILE_TYPE_DISK || !GetFileInformationByHandle(h, &info) ||
        !GetFileInformationByHandleEx(h, FileAttributeTagInfo, &tag, sizeof tag)) {
        Meldung(fehler, fehler_n, "Konfiguration ist keine normale Datei");
        goto ende;
    }
    if ((info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0 ||
        (tag.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
        Meldung(fehler, fehler_n, "Konfiguration ist ein Ordner oder ein Reparse Point");
        goto ende;
    }
    if (info.nNumberOfLinks != 1) {
        Meldung(fehler, fehler_n, "Konfiguration hat %lu harte Links", (unsigned long)info.nNumberOfLinks);
        goto ende;
    }
    if (!GetFileSizeEx(h, &groesse) || groesse.QuadPart <= 0 ||
        (unsigned long long)groesse.QuadPart > SB_KONFIG_MAX_BYTES) {
        Meldung(fehler, fehler_n, "Konfiguration leer oder groesser als %u Bytes", (unsigned)SB_KONFIG_MAX_BYTES);
        goto ende;
    }
    puffer = (char *)malloc((size_t)groesse.QuadPart);
    if (puffer == NULL) {
        Meldung(fehler, fehler_n, "kein Speicher");
        goto ende;
    }
    if (!ReadFile(h, puffer, (DWORD)groesse.QuadPart, &gelesen, NULL) || gelesen != (DWORD)groesse.QuadPart) {
        Meldung(fehler, fehler_n, "Konfiguration nicht vollstaendig gelesen");
        goto ende;
    }
    ok = sb_konfig_aus_text(puffer, gelesen, k, fehler, fehler_n);
ende:
    CloseHandle(h);
    if (!ok) {
        memset(k, 0, sizeof *k);
        free(puffer);
        puffer = NULL;
        gelesen = 0;
    }
    if (inhalt != NULL && inhalt_n != NULL) {
        *inhalt = puffer;
        *inhalt_n = gelesen;
    } else {
        free(puffer);
    }
    return ok;
}

/* ------------------------------------------------------------------------------------------ */
/* Auftraege                                                                                  */
/* ------------------------------------------------------------------------------------------ */
void sb_konfig_auftrag(const sb_konfig *k, sb_auftrag *a, const wchar_t *ordner)
{
    memset(a, 0, sizeof *a);
    a->ordner = ordner;
    a->wandzeit_ms = k->wandzeit_ms;
    a->cpu_ms = k->cpu_ms;
    a->prozesse = k->prozesse;
    a->speicher_prozess = k->speicher_prozess;
    a->speicher_job = k->speicher_job;
    a->umgebung = 0;
    a->warten = SB_WARTEN_HAUPTPROZESS;
    a->platte = k->platte;
}

int sb_shell_programm(wchar_t *aus, size_t n)
{
    static const wchar_t datei[] = L"\\cmd.exe";
    UINT l;
    if (aus == NULL || n <= sizeof datei / sizeof datei[0]) {
        return 0;
    }
    l = GetSystemDirectoryW(aus, (UINT)n);
    if (l == 0 || l + sizeof datei / sizeof datei[0] > n) {
        aus[0] = L'\0';
        return 0;
    }
    wcscpy(aus + l, datei);
    return sb_pfad_gueltig(aus);
}

int sb_konfig_auftrag_shell(const sb_konfig *k, sb_auftrag *a, const wchar_t *programm, const wchar_t *ordner)
{
    memset(a, 0, sizeof *a);
    if (!k->shell.vorhanden) {
        return 0;
    }
    a->profil = SB_PROFIL_SHELL;
    a->programm = programm;
    a->ordner = ordner;
    a->wandzeit_ms = k->shell.wandzeit_ms;
    a->cpu_ms = k->shell.cpu_ms;
    a->prozesse = k->shell.prozesse;
    a->speicher_prozess = k->shell.speicher_prozess;
    a->speicher_job = k->shell.speicher_job;
    a->platte = k->shell.platte;
    a->ausgabe_grenze = k->shell.ausgabe;
    a->shell_pfade = k->shell.pfade;
    a->warten = SB_WARTEN_HAUPTPROZESS;
    return 1;
}

/* ADR-048: Was nur im Profil shell gilt. Danach laufen dieselben Pruefungen wie im Profil nachweis, mit den
 * Obergrenzen des Abschnitts shell.*. */
static int ShellAuftragPruefen(const sb_konfig *k, const sb_auftrag *a, char *fehler, size_t fn)
{
    wchar_t cmd[MAX_PATH];
    if (!k->shell.vorhanden) {
        Meldung(fehler, fn, "die Konfiguration hat kein Profil shell");
        return 0;
    }
    if (!sb_shell_programm(cmd, MAX_PATH) || a->programm == NULL || _wcsicmp(a->programm, cmd) != 0) {
        Meldung(fehler, fn, "im Profil shell startet nur cmd.exe aus dem Systemordner");
        return 0;
    }
    if (a->shell_pfade == NULL || wcscmp(a->shell_pfade, k->shell.pfade) != 0) {
        Meldung(fehler, fn, "Ordner fuer PATH weichen von shell.pfade ab");
        return 0;
    }
    if (a->ausgabe_grenze == 0 || a->ausgabe_grenze > k->shell.ausgabe) {
        Meldung(fehler, fn, "Ausgabegrenze ausserhalb der Obergrenze");
        return 0;
    }
    if (a->faehigkeit != NULL && !sb_faehigkeit_gueltig(a->faehigkeit)) {
        Meldung(fehler, fn, "Faehigkeit ist keine Kennung einer Arbeitskopie");
        return 0;
    }
    if (a->cargo_pkg_version != NULL || a->cargo_manifest_dir != NULL) {
        Meldung(fehler, fn, "Umgebungswerte gibt es nur in der Rust-Kette");
        return 0;
    }
    return 1;
}

int sb_auftrag_pruefen(const sb_konfig *k, const sb_auftrag *a, char *fehler, size_t fehler_n)
{
    sb_konfig grenzen;
    int i;
    if (k == NULL || a == NULL) {
        Meldung(fehler, fehler_n, "kein Auftrag");
        return 0;
    }
    if (a->profil == SB_PROFIL_SHELL) {
        if (!ShellAuftragPruefen(k, a, fehler, fehler_n)) {
            return 0;
        }
        memset(&grenzen, 0, sizeof grenzen);
        grenzen.wandzeit_ms = k->shell.wandzeit_ms;
        grenzen.cpu_ms = k->shell.cpu_ms;
        grenzen.prozesse = k->shell.prozesse;
        grenzen.speicher_prozess = k->shell.speicher_prozess;
        grenzen.speicher_job = k->shell.speicher_job;
        grenzen.platte = k->shell.platte;
        k = &grenzen;
    } else if (a->profil != SB_PROFIL_NACHWEIS) {
        Meldung(fehler, fehler_n, "unbekanntes Profil");
        return 0;
    } else if (a->ausgabe_grenze != 0 || a->shell_pfade != NULL || a->platte_auch != NULL || a->faehigkeit != NULL) {
        Meldung(fehler, fehler_n, "Felder des Profils shell im Profil nachweis");
        return 0;
    }
    if (!sb_pfad_gueltig(a->programm) || !sb_pfad_gueltig(a->ordner)) {
        Meldung(fehler, fehler_n, "Programm oder Arbeitsordner ist kein gueltiger absoluter Pfad");
        return 0;
    }
    for (i = 0; i < SB_MAX_ARGUMENTE && a->argumente[i] != NULL; ++i) {
    }
    if (i == SB_MAX_ARGUMENTE) {
        Meldung(fehler, fehler_n, "Argumentliste ist nicht mit NULL beendet");
        return 0;
    }
    if (a->platte == 0 || a->platte > k->platte) {
        Meldung(fehler, fehler_n, "Plattengrenze fehlt oder liegt ueber platte_mb (SB-5)");
        return 0;
    }
    if (a->kinder_erlaubt_nur_test != 0) {
        Meldung(fehler, fehler_n, "Kindprozesse sind im Broker immer gesperrt (ADR-012); das Testfeld gilt hier nie");
        return 0;
    }
    if (a->wandzeit_ms == 0 || a->wandzeit_ms > k->wandzeit_ms) {
        Meldung(fehler, fehler_n, "Wandzeit ausserhalb 1..%lu ms", (unsigned long)k->wandzeit_ms);
        return 0;
    }
    if (a->cpu_ms == 0 || a->cpu_ms > k->cpu_ms) {
        Meldung(fehler, fehler_n, "CPU-Zeit ausserhalb 1..%lu ms", (unsigned long)k->cpu_ms);
        return 0;
    }
    if (a->prozesse == 0 || a->prozesse > k->prozesse) {
        Meldung(fehler, fehler_n, "Prozesse ausserhalb 1..%lu", (unsigned long)k->prozesse);
        return 0;
    }
    if (a->speicher_prozess == 0 || a->speicher_prozess > k->speicher_prozess || a->speicher_job == 0 ||
        a->speicher_job > k->speicher_job || a->speicher_job < a->speicher_prozess) {
        Meldung(fehler, fehler_n, "Speichergrenzen ausserhalb der Obergrenzen");
        return 0;
    }
    if (a->umgebung != 0) {
        Meldung(fehler, fehler_n, "Umgebungsmodus %d ist nur fuer die Diagnose", a->umgebung);
        return 0;
    }
    if (a->warten != SB_WARTEN_HAUPTPROZESS && a->warten != SB_WARTEN_JOB) {
        Meldung(fehler, fehler_n, "unbekannter Wartemodus");
        return 0;
    }
    Meldung(fehler, fehler_n, "in Ordnung");
    return 1;
}
