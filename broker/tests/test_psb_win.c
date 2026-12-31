/*
 * test_psb_win.c - Unit-Tests fuer den Windows-Teil des Brokers (AP 3, Paket 3). Kein AppContainer-
 * Profil, keine ACL-Aenderung: Sicherheitsbeschreibungen werden nur im Speicher erzeugt (SDDL) oder
 * gelesen. Dateien entstehen nur in einem eigenen Unterordner von %TEMP% und werden am Ende entfernt.
 *
 *   W-01 SHA-256 (BCrypt) gegen FIPS-180-Beispiele
 *   W-02 DACL-Pruefung auf AppContainer-Eintraege (S-1-15-*), INHERIT_ONLY, NULL-DACL, Verweigerung
 *   W-03 Pipe-Namen
 *   W-04 Programm der Allowlist: offen gehalten -> nicht aenderbar, loeschbar, umbenennbar;
 *        Ordner statt Datei, fehlende Datei, Symlink und Ordner-Symlink im Pfad, 8.3-Name abgelehnt
 *   W-05 Journal: anlegen, anhaengen, nur am Ende schreibbar, zweiter Oeffner scheitert, harter Link
 *        abgelehnt, Inhalt nach erneutem Oeffnen gleich
 *   W-07 SB-4/SB-7: sb_baum_leeren folgt keinem Reparse Point (Junction, Ordner-Symlink, Datei-Symlink),
 *        harter Link und ADS bleiben am Ziel unberuehrt, schreibgeschuetzte Datei, tiefe Ordner,
 *        "ausser"-Eintrag bleibt; sb_belegung zaehlt Links nicht mit
 *   W-08 Kette (AP 4): Pruefung vor jedem Schritt (P-1, keine DLL/EXE), Kettenordner anlegen, Dateien anhaengen und lesen (SHA-256), Reste frueherer
 *        Ketten werden entfernt, fremde Eintraege fail closed; Junction, harter Link und Symlink im
 *        Kettenordner werden beim Lesen und Schreiben abgelehnt, das Ziel bleibt unberuehrt; der offene
 *        Ordner ist nicht umbenennbar; Aufraeumen bei offener Kette laesst nur sie stehen
 *   W-09 Rust-Kette (T-1b, ADR-046): vor jedem Schritt nur .rs und .rmeta im Ordner, dieselben Dateien
 *        sperren eine C-Kette und umgekehrt; der Start prueft Art, Programm und Umgebungswerte selbst
 *   W-10 Profil shell (ADR-048): Pruefung von kopie_basis und shell.pfade, Arbeitskopie fehlt oder ist ein Link,
 *        Start ohne Konfiguration, bei offener Kette, mit fremdem Programm oder unbekanntem Profil; ein
 *        gescheiterter Start laesst die Arbeitskopie stehen, haelt sie nicht fest und gibt den naechsten Start frei
 *   W-06 Elternpruefung: eigene PID ist nicht der Elternprozess; der echte Elternprozess besteht
 */
#include "psb_win.h"

#include <winioctl.h>

#include <sddl.h>
#include <tlhelp32.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

static int g_fehler = 0, g_geprueft = 0;

#define PRUEFE(bed)                                                                                      \
    do {                                                                                                 \
        ++g_geprueft;                                                                                    \
        if (!(bed)) {                                                                                    \
            ++g_fehler;                                                                                  \
            fprintf(stderr, "FEHLER %s:%d: %s\n", __FILE__, __LINE__, #bed);                             \
        }                                                                                                \
    } while (0)

static void TestSha(void)
{
    unsigned char h[32];
    char hex[65];
    PRUEFE(psb_win_sha256("abc", 3, h) == 1);
    psb_hex(h, 32, hex);
    PRUEFE(strcmp(hex, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad") == 0);
    PRUEFE(psb_win_sha256("", 0, h) == 1);
    psb_hex(h, 32, hex);
    PRUEFE(strcmp(hex, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855") == 0);
    PRUEFE(psb_win_sha256("Hallo", 5, h) == 1);
    psb_hex(h, 32, hex);
    PRUEFE(strcmp(hex, "753692ec36adb4c794c973945eb2a99c1649703ea6f76bf259abb4fb838e013e") == 0);
}

/* -1 = SDDL nicht umsetzbar, sonst Ergebnis der Pruefung */
static int Dacl(const wchar_t *sddl, ACCESS_MASK maske)
{
    PSECURITY_DESCRIPTOR sd = NULL;
    BOOL vorhanden = FALSE, standard = FALSE;
    PACL dacl = NULL;
    int r;
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, SDDL_REVISION_1, &sd, NULL)) {
        return -1;
    }
    if (!GetSecurityDescriptorDacl(sd, &vorhanden, &dacl, &standard)) {
        LocalFree(sd);
        return -1;
    }
    r = psb_win_dacl_ohne_appcontainer(dacl, vorhanden, maske);
    LocalFree(sd);
    return r;
}

static void TestDacl(void)
{
    /* AC = ALL APPLICATION PACKAGES (S-1-15-2-1) */
    PRUEFE(Dacl(L"D:(A;;FA;;;WD)(A;;FA;;;SY)", 0) == 1);
    PRUEFE(Dacl(L"D:(A;;FR;;;AC)", 0) == 0);
    PRUEFE(Dacl(L"D:(A;;FRFX;;;AC)", PSB_SCHREIBRECHTE) == 1);
    PRUEFE(Dacl(L"D:(A;;FW;;;AC)", PSB_SCHREIBRECHTE) == 0);
    PRUEFE(Dacl(L"D:(A;;0x00010000;;;AC)", PSB_SCHREIBRECHTE) == 0);          /* DELETE */
    PRUEFE(Dacl(L"D:(A;;0x00040000;;;AC)", PSB_SCHREIBRECHTE) == 0);          /* WRITE_DAC */
    PRUEFE(Dacl(L"D:(A;;GA;;;AC)", PSB_SCHREIBRECHTE) == 0);
    PRUEFE(Dacl(L"D:(A;;0x40;;;AC)", PSB_SCHREIBRECHTE) == 0);                /* FILE_DELETE_CHILD */
    PRUEFE(Dacl(L"D:(A;OICIIO;FA;;;AC)", 0) == 1);                           /* gilt nur fuer Kinder */
    PRUEFE(Dacl(L"D:(D;;FA;;;AC)", 0) == 1);                                 /* Verweigerung */
    PRUEFE(Dacl(L"D:(A;;FR;;;S-1-15-2-1-2-3-4-5-6-7)", 0) == 0);             /* bestimmter Container */
    PRUEFE(Dacl(L"D:(A;;FR;;;S-1-15-3-1)", 0) == 0);                         /* Capability-SID */
    PRUEFE(Dacl(L"D:(A;;FR;;;S-1-15-2-2)", 0) == 0);                         /* ALL RESTRICTED APP PACKAGES */
    PRUEFE(Dacl(L"D:NO_ACCESS_CONTROL", 0) == 0);                            /* NULL-DACL */
    PRUEFE(Dacl(L"D:", 0) == 1);                                             /* leere DACL: niemand */
    PRUEFE(psb_win_dacl_ohne_appcontainer(NULL, 0, 0) == 0);
}

/* DACL einer Arbeitskopie: %s steht fuer ihre Kennung */
static int DaclKopie(const wchar_t *vor, const wchar_t *nach, PSID sid)
{
    wchar_t *text = NULL, sddl[1024];
    PSECURITY_DESCRIPTOR sd = NULL;
    BOOL vorhanden = FALSE, standard = FALSE;
    PACL dacl = NULL;
    int r = -1;
    if (!ConvertSidToStringSidW(sid, &text)) {
        return -1;
    }
    swprintf(sddl, 1024, L"%ls%ls%ls", vor, text, nach);
    LocalFree(text);
    if (ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, SDDL_REVISION_1, &sd, NULL)) {
        if (GetSecurityDescriptorDacl(sd, &vorhanden, &dacl, &standard)) {
            r = psb_win_dacl_nur_kopie(dacl, vorhanden, sid);
        }
        LocalFree(sd);
    }
    return r;
}

static void TestKopieSid(void)
{
    static const char id[] = "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f";
    psb_kopie_sid a, b;
    wchar_t *text = NULL;
    BYTE netz[SECURITY_MAX_SID_SIZE];
    DWORD n = sizeof netz;
    PRUEFE(psb_win_kopie_sid(id, &a) && psb_win_kopie_sid("3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e50", &b));
    PRUEFE(!EqualSid(a.wert, b.wert) && sb_faehigkeit_gueltig(a.wert));
    /* derselbe Wert wie in crates/proxy-sandbox/src/arbeitskopie.rs */
    PRUEFE(ConvertSidToStringSidW(a.wert, &text) && wcscmp(text, L"S-1-15-3-1024-3612363488-34328072-3177569089-2227846388-492342751-2074156439-532435390-4167231145") == 0);
    LocalFree(text);
    PRUEFE(psb_win_kopie_sid("..", &b) == 0 && psb_win_kopie_sid(NULL, &b) == 0);
    /* Faehigkeiten mit Bedeutung und Container-SIDs sind keine Kennung */
    PRUEFE(CreateWellKnownSid(WinCapabilityInternetClientSid, NULL, netz, &n) && !sb_faehigkeit_gueltig(netz));
    n = sizeof netz;
    PRUEFE(CreateWellKnownSid(WinBuiltinAnyPackageSid, NULL, netz, &n) && !sb_faehigkeit_gueltig(netz));
    PRUEFE(!sb_faehigkeit_gueltig(NULL));
    PRUEFE(DaclKopie(L"D:P(A;OICI;FA;;;SY)(A;OICI;0x1301bf;;;", L")", a.wert) == 1);
    PRUEFE(DaclKopie(L"D:P(A;OICIIO;0x1301bf;;;", L")", a.wert) == 0);                /* nur fuer Kinder */
    PRUEFE(DaclKopie(L"D:P(A;;FR;;;AC)(A;OICI;0x1301bf;;;", L")", a.wert) == 0);      /* zusaetzlich alle Container */
    PRUEFE(DaclKopie(L"D:P(A;OICIIO;FR;;;S-1-15-2-1-2-3-4-5-6-7)(A;;FA;;;", L")", a.wert) == 0);
    PRUEFE(DaclKopie(L"D:P(A;OICI;FA;;;SY)(D;;FA;;;", L")", a.wert) == 0);
    PRUEFE(psb_win_dacl_nur_kopie(NULL, 0, a.wert) == 0);
}

/* Legt eine Arbeitskopie mit den Rechten an, die der Broker verlangt. */
static int KopieAnlegen(const wchar_t *pfad, const char *kopie_id)
{
    psb_kopie_sid sid;
    wchar_t *text = NULL, sddl[512];
    SECURITY_ATTRIBUTES sa;
    int ok;
    if (!psb_win_kopie_sid(kopie_id, &sid) || !ConvertSidToStringSidW(sid.wert, &text)) {
        return 0;
    }
    swprintf(sddl, 512, L"D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1301bf;;;%ls)", text);
    LocalFree(text);
    memset(&sa, 0, sizeof sa);
    sa.nLength = sizeof sa;
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, SDDL_REVISION_1, &sa.lpSecurityDescriptor, NULL)) {
        return 0;
    }
    ok = CreateDirectoryW(pfad, &sa);
    LocalFree(sa.lpSecurityDescriptor);
    return ok;
}

static void TestPipeName(void)
{
    PRUEFE(psb_win_pipe_name_gueltig(L"\\\\.\\pipe\\proxy-psb-0123456789abcdef0123456789abcdef") == 1);
    PRUEFE(psb_win_pipe_name_gueltig(L"\\\\.\\pipe\\proxy-psb-0123456789ABCDEF0123456789abcdef") == 0);
    PRUEFE(psb_win_pipe_name_gueltig(L"\\\\.\\pipe\\proxy-psb-0123") == 0);
    PRUEFE(psb_win_pipe_name_gueltig(L"\\\\server\\pipe\\proxy-psb-0123456789abcdef0123456789abcdef") == 0);
    PRUEFE(psb_win_pipe_name_gueltig(L"\\\\.\\pipe\\proxy-psb-0123456789abcdef0123456789abcdef0") == 0);
}

static int Schreiben(const wchar_t *pfad, const char *text)
{
    HANDLE h = CreateFileW(pfad, GENERIC_WRITE, 0, NULL, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, NULL);
    DWORD n = 0;
    int ok;
    if (h == INVALID_HANDLE_VALUE) {
        return 0;
    }
    ok = WriteFile(h, text, (DWORD)strlen(text), &n, NULL) && n == strlen(text);
    CloseHandle(h);
    return ok;
}

/* Kanonische Form des Temp-Ordners (GetTempPath kann 8.3-Namen liefern) */
static int Arbeitsordner(wchar_t *ordner)
{
    wchar_t temp[MAX_PATH], lang[MAX_PATH];
    DWORD r = GetTempPathW(MAX_PATH, temp);
    if (r == 0 || r >= MAX_PATH || GetLongPathNameW(temp, lang, MAX_PATH) == 0) {
        return 0;
    }
    r = (DWORD)wcslen(lang);
    if (r > 0 && lang[r - 1] == L'\\') {
        lang[r - 1] = L'\0';
    }
    swprintf(ordner, MAX_PATH, L"%ls\\psb_win_%lu", lang, (unsigned long)GetCurrentProcessId());
    return sb_pfad_gueltig(ordner) && CreateDirectoryW(ordner, NULL);
}

static void TestProgramm(const wchar_t *ordner)
{
    wchar_t prog[MAX_PATH], neu[MAX_PATH], link[MAX_PATH], unter[MAX_PATH], ulink[MAX_PATH], uprog[MAX_PATH],
        kurz[MAX_PATH];
    char f[256];
    HANDLE h = INVALID_HANDLE_VALUE, h2;
    swprintf(prog, MAX_PATH, L"%ls\\werkzeug.exe", ordner);
    swprintf(neu, MAX_PATH, L"%ls\\umbenannt.exe", ordner);
    swprintf(link, MAX_PATH, L"%ls\\link.exe", ordner);
    swprintf(unter, MAX_PATH, L"%ls\\langer ordnername", ordner);
    swprintf(ulink, MAX_PATH, L"%ls\\ordnerlink", ordner);
    PRUEFE(Schreiben(prog, "MZ kein echtes Programm"));

    if (psb_win_programm_oeffnen(prog, NULL, &h, f, sizeof f)) {
        /* offen gehalten: weder schreiben noch loeschen noch umbenennen */
        h2 = CreateFileW(prog, GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                         OPEN_EXISTING, 0, NULL);
        PRUEFE(h2 == INVALID_HANDLE_VALUE && GetLastError() == ERROR_SHARING_VIOLATION);
        if (h2 != INVALID_HANDLE_VALUE) CloseHandle(h2);
        PRUEFE(DeleteFileW(prog) == 0);
        PRUEFE(MoveFileW(prog, neu) == 0);
        /* lesen bleibt moeglich (so oeffnet auch CreateProcessW) */
        h2 = CreateFileW(prog, GENERIC_READ | GENERIC_EXECUTE, FILE_SHARE_READ | FILE_SHARE_DELETE, NULL,
                         OPEN_EXISTING, 0, NULL);
        PRUEFE(h2 != INVALID_HANDLE_VALUE);
        if (h2 != INVALID_HANDLE_VALUE) CloseHandle(h2);
        CloseHandle(h);
        PRUEFE(MoveFileW(prog, neu) == 1 && MoveFileW(neu, prog) == 1);
    } else {
        printf("W-04 Positivfall NICHT AUSGEFUEHRT - %s (Temp-Ordner mit AppContainer-Rechten?)\n", f);
    }
    /* abgelehnt: Ordner, fehlend, verboten, relativ */
    PRUEFE(psb_win_programm_oeffnen(ordner, NULL, &h, f, sizeof f) == 0);
    swprintf(neu, MAX_PATH, L"%ls\\fehlt.exe", ordner);
    PRUEFE(psb_win_programm_oeffnen(neu, NULL, &h, f, sizeof f) == 0);
    swprintf(neu, MAX_PATH, L"%ls\\cmd.exe", ordner);
    PRUEFE(Schreiben(neu, "x"));
    PRUEFE(psb_win_programm_oeffnen(neu, NULL, &h, f, sizeof f) == 0);
    PRUEFE(DeleteFileW(neu));
    PRUEFE(psb_win_programm_oeffnen(L"werkzeug.exe", NULL, &h, f, sizeof f) == 0);
    /* im AppContainer-Profil (hier: als acordner angegebener Testordner) */
    PRUEFE(psb_win_programm_oeffnen(prog, ordner, &h, f, sizeof f) == 0);
    /* Datei-Symlink */
    if (CreateSymbolicLinkW(link, prog, 0x2)) {
        PRUEFE(psb_win_programm_oeffnen(link, NULL, &h, f, sizeof f) == 0);
        PRUEFE(DeleteFileW(link));
    } else {
        printf("W-04 Datei-Symlink NICHT AUSGEFUEHRT - Fehler %lu\n", (unsigned long)GetLastError());
    }
    /* Ordner-Symlink im Pfad: kanonischer Pfad weicht ab */
    PRUEFE(CreateDirectoryW(unter, NULL));
    swprintf(uprog, MAX_PATH, L"%ls\\werkzeug.exe", unter);
    PRUEFE(Schreiben(uprog, "MZ"));
    if (CreateSymbolicLinkW(ulink, unter, SYMBOLIC_LINK_FLAG_DIRECTORY | 0x2)) {
        wchar_t ueber[MAX_PATH];
        swprintf(ueber, MAX_PATH, L"%ls\\werkzeug.exe", ulink);
        PRUEFE(psb_win_programm_oeffnen(ueber, NULL, &h, f, sizeof f) == 0);
        PRUEFE(RemoveDirectoryW(ulink));
    } else {
        printf("W-04 Ordner-Symlink NICHT AUSGEFUEHRT - Fehler %lu\n", (unsigned long)GetLastError());
    }
    /* 8.3-Name */
    if (GetShortPathNameW(uprog, kurz, MAX_PATH) > 0 && _wcsicmp(kurz, uprog) != 0) {
        PRUEFE(psb_win_programm_oeffnen(kurz, NULL, &h, f, sizeof f) == 0);
    } else {
        printf("W-04 8.3-Name NICHT AUSGEFUEHRT - keine Kurznamen auf diesem Laufwerk\n");
    }
    PRUEFE(DeleteFileW(uprog));
    PRUEFE(RemoveDirectoryW(unter));
    PRUEFE(DeleteFileW(prog));
}

static int ArchivZaehlen(const wchar_t *ordner, int loeschen)
{
    wchar_t muster[MAX_PATH], datei[MAX_PATH];
    WIN32_FIND_DATAW fd;
    HANDLE s;
    int anzahl = 0;
    swprintf(muster, MAX_PATH, L"%ls\\jobs.archiv.*.log", ordner);
    s = FindFirstFileW(muster, &fd);
    if (s == INVALID_HANDLE_VALUE) {
        return 0;
    }
    do {
        anzahl++;
        if (loeschen) {
            swprintf(datei, MAX_PATH, L"%ls\\%ls", ordner, fd.cFileName);
            DeleteFileW(datei);
        }
    } while (FindNextFileW(s, &fd));
    FindClose(s);
    return anzahl;
}

static void TestJournal(const wchar_t *ordner)
{
    wchar_t pfad[MAX_PATH], link[MAX_PATH], neu[MAX_PATH];
    HANDLE h = INVALID_HANDLE_VALUE, h2 = INVALID_HANDLE_VALUE, sp, sp2;
    char *text = NULL, f[256], ort[PSB_ORT_ZEICHEN + 1], ort2[PSB_ORT_ZEICHEN + 1];
    size_t n = 99;
    int da = 7;
    LARGE_INTEGER null;
    DWORD w = 0;
    swprintf(pfad, MAX_PATH, L"%ls\\%ls", ordner, PSB_JOURNAL_NAME);
    swprintf(neu, MAX_PATH, L"%ls\\%ls", ordner, PSB_JOURNAL_NEU);
    swprintf(link, MAX_PATH, L"%ls\\zweitname.log", ordner);
    DeleteFileW(pfad);
    ArchivZaehlen(ordner, 1);
    /* psb/2: Oeffnen legt nie an */
    if (!psb_win_journal_oeffnen(ordner, &h, &text, &n, &da, f, sizeof f)) {
        printf("W-05 NICHT AUSGEFUEHRT - %s (Temp-Ordner mit AppContainer-Rechten?)\n", f);
        return;
    }
    PRUEFE(da == 0 && h == INVALID_HANDLE_VALUE && text == NULL);
    PRUEFE(GetFileAttributesW(pfad) == INVALID_FILE_ATTRIBUTES);
    /* Genesis */
    PRUEFE(psb_win_journal_anlegen(ordner, &h, 0, "{\"g\":1}", 7, f, sizeof f) == 1);
    PRUEFE(h != INVALID_HANDLE_VALUE);
    PRUEFE(GetFileAttributesW(neu) == INVALID_FILE_ATTRIBUTES);
    /* zweite Genesis ohne Archivieren: jobs.log besteht, kein Ersetzen */
    h2 = INVALID_HANDLE_VALUE;
    PRUEFE(psb_win_journal_anlegen(ordner, &h2, 0, "{\"g\":2}", 7, f, sizeof f) == 0);
    PRUEFE(GetFileAttributesW(neu) == INVALID_FILE_ATTRIBUTES);
    PRUEFE(psb_win_journal_anhaengen(h, "{\"a\":1}", 7) == 1);
    PRUEFE(psb_win_journal_anhaengen(h, "x\ny", 3) == 0);       /* Zeilenumbruch in der Zeile */
    PRUEFE(psb_win_journal_anhaengen(h, "", 0) == 0);
    /* zweiter Oeffner (z. B. zweiter Broker) scheitert */
    PRUEFE(psb_win_journal_oeffnen(ordner, &h2, &text, &n, &da, f, sizeof f) == 0);
    /* nur Anhaengen: der Dateizeiger wird ignoriert */
    null.QuadPart = 0;
    PRUEFE(SetFilePointerEx(h, null, NULL, FILE_BEGIN));
    PRUEFE(WriteFile(h, "Z\n", 2, &w, NULL) && w == 2);
    CloseHandle(h);
    h = INVALID_HANDLE_VALUE;
    PRUEFE(psb_win_journal_oeffnen(ordner, &h, &text, &n, &da, f, sizeof f) == 1);
    PRUEFE(da == 1 && n == 18 && text != NULL && memcmp(text, "{\"g\":1}\n{\"a\":1}\nZ\n", 18) == 0);
    free(text);
    text = NULL;
    /* Genesis mit Archivieren: alte Datei bleibt als jobs.archiv.*.log erhalten */
    PRUEFE(psb_win_journal_anlegen(ordner, &h, 1, "{\"g\":3}", 7, f, sizeof f) == 1);
    PRUEFE(ArchivZaehlen(ordner, 0) == 1);
    if (h != INVALID_HANDLE_VALUE) CloseHandle(h);
    h = INVALID_HANDLE_VALUE;
    PRUEFE(psb_win_journal_oeffnen(ordner, &h, &text, &n, &da, f, sizeof f) == 1);
    PRUEFE(da == 1 && n == 8 && text != NULL && memcmp(text, "{\"g\":3}\n", 8) == 0);
    free(text);
    text = NULL;
    if (h != INVALID_HANDLE_VALUE) CloseHandle(h);
    h = INVALID_HANDLE_VALUE;
    /* harter Link: abgelehnt */
    if (CreateHardLinkW(link, pfad, NULL)) {
        PRUEFE(psb_win_journal_oeffnen(ordner, &h, &text, &n, &da, f, sizeof f) == 0);
        PRUEFE(DeleteFileW(link));
    } else {
        printf("W-05 Hardlink NICHT AUSGEFUEHRT - Fehler %lu\n", (unsigned long)GetLastError());
    }
    PRUEFE(DeleteFileW(pfad));
    PRUEFE(ArchivZaehlen(ordner, 1) == 1);
    /* Broker-Sperre: exklusiv, beim Schliessen entfernt */
    sp = psb_win_sperre(ordner, f, sizeof f);
    PRUEFE(sp != INVALID_HANDLE_VALUE);
    sp2 = psb_win_sperre(ordner, f, sizeof f);
    PRUEFE(sp2 == INVALID_HANDLE_VALUE);
    if (sp2 != INVALID_HANDLE_VALUE) CloseHandle(sp2);
    if (sp != INVALID_HANDLE_VALUE) CloseHandle(sp);
    sp = psb_win_sperre(ordner, f, sizeof f);
    PRUEFE(sp != INVALID_HANDLE_VALUE);
    if (sp != INVALID_HANDLE_VALUE) CloseHandle(sp);
    /* Ort: stabil und im Format vol:<16>:id:<32> */
    PRUEFE(psb_win_ort(ordner, ort) == 1 && psb_win_ort(ordner, ort2) == 1);
    PRUEFE(strlen(ort) == 4 + 16 + 4 + 32 && strncmp(ort, "vol:", 4) == 0 && strcmp(ort, ort2) == 0);
    /* Zustandsordner: Datei statt Ordner, fehlend */
    PRUEFE(psb_win_zustand_pruefen(L"E:\\gibt\\es\\nicht\\psb", f, sizeof f) == 0);
    {
        wchar_t datei[MAX_PATH];
        swprintf(datei, MAX_PATH, L"%ls\\datei", ordner);
        PRUEFE(Schreiben(datei, "x"));
        PRUEFE(psb_win_zustand_pruefen(datei, f, sizeof f) == 0);
        PRUEFE(psb_win_arbeit_pruefen(datei, f, sizeof f) == 0);
        PRUEFE(DeleteFileW(datei));
    }
    if (psb_win_zustand_pruefen(ordner, f, sizeof f)) {
        printf("W-05 Zustandsordner %%TEMP%%: ohne AppContainer-Eintraege\n");
    } else {
        printf("W-05 Zustandsordner %%TEMP%%: abgelehnt (%s)\n", f);
    }
}

static int Existiert(const wchar_t *p)
{
    return GetFileAttributesW(p) != INVALID_FILE_ATTRIBUTES;
}

static DWORD Junction(const wchar_t *link, const wchar_t *ziel)
{
    /* wie psb_testprog: Mount Point ueber FSCTL_SET_REPARSE_POINT */
    struct {
        DWORD tag;
        WORD laenge, reserviert, ea, el, aa, al;
        WCHAR p[1024];
    } m;
    wchar_t ersatz[600];
    HANDLE h;
    DWORD n = 0;
    size_t le, la;
    if (!CreateDirectoryW(link, NULL)) {
        return GetLastError();
    }
    swprintf(ersatz, 600, L"\\??\\%ls", ziel);
    le = wcslen(ersatz);
    la = wcslen(ziel);
    memset(&m, 0, sizeof m);
    m.tag = IO_REPARSE_TAG_MOUNT_POINT;
    m.el = (WORD)(le * sizeof(WCHAR));
    m.aa = (WORD)((le + 1) * sizeof(WCHAR));
    m.al = (WORD)(la * sizeof(WCHAR));
    memcpy(m.p, ersatz, le * sizeof(WCHAR));
    memcpy(m.p + le + 1, ziel, la * sizeof(WCHAR));
    m.laenge = (WORD)(8 + (le + 1 + la + 1) * sizeof(WCHAR));
    h = CreateFileW(link, GENERIC_WRITE, 0, NULL, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
                    NULL);
    if (h == INVALID_HANDLE_VALUE) {
        return GetLastError();
    }
    if (!DeviceIoControl(h, FSCTL_SET_REPARSE_POINT, &m, (DWORD)(8 + m.laenge), NULL, 0, &n, NULL)) {
        DWORD f = GetLastError();
        CloseHandle(h);
        return f;
    }
    CloseHandle(h);
    return 0;
}

static void TestBaum(const wchar_t *ordner)
{
    wchar_t ziel[MAX_PATH], kanarie[MAX_PATH], baum[MAX_PATH], p[MAX_PATH], tief[MAX_PATH], bleibt[MAX_PATH];
    char f[256];
    unsigned long long belegt = 0;
    int i;
    swprintf(ziel, MAX_PATH, L"%ls\\ziel", ordner);
    swprintf(kanarie, MAX_PATH, L"%ls\\ziel\\kanarie.txt", ordner);
    swprintf(baum, MAX_PATH, L"%ls\\baum", ordner);
    PRUEFE(CreateDirectoryW(ziel, NULL));
    PRUEFE(Schreiben(kanarie, "kanarie"));
    PRUEFE(CreateDirectoryW(baum, NULL));
    /* Junction, Ordner-Symlink, Datei-Symlink, harter Link, ADS, schreibgeschuetzte Datei, tiefe Ordner */
    swprintf(p, MAX_PATH, L"%ls\\junction", baum);
    PRUEFE(Junction(p, ziel) == 0);
    swprintf(p, MAX_PATH, L"%ls\\symlink_ordner", baum);
    if (!CreateSymbolicLinkW(p, ziel, SYMBOLIC_LINK_FLAG_DIRECTORY | 0x2)) {
        printf("W-07 Ordner-Symlink NICHT AUSGEFUEHRT - Fehler %lu\n", (unsigned long)GetLastError());
    }
    swprintf(p, MAX_PATH, L"%ls\\symlink_datei.txt", baum);
    if (!CreateSymbolicLinkW(p, kanarie, 0x2)) {
        printf("W-07 Datei-Symlink NICHT AUSGEFUEHRT - Fehler %lu\n", (unsigned long)GetLastError());
    }
    swprintf(p, MAX_PATH, L"%ls\\hardlink.txt", baum);
    PRUEFE(CreateHardLinkW(p, kanarie, NULL));
    swprintf(p, MAX_PATH, L"%ls\\ads.txt", baum);
    PRUEFE(Schreiben(p, "a"));
    swprintf(p, MAX_PATH, L"%ls\\ads.txt:strom", baum);
    PRUEFE(Schreiben(p, "versteckt"));
    swprintf(p, MAX_PATH, L"%ls\\nurlesen.txt", baum);
    PRUEFE(Schreiben(p, "r"));
    PRUEFE(SetFileAttributesW(p, FILE_ATTRIBUTE_READONLY));
    wcscpy(tief, baum);
    for (i = 0; i < 10; ++i) {
        wcscat(tief, L"\\t");
        PRUEFE(CreateDirectoryW(tief, NULL));
    }
    swprintf(p, MAX_PATH, L"%ls\\junction_tief", tief);
    PRUEFE(Junction(p, ziel) == 0);
    swprintf(bleibt, MAX_PATH, L"%ls\\bleibt", baum);
    PRUEFE(CreateDirectoryW(bleibt, NULL));
    swprintf(p, MAX_PATH, L"%ls\\bleibt\\b.txt", baum);
    PRUEFE(Schreiben(p, "b"));

    /* Belegung: Links nicht verfolgt; Kanarie (7 Bytes) wird nur ueber den harten Link gezaehlt */
    PRUEFE(sb_belegung(baum, &belegt) == 1);
    printf("W-07 Belegung %llu Bytes\n", belegt);
    PRUEFE(belegt == 7 + 1 + 1 + 1);   /* hardlink.txt, ads.txt (Hauptstrom), nurlesen.txt, bleibt\b.txt */

    /* Leeren mit Ausnahme */
    PRUEFE(sb_baum_leeren(baum, L"bleibt", 0, f, sizeof f) == 1);
    if (f[0] != '\0') {
        printf("W-07 Meldung: %s\n", f);
    }
    PRUEFE(Existiert(bleibt));
    swprintf(p, MAX_PATH, L"%ls\\junction", baum);
    PRUEFE(!Existiert(p));
    swprintf(p, MAX_PATH, L"%ls\\t", baum);
    PRUEFE(!Existiert(p));
    /* Ziel unberuehrt */
    PRUEFE(Existiert(kanarie));
    {
        HANDLE h = CreateFileW(kanarie, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
        char inhalt[16];
        DWORD n = 0;
        BY_HANDLE_FILE_INFORMATION bi;
        PRUEFE(h != INVALID_HANDLE_VALUE);
        if (h != INVALID_HANDLE_VALUE) {
            PRUEFE(ReadFile(h, inhalt, sizeof inhalt, &n, NULL) && n == 7 && memcmp(inhalt, "kanarie", 7) == 0);
            PRUEFE(GetFileInformationByHandle(h, &bi) && bi.nNumberOfLinks == 1);
            CloseHandle(h);
        }
    }
    /* ganzer Baum samt Ordner; ein Ordner, der selbst eine Junction ist, wird nicht betreten */
    swprintf(p, MAX_PATH, L"%ls\\wurzel_link", ordner);
    PRUEFE(Junction(p, ziel) == 0);
    PRUEFE(sb_baum_leeren(p, NULL, 0, f, sizeof f) == 0);   /* nicht leeren durch die Junction */
    PRUEFE(Existiert(kanarie));
    PRUEFE(sb_baum_leeren(p, NULL, 1, f, sizeof f) == 1);   /* nur der Link selbst */
    PRUEFE(!Existiert(p) && Existiert(kanarie));
    PRUEFE(sb_baum_leeren(baum, NULL, 1, f, sizeof f) == 1);
    PRUEFE(!Existiert(baum));
    PRUEFE(sb_baum_leeren(ziel, NULL, 1, f, sizeof f) == 1);
    PRUEFE(!Existiert(ziel));
    /* 200 Ebenen, laenger als MAX_PATH: nicht messbar, aber loeschbar */
    {
        wchar_t *lang = (wchar_t *)calloc(4096, sizeof(wchar_t));
        PRUEFE(lang != NULL);
        if (lang != NULL) {
            swprintf(lang, 4096, L"\\\\?\\%ls", baum);
            PRUEFE(CreateDirectoryW(lang, NULL));
            for (i = 0; i < 200; ++i) {
                wcscat(lang, L"\\ebene");
                PRUEFE(CreateDirectoryW(lang, NULL));
            }
            free(lang);
            PRUEFE(sb_belegung(baum, &belegt) == 0);
            PRUEFE(sb_baum_leeren(baum, NULL, 1, f, sizeof f) == 1);
            PRUEFE(!Existiert(baum));
        }
    }
}

/* ------------------------------------------------------------------------------------------ */
/* W-08 Kette (AP 4)                                                                          */
/* ------------------------------------------------------------------------------------------ */
static const char KID[] = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";

static void TestKette(const wchar_t *ordner)
{
    static sb_konfig k;
    static sb_kontext kx;
    wchar_t arbeit[MAX_PATH], kette[MAX_PATH], p[MAX_PATH], ziel[MAX_PATH], kanarie[MAX_PATH], anders[MAX_PATH];
    wchar_t kid_w[40];
    psb_win *w;
    psb_backend b;
    char d[256], sha[65], sha_soll[65];
    unsigned char h[32], *daten = NULL;
    uint32_t w32 = 0;
    uint64_t groesse = 0;
    size_t n = 0;
    memset(&k, 0, sizeof k);
    memset(&kx, 0, sizeof kx);
    swprintf(arbeit, MAX_PATH, L"%ls\\arbeit", ordner);
    swprintf(ziel, MAX_PATH, L"%ls\\geheim", ordner);
    swprintf(kanarie, MAX_PATH, L"%ls\\geheim\\kanarie.txt", ordner);
    PRUEFE(CreateDirectoryW(arbeit, NULL) && CreateDirectoryW(ziel, NULL) && Schreiben(kanarie, "kanarie"));
    wcscpy(k.arbeit_basis, arbeit);
    w = psb_win_neu(&k, &kx, INVALID_HANDLE_VALUE, NULL);
    PRUEFE(w != NULL);
    if (w == NULL) {
        return;
    }
    b = psb_win_backend(w);
    /* Reste frueherer Laeufe und Ketten werden entfernt; ein fremder Eintrag ist fail closed */
    swprintf(p, MAX_PATH, L"%ls\\kette_alt", arbeit);
    PRUEFE(CreateDirectoryW(p, NULL));
    swprintf(p, MAX_PATH, L"%ls\\kette_alt\\x.o", arbeit);
    PRUEFE(Schreiben(p, "x"));
    swprintf(p, MAX_PATH, L"%ls\\lauf_alt", arbeit);
    PRUEFE(CreateDirectoryW(p, NULL));
    swprintf(p, MAX_PATH, L"%ls\\fremd", arbeit);
    PRUEFE(CreateDirectoryW(p, NULL));
    PRUEFE(b.kette_oeffnen(b.ctx, KID, &w32, d, sizeof d) == PSB_E_SETUP);
    PRUEFE(RemoveDirectoryW(p));
    PRUEFE(b.kette_oeffnen(b.ctx, KID, &w32, d, sizeof d) == PSB_OK);
    swprintf(p, MAX_PATH, L"%ls\\kette_alt", arbeit);
    PRUEFE(!Existiert(p));
    for (n = 0; n <= strlen(KID); ++n) {
        kid_w[n] = (wchar_t)(unsigned char)KID[n];
    }
    swprintf(kette, MAX_PATH, L"%ls\\kette_%ls", arbeit, kid_w);
    PRUEFE(Existiert(kette));
    /* zweite Kette: abgelehnt */
    PRUEFE(b.kette_oeffnen(b.ctx, KID, &w32, d, sizeof d) == PSB_E_STATE);
    /* Schreiben: anlegen mit Unterordner, anhaengen, falscher offset, vorhanden */
    PRUEFE(b.datei_schreiben(b.ctx, "src/a.c", 0, (const unsigned char *)"int ", 4, &groesse, &w32, d, sizeof d) ==
               PSB_OK &&
           groesse == 4);
    PRUEFE(b.datei_schreiben(b.ctx, "src/a.c", 4, (const unsigned char *)"x;\n", 3, &groesse, &w32, d, sizeof d) ==
               PSB_OK &&
           groesse == 7);
    PRUEFE(b.datei_schreiben(b.ctx, "src/a.c", 4, (const unsigned char *)"y", 1, &groesse, &w32, d, sizeof d) ==
           PSB_E_STATE);
    PRUEFE(b.datei_schreiben(b.ctx, "src/a.c", 0, (const unsigned char *)"y", 1, &groesse, &w32, d, sizeof d) ==
           PSB_E_STATE);
    PRUEFE(b.datei_schreiben(b.ctx, "b.o", 0, (const unsigned char *)"OBJ", 3, &groesse, &w32, d, sizeof d) == PSB_OK);
    /* Lesen in Stuecken, SHA-256 ueber die ganze Datei */
    PRUEFE(psb_win_sha256("OBJ", 3, h));
    psb_hex(h, 32, sha_soll);
    PRUEFE(b.datei_lesen(b.ctx, "b.o", 0, 2, &daten, &n, &groesse, sha, &w32, d, sizeof d) == PSB_OK && n == 2 &&
           groesse == 3 && memcmp(daten, "OB", 2) == 0 && strcmp(sha, sha_soll) == 0);
    free(daten);
    daten = NULL;
    PRUEFE(b.datei_lesen(b.ctx, "b.o", 2, 2, &daten, &n, &groesse, sha, &w32, d, sizeof d) == PSB_OK && n == 1 &&
           daten[0] == 'J');
    free(daten);
    daten = NULL;
    PRUEFE(b.datei_lesen(b.ctx, "b.o", 4, 2, &daten, &n, &groesse, sha, &w32, d, sizeof d) == PSB_E_LIMIT);
    free(daten);
    daten = NULL;
    PRUEFE(b.datei_lesen(b.ctx, "fehlt.o", 0, 2, &daten, &n, &groesse, sha, &w32, d, sizeof d) == PSB_E_PATH);
    free(daten);
    daten = NULL;
    /* P-1: vor jedem Schritt nur Quellen, Header, .s und .o im Kettenordner; DLL/EXE (cc1 sucht DLLs im
     * aktuellen Verzeichnis vor PATH), Manifest und Reparse Points sperren den Start */
    PRUEFE(psb_win_kette_pruefen(w, d, sizeof d) == 1);
    {
        static const wchar_t *const boese[] = {L"zlib1.dll", L"src\\libgmp-10.DLL", L"p.exe", L"cc1.exe.local",
                                               L"x.manifest", L"ohne_endung"};
        size_t i;
        for (i = 0; i < sizeof boese / sizeof boese[0]; ++i) {
            swprintf(p, MAX_PATH, L"%ls\\%ls", kette, boese[i]);
            PRUEFE(Schreiben(p, "MZ"));
            PRUEFE(psb_win_kette_pruefen(w, d, sizeof d) == 0);
            PRUEFE(DeleteFileW(p));
        }
    }
    PRUEFE(psb_win_kette_pruefen(w, d, sizeof d) == 1);
    /* Angriffe aus dem Container (hier vom Test nachgestellt): Junction, harter Link, Symlink */
    swprintf(p, MAX_PATH, L"%ls\\j", kette);
    PRUEFE(Junction(p, ziel) == 0);
    PRUEFE(psb_win_kette_pruefen(w, d, sizeof d) == 0);   /* Junction im Kettenordner */
    PRUEFE(b.datei_schreiben(b.ctx, "j/neu.c", 0, (const unsigned char *)"x", 1, &groesse, &w32, d, sizeof d) ==
           PSB_E_PATH);
    swprintf(p, MAX_PATH, L"%ls\\neu.c", ziel);
    PRUEFE(!Existiert(p));
    PRUEFE(b.datei_lesen(b.ctx, "j", 0, 16, &daten, &n, &groesse, sha, &w32, d, sizeof d) == PSB_E_PATH);
    free(daten);
    daten = NULL;
    swprintf(p, MAX_PATH, L"%ls\\h.o", kette);
    PRUEFE(CreateHardLinkW(p, kanarie, NULL));
    PRUEFE(b.datei_lesen(b.ctx, "h.o", 0, 16, &daten, &n, &groesse, sha, &w32, d, sizeof d) == PSB_E_PATH);
    free(daten);
    daten = NULL;
    swprintf(p, MAX_PATH, L"%ls\\s.o", kette);
    if (CreateSymbolicLinkW(p, kanarie, 0x2)) {
        PRUEFE(b.datei_lesen(b.ctx, "s.o", 0, 16, &daten, &n, &groesse, sha, &w32, d, sizeof d) == PSB_E_PATH);
        free(daten);
        daten = NULL;
    } else {
        printf("W-08 Datei-Symlink NICHT AUSGEFUEHRT - Fehler %lu\n", (unsigned long)GetLastError());
    }
    /* der offene Kettenordner ist weder umbenennbar noch ersetzbar */
    swprintf(anders, MAX_PATH, L"%ls\\umbenannt", arbeit);
    PRUEFE(!MoveFileW(kette, anders));
    PRUEFE(Existiert(kette) && !Existiert(anders));
    /* Aufraeumen bei offener Kette: nur sie bleibt */
    swprintf(p, MAX_PATH, L"%ls\\lauf_neu", arbeit);
    PRUEFE(CreateDirectoryW(p, NULL));
    swprintf(anders, MAX_PATH, L"kette_%ls", kid_w);
    PRUEFE(psb_win_aufraeumen(&k, &kx, anders, d, sizeof d) == 1);
    PRUEFE(!Existiert(p) && Existiert(kette));
    /* Schliessen: Ordner weg, Ziele der Links unberuehrt */
    PRUEFE(b.kette_schliessen(b.ctx, &w32, d, sizeof d) == PSB_OK);
    PRUEFE(!Existiert(kette));
    PRUEFE(Existiert(kanarie));
    {
        HANDLE hk = CreateFileW(kanarie, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
        BY_HANDLE_FILE_INFORMATION bi;
        PRUEFE(hk != INVALID_HANDLE_VALUE && GetFileInformationByHandle(hk, &bi) && bi.nNumberOfLinks == 1);
        if (hk != INVALID_HANDLE_VALUE) {
            CloseHandle(hk);
        }
    }
    PRUEFE(b.datei_schreiben(b.ctx, "a.c", 0, (const unsigned char *)"x", 1, &groesse, &w32, d, sizeof d) ==
           PSB_E_STATE);
    psb_win_frei(w);
    PRUEFE(sb_baum_leeren(arbeit, NULL, 1, d, sizeof d) == 1);
    PRUEFE(sb_baum_leeren(ziel, NULL, 1, d, sizeof d) == 1);
    printf("W-08 Kette geprueft\n");
}

/* ------------------------------------------------------------------------------------------ */
/* W-09 Rust-Kette (T-1b)                                                                     */
/* ------------------------------------------------------------------------------------------ */
static void TestRustKette(const wchar_t *ordner)
{
    static const wchar_t *const boese[] = {
        L"a.dll", L"crates\\a\\src\\rustc_driver.DLL", L"p.exe", L"liba.rlib", L"a.o", L"a.s", L"a.c", L"a.h", L"a.lib",
        L"a.pdb", L"a.rs.dll", L"a.rmeta.exe", L"Cargo.toml", L"rustc-ice-1.txt", L"args.rsp", L"rustc.exe.local",
        L"x.manifest", L"ohne_endung"};
    static sb_konfig k;
    static sb_kontext kx;
    wchar_t arbeit[MAX_PATH], kette[MAX_PATH], p[MAX_PATH], prog[MAX_PATH], kid_w[40];
    psb_win *w;
    psb_backend b;
    psb_start_auftrag s;
    HANDLE h = INVALID_HANDLE_VALUE;
    char d[256];
    uint32_t w32 = 0;
    uint64_t groesse = 0;
    size_t i, n;
    memset(&k, 0, sizeof k);
    memset(&kx, 0, sizeof kx);
    swprintf(arbeit, MAX_PATH, L"%ls\\arbeit", ordner);
    swprintf(prog, MAX_PATH, L"%ls\\rustc.exe", ordner);
    PRUEFE(CreateDirectoryW(arbeit, NULL) && Schreiben(prog, "MZ kein echtes Programm"));
    wcscpy(k.arbeit_basis, arbeit);
    k.wandzeit_ms = 1000;
    k.cpu_ms = 1000;
    k.prozesse = 1;
    k.speicher_prozess = SB_MB;
    k.speicher_job = SB_MB;
    k.platte = SB_MB;
    k.programme_n = 2;
    wcscpy(k.programm_name[0], L"rustc");
    wcscpy(k.programm_pfad[0], prog);
    wcscpy(k.programm_name[1], L"cc1");
    wcscpy(k.programm_pfad[1], prog);
    w = psb_win_neu(&k, &kx, INVALID_HANDLE_VALUE, NULL);
    PRUEFE(w != NULL);
    if (w == NULL) {
        return;
    }
    b = psb_win_backend(w);
    PRUEFE(psb_win_kette_pruefen_art(w, PSB_KETTE_RUST, d, sizeof d) == 0);   /* keine Kette offen */
    PRUEFE(b.kette_oeffnen(b.ctx, KID, &w32, d, sizeof d) == PSB_OK);
    for (n = 0; n <= strlen(KID); ++n) {
        kid_w[n] = (wchar_t)(unsigned char)KID[n];
    }
    swprintf(kette, MAX_PATH, L"%ls\\kette_%ls", arbeit, kid_w);
    PRUEFE(b.datei_schreiben(b.ctx, "crates/a/src/lib.rs", 0, (const unsigned char *)"fn a(){}", 8, &groesse, &w32, d,
                             sizeof d) == PSB_OK);
    swprintf(p, MAX_PATH, L"%ls\\liba.rmeta", kette);
    PRUEFE(Schreiben(p, "META"));
    /* Ordnerpruefung: jede Kette nur mit ihren Dateiarten */
    PRUEFE(psb_win_kette_pruefen_art(w, PSB_KETTE_RUST, d, sizeof d) == 1);
    PRUEFE(psb_win_kette_pruefen_art(w, PSB_KETTE_C, d, sizeof d) == 0);
    PRUEFE(psb_win_kette_pruefen(w, d, sizeof d) == 0);
    PRUEFE(psb_win_kette_pruefen_art(w, (psb_kettenart)7, d, sizeof d) == 0);
    for (i = 0; i < sizeof boese / sizeof boese[0]; ++i) {
        swprintf(p, MAX_PATH, L"%ls\\%ls", kette, boese[i]);
        PRUEFE(Schreiben(p, "MZ"));
        PRUEFE(psb_win_kette_pruefen_art(w, PSB_KETTE_RUST, d, sizeof d) == 0);
        PRUEFE(DeleteFileW(p));
    }
    PRUEFE(psb_win_kette_pruefen_art(w, PSB_KETTE_RUST, d, sizeof d) == 1);
    /* Start: Art, Programm und Umgebungswerte, unabhaengig von der Sitzungslogik */
    memset(&s, 0, sizeof s);
    s.job_id = "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f";
    s.profil = PSB_PROFIL_NACHWEIS;
    s.programm = "rustc";
    s.wandzeit_ms = 1000;
    s.cpu_ms = 1000;
    s.prozesse = 1;
    s.speicher_prozess_mb = 1;
    s.speicher_job_mb = 1;
    s.kette_id = KID;
    s.kettenart = PSB_KETTE_C;
    PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_PATH && strstr(d, "Rust-Kette") != NULL);
    s.kette_id = NULL;
    PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_PATH && strstr(d, "Rust-Kette") != NULL);
    s.kettenart = PSB_KETTE_RUST;
    PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_PATH && strstr(d, "Rust-Kette") != NULL);
    s.kette_id = KID;
    s.programm = "cc1";
    PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_PATH && strstr(d, "Rust-Kette") != NULL);
    s.kettenart = PSB_KETTE_C;
    s.cargo_pkg_version = "0.1.0";
    s.cargo_manifest_dir = "crates/a";
    PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_SETUP && strstr(d, "Umgebungswerte") != NULL);
    s.kette_id = NULL;
    PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_SETUP && strstr(d, "Umgebungswerte") != NULL);
    s.kette_id = KID;
    s.kettenart = PSB_KETTE_RUST;
    s.programm = "rustc";
    s.cargo_manifest_dir = NULL;
    PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_SETUP && strstr(d, "Umgebungswerte") != NULL);
    s.cargo_manifest_dir = "crates/a";
    if (psb_win_programm_oeffnen(prog, NULL, &h, d, sizeof d)) {
        CloseHandle(h);
        /* sauberer Ordner: der Start kommt bis zum Container (hier ohne Profil, also E_START) */
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_START);
        /* eine DLL neben den Quellen sperrt den Start vorher */
        swprintf(p, MAX_PATH, L"%ls\\a.dll", kette);
        PRUEFE(Schreiben(p, "MZ"));
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_SETUP && strstr(d, "a.dll") != NULL);
        PRUEFE(DeleteFileW(p));
        /* dieselben Rust-Dateien sperren einen C-Schritt */
        s.programm = "cc1";
        s.kettenart = PSB_KETTE_C;
        s.cargo_pkg_version = NULL;
        s.cargo_manifest_dir = NULL;
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_SETUP && strstr(d, "Kettenordner") != NULL);
    } else {
        printf("W-09 Start NICHT AUSGEFUEHRT - %s\n", d);
    }
    PRUEFE(b.kette_schliessen(b.ctx, &w32, d, sizeof d) == PSB_OK);
    PRUEFE(!Existiert(kette));
    psb_win_frei(w);
    PRUEFE(sb_baum_leeren(arbeit, NULL, 1, d, sizeof d) == 1);
    PRUEFE(DeleteFileW(prog));
    printf("W-09 Rust-Kette geprueft\n");
}

/* ------------------------------------------------------------------------------------------ */
/* W-10 Profil shell (ADR-048)                                                                */
/* ------------------------------------------------------------------------------------------ */
static void TestShell(const wchar_t *ordner)
{
    static sb_konfig k;
    static sb_kontext kx;
    wchar_t arbeit[MAX_PATH], kopien[MAX_PATH], pfad[MAX_PATH], ziel[MAX_PATH], kopie[MAX_PATH], neu[MAX_PATH],
        p[MAX_PATH], paket[MAX_PATH], kanarie[MAX_PATH], kid_w[40];
    psb_win *w;
    psb_backend b;
    psb_start_auftrag s;
    char d[256];
    uint32_t w32 = 0;
    size_t n;
    memset(&k, 0, sizeof k);
    memset(&kx, 0, sizeof kx);
    swprintf(arbeit, MAX_PATH, L"%ls\\arbeit", ordner);
    swprintf(kopien, MAX_PATH, L"%ls\\kopien", ordner);
    swprintf(pfad, MAX_PATH, L"%ls\\werkzeug", ordner);
    swprintf(ziel, MAX_PATH, L"%ls\\ziel", ordner);
    wcscpy(kx.container_name, L"w10");
    swprintf(p, MAX_PATH, L"%ls\\Packages", ordner);
    swprintf(paket, MAX_PATH, L"%ls\\w10", p);
    PRUEFE(CreateDirectoryW(p, NULL) && CreateDirectoryW(paket, NULL));
    swprintf(kx.acordner, MAX_PATH, L"%ls\\AC", paket);
    swprintf(kx.actemp, MAX_PATH, L"%ls\\Temp", kx.acordner);
    PRUEFE(CreateDirectoryW(arbeit, NULL) && CreateDirectoryW(kopien, NULL) && CreateDirectoryW(pfad, NULL) &&
           CreateDirectoryW(ziel, NULL) && CreateDirectoryW(kx.acordner, NULL) && CreateDirectoryW(kx.actemp, NULL));
    for (n = 0; n <= strlen(KID); ++n) {
        kid_w[n] = (wchar_t)(unsigned char)KID[n];
    }
    swprintf(kopie, MAX_PATH, L"%ls\\kopie_%ls", kopien, kid_w);
    swprintf(neu, MAX_PATH, L"%ls\\umbenannt", kopien);
    wcscpy(k.arbeit_basis, arbeit);
    w = psb_win_neu(&k, &kx, INVALID_HANDLE_VALUE, NULL);
    PRUEFE(w != NULL);
    if (w == NULL) {
        return;
    }
    b = psb_win_backend(w);
    memset(&s, 0, sizeof s);
    s.job_id = "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f";
    s.profil = PSB_PROFIL_SHELL;
    s.programm = PSB_PROGRAMM_SHELL;
    s.kopie_id = KID;
    s.skript = (const unsigned char *)"@exit 0\r\n";
    s.skript_n = 9;
    s.wandzeit_ms = 1000;
    s.cpu_ms = 1000;
    s.prozesse = 2;
    s.speicher_prozess_mb = 16;
    s.speicher_job_mb = 16;
    /* Konfiguration ohne Shell */
    PRUEFE(psb_win_shell_pruefen(&k, &kx, d, sizeof d) == 0 && strstr(d, "nicht konfiguriert") != NULL);
    PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_SETUP && strstr(d, "nicht konfiguriert") != NULL);
    k.shell.vorhanden = 1;
    wcscpy(k.shell.kopie_basis, kopien);
    wcscpy(k.shell.pfade, pfad);
    k.shell.wandzeit_ms = 1000;
    k.shell.cpu_ms = 1000;
    k.shell.prozesse = 2;
    k.shell.speicher_prozess = 16 * SB_MB;
    k.shell.speicher_job = 16 * SB_MB;
    k.shell.platte = 16ULL * 1024 * 1024;
    k.shell.ausgabe = 16 * 1024;
    /* Ordner */
    wcscpy(k.shell.kopie_basis, kx.actemp);
    PRUEFE(psb_win_shell_pruefen(&k, &kx, d, sizeof d) == 0 && strstr(d, "Paketordner") != NULL);
    swprintf(k.shell.kopie_basis, MAX_PATH, L"%ls\\kopien", paket);
    PRUEFE(psb_win_shell_pruefen(&k, &kx, d, sizeof d) == 0 && strstr(d, "Paketordner") != NULL);
    wcscpy(k.shell.kopie_basis, kopien);
    swprintf(k.arbeit_basis, MAX_PATH, L"%ls\\arbeit", kx.acordner);
    PRUEFE(psb_win_shell_pruefen(&k, &kx, d, sizeof d) == 0 && strstr(d, "arbeit_basis") != NULL);
    wcscpy(k.arbeit_basis, arbeit);
    /* Paketordner: Fremdes weg, Geruest bleibt leer stehen, Links werden nicht betreten, Temp entsteht neu */
    swprintf(kanarie, MAX_PATH, L"%ls\\kanarie.txt", ziel);
    PRUEFE(Schreiben(kanarie, "kanarie"));
    swprintf(p, MAX_PATH, L"%ls\\INetCache", kx.acordner);
    PRUEFE(CreateDirectoryW(p, NULL));
    swprintf(p, MAX_PATH, L"%ls\\INetCache\\rest.bin", kx.acordner);
    PRUEFE(Schreiben(p, "x"));
    swprintf(p, MAX_PATH, L"%ls\\INetCookies", kx.acordner);
    PRUEFE(Junction(p, ziel) == 0);
    swprintf(p, MAX_PATH, L"%ls\\neben", kx.acordner);
    PRUEFE(CreateDirectoryW(p, NULL));
    swprintf(p, MAX_PATH, L"%ls\\neben\\rest.bin", kx.acordner);
    PRUEFE(Schreiben(p, "x"));
    swprintf(p, MAX_PATH, L"%ls\\rest.bin", paket);
    PRUEFE(Schreiben(p, "x"));
    PRUEFE(RemoveDirectoryW(kx.actemp) && Junction(kx.actemp, ziel) == 0);
    PRUEFE(psb_win_shell_aufraeumen(&k, &kx, 0, d, sizeof d) == 1);
    PRUEFE(!Existiert(p) && Existiert(kanarie));
    swprintf(p, MAX_PATH, L"%ls\\INetCache\\rest.bin", kx.acordner);
    PRUEFE(!Existiert(p));
    swprintf(p, MAX_PATH, L"%ls\\INetCache", kx.acordner);
    PRUEFE(Existiert(p));
    swprintf(p, MAX_PATH, L"%ls\\INetCookies", kx.acordner);
    PRUEFE(!Existiert(p));
    swprintf(p, MAX_PATH, L"%ls\\neben", kx.acordner);
    PRUEFE(!Existiert(p));
    PRUEFE(Existiert(kx.actemp) && (GetFileAttributesW(kx.actemp) & FILE_ATTRIBUTE_REPARSE_POINT) == 0);
    /* fremder Eintrag in arbeit_basis: vor einem Lauf ein Fehler, danach ein Rest des Laufs */
    swprintf(p, MAX_PATH, L"%ls\\fremd", arbeit);
    PRUEFE(CreateDirectoryW(p, NULL));
    PRUEFE(psb_win_shell_aufraeumen(&k, &kx, 0, d, sizeof d) == 0 && Existiert(p));
    PRUEFE(psb_win_shell_aufraeumen(&k, &kx, 1, d, sizeof d) == 1 && !Existiert(p));
    /* <AC> selbst durch einen Link ersetzt: nichts wird geloescht, auch nicht im Profil nachweis */
    swprintf(p, MAX_PATH, L"%ls\\Temp", ziel);
    PRUEFE(CreateDirectoryW(p, NULL));
    swprintf(p, MAX_PATH, L"%ls\\Temp\\wichtig.txt", ziel);
    PRUEFE(Schreiben(p, "x"));
    swprintf(neu, MAX_PATH, L"%ls\\weg", ordner);
    PRUEFE(MoveFileW(kx.acordner, neu) && Junction(kx.acordner, ziel) == 0);
    PRUEFE(psb_win_shell_aufraeumen(&k, &kx, 1, d, sizeof d) == 0 && strstr(d, "Link") != NULL);
    PRUEFE(psb_win_aufraeumen(&k, &kx, NULL, d, sizeof d) == 0);
    PRUEFE(Existiert(p) && Existiert(kanarie));
    PRUEFE(RemoveDirectoryW(kx.acordner) && MoveFileW(neu, kx.acordner));
    PRUEFE(DeleteFileW(p) && DeleteFileW(kanarie));
    swprintf(p, MAX_PATH, L"%ls\\Temp", ziel);
    PRUEFE(RemoveDirectoryW(p));
    swprintf(neu, MAX_PATH, L"%ls\\umbenannt", kopien);
    wcscpy(k.shell.kopie_basis, kopie);                                    /* fehlt */
    PRUEFE(psb_win_shell_pruefen(&k, &kx, d, sizeof d) == 0 && strstr(d, "kopie_basis") != NULL);
    PRUEFE(Junction(kopie, ziel) == 0);                                    /* Link */
    PRUEFE(psb_win_shell_pruefen(&k, &kx, d, sizeof d) == 0);
    PRUEFE(RemoveDirectoryW(kopie));
    wcscpy(k.shell.kopie_basis, kopien);
    wcscpy(k.shell.pfade, kx.acordner);
    PRUEFE(psb_win_shell_pruefen(&k, &kx, d, sizeof d) == 0 && strstr(d, "AppContainer-Profil") != NULL);
    swprintf(k.shell.pfade, SB_SHELL_PFADE_ZEICHEN, L"%ls;%ls\\fehlt", pfad, ordner);
    PRUEFE(psb_win_shell_pruefen(&k, &kx, d, sizeof d) == 0 && strstr(d, "shell.pfade") != NULL);
    wcscpy(k.shell.pfade, pfad);
    if (!psb_win_shell_pruefen(&k, &kx, d, sizeof d)) {
        printf("W-10 Start NICHT AUSGEFUEHRT - %s\n", d);
    } else {
        /* unabhaengig von der Sitzungslogik */
        s.programm = "hallo";
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_SETUP);
        s.programm = PSB_PROGRAMM_SHELL;
        s.skript_n = 0;
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_SETUP);
        s.skript_n = 9;
        s.cargo_pkg_version = "0.1.0";
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_SETUP);
        s.cargo_pkg_version = NULL;
        s.kopie_id = "..\\x";
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_PATH);
        s.kopie_id = KID;
        /* Arbeitskopie fehlt, ist eine Datei, ist ein Link: das Ziel bleibt unberuehrt */
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_PATH && strstr(d, "Arbeitskopie") != NULL);
        PRUEFE(Schreiben(kopie, "x"));
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_PATH);
        PRUEFE(DeleteFileW(kopie));
        PRUEFE(Junction(kopie, ziel) == 0);
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_PATH);
        PRUEFE(RemoveDirectoryW(kopie) && Existiert(ziel));
        /* Rechte der Arbeitskopie: ohne Eintrag fuer ihre Kennung und mit der einer anderen Kopie kein Start */
        PRUEFE(CreateDirectoryW(kopie, NULL));
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_PATH && strstr(d, "Kennung") != NULL);
        PRUEFE(RemoveDirectoryW(kopie) && KopieAnlegen(kopie, "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e50"));
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_PATH && strstr(d, "Kennung") != NULL);
        PRUEFE(RemoveDirectoryW(kopie) && KopieAnlegen(kopie, KID));
        /* offene Kette */
        PRUEFE(b.kette_oeffnen(b.ctx, KID, &w32, d, sizeof d) == PSB_OK);
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_STATE);
        PRUEFE(b.kette_schliessen(b.ctx, &w32, d, sizeof d) == PSB_OK);
        /* ueber der Grenze */
        s.prozesse = 3;
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_LIMIT);
        s.prozesse = 2;
        swprintf(p, MAX_PATH, L"%ls\\bleibt.txt", kopie);
        PRUEFE(Schreiben(p, "x"));
        /* alles in Ordnung: der Start kommt bis zum Container (hier ohne Profil, also E_START), auch zweimal */
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_START);
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_START);
        PRUEFE(Existiert(p));
        PRUEFE(MoveFileW(kopie, neu) == 1 && MoveFileW(neu, kopie) == 1);  /* nicht mehr festgehalten */
        /* nachweis nimmt keine Felder der Shell an, ein unbekanntes Profil startet nichts */
        s.profil = PSB_PROFIL_NACHWEIS;
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_SETUP);
        s.profil = (psb_profil)0;
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_SETUP);
        s.profil = (psb_profil)7;
        PRUEFE(b.starten(b.ctx, &s, &w32, d, sizeof d) == PSB_E_SETUP);
    }
    /* Probe ohne Containerprofil: keine Shell, mit Grund */
    PRUEFE(psb_win_shell_probe(&k, &kx, d, sizeof d) == 0 && d[0] != '\0');
    psb_win_frei(w);
    PRUEFE(sb_baum_leeren(arbeit, NULL, 1, d, sizeof d) == 1);
    PRUEFE(sb_baum_leeren(kopien, NULL, 1, d, sizeof d) == 1);
    swprintf(p, MAX_PATH, L"%ls\\Packages", ordner);
    PRUEFE(sb_baum_leeren(p, NULL, 1, d, sizeof d) == 1);
    PRUEFE(RemoveDirectoryW(pfad) && RemoveDirectoryW(ziel));
    printf("W-10 Profil shell geprueft\n");
}

static void TestEltern(void)
{
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0), h;
    PROCESSENTRY32W pe;
    DWORD eltern = 0;
    char f[256];
    PRUEFE(psb_win_eltern_pruefen(GetCurrentProcessId(), f, sizeof f) == NULL);
    PRUEFE(psb_win_eltern_pruefen(4, f, sizeof f) == NULL);
    if (snap == INVALID_HANDLE_VALUE) {
        return;
    }
    pe.dwSize = sizeof pe;
    if (Process32FirstW(snap, &pe)) {
        do {
            if (pe.th32ProcessID == GetCurrentProcessId()) {
                eltern = pe.th32ParentProcessID;
            }
        } while (Process32NextW(snap, &pe));
    }
    CloseHandle(snap);
    h = psb_win_eltern_pruefen(eltern, f, sizeof f);
    if (h == NULL) {
        printf("W-06 echter Elternprozess abgelehnt: %s\n", f);
    }
    PRUEFE(h != NULL);
    if (h != NULL) CloseHandle(h);
}

int main(void)
{
    wchar_t ordner[MAX_PATH];
    TestSha();
    TestDacl();
    TestKopieSid();
    TestPipeName();
    TestEltern();
    if (Arbeitsordner(ordner)) {
        TestProgramm(ordner);
        TestJournal(ordner);
        TestBaum(ordner);
        TestKette(ordner);
        TestRustKette(ordner);
        TestShell(ordner);
        PRUEFE(RemoveDirectoryW(ordner));
    } else {
        printf("W-04/W-05 NICHT AUSGEFUEHRT - Temp-Ordner nicht nutzbar\n");
    }
    printf("psb_win: %d Pruefungen, %d Fehler\n", g_geprueft, g_fehler);
    return g_fehler == 0 ? 0 : 1;
}
