/*
 * psb_win.c - Windows-Teil des Sandbox-Brokers (AP 3, Paket 3). Beschreibung: include/psb_win.h.
 */
#include "psb_win.h"

#include <aclapi.h>
#include <bcrypt.h>
#include <sddl.h>
#include <tlhelp32.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

#ifndef STATUS_SUCCESS
#define STATUS_SUCCESS ((NTSTATUS)0x00000000L)
#endif

static void Meldung(char *f, size_t n, const char *fmt, ...)
{
    va_list ap;
    if (f == NULL || n == 0) {
        return;
    }
    va_start(ap, fmt);
    vsnprintf(f, n, fmt, ap);
    va_end(ap);
}

/* ------------------------------------------------------------------------------------------ */
/* SHA-256                                                                                    */
/* ------------------------------------------------------------------------------------------ */
int psb_win_sha256(const void *d, size_t n, unsigned char aus[32])
{
    BCRYPT_ALG_HANDLE alg = NULL;
    BCRYPT_HASH_HANDLE h = NULL;
    int ok = 0;
    if (n > 0xFFFFFFFFu) {
        return 0;
    }
    if (BCryptOpenAlgorithmProvider(&alg, BCRYPT_SHA256_ALGORITHM, NULL, 0) != STATUS_SUCCESS) {
        return 0;
    }
    if (BCryptCreateHash(alg, &h, NULL, 0, NULL, 0, 0) == STATUS_SUCCESS &&
        (n == 0 || BCryptHashData(h, (PUCHAR)(ULONG_PTR)d, (ULONG)n, 0) == STATUS_SUCCESS) &&
        BCryptFinishHash(h, aus, 32, 0) == STATUS_SUCCESS) {
        ok = 1;
    }
    if (h != NULL) {
        BCryptDestroyHash(h);
    }
    BCryptCloseAlgorithmProvider(alg, 0);
    return ok;
}

/* ------------------------------------------------------------------------------------------ */
/* Pfade und Sicherheitsbeschreibungen (nur lesen)                                            */
/* ------------------------------------------------------------------------------------------ */
/* Kanonischer Pfad eines offenen Handles ohne \\?\-Praefix. 0 bei Fehler oder Netzpfad. */
static int KanonischerPfad(HANDLE h, wchar_t *aus, size_t n)
{
    wchar_t puffer[MAX_PATH + 8];
    DWORD l = GetFinalPathNameByHandleW(h, puffer, MAX_PATH + 8, FILE_NAME_NORMALIZED | VOLUME_NAME_DOS);
    const wchar_t *p = puffer;
    if (l == 0 || l >= MAX_PATH + 8) {
        return 0;
    }
    if (wcsncmp(p, L"\\\\?\\UNC\\", 8) == 0) {
        return 0;
    }
    if (wcsncmp(p, L"\\\\?\\", 4) == 0) {
        p += 4;
    }
    if (wcslen(p) >= n) {
        return 0;
    }
    wcscpy(aus, p);
    return 1;
}

static int IstAppContainerSid(PSID sid)
{
    static const SID_IDENTIFIER_AUTHORITY app = SECURITY_APP_PACKAGE_AUTHORITY;
    PSID_IDENTIFIER_AUTHORITY ia;
    if (sid == NULL || !IsValidSid(sid)) {
        return 1;   /* unklar: wie ein Treffer behandeln */
    }
    ia = GetSidIdentifierAuthority(sid);
    return ia != NULL && memcmp(ia->Value, app.Value, sizeof app.Value) == 0;
}

/* Gemeinsame Suche: 1 = kein erlaubender Eintrag aus maske fuer eine AppContainer-SID ausser erlaubt (darf NULL sein).
 * auch_vererbt = 1: auch Eintraege, die nur fuer Kinder gelten. *gefunden = 1: erlaubt hat Rechte am Objekt selbst. */
static int DaclSuchen(PACL dacl, int dacl_vorhanden, ACCESS_MASK maske, PSID erlaubt, int auch_vererbt, int *gefunden)
{
    ACL_SIZE_INFORMATION info;
    DWORD i;
    if (!dacl_vorhanden || dacl == NULL) {
        return 0;   /* keine DACL: jeder hat vollen Zugriff */
    }
    if (!GetAclInformation(dacl, &info, sizeof info, AclSizeInformation)) {
        return 0;
    }
    for (i = 0; i < info.AceCount; ++i) {
        ACE_HEADER *kopf = NULL;
        ACCESS_MASK m;
        PSID sid;
        if (!GetAce(dacl, i, (LPVOID *)&kopf) || kopf == NULL) {
            return 0;
        }
        if ((kopf->AceFlags & INHERIT_ONLY_ACE) && !auch_vererbt) {
            continue;
        }
        switch (kopf->AceType) {
        case ACCESS_ALLOWED_ACE_TYPE: {
            ACCESS_ALLOWED_ACE *a = (ACCESS_ALLOWED_ACE *)kopf;
            m = a->Mask;
            sid = (PSID)&a->SidStart;
            break;
        }
        case ACCESS_ALLOWED_CALLBACK_ACE_TYPE: {
            ACCESS_ALLOWED_CALLBACK_ACE *a = (ACCESS_ALLOWED_CALLBACK_ACE *)kopf;
            m = a->Mask;
            sid = (PSID)&a->SidStart;
            break;
        }
        case ACCESS_DENIED_ACE_TYPE:
        case ACCESS_DENIED_CALLBACK_ACE_TYPE:
            continue;   /* Verweigerungen schaden nicht */
        default:
            return 0;   /* unbekannte Art (Objekt-ACEs gibt es bei Dateien nicht): ablehnen */
        }
        if (!IstAppContainerSid(sid) || (maske != 0 && (m & maske) == 0)) {
            continue;
        }
        if (erlaubt == NULL || !EqualSid(sid, erlaubt)) {
            return 0;
        }
        if (!(kopf->AceFlags & INHERIT_ONLY_ACE)) {
            *gefunden = 1;
        }
    }
    return 1;
}

int psb_win_dacl_ohne_appcontainer(PACL dacl, int dacl_vorhanden, ACCESS_MASK maske)
{
    int gefunden = 0;
    return DaclSuchen(dacl, dacl_vorhanden, maske, NULL, 0, &gefunden);
}

int psb_win_dacl_nur_kopie(PACL dacl, int dacl_vorhanden, PSID sid)
{
    int gefunden = 0;
    return sid != NULL && DaclSuchen(dacl, dacl_vorhanden, 0, sid, 1, &gefunden) && gefunden;
}

int psb_win_kopie_sid(const char *kopie_id, psb_kopie_sid *aus)
{
    static SID_IDENTIFIER_AUTHORITY app = SECURITY_APP_PACKAGE_AUTHORITY;
    char text[64];
    unsigned char h[32];
    DWORD i;
    int n;
    memset(aus, 0, sizeof *aus);
    if (kopie_id == NULL || !psb_job_id_gueltig(kopie_id, strlen(kopie_id))) {
        return 0;
    }
    n = snprintf(text, sizeof text, "proxy-psb-kopie-v1:%s", kopie_id);
    if (n <= 0 || (size_t)n >= sizeof text || !psb_win_sha256(text, (size_t)n, h) || !InitializeSid(aus->wert, &app, 10)) {
        return 0;
    }
    *GetSidSubAuthority(aus->wert, 0) = 3;
    *GetSidSubAuthority(aus->wert, 1) = 1024;
    for (i = 0; i < 8; ++i) {
        const unsigned char *p = h + 4 * i;
        *GetSidSubAuthority(aus->wert, 2 + i) =
            (DWORD)p[0] | ((DWORD)p[1] << 8) | ((DWORD)p[2] << 16) | ((DWORD)p[3] << 24);
    }
    return 1;
}

static int DaclPruefen(HANDLE h, ACCESS_MASK maske, char *f, size_t fn, const char *was)
{
    PACL dacl = NULL;
    PSECURITY_DESCRIPTOR sd = NULL;
    DWORD r = GetSecurityInfo(h, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, NULL, NULL, &dacl, NULL, &sd);
    int ok;
    if (r != ERROR_SUCCESS) {
        Meldung(f, fn, "%s: Sicherheitsbeschreibung nicht lesbar (Fehler %lu)", was, (unsigned long)r);
        return 0;
    }
    ok = psb_win_dacl_ohne_appcontainer(dacl, 1, maske);
    LocalFree(sd);
    if (!ok) {
        Meldung(f, fn, "%s: AppContainer haben Rechte (oder DACL fehlt)", was);
    }
    return ok;
}

/* Oeffnet einen Ordner ohne Links zu folgen und prueft Art und kanonischen Pfad. */
static HANDLE OrdnerOeffnen(const wchar_t *pfad, char *f, size_t fn, const char *was)
{
    HANDLE h;
    BY_HANDLE_FILE_INFORMATION info;
    FILE_ATTRIBUTE_TAG_INFO tag;
    wchar_t kanon[MAX_PATH];
    h = CreateFileW(pfad, READ_CONTROL | FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL,
                    OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        Meldung(f, fn, "%s: nicht vorhanden oder nicht lesbar (Fehler %lu)", was, (unsigned long)GetLastError());
        return INVALID_HANDLE_VALUE;
    }
    if (!GetFileInformationByHandle(h, &info) ||
        !GetFileInformationByHandleEx(h, FileAttributeTagInfo, &tag, sizeof tag) ||
        (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) == 0 ||
        ((info.dwFileAttributes | tag.FileAttributes) & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
        Meldung(f, fn, "%s: kein Ordner oder ein Reparse Point", was);
        CloseHandle(h);
        return INVALID_HANDLE_VALUE;
    }
    if (!KanonischerPfad(h, kanon, MAX_PATH) || _wcsicmp(kanon, pfad) != 0) {
        Meldung(f, fn, "%s: kanonischer Pfad weicht ab (Link, Junction, 8.3-Name oder SUBST im Pfad)", was);
        CloseHandle(h);
        return INVALID_HANDLE_VALUE;
    }
    return h;
}

int psb_win_zustand_pruefen(const wchar_t *zustand_basis, char *f, size_t fn)
{
    HANDLE h = OrdnerOeffnen(zustand_basis, f, fn, "zustand_basis");
    int ok;
    if (h == INVALID_HANDLE_VALUE) {
        return 0;
    }
    ok = DaclPruefen(h, 0, f, fn, "zustand_basis");
    CloseHandle(h);
    return ok;
}

int psb_win_arbeit_pruefen(const wchar_t *arbeit_basis, char *f, size_t fn)
{
    HANDLE h;
    if (wcslen(arbeit_basis) + 1 + wcslen(PSB_LAUF_PRAEFIX) + PSB_JOB_ID_ZEICHEN > SB_PFAD_MAX) {
        Meldung(f, fn, "arbeit_basis zu lang fuer \\lauf_<job_id>");
        return 0;
    }
    h = OrdnerOeffnen(arbeit_basis, f, fn, "arbeit_basis");
    if (h == INVALID_HANDLE_VALUE) {
        return 0;
    }
    CloseHandle(h);
    return 1;
}

int psb_win_programm_oeffnen(const wchar_t *pfad, const wchar_t *acordner, HANDLE *aus, char *f, size_t fn)
{
    HANDLE h, ordner;
    BY_HANDLE_FILE_INFORMATION info;
    FILE_ATTRIBUTE_TAG_INFO tag;
    wchar_t kanon[MAX_PATH], eltern[MAX_PATH];
    wchar_t *trenner;
    *aus = INVALID_HANDLE_VALUE;
    if (!sb_pfad_gueltig(pfad) || sb_programm_verboten(pfad)) {
        Meldung(f, fn, "Programmpfad ungueltig oder verboten");
        return 0;
    }
    if (acordner != NULL && acordner[0] != L'\0' && sb_pfad_in(pfad, acordner)) {
        Meldung(f, fn, "Programm liegt im AppContainer-Profil");
        return 0;
    }
    /* Nur Lesen teilen: waehrend der Handle offen ist, kann niemand schreiben, loeschen oder
     * umbenennen. CreateProcessW oeffnet zum Lesen und Ausfuehren und ist damit vertraeglich. */
    h = CreateFileW(pfad, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        Meldung(f, fn, "Programm nicht lesbar (Fehler %lu)", (unsigned long)GetLastError());
        return 0;
    }
    if (GetFileType(h) != FILE_TYPE_DISK || !GetFileInformationByHandle(h, &info) ||
        !GetFileInformationByHandleEx(h, FileAttributeTagInfo, &tag, sizeof tag) ||
        (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0 ||
        ((info.dwFileAttributes | tag.FileAttributes) & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
        Meldung(f, fn, "Programm ist keine normale Datei oder ein Reparse Point");
        CloseHandle(h);
        return 0;
    }
    if (!KanonischerPfad(h, kanon, MAX_PATH) || _wcsicmp(kanon, pfad) != 0) {
        Meldung(f, fn, "kanonischer Programmpfad weicht ab (Link, Junction, 8.3-Name oder SUBST im Pfad)");
        CloseHandle(h);
        return 0;
    }
    if (!DaclPruefen(h, PSB_SCHREIBRECHTE, f, fn, "Programm")) {
        CloseHandle(h);
        return 0;
    }
    wcscpy(eltern, kanon);
    trenner = wcsrchr(eltern, L'\\');
    if (trenner == NULL || trenner - eltern < 3) {
        Meldung(f, fn, "Programm liegt in der Laufwerkswurzel");
        CloseHandle(h);
        return 0;
    }
    *trenner = L'\0';
    ordner = OrdnerOeffnen(eltern, f, fn, "Programmordner");
    if (ordner == INVALID_HANDLE_VALUE) {
        CloseHandle(h);
        return 0;
    }
    if (!DaclPruefen(ordner, PSB_SCHREIBRECHTE, f, fn, "Programmordner")) {
        CloseHandle(ordner);
        CloseHandle(h);
        return 0;
    }
    CloseHandle(ordner);
    *aus = h;
    return 1;
}

/* ------------------------------------------------------------------------------------------ */
/* Journal                                                                                    */
/* ------------------------------------------------------------------------------------------ */
int psb_win_journal_oeffnen(const wchar_t *zustand_basis, HANDLE *aus, char **text, size_t *n, int *vorhanden,
                            char *f, size_t fn)
{
    wchar_t pfad[MAX_PATH], kanon[MAX_PATH];
    HANDLE h;
    BY_HANDLE_FILE_INFORMATION info;
    FILE_ATTRIBUTE_TAG_INFO tag;
    LARGE_INTEGER groesse;
    char *puffer = NULL;
    DWORD gelesen = 0;
    *aus = INVALID_HANDLE_VALUE;
    *text = NULL;
    *n = 0;
    *vorhanden = 0;
    if (swprintf(pfad, MAX_PATH, L"%ls\\%ls", zustand_basis, PSB_JOURNAL_NAME) < 0) {
        Meldung(f, fn, "Journalpfad zu lang");
        return 0;
    }
    /* FILE_APPEND_DATA ohne FILE_WRITE_DATA: jeder Schreibvorgang geht ans Ende, Vorhandenes kann
     * ueber diesen Handle nicht ueberschrieben werden. Andere duerfen nur lesen.
     * psb/2 (S3-1 A): OPEN_EXISTING. Ein fehlendes Journal wird nie still neu angelegt; der Broker startet
     * dann im Modus ohne_journal, und nur journal_anlegen mit Freigabe legt es an. */
    h = CreateFileW(pfad, FILE_READ_DATA | FILE_READ_ATTRIBUTES | FILE_APPEND_DATA | SYNCHRONIZE | READ_CONTROL,
                    FILE_SHARE_READ, NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        DWORD e = GetLastError();
        if (e == ERROR_FILE_NOT_FOUND) {
            return 1;   /* fehlt: *vorhanden = 0 */
        }
        Meldung(f, fn, "Journal nicht oeffenbar (Fehler %lu; laeuft schon ein Broker?)", (unsigned long)e);
        return 0;
    }
    if (GetFileType(h) != FILE_TYPE_DISK || !GetFileInformationByHandle(h, &info) ||
        !GetFileInformationByHandleEx(h, FileAttributeTagInfo, &tag, sizeof tag) ||
        (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0 ||
        ((info.dwFileAttributes | tag.FileAttributes) & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
        Meldung(f, fn, "Journal ist keine normale Datei");
        goto fehler;
    }
    if (info.nNumberOfLinks != 1) {
        Meldung(f, fn, "Journal hat %lu harte Links", (unsigned long)info.nNumberOfLinks);
        goto fehler;
    }
    if (!KanonischerPfad(h, kanon, MAX_PATH) || _wcsicmp(kanon, pfad) != 0) {
        Meldung(f, fn, "kanonischer Journalpfad weicht ab");
        goto fehler;
    }
    if (!DaclPruefen(h, 0, f, fn, "Journal")) {
        goto fehler;
    }
    if (!GetFileSizeEx(h, &groesse) || groesse.QuadPart < 0 ||
        (unsigned long long)groesse.QuadPart > PSB_JOURNAL_MAX_BYTES) {
        Meldung(f, fn, "Journal groesser als %u Bytes", (unsigned)PSB_JOURNAL_MAX_BYTES);
        goto fehler;
    }
    if (groesse.QuadPart > 0) {
        puffer = (char *)malloc((size_t)groesse.QuadPart);
        if (puffer == NULL) {
            Meldung(f, fn, "kein Speicher");
            goto fehler;
        }
        if (!ReadFile(h, puffer, (DWORD)groesse.QuadPart, &gelesen, NULL) || gelesen != (DWORD)groesse.QuadPart) {
            Meldung(f, fn, "Journal nicht vollstaendig gelesen");
            goto fehler;
        }
    }
    *aus = h;
    *text = puffer;
    *n = gelesen;
    *vorhanden = 1;
    return 1;
fehler:
    free(puffer);
    CloseHandle(h);
    return 0;
}

int psb_win_journal_anlegen(const wchar_t *zustand_basis, HANDLE *journal, int archivieren, const char *zeile,
                            size_t n, char *f, size_t fn)
{
    wchar_t pfad[MAX_PATH], neu[MAX_PATH], archiv[MAX_PATH];
    SYSTEMTIME st;
    HANDLE h;
    char *p, *text = NULL;
    DWORD geschrieben = 0;
    size_t tn = 0;
    int ok, da = 0;
    if (n == 0 || n > PSB_JOURNAL_MAX_ZEILE || memchr(zeile, '\n', n) != NULL ||
        swprintf(pfad, MAX_PATH, L"%ls\\%ls", zustand_basis, PSB_JOURNAL_NAME) < 0 ||
        swprintf(neu, MAX_PATH, L"%ls\\%ls", zustand_basis, PSB_JOURNAL_NEU) < 0) {
        Meldung(f, fn, "Journalpfad zu lang oder Zeile ungueltig");
        return 0;
    }
    if (archivieren) {
        /* Altes Journal umbenennen, nie loeschen; vorhandene Archive werden nie ueberschrieben. */
        GetSystemTime(&st);
        if (swprintf(archiv, MAX_PATH, L"%ls\\jobs.archiv.%04u%02u%02uT%02u%02u%02u%03u.log", zustand_basis,
                     st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds) < 0) {
            Meldung(f, fn, "Archivpfad zu lang");
            return 0;
        }
        if (*journal != INVALID_HANDLE_VALUE && *journal != NULL) {
            CloseHandle(*journal);
            *journal = INVALID_HANDLE_VALUE;
        }
        if (!MoveFileExW(pfad, archiv, MOVEFILE_WRITE_THROUGH)) {
            Meldung(f, fn, "Journal nicht archivierbar (Fehler %lu)", (unsigned long)GetLastError());
            return 0;
        }
    }
    /* Reste eines abgebrochenen Versuchs: die Datei .neu ist nie massgeblich */
    if (!DeleteFileW(neu) && GetLastError() != ERROR_FILE_NOT_FOUND) {
        Meldung(f, fn, "alte Genesis-Datei nicht entfernbar (Fehler %lu)", (unsigned long)GetLastError());
        return 0;
    }
    h = CreateFileW(neu, GENERIC_WRITE, 0, NULL, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        Meldung(f, fn, "Genesis-Datei nicht anlegbar (Fehler %lu)", (unsigned long)GetLastError());
        return 0;
    }
    p = (char *)malloc(n + 1);
    ok = p != NULL;
    if (ok) {
        memcpy(p, zeile, n);
        p[n] = '\n';
        ok = WriteFile(h, p, (DWORD)(n + 1), &geschrieben, NULL) && geschrieben == (DWORD)(n + 1) &&
             FlushFileBuffers(h);
    }
    free(p);
    CloseHandle(h);
    /* Erst die vollstaendige, dauerhafte Datei kommt an ihren Platz; ein vorhandenes Journal bleibt
     * unangetastet (MoveFileEx ohne REPLACE_EXISTING scheitert dann). */
    if (!ok || !MoveFileExW(neu, pfad, MOVEFILE_WRITE_THROUGH)) {
        Meldung(f, fn, "Genesis nicht an ihren Platz gebracht (Fehler %lu)", (unsigned long)GetLastError());
        DeleteFileW(neu);
        return 0;
    }
    if (!psb_win_journal_oeffnen(zustand_basis, journal, &text, &tn, &da, f, fn)) {
        return 0;
    }
    ok = da && tn == n + 1 && text != NULL && memcmp(text, zeile, n) == 0;
    free(text);
    if (!ok) {
        Meldung(f, fn, "Journal nach der Genesis weicht ab");
        CloseHandle(*journal);
        *journal = INVALID_HANDLE_VALUE;
    }
    return ok;
}

HANDLE psb_win_sperre(const wchar_t *zustand_basis, char *f, size_t fn)
{
    wchar_t pfad[MAX_PATH];
    HANDLE h;
    if (swprintf(pfad, MAX_PATH, L"%ls\\%ls", zustand_basis, PSB_SPERRE_NAME) < 0) {
        Meldung(f, fn, "Sperrpfad zu lang");
        return INVALID_HANDLE_VALUE;
    }
    /* Ohne Freigabe fuer andere und mit Loeschen beim Schliessen: solange ein Broker laeuft, scheitert jeder
     * zweite mit ERROR_SHARING_VIOLATION, auch im Modus ohne_journal (dann gibt es keinen Journal-Handle). */
    h = CreateFileW(pfad, GENERIC_READ | GENERIC_WRITE | DELETE, 0, NULL, OPEN_ALWAYS,
                    FILE_ATTRIBUTE_NORMAL | FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        Meldung(f, fn, "Broker-Sperre nicht erhalten (Fehler %lu; laeuft schon ein Broker?)",
                (unsigned long)GetLastError());
    }
    return h;
}

int psb_win_ort(const wchar_t *zustand_basis, char aus[PSB_ORT_ZEICHEN + 1])
{
    HANDLE h = CreateFileW(zustand_basis, FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                           NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    FILE_ID_INFO id;
    char hex[33];
    int ok;
    aus[0] = '\0';
    if (h == INVALID_HANDLE_VALUE) {
        return 0;
    }
    ok = GetFileInformationByHandleEx(h, FileIdInfo, &id, sizeof id);
    CloseHandle(h);
    if (!ok) {
        return 0;
    }
    psb_hex(id.FileId.Identifier, sizeof id.FileId.Identifier, hex);
    snprintf(aus, PSB_ORT_ZEICHEN + 1, "vol:%016llx:id:%s", (unsigned long long)id.VolumeSerialNumber, hex);
    return 1;
}

int psb_win_journal_anhaengen(HANDLE h, const char *zeile, size_t n)
{
    char *p;
    DWORD geschrieben = 0;
    int ok;
    if (n == 0 || n > PSB_JOURNAL_MAX_ZEILE || memchr(zeile, '\n', n) != NULL) {
        return 0;
    }
    p = (char *)malloc(n + 1);
    if (p == NULL) {
        return 0;
    }
    memcpy(p, zeile, n);
    p[n] = '\n';
    ok = WriteFile(h, p, (DWORD)(n + 1), &geschrieben, NULL) && geschrieben == (DWORD)(n + 1) && FlushFileBuffers(h);
    free(p);
    return ok;
}

/* ------------------------------------------------------------------------------------------ */
/* Backend                                                                                    */
/* ------------------------------------------------------------------------------------------ */
struct psb_win {
    const sb_konfig *k;
    const sb_kontext *kx;
    HANDLE journal;
    HANDLE eltern;
    HANDLE fertig;            /* manuell zurueckgesetzt */
    HANDLE arbeiter;
    sb_lauf *lauf;
    sb_ergebnis erg;
    ULONGLONG start_ms, ende_ms;
    psb_broker *br;
    /* AP 4: Kette */
    HANDLE kette_h;                        /* Ordner, ohne FILE_SHARE_DELETE offen gehalten */
    wchar_t kette_name[64];                /* kette_<id> (Eintrag in arbeit_basis) */
    wchar_t kette_ordner[MAX_PATH];        /* wie konfiguriert: arbeit_basis\kette_<id> */
    wchar_t kette_kanonisch[MAX_PATH];     /* kanonischer Pfad des Ordners */
    char lese_name[PSB_NAME_BYTES + 1];    /* letzte gelesene Datei (zwischengespeichert bis zum naechsten Start) */
    unsigned char *lese_daten;
    size_t lese_n;
    char lese_sha[65];
    /* ADR-048 */
    int shell;                             /* der laufende Auftrag hat das Profil shell */
    HANDLE kopie_h;                        /* Arbeitskopie, waehrend des Laufs ohne FILE_SHARE_DELETE offen */
};

static int B_Journal(void *ctx, const char *zeile, size_t n)
{
    psb_win *w = (psb_win *)ctx;
    if (w->journal == INVALID_HANDLE_VALUE || w->journal == NULL) {
        return 0;
    }
    return psb_win_journal_anhaengen(w->journal, zeile, n);
}

static int B_Anlegen(void *ctx, int archivieren, const char *zeile, size_t n)
{
    psb_win *w = (psb_win *)ctx;
    char f[256];
    if (!psb_win_journal_anlegen(w->k->zustand_basis, &w->journal, archivieren, zeile, n, f, sizeof f)) {
        fprintf(stderr, "psb: Genesis: %s\n", f);
        fflush(stderr);
        return 0;
    }
    return 1;
}

static void B_Ort(void *ctx, char aus[PSB_ORT_ZEICHEN + 1])
{
    psb_win *w = (psb_win *)ctx;
    if (!psb_win_ort(w->k->zustand_basis, aus)) {
        aus[0] = '\0';
    }
}

static int B_Zufall(void *ctx, unsigned char *aus, size_t n)
{
    (void)ctx;
    return n <= 0xFFFFFFFFu && BCryptGenRandom(NULL, aus, (ULONG)n, BCRYPT_USE_SYSTEM_PREFERRED_RNG) == STATUS_SUCCESS;
}

static void B_Sha(void *ctx, const void *d, size_t n, unsigned char aus[32])
{
    (void)ctx;
    if (!psb_win_sha256(d, n, aus)) {
        /* Ohne Hash keine gueltige Kette: sofort beenden. Laufende Prozesse beendet KILL_ON_JOB_CLOSE,
         * das Journal fuehrt beim naechsten Start in den Modus recovery. */
        fprintf(stderr, "psb: SHA-256 nicht verfuegbar - Broker beendet sich\n");
        fflush(stderr);
        ExitProcess(70);
    }
}

static void B_Zeit(void *ctx, char aus[32])
{
    SYSTEMTIME st;
    char puffer[64];
    (void)ctx;
    GetSystemTime(&st);
    /* Werte begrenzt, damit die Laenge feststeht: genau 24 Zeichen */
    snprintf(puffer, sizeof puffer, "%04u-%02u-%02uT%02u:%02u:%02u.%03uZ", (unsigned)(st.wYear % 10000u),
             (unsigned)(st.wMonth % 100u), (unsigned)(st.wDay % 100u), (unsigned)(st.wHour % 100u),
             (unsigned)(st.wMinute % 100u), (unsigned)(st.wSecond % 100u), (unsigned)(st.wMilliseconds % 1000u));
    memcpy(aus, puffer, 24);
    aus[24] = '\0';
}

static DWORD WINAPI Arbeiter(LPVOID p)
{
    psb_win *w = (psb_win *)p;
    sb_lauf_warten(w->lauf, &w->erg);
    w->ende_ms = GetTickCount64();
    SetEvent(w->fertig);
    return 0;
}

/* Paketordner des Containers (...\Packages\<Name>). 1 = Lage wie von Windows angelegt. */
static int PaketOrdner(const sb_kontext *kx, wchar_t paket[MAX_PATH])
{
    wchar_t endung[MAX_PATH];
    size_t l, e;
    if (kx->container_name[0] == L'\0' || swprintf(endung, MAX_PATH, L"\\Packages\\%ls\\AC", kx->container_name) < 0) {
        return 0;
    }
    l = wcslen(kx->acordner);
    e = wcslen(endung);
    if (l <= e || l >= MAX_PATH || _wcsicmp(kx->acordner + l - e, endung) != 0) {
        return 0;
    }
    wmemcpy(paket, kx->acordner, l - 3);
    paket[l - 3] = L'\0';
    return 1;
}

/* Kanonischer Pfad eines Ordners, Links werden verfolgt. */
static int KanonischerOrdner(const wchar_t *pfad, wchar_t aus[MAX_PATH])
{
    HANDLE h = CreateFileW(pfad, FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                           OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    int ok;
    if (h == INVALID_HANDLE_VALUE) {
        return 0;
    }
    ok = KanonischerPfad(h, aus, MAX_PATH);
    CloseHandle(h);
    return ok;
}

/* Vor dem Loeschen unter <AC>: Der Container schreibt im Paketordner. Ersetzte er <AC> oder den Paketordner durch einen
 * Link, loeschte der Broker am Ziel des Links. Packages selbst gehoert dem Benutzer und darf umgeleitet sein. */
static int PaketEcht(const sb_kontext *kx, char *f, size_t fn)
{
    wchar_t paket[MAX_PATH], packages[MAX_PATH], soll[MAX_PATH], ist[MAX_PATH];
    if (!PaketOrdner(kx, paket)) {
        return 1;   /* nur in Unit-Tests: sb_umgebungswerte_ermitteln verlangt diese Lage */
    }
    wcscpy(packages, paket);
    *wcsrchr(packages, L'\\') = L'\0';
    if (!KanonischerOrdner(packages, soll) || !KanonischerOrdner(kx->acordner, ist) ||
        wcslen(soll) + wcslen(kx->container_name) + 5 > MAX_PATH) {
        Meldung(f, fn, "Paketordner des Containers nicht pruefbar");
        return 0;
    }
    wcscat(soll, L"\\");
    wcscat(soll, kx->container_name);
    wcscat(soll, L"\\AC");
    if (_wcsicmp(soll, ist) != 0) {
        Meldung(f, fn, "Paketordner des Containers ist durch einen Link ersetzt; nichts geloescht");
        return 0;
    }
    return 1;
}

/* SB-7 (Weg A) und SB-4: entfernt alles, was fruehere Laeufe hinterlassen haben, ohne Reparse Points
 * zu folgen. <AC>\Temp wird geleert (ausser dem Eintrag, der arbeit_basis enthaelt). arbeit_basis wird
 * geleert, wenn es im Profilordner des Containers liegt; sonst werden nur lauf_*-Ordner entfernt und
 * jeder andere Eintrag gilt als Rest. 1 = nichts mehr uebrig. Nur aufrufen, wenn kein Lauf aktiv ist. */
int psb_win_aufraeumen(const sb_konfig *k, const sb_kontext *kx, const wchar_t *behalten, char *f, size_t fn)
{
    const wchar_t *arbeit = k->arbeit_basis;
    const wchar_t *temp = kx->actemp;
    wchar_t ausser[MAX_PATH], muster[MAX_PATH + 4], pfad[MAX_PATH];
    const wchar_t *ausser_p = NULL;
    WIN32_FIND_DATAW d;
    HANDLE h;
    int ok = 1;
    if (!PaketEcht(kx, f, fn)) {
        return 0;
    }
    if (temp[0] != L'\0') {
        size_t lt = wcslen(temp);
        if (sb_pfad_in(arbeit, temp) && wcslen(arbeit) > lt) {
            const wchar_t *rest = arbeit + lt + 1;
            size_t n = wcscspn(rest, L"\\");
            if (n == 0 || n >= MAX_PATH) {
                Meldung(f, fn, "arbeit_basis in <AC>\\Temp nicht bestimmbar");
                return 0;
            }
            wmemcpy(ausser, rest, n);
            ausser[n] = L'\0';
            ausser_p = ausser;
        }
        if (!sb_baum_leeren(temp, ausser_p, 0, f, fn)) {
            return 0;
        }
    }
    if (kx->acordner[0] != L'\0' && sb_pfad_in(arbeit, kx->acordner)) {
        return sb_baum_leeren(arbeit, behalten, 0, f, fn);
    }
    if (swprintf(muster, MAX_PATH + 4, L"%ls\\*", arbeit) < 0) {
        Meldung(f, fn, "arbeit_basis zu lang");
        return 0;
    }
    h = FindFirstFileExW(muster, FindExInfoBasic, &d, FindExSearchNameMatch, NULL, 0);
    if (h == INVALID_HANDLE_VALUE) {
        DWORD e = GetLastError();
        if (e == ERROR_FILE_NOT_FOUND) {
            return 1;
        }
        Meldung(f, fn, "arbeit_basis nicht lesbar (Fehler %lu)", (unsigned long)e);
        return 0;
    }
    do {
        if (wcscmp(d.cFileName, L".") == 0 || wcscmp(d.cFileName, L"..") == 0 ||
            (behalten != NULL && wcscmp(d.cFileName, behalten) == 0)) {
            continue;
        }
        if (wcsncmp(d.cFileName, PSB_LAUF_PRAEFIX, wcslen(PSB_LAUF_PRAEFIX)) != 0 &&
            wcsncmp(d.cFileName, PSB_KETTE_PRAEFIX, wcslen(PSB_KETTE_PRAEFIX)) != 0) {
            Meldung(f, fn, "unbekannter Eintrag in arbeit_basis: %.60ls", d.cFileName);
            ok = 0;
            break;
        }
        if (swprintf(pfad, MAX_PATH, L"%ls\\%ls", arbeit, d.cFileName) < 0 || !sb_baum_leeren(pfad, NULL, 1, f, fn)) {
            ok = 0;
            break;
        }
    } while (FindNextFileW(h, &d));
    FindClose(h);
    return ok;
}

/* ------------------------------------------------------------------------------------------ */
/* ADR-048: Profil shell                                                                      */
/* ------------------------------------------------------------------------------------------ */
/* Entfernt in ordner alles ausser den Ordnern aus geruest; sie bleiben, ihr Inhalt nicht. halten (darf NULL sein): Name
 * aus geruest, den diese Funktion nicht anfasst. Ein Link mit einem Namen aus geruest wird entfernt, nie betreten. */
static int GeruestLeeren(const wchar_t *ordner, const wchar_t *const *geruest, size_t n, const wchar_t *halten, char *f,
                         size_t fn)
{
    wchar_t p[MAX_PATH + 4];
    wchar_t *lang;
    WIN32_FIND_DATAW d;
    HANDLE h;
    int ok = 1;
    if (swprintf(p, MAX_PATH + 4, L"%ls\\*", ordner) < 0) {
        Meldung(f, fn, "Paketordner: Pfad zu lang");
        return 0;
    }
    h = FindFirstFileExW(p, FindExInfoBasic, &d, FindExSearchNameMatch, NULL, 0);
    if (h == INVALID_HANDLE_VALUE) {
        Meldung(f, fn, "Paketordner nicht lesbar (Fehler %lu)", (unsigned long)GetLastError());
        return 0;
    }
    /* Namen bis 255 Zeichen: der ganze Pfad kann laenger als MAX_PATH sein */
    lang = (wchar_t *)calloc(2 * MAX_PATH + 8, sizeof(wchar_t));
    ok = lang != NULL;
    while (ok) {
        const int echt = (d.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) && !(d.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT);
        int bleibt = 0;
        size_t i;
        for (i = 0; echt && i < n; ++i) {
            bleibt = bleibt || _wcsicmp(d.cFileName, geruest[i]) == 0;
        }
        if (wcscmp(d.cFileName, L".") != 0 && wcscmp(d.cFileName, L"..") != 0 &&
            !(bleibt && halten != NULL && _wcsicmp(d.cFileName, halten) == 0)) {
            ok = swprintf(lang, 2 * MAX_PATH + 8, L"\\\\?\\%ls\\%ls", ordner, d.cFileName) > 0 &&
                 sb_baum_leeren(lang, NULL, !bleibt, f, fn);
        }
        if (!FindNextFileW(h, &d)) {
            break;
        }
    }
    if (lang == NULL) {
        Meldung(f, fn, "kein Speicher");
    }
    free(lang);
    FindClose(h);
    return ok;
}

int psb_win_shell_aufraeumen(const sb_konfig *k, const sb_kontext *kx, int nach_lauf, char *f, size_t fn)
{
    /* was Windows mit einem AppContainer-Profil anlegt oder fuer Paketdaten vorsieht */
    static const wchar_t *const im_paket[] = {L"AC",          L"AppData",      L"LocalCache", L"LocalState",
                                              L"RoamingState", L"Settings",     L"SystemAppData", L"TempState"};
    static const wchar_t *const im_ac[] = {L"Temp", L"INetCache", L"INetCookies", L"INetHistory"};
    wchar_t paket[MAX_PATH];
    DWORD attr;
    if (!PaketOrdner(kx, paket)) {
        Meldung(f, fn, "Paketordner des Containers nicht bestimmbar");
        return 0;
    }
    if (!PaketEcht(kx, f, fn) ||
        !GeruestLeeren(paket, im_paket, sizeof im_paket / sizeof im_paket[0], L"AC", f, fn) ||
        !GeruestLeeren(kx->acordner, im_ac, sizeof im_ac / sizeof im_ac[0], L"Temp", f, fn)) {
        return 0;
    }
    /* war Temp ein Link oder eine Datei, ist der Eintrag jetzt weg; die Rechte erbt der neue Ordner von <AC> */
    attr = GetFileAttributesW(kx->actemp);
    if (attr == INVALID_FILE_ATTRIBUTES && !CreateDirectoryW(kx->actemp, NULL)) {
        Meldung(f, fn, "<AC>\\Temp nicht wiederhergestellt (Fehler %lu)", (unsigned long)GetLastError());
        return 0;
    }
    /* Vor dem Lauf war arbeit_basis leer (psb_win_aufraeumen), also stammt danach jeder Eintrag aus ihm, auch ein fremder
     * Name. Ohne vorherigen Lauf bleibt ein fremder Eintrag ein Fehler: er kann dem Benutzer gehoeren. */
    return (!nach_lauf || sb_baum_leeren(k->arbeit_basis, NULL, 0, f, fn)) && psb_win_aufraeumen(k, kx, NULL, f, fn);
}

int psb_win_shell_pruefen(const sb_konfig *k, const sb_kontext *kx, char *f, size_t fn)
{
    const wchar_t *wert = k->shell.pfade;
    wchar_t p[MAX_PATH], paket[MAX_PATH];
    HANDLE h;
    int frei;
    if (!k->shell.vorhanden) {
        Meldung(f, fn, "nicht konfiguriert");
        return 0;
    }
    if (wcslen(k->shell.kopie_basis) + 1 + wcslen(PSB_KOPIE_PRAEFIX) + PSB_JOB_ID_ZEICHEN > SB_PFAD_MAX) {
        Meldung(f, fn, "shell.kopie_basis zu lang");
        return 0;
    }
    if (kx->actemp[0] == L'\0' || !PaketOrdner(kx, paket)) {
        Meldung(f, fn, "Paketordner des Containers nicht bestimmbar");
        return 0;
    }
    if (sb_pfad_in(k->shell.kopie_basis, paket) || sb_pfad_in(paket, k->shell.kopie_basis)) {
        Meldung(f, fn, "shell.kopie_basis liegt im Paketordner des Containers; der Broker leert ihn vor jedem Start");
        return 0;
    }
    if (sb_pfad_in(paket, k->arbeit_basis) ||
        (sb_pfad_in(k->arbeit_basis, paket) && !sb_pfad_in(k->arbeit_basis, kx->actemp))) {
        Meldung(f, fn, "arbeit_basis liegt im Paketordner des Containers neben <AC>\\Temp");
        return 0;
    }
    h = OrdnerOeffnen(k->shell.kopie_basis, f, fn, "shell.kopie_basis");
    if (h == INVALID_HANDLE_VALUE) {
        return 0;
    }
    /* sonst koennte jeder Lauf neben den Arbeitskopien schreiben oder eine fremde umbenennen */
    frei = DaclPruefen(h, PSB_SCHREIBRECHTE, f, fn, "shell.kopie_basis");
    CloseHandle(h);
    if (!frei) {
        return 0;
    }
    for (;;) {
        size_t l = wcscspn(wert, L";");
        int ok;
        if (l == 0 || l >= MAX_PATH) {
            Meldung(f, fn, "shell.pfade ungueltig");
            return 0;
        }
        wmemcpy(p, wert, l);
        p[l] = L'\0';
        if (sb_pfad_in(p, kx->acordner)) {
            Meldung(f, fn, "Ordner aus shell.pfade liegt im AppContainer-Profil");
            return 0;
        }
        h = OrdnerOeffnen(p, f, fn, "Ordner aus shell.pfade");
        if (h == INVALID_HANDLE_VALUE) {
            return 0;
        }
        ok = DaclPruefen(h, PSB_SCHREIBRECHTE, f, fn, "Ordner aus shell.pfade");
        CloseHandle(h);
        if (!ok) {
            return 0;
        }
        if (wert[l] == L'\0') {
            return 1;
        }
        wert += l + 1;
    }
}

int psb_win_shell_probe(const sb_konfig *k, const sb_kontext *kx, char *f, size_t fn)
{
    /* Gelingt eine Umleitung nicht, laeuft das naechste Kommando nicht: 42 heisst, dass beide gelangen. */
    static const wchar_t *const zeile[] = {L"/d", L"/c", L"type", L"NUL&&echo", L"x>NUL&&exit", L"42"};
    wchar_t cmd[MAX_PATH];
    sb_auftrag a;
    sb_ergebnis e;
    size_t i;
    int ok;
    if (!sb_shell_programm(cmd, MAX_PATH) || !sb_konfig_auftrag_shell(k, &a, cmd, k->arbeit_basis)) {
        Meldung(f, fn, "cmd.exe nicht bestimmbar");
        return 0;
    }
    for (i = 0; i < sizeof zeile / sizeof zeile[0]; ++i) {
        a.argumente[i] = zeile[i];
    }
    a.wandzeit_ms = a.wandzeit_ms > 30000 ? 30000 : a.wandzeit_ms;
    if (!sb_auftrag_pruefen(k, &a, f, fn)) {
        return 0;
    }
    sb_ausfuehren(kx, &a, &e);
    ok = e.gestartet && e.ende == SB_ENDE_NORMAL && e.exitcode == 42 && e.alle_beendet;
    if (!e.gestartet) {
        Meldung(f, fn, "cmd.exe startet im Container nicht (%s, Fehler %lu)",
                e.startstelle != NULL ? e.startstelle : "Start", (unsigned long)e.startfehler);
    } else if (!ok) {
        Meldung(f, fn, "NUL geht im Container nicht auf (Ende %d, Exit %lu); Einrichtung fehlt", (int)e.ende,
                (unsigned long)e.exitcode);
    }
    sb_ergebnis_frei(&e);
    return ok;
}

/* Legt den Laufordner <arbeit_basis>\lauf_<job_id> an. Er muss neu sein. */
static psb_code LaufordnerAnlegen(const psb_win *w, const char *job_id, wchar_t ordner[MAX_PATH], uint32_t *win32,
                                  char *detail, size_t dn)
{
    size_t l, i;
    if (swprintf(ordner, MAX_PATH, L"%ls\\%ls", w->k->arbeit_basis, PSB_LAUF_PRAEFIX) < 0) {
        Meldung(detail, dn, "Laufordner zu lang");
        return PSB_E_SETUP;
    }
    l = wcslen(ordner);
    for (i = 0; i < PSB_JOB_ID_ZEICHEN && l + 1 < MAX_PATH; ++i) {
        ordner[l++] = (wchar_t)(unsigned char)job_id[i];
    }
    ordner[l] = L'\0';
    if (!sb_pfad_gueltig(ordner) || !CreateDirectoryW(ordner, NULL)) {
        *win32 = GetLastError();
        Meldung(detail, dn, "Laufordner nicht angelegt");
        return PSB_E_SETUP;
    }
    return PSB_OK;
}

/* Prueft die Arbeitskopie und haelt sie offen: ohne FILE_SHARE_DELETE kann sie waehrend des Laufs niemand
 * umbenennen, loeschen oder durch einen Link ersetzen. Der Broker legt sie nicht an und loescht sie nie. */
static int KopieOeffnen(psb_win *w, const char *kopie_id, wchar_t ordner[MAX_PATH], psb_kopie_sid *sid, char *f, size_t fn)
{
    wchar_t id[PSB_JOB_ID_ZEICHEN + 1];
    HANDLE h, pruef;
    PACL dacl = NULL;
    PSECURITY_DESCRIPTOR sd = NULL;
    DWORD r;
    size_t i;
    int nur;
    if (kopie_id == NULL || !psb_job_id_gueltig(kopie_id, strlen(kopie_id))) {
        Meldung(f, fn, "kopie_id ungueltig");
        return 0;
    }
    if (!psb_win_kopie_sid(kopie_id, sid)) {
        Meldung(f, fn, "Kennung der Arbeitskopie nicht berechenbar");
        return 0;
    }
    for (i = 0; i <= PSB_JOB_ID_ZEICHEN; ++i) {
        id[i] = (wchar_t)(unsigned char)kopie_id[i];
    }
    if (swprintf(ordner, MAX_PATH, L"%ls\\%ls%ls", w->k->shell.kopie_basis, PSB_KOPIE_PRAEFIX, id) < 0 ||
        !sb_pfad_gueltig(ordner)) {
        Meldung(f, fn, "Arbeitskopie: Pfad zu lang");
        return 0;
    }
    /* erst festhalten, dann pruefen. FILE_LIST_DIRECTORY ist noetig: ein Handle nur fuer Attribute nimmt nicht
     * an der Freigabepruefung teil und schuetzt den Namen nicht. */
    h = CreateFileW(ordner, FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE, FILE_SHARE_READ | FILE_SHARE_WRITE,
                    NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        Meldung(f, fn, "Arbeitskopie fehlt oder ist nicht oeffenbar (Fehler %lu)", (unsigned long)GetLastError());
        return 0;
    }
    pruef = OrdnerOeffnen(ordner, f, fn, "Arbeitskopie");
    if (pruef == INVALID_HANDLE_VALUE) {
        CloseHandle(h);
        return 0;
    }
    r = GetSecurityInfo(pruef, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, NULL, NULL, &dacl, NULL, &sd);
    nur = r == ERROR_SUCCESS && psb_win_dacl_nur_kopie(dacl, 1, sid->wert);
    if (r == ERROR_SUCCESS) {
        LocalFree(sd);
    }
    CloseHandle(pruef);
    if (!nur) {
        Meldung(f, fn, "Arbeitskopie: Rechte muessen unter den AppContainern genau ihrer Kennung gehoeren");
        CloseHandle(h);
        return 0;
    }
    w->kopie_h = h;
    return 1;
}

static void KopieSchliessen(psb_win *w)
{
    if (w->kopie_h != NULL) {
        CloseHandle(w->kopie_h);
        w->kopie_h = NULL;
    }
}

static psb_code LaufBeginnen(psb_win *w, const sb_auftrag *a, uint32_t *win32, char *detail, size_t dn);

static psb_code ShellStarten(psb_win *w, const psb_start_auftrag *s, uint32_t *win32, char *detail, size_t dn)
{
    wchar_t cmd[MAX_PATH], kopie[MAX_PATH], lauf[MAX_PATH], skript[MAX_PATH];
    psb_kopie_sid kennung;
    HANDLE h;
    DWORD n = 0;
    sb_auftrag a;
    char f[256];
    psb_code c;
    int ok;
    /* unabhaengig von der Sitzungslogik (fail closed) */
    if (strcmp(s->programm, PSB_PROGRAMM_SHELL) != 0 || s->argc != 0 || s->cargo_pkg_version != NULL ||
        s->cargo_manifest_dir != NULL || s->skript == NULL || s->skript_n == 0 || s->skript_n > PSB_MAX_STUECK) {
        Meldung(detail, dn, "Auftrag im Profil shell ungueltig");
        return PSB_E_SETUP;
    }
    if (s->kette_id != NULL || w->kette_h != NULL) {
        Meldung(detail, dn, "Profil shell nicht bei offener Kette");
        return PSB_E_STATE;
    }
    if (!sb_shell_programm(cmd, MAX_PATH) || !sb_konfig_auftrag_shell(w->k, &a, cmd, NULL)) {
        Meldung(detail, dn, "Profil shell nicht konfiguriert");
        return PSB_E_SETUP;
    }
    a.wandzeit_ms = s->wandzeit_ms;
    a.cpu_ms = s->cpu_ms;
    a.prozesse = s->prozesse;
    a.speicher_prozess = (SIZE_T)s->speicher_prozess_mb * SB_MB;
    a.speicher_job = (SIZE_T)s->speicher_job_mb * SB_MB;
    a.warten = s->warten_job ? SB_WARTEN_JOB : SB_WARTEN_HAUPTPROZESS;
    /* Ordner vor jedem Start erneut pruefen, wie die Programme der Allowlist */
    if (!psb_win_shell_pruefen(w->k, w->kx, f, sizeof f)) {
        Meldung(detail, dn, "%s", f);
        return PSB_E_PATH;
    }
    if (!psb_win_shell_aufraeumen(w->k, w->kx, 0, f, sizeof f)) {
        Meldung(detail, dn, "Rest frueherer Laeufe: %s", f);
        return PSB_E_SETUP;
    }
    if (!KopieOeffnen(w, s->kopie_id, kopie, &kennung, f, sizeof f)) {
        Meldung(detail, dn, "%s", f);
        return PSB_E_PATH;
    }
    c = LaufordnerAnlegen(w, s->job_id, lauf, win32, detail, dn);
    if (c != PSB_OK) {
        KopieSchliessen(w);
        return c;
    }
    if (swprintf(skript, MAX_PATH, L"%ls\\%ls", lauf, PSB_SKRIPT_NAME) < 0) {
        Meldung(detail, dn, "Skriptpfad zu lang");
        KopieSchliessen(w);
        return PSB_E_SETUP;
    }
    h = CreateFileW(skript, GENERIC_WRITE, 0, NULL, CREATE_NEW, FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
                    NULL);
    ok = h != INVALID_HANDLE_VALUE && WriteFile(h, s->skript, (DWORD)s->skript_n, &n, NULL) && n == (DWORD)s->skript_n;
    if (!ok) {
        *win32 = GetLastError();
    }
    if (h != INVALID_HANDLE_VALUE) {
        CloseHandle(h);
    }
    if (!ok) {
        Meldung(detail, dn, "Skript nicht geschrieben");
        KopieSchliessen(w);
        return PSB_E_SETUP;
    }
    a.argumente[0] = L"/d";
    a.argumente[1] = L"/c";
    /* "call" ist noetig: ohne es loest cmd.exe den vollen Pfad ab der Wurzel des Laufwerks auf. Die darf der
     * Container nicht auflisten, und der Start endet mit "Access is denied" (CI-Lauf 52891065162). */
    a.argumente[2] = L"call";
    a.argumente[3] = skript;
    a.ordner = kopie;
    a.platte_auch = lauf;
    a.faehigkeit = kennung.wert;
    /* cmd.exe zerlegt den Pfad selbst. arbeit_basis kommt aus der Konfiguration; Sonderzeichen darin lehnt der
     * Broker ab, statt sie zu maskieren. Leerzeichen sind erlaubt: die Zeile beginnt mit call,
     * also behaelt cmd /c die Anfuehrungszeichen um den Pfad. */
    if (wcspbrk(skript, L"&()^%!=,;'`~+@[]{}") != NULL) {
        Meldung(detail, dn, "arbeit_basis enthaelt Zeichen, die cmd.exe auswertet");
        KopieSchliessen(w);
        return PSB_E_PATH;
    }
    w->shell = 1;
    c = LaufBeginnen(w, &a, win32, detail, dn);
    if (c != PSB_OK) {
        w->shell = 0;
        KopieSchliessen(w);
    }
    return c;
}

static wchar_t *Breit(const char *utf8)
{
    int n = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, utf8, -1, NULL, 0);
    wchar_t *w;
    if (n <= 0) {
        return NULL;
    }
    w = (wchar_t *)calloc((size_t)n, sizeof(wchar_t));
    if (w != NULL && MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, utf8, -1, w, n) != n) {
        free(w);
        return NULL;
    }
    return w;
}

/* ------------------------------------------------------------------------------------------ */
/* AP 4: Kette (Arbeitsordner ueber mehrere Auftraege)                                        */
/* ------------------------------------------------------------------------------------------ */
static void LeseVergessen(psb_win *w)
{
    free(w->lese_daten);
    w->lese_daten = NULL;
    w->lese_n = 0;
    w->lese_name[0] = '\0';
    w->lese_sha[0] = '\0';
}

/* innen liegt echt unter aussen (kanonische Pfade, ohne Ruecksicht auf Gross-/Kleinschreibung) */
static int Unter(const wchar_t *innen, const wchar_t *aussen)
{
    size_t la = wcslen(aussen);
    return wcslen(innen) > la + 1 && _wcsnicmp(innen, aussen, la) == 0 && innen[la] == L'\\';
}

/* Eintrag pruefen: kein Reparse Point, Typ wie verlangt, bei Dateien genau ein Name. */
static int EintragPruefen(HANDLE h, int ordner, BY_HANDLE_FILE_INFORMATION *bi, char *f, size_t fn)
{
    if (!GetFileInformationByHandle(h, bi)) {
        Meldung(f, fn, "Dateiinformation nicht lesbar (Fehler %lu)", (unsigned long)GetLastError());
        return 0;
    }
    if ((bi->dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
        Meldung(f, fn, "Reparse Point abgelehnt");
        return 0;
    }
    if (ordner != ((bi->dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0)) {
        Meldung(f, fn, ordner ? "kein Ordner" : "keine Datei");
        return 0;
    }
    if (!ordner && (GetFileType(h) != FILE_TYPE_DISK || bi->nNumberOfLinks != 1 ||
                    (bi->dwFileAttributes & FILE_ATTRIBUTE_DEVICE) != 0)) {
        Meldung(f, fn, "keine normale Datei mit genau einem Namen (harter Link?)");
        return 0;
    }
    return 1;
}

/* Pfad im Kettenordner aus einem geprueften Namen (ASCII, '/' -> '\'). bis: so viele Bytes von name. */
static int KettenPfad(const psb_win *w, const char *name, size_t bis, wchar_t *aus, size_t n)
{
    size_t lo = wcslen(w->kette_ordner), i;
    if (lo + 1 + bis + 1 > n) {
        return 0;
    }
    wcscpy(aus, w->kette_ordner);
    aus[lo] = L'\\';
    for (i = 0; i < bis; ++i) {
        aus[lo + 1 + i] = name[i] == '/' ? L'\\' : (wchar_t)(unsigned char)name[i];
    }
    aus[lo + 1 + bis] = L'\0';
    return sb_pfad_gueltig(aus);
}

static int KetteBaumPruefen(const wchar_t *ordner, int tiefe, psb_kettenart art, char *f, size_t fn)
{
    wchar_t muster[MAX_PATH + 4], kind[MAX_PATH];
    WIN32_FIND_DATAW d;
    HANDLE s;
    int ok = 1;
    if (tiefe > PSB_NAME_SEGMENTE + 2) {
        Meldung(f, fn, "Kettenordner zu tief verschachtelt");
        return 0;
    }
    if (swprintf(muster, MAX_PATH + 4, L"%ls\\*", ordner) < 0) {
        Meldung(f, fn, "Pfad zu lang");
        return 0;
    }
    s = FindFirstFileExW(muster, FindExInfoBasic, &d, FindExSearchNameMatch, NULL, 0);
    if (s == INVALID_HANDLE_VALUE) {
        Meldung(f, fn, "Kettenordner nicht lesbar (Fehler %lu)", (unsigned long)GetLastError());
        return 0;
    }
    do {
        char a[PSB_NAME_SEGMENT_BYTES + 1];
        size_t i, n = wcslen(d.cFileName);
        if (wcscmp(d.cFileName, L".") == 0 || wcscmp(d.cFileName, L"..") == 0) {
            continue;
        }
        if ((d.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
            Meldung(f, fn, "Reparse Point im Kettenordner: %.60ls", d.cFileName);
            ok = 0;
            break;
        }
        if (n > PSB_NAME_SEGMENT_BYTES) {
            Meldung(f, fn, "Name im Kettenordner zu lang");
            ok = 0;
            break;
        }
        for (i = 0; i < n; ++i) {
            if (d.cFileName[i] == 0 || d.cFileName[i] >= 128) {
                break;
            }
            a[i] = (char)d.cFileName[i];
        }
        a[i] = '\0';
        if (i != n) {
            Meldung(f, fn, "Name im Kettenordner nicht ASCII");
            ok = 0;
            break;
        }
        if ((d.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) {
            if (swprintf(kind, MAX_PATH, L"%ls\\%ls", ordner, d.cFileName) < 0 ||
                !KetteBaumPruefen(kind, tiefe + 1, art, f, fn)) {
                if (f[0] == '\0') {
                    Meldung(f, fn, "Pfad zu lang");
                }
                ok = 0;
                break;
            }
        } else if (!psb_endung_kette_art(art, a, n)) {
            Meldung(f, fn, "unzulaessige Datei im Kettenordner: %.60s", a);
            ok = 0;
            break;
        }
    } while (FindNextFileW(s, &d));
    FindClose(s);
    return ok;
}

int psb_win_kette_pruefen(psb_win *w, char *f, size_t fn)
{
    return psb_win_kette_pruefen_art(w, PSB_KETTE_C, f, fn);
}

int psb_win_kette_pruefen_art(psb_win *w, psb_kettenart art, char *f, size_t fn)
{
    if (f != NULL && fn > 0) {
        f[0] = '\0';
    }
    if (w == NULL || w->kette_h == NULL) {
        Meldung(f, fn, "keine Kette offen");
        return 0;
    }
    return KetteBaumPruefen(w->kette_ordner, 0, art, f, fn);
}

static psb_code B_KetteOeffnen(void *ctx, const char *kette_id, uint32_t *win32, char *detail, size_t dn)
{
    psb_win *w = (psb_win *)ctx;
    BY_HANDLE_FILE_INFORMATION bi;
    HANDLE h;
    char f[256];
    size_t i, l;
    if (w->lauf != NULL || w->kette_h != NULL) {
        Meldung(detail, dn, "Lauf oder Kette aktiv");
        return PSB_E_STATE;
    }
    LeseVergessen(w);
    /* SB-7: wie vor jedem Start, auch Reste frueherer Ketten (fail closed) */
    if (!psb_win_aufraeumen(w->k, w->kx, NULL, f, sizeof f)) {
        Meldung(detail, dn, "Rest frueherer Laeufe: %s", f);
        return PSB_E_SETUP;
    }
    wcscpy(w->kette_name, PSB_KETTE_PRAEFIX);
    l = wcslen(w->kette_name);
    for (i = 0; i < PSB_JOB_ID_ZEICHEN; ++i) {
        w->kette_name[l + i] = (wchar_t)(unsigned char)kette_id[i];
    }
    w->kette_name[l + PSB_JOB_ID_ZEICHEN] = L'\0';
    if (swprintf(w->kette_ordner, MAX_PATH, L"%ls\\%ls", w->k->arbeit_basis, w->kette_name) < 0 ||
        !sb_pfad_gueltig(w->kette_ordner) || !CreateDirectoryW(w->kette_ordner, NULL)) {
        *win32 = GetLastError();
        Meldung(detail, dn, "Kettenordner nicht angelegt");
        w->kette_ordner[0] = L'\0';
        return PSB_E_SETUP;
    }
    /* ohne FILE_SHARE_DELETE: niemand kann den Ordner loeschen, umbenennen oder ersetzen */
    h = CreateFileW(w->kette_ordner, FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        *win32 = GetLastError();
        Meldung(detail, dn, "Kettenordner nicht oeffenbar");
        RemoveDirectoryW(w->kette_ordner);
        return PSB_E_SETUP;
    }
    if (!EintragPruefen(h, 1, &bi, f, sizeof f) || !KanonischerPfad(h, w->kette_kanonisch, MAX_PATH)) {
        Meldung(detail, dn, "Kettenordner: %s", f);
        CloseHandle(h);
        RemoveDirectoryW(w->kette_ordner);
        return PSB_E_SETUP;
    }
    w->kette_h = h;
    return PSB_OK;
}

static psb_code B_DateiSchreiben(void *ctx, const char *name, uint64_t offset, const unsigned char *d, size_t n,
                                 uint64_t *groesse, uint32_t *win32, char *detail, size_t dn)
{
    psb_win *w = (psb_win *)ctx;
    wchar_t pfad[MAX_PATH], kan[MAX_PATH];
    BY_HANDLE_FILE_INFORMATION bi;
    LARGE_INTEGER g;
    HANDLE h;
    DWORD geschrieben = 0;
    char f[256];
    size_t i, l = strlen(name);
    if (w->kette_h == NULL || w->lauf != NULL) {
        Meldung(detail, dn, "keine Kette offen oder Lauf aktiv");
        return PSB_E_STATE;
    }
    if (n > PSB_MAX_STUECK) {
        return PSB_E_LIMIT;
    }
    /* Zwischenordner: anlegen oder vorhanden, je ohne Reparse Point */
    for (i = 0; i < l; ++i) {
        if (name[i] != '/') {
            continue;
        }
        if (!KettenPfad(w, name, i, pfad, MAX_PATH)) {
            Meldung(detail, dn, "Pfad zu lang");
            return PSB_E_PATH;
        }
        if (!CreateDirectoryW(pfad, NULL) && GetLastError() != ERROR_ALREADY_EXISTS) {
            *win32 = GetLastError();
            Meldung(detail, dn, "Unterordner nicht angelegt");
            return PSB_E_SETUP;
        }
        h = CreateFileW(pfad, FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING,
                        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
        if (h == INVALID_HANDLE_VALUE) {
            *win32 = GetLastError();
            Meldung(detail, dn, "Unterordner nicht oeffenbar");
            return PSB_E_PATH;
        }
        if (!EintragPruefen(h, 1, &bi, f, sizeof f) || !KanonischerPfad(h, kan, MAX_PATH) ||
            !Unter(kan, w->kette_kanonisch)) {
            CloseHandle(h);
            Meldung(detail, dn, "Unterordner: %s", f[0] != '\0' ? f : "ausserhalb der Kette");
            return PSB_E_PATH;
        }
        CloseHandle(h);
    }
    if (!KettenPfad(w, name, l, pfad, MAX_PATH)) {
        Meldung(detail, dn, "Pfad zu lang");
        return PSB_E_PATH;
    }
    f[0] = '\0';
    h = CreateFileW(pfad, FILE_APPEND_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE, 0, NULL,
                    offset == 0 ? CREATE_NEW : OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
                    NULL);
    if (h == INVALID_HANDLE_VALUE) {
        *win32 = GetLastError();
        Meldung(detail, dn, offset == 0 ? "Datei vorhanden oder nicht anlegbar" : "Datei fehlt");
        return (*win32 == ERROR_FILE_EXISTS || *win32 == ERROR_FILE_NOT_FOUND) ? PSB_E_STATE : PSB_E_PATH;
    }
    if (!EintragPruefen(h, 0, &bi, f, sizeof f) || !KanonischerPfad(h, kan, MAX_PATH) ||
        !Unter(kan, w->kette_kanonisch)) {
        CloseHandle(h);
        Meldung(detail, dn, "Datei: %s", f[0] != '\0' ? f : "ausserhalb der Kette");
        return PSB_E_PATH;
    }
    if (!GetFileSizeEx(h, &g) || (uint64_t)g.QuadPart != offset) {
        CloseHandle(h);
        Meldung(detail, dn, "offset ist nicht das Ende der Datei");
        return PSB_E_STATE;
    }
    if (!WriteFile(h, d, (DWORD)n, &geschrieben, NULL) || geschrieben != (DWORD)n) {
        *win32 = GetLastError();
        CloseHandle(h);
        Meldung(detail, dn, "Schreiben gescheitert");
        return PSB_E_SETUP;
    }
    CloseHandle(h);
    *groesse = offset + n;
    return PSB_OK;
}

static psb_code B_DateiLesen(void *ctx, const char *name, uint64_t offset, size_t max, unsigned char **d, size_t *n,
                             uint64_t *groesse, char sha256[65], uint32_t *win32, char *detail, size_t dn)
{
    psb_win *w = (psb_win *)ctx;
    wchar_t pfad[MAX_PATH], kan[MAX_PATH];
    BY_HANDLE_FILE_INFORMATION bi;
    unsigned char hash[32];
    HANDLE h;
    char f[256];
    size_t k;
    *d = NULL;
    *n = 0;
    if (w->kette_h == NULL || w->lauf != NULL) {
        Meldung(detail, dn, "keine Kette offen oder Lauf aktiv");
        return PSB_E_STATE;
    }
    if (strcmp(w->lese_name, name) != 0) {
        uint64_t groesse_datei;
        DWORD gelesen = 0;
        LeseVergessen(w);
        if (!KettenPfad(w, name, strlen(name), pfad, MAX_PATH)) {
            Meldung(detail, dn, "Pfad zu lang");
            return PSB_E_PATH;
        }
        f[0] = '\0';
        h = CreateFileW(pfad, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING,
                        FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN, NULL);
        if (h == INVALID_HANDLE_VALUE) {
            *win32 = GetLastError();
            Meldung(detail, dn, "Datei fehlt oder ist nicht lesbar");
            return PSB_E_PATH;
        }
        if (!EintragPruefen(h, 0, &bi, f, sizeof f) || !KanonischerPfad(h, kan, MAX_PATH) ||
            !Unter(kan, w->kette_kanonisch)) {
            CloseHandle(h);
            Meldung(detail, dn, "Datei: %s", f[0] != '\0' ? f : "ausserhalb der Kette");
            return PSB_E_PATH;
        }
        groesse_datei = ((uint64_t)bi.nFileSizeHigh << 32) | bi.nFileSizeLow;
        if (groesse_datei > PSB_DATEI_MAX_BYTES) {
            CloseHandle(h);
            Meldung(detail, dn, "Datei groesser als 64 MiB");
            return PSB_E_LIMIT;
        }
        w->lese_daten = (unsigned char *)malloc((size_t)groesse_datei + 1);
        if (w->lese_daten == NULL) {
            CloseHandle(h);
            Meldung(detail, dn, "kein Speicher");
            return PSB_E_SETUP;
        }
        if (groesse_datei > 0 &&
            (!ReadFile(h, w->lese_daten, (DWORD)groesse_datei, &gelesen, NULL) || gelesen != (DWORD)groesse_datei)) {
            *win32 = GetLastError();
            CloseHandle(h);
            LeseVergessen(w);
            Meldung(detail, dn, "Lesen gescheitert");
            return PSB_E_SETUP;
        }
        CloseHandle(h);
        w->lese_n = (size_t)groesse_datei;
        if (!psb_win_sha256(w->lese_daten, w->lese_n, hash)) {
            LeseVergessen(w);
            Meldung(detail, dn, "SHA-256 nicht berechenbar");
            return PSB_E_SETUP;
        }
        psb_hex(hash, 32, w->lese_sha);
        memcpy(w->lese_name, name, strlen(name) + 1);
    }
    if (offset > w->lese_n) {
        Meldung(detail, dn, "offset hinter dem Ende der Datei");
        return PSB_E_LIMIT;
    }
    k = w->lese_n - (size_t)offset;
    if (k > max) {
        k = max;
    }
    *d = (unsigned char *)malloc(k + 1);
    if (*d == NULL) {
        Meldung(detail, dn, "kein Speicher");
        return PSB_E_SETUP;
    }
    memcpy(*d, w->lese_daten + offset, k);
    *n = k;
    *groesse = w->lese_n;
    memcpy(sha256, w->lese_sha, 65);
    return PSB_OK;
}

static psb_code B_KetteSchliessen(void *ctx, uint32_t *win32, char *detail, size_t dn)
{
    psb_win *w = (psb_win *)ctx;
    char f[256];
    (void)win32;
    LeseVergessen(w);
    if (w->kette_h == NULL) {
        return PSB_OK;
    }
    CloseHandle(w->kette_h);
    w->kette_h = NULL;
    if (!sb_baum_leeren(w->kette_ordner, NULL, 1, f, sizeof f)) {
        Meldung(detail, dn, "Kettenordner nicht vollstaendig geloescht: %s", f);
        return PSB_E_SETUP;
    }
    return PSB_OK;
}

/* Letzte Pruefung gegen die Obergrenzen, Start im Container und Warte-Thread; fuer beide Profile gleich. */
static psb_code LaufBeginnen(psb_win *w, const sb_auftrag *a, uint32_t *win32, char *detail, size_t dn)
{
    char f[256];
    if (!sb_auftrag_pruefen(w->k, a, f, sizeof f)) {
        Meldung(detail, dn, "%s", f);
        return PSB_E_LIMIT;
    }
    memset(&w->erg, 0, sizeof w->erg);
    ResetEvent(w->fertig);
    w->start_ms = GetTickCount64();
    if (!sb_lauf_starten(w->kx, a, &w->lauf, &w->erg)) {
        *win32 = w->erg.startfehler;
        Meldung(detail, dn, "%s", w->erg.startstelle != NULL ? w->erg.startstelle : "Start");
        sb_ergebnis_frei(&w->erg);
        w->lauf = NULL;
        return PSB_E_START;
    }
    w->arbeiter = CreateThread(NULL, 0, Arbeiter, w, 0, NULL);
    if (w->arbeiter == NULL) {
        /* ohne Warte-Thread kein sauberes Ende: abbrechen und hier warten */
        *win32 = GetLastError();
        sb_lauf_abbrechen(w->lauf);
        sb_lauf_warten(w->lauf, &w->erg);
        sb_lauf_frei(w->lauf);
        sb_ergebnis_frei(&w->erg);
        w->lauf = NULL;
        Meldung(detail, dn, "Warte-Thread nicht gestartet");
        return PSB_E_START;
    }
    return PSB_OK;
}

static psb_code B_Starten(void *ctx, const psb_start_auftrag *s, uint32_t *win32, char *detail, size_t dn)
{
    psb_win *w = (psb_win *)ctx;
    wchar_t name[SB_PROGRAMMNAME_ZEICHEN + 1], ordner[MAX_PATH], *zeile = NULL;
    wchar_t *argv_w[PSB_MAX_ARGV], *version_w = NULL, *manifest_w = NULL;
    HANDLE programm = INVALID_HANDLE_VALUE;
    sb_auftrag a;
    char f[256];
    psb_code c = PSB_E_START;
    int i, idx;
    size_t l;

    memset(argv_w, 0, sizeof argv_w);
    *win32 = 0;
    LeseVergessen(w);
    if (s->profil == PSB_PROFIL_SHELL) {
        return ShellStarten(w, s, win32, detail, dn);
    }
    if (s->profil != PSB_PROFIL_NACHWEIS || s->kopie_id != NULL || s->skript != NULL) {
        Meldung(detail, dn, "Profil fehlt oder passt nicht zum Auftrag");
        return PSB_E_SETUP;
    }
    if (s->kette_id != NULL && w->kette_h == NULL) {
        Meldung(detail, dn, "keine Kette offen");
        return PSB_E_SETUP;
    }
    l = strlen(s->programm);
    if (l == 0 || l > SB_PROGRAMMNAME_ZEICHEN || s->argc < 0 || s->argc >= SB_MAX_ARGUMENTE) {
        Meldung(detail, dn, "Auftrag ungueltig");
        return PSB_E_LIMIT;
    }
    /* T-1b: hier noch einmal, unabhaengig von der Sitzungslogik (fail closed) */
    if (!psb_programm_passt(s->kette_id != NULL, s->kettenart, s->programm)) {
        Meldung(detail, dn, "rustc und Rust-Kette gehoeren zusammen");
        return PSB_E_PATH;
    }
    if ((s->cargo_pkg_version != NULL) != (s->cargo_manifest_dir != NULL) ||
        (s->cargo_pkg_version != NULL && (s->kette_id == NULL || s->kettenart != PSB_KETTE_RUST))) {
        Meldung(detail, dn, "Umgebungswerte nur zu zweit und nur in der Rust-Kette");
        return PSB_E_SETUP;
    }
    for (i = 0; i <= (int)l; ++i) {
        name[i] = (wchar_t)(unsigned char)s->programm[i];
    }
    idx = sb_konfig_programm(w->k, name);
    if (idx < 0) {
        Meldung(detail, dn, "Programm nicht in der Allowlist");
        return PSB_E_PATH;
    }
    /* PE-6: Datei vor jedem Start erneut pruefen und bis nach CreateProcessW offen halten */
    if (!psb_win_programm_oeffnen(w->k->programm_pfad[idx], w->kx->acordner, &programm, f, sizeof f)) {
        Meldung(detail, dn, "%s", f);
        return PSB_E_PATH;
    }
    for (i = 0; i < s->argc; ++i) {
        argv_w[i] = Breit(s->argv[i]);
        if (argv_w[i] == NULL) {
            Meldung(detail, dn, "argv[%d] nicht umwandelbar", i);
            c = PSB_E_LIMIT;
            goto ende;
        }
    }
    sb_konfig_auftrag(w->k, &a, NULL);
    a.programm = w->k->programm_pfad[idx];
    for (i = 0; i < s->argc; ++i) {
        a.argumente[i] = argv_w[i];
    }
    a.argumente[s->argc] = NULL;
    if (s->cargo_pkg_version != NULL) {
        version_w = Breit(s->cargo_pkg_version);
        manifest_w = Breit(s->cargo_manifest_dir);
        if (version_w == NULL || manifest_w == NULL) {
            Meldung(detail, dn, "Umgebungswert nicht umwandelbar");
            c = PSB_E_SETUP;
            goto ende;
        }
        a.cargo_pkg_version = version_w;
        a.cargo_manifest_dir = manifest_w;
    }
    a.wandzeit_ms = s->wandzeit_ms;
    a.cpu_ms = s->cpu_ms;
    a.prozesse = s->prozesse;
    a.speicher_prozess = (SIZE_T)s->speicher_prozess_mb * SB_MB;
    a.speicher_job = (SIZE_T)s->speicher_job_mb * SB_MB;
    a.warten = s->warten_job ? SB_WARTEN_JOB : SB_WARTEN_HAUPTPROZESS;
    /* Befehlszeile vorab: zu lang ist E_LIMIT, nicht E_START */
    zeile = (wchar_t *)calloc(SB_ZEILE_ZEICHEN, sizeof(wchar_t));
    if (zeile == NULL) {
        Meldung(detail, dn, "kein Speicher");
        c = PSB_E_SETUP;
        goto ende;
    }
    if (!sb_programm_an(zeile, SB_ZEILE_ZEICHEN, a.programm)) {
        Meldung(detail, dn, "Programmpfad nicht als argv[0] darstellbar");
        c = PSB_E_PATH;
        goto ende;
    }
    for (i = 0; i < s->argc; ++i) {
        if (!sb_arg_an(zeile, SB_ZEILE_ZEICHEN, argv_w[i])) {
            Meldung(detail, dn, "Befehlszeile laenger als %d Zeichen", SB_ZEILE_ZEICHEN);
            c = PSB_E_LIMIT;
            goto ende;
        }
    }
    /* SB-7: vor jedem Start darf nichts von frueheren Laeufen uebrig sein (fail closed); eine offene
     * Kette bleibt (AP 4), <AC>\Temp wird trotzdem geleert */
    if (!psb_win_aufraeumen(w->k, w->kx, w->kette_h != NULL ? w->kette_name : NULL, f, sizeof f)) {
        Meldung(detail, dn, "Rest frueherer Laeufe: %s", f);
        c = PSB_E_SETUP;
        goto ende;
    }
    if (s->kette_id != NULL) {
        /* AP 4: Schritt einer Kette laeuft im Ordner der Kette. P-1: vorher pruefen, dass dort nur Quellen,
         * Header, .s und .o liegen (keine DLL, die cc1 aus dem aktuellen Verzeichnis laden wuerde); in der
         * Rust-Kette nur .rs und .rmeta (T-1b). */
        if (!psb_win_kette_pruefen_art(w, s->kettenart, f, sizeof f)) {
            Meldung(detail, dn, "Kettenordner: %s", f);
            c = PSB_E_SETUP;
            goto ende;
        }
        wcscpy(ordner, w->kette_ordner);
        goto ordner_fertig;
    }
    /* Laufordner: muss neu sein */
    c = LaufordnerAnlegen(w, s->job_id, ordner, win32, detail, dn);
    if (c != PSB_OK) {
        goto ende;
    }
ordner_fertig:
    a.ordner = ordner;
    c = LaufBeginnen(w, &a, win32, detail, dn);
ende:
    if (programm != INVALID_HANDLE_VALUE) {
        CloseHandle(programm);
    }
    for (i = 0; i < PSB_MAX_ARGV; ++i) {
        free(argv_w[i]);
    }
    free(version_w);
    free(manifest_w);
    free(zeile);
    return c;
}

static void B_Abbrechen(void *ctx)
{
    psb_win *w = (psb_win *)ctx;
    if (w->lauf != NULL) {
        sb_lauf_abbrechen(w->lauf);
    }
}

int psb_win_job_pruefen(psb_win *w)
{
    psb_ergebnis e;
    unsigned char *aus;
    size_t n;
    if (w->lauf == NULL || WaitForSingleObject(w->fertig, 0) != WAIT_OBJECT_0) {
        return 0;
    }
    WaitForSingleObject(w->arbeiter, INFINITE);
    CloseHandle(w->arbeiter);
    w->arbeiter = NULL;
    sb_lauf_frei(w->lauf);   /* KILL_ON_JOB_CLOSE: danach laeuft nichts mehr im Job */
    w->lauf = NULL;
    ResetEvent(w->fertig);
    {
        /* SB-7: sofort aufraeumen; misslingt es, verweigert der naechste Start (E_SETUP). */
        char rest[256];
        const int shell = w->shell;
        w->shell = 0;
        KopieSchliessen(w);
        if (!(shell ? psb_win_shell_aufraeumen(w->k, w->kx, 1, rest, sizeof rest)
                    : psb_win_aufraeumen(w->k, w->kx, w->kette_h != NULL ? w->kette_name : NULL, rest, sizeof rest))) {
            fprintf(stderr, "psb: Aufraeumen nach dem Lauf unvollstaendig: %s\n", rest);
        }
    }
    memset(&e, 0, sizeof e);
    switch (w->erg.ende) {
    case SB_ENDE_NORMAL: e.ende = PSB_ENDE_NORMAL; break;
    case SB_ENDE_WANDZEIT: e.ende = PSB_ENDE_WANDZEIT; break;
    case SB_ENDE_CPUZEIT: e.ende = PSB_ENDE_CPUZEIT; break;
    case SB_ENDE_ABBRUCH: e.ende = PSB_ENDE_ABBRUCH; break;
    case SB_ENDE_PLATTE: e.ende = PSB_ENDE_PLATTE; break;
    default: e.ende = PSB_ENDE_FEHLER; break;
    }
    e.exit_code = w->erg.exitcode;
    e.wall_ms = w->ende_ms - w->start_ms;
    e.user_ms = w->erg.cpu_100ns / 10000ULL;
    e.kernel_ms = w->erg.kernel_100ns / 10000ULL;
    e.prozesse_gesamt = w->erg.prozesse_gesamt;
    e.cpu_grenze = w->erg.cpu_grenze_erreicht != 0;
    e.prozess_grenze = w->erg.prozess_grenze_erreicht != 0;
    e.speicher_grenze = w->erg.speicher_grenze_erreicht != 0;
    e.abnormale_enden = w->erg.abnormale_enden;
    e.restprozesse_beendet = w->erg.restprozesse_beendet != 0;
    e.alle_beendet = w->erg.alle_beendet != 0;
    e.wartefehler = w->erg.wartefehler;
    e.ausgabe_erzeugt = w->erg.ausgabe_gesamt;
    e.ausgabe_gekuerzt = w->erg.ausgabe_gekuerzt != 0;
    aus = (unsigned char *)w->erg.ausgabe;
    n = w->erg.ausgabe_laenge;
    w->erg.ausgabe = NULL;   /* geht an den Broker */
    sb_ergebnis_frei(&w->erg);
    if (w->br != NULL) {
        psb_broker_job_fertig(w->br, &e, aus, n);
    } else {
        free(aus);
    }
    return 1;
}

static void B_Warten(void *ctx, uint32_t ms)
{
    psb_win *w = (psb_win *)ctx;
    HANDLE warte[2];
    DWORD r;
    if (w->lauf == NULL) {
        return;
    }
    warte[0] = w->fertig;
    warte[1] = w->eltern;
    r = WaitForMultipleObjects(w->eltern != NULL ? 2 : 1, warte, FALSE, ms);
    if (r == WAIT_OBJECT_0) {
        psb_win_job_pruefen(w);
    }
}

psb_win *psb_win_neu(const sb_konfig *k, const sb_kontext *kx, HANDLE journal, HANDLE eltern)
{
    psb_win *w = (psb_win *)calloc(1, sizeof *w);
    if (w == NULL) {
        return NULL;
    }
    w->k = k;
    w->kx = kx;
    w->journal = journal;
    w->eltern = eltern;
    w->fertig = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (w->fertig == NULL) {
        free(w);
        return NULL;
    }
    return w;
}

void psb_win_frei(psb_win *w)
{
    if (w == NULL) {
        return;
    }
    if (w->lauf != NULL) {
        sb_lauf_abbrechen(w->lauf);
        if (w->arbeiter != NULL) {
            WaitForSingleObject(w->arbeiter, INFINITE);
            CloseHandle(w->arbeiter);
        }
        sb_lauf_frei(w->lauf);
        sb_ergebnis_frei(&w->erg);
    }
    LeseVergessen(w);
    KopieSchliessen(w);
    if (w->kette_h != NULL) {
        CloseHandle(w->kette_h);   /* der Ordner bleibt; das Aufraeumen beim naechsten Start entfernt ihn */
    }
    CloseHandle(w->fertig);
    /* Das Journal gehoert ab psb_win_neu dem Backend, weil journal_anlegen den Handle ersetzt. */
    if (w->journal != INVALID_HANDLE_VALUE && w->journal != NULL) {
        CloseHandle(w->journal);
    }
    free(w);
}

psb_backend psb_win_backend(psb_win *w)
{
    psb_backend b;
    b.ctx = w;
    b.journal_anhaengen = B_Journal;
    b.journal_anlegen = B_Anlegen;
    b.ort = B_Ort;
    b.zufall = B_Zufall;
    b.sha256 = B_Sha;
    b.zeit = B_Zeit;
    b.starten = B_Starten;
    b.abbrechen = B_Abbrechen;
    b.warten = B_Warten;
    b.kette_oeffnen = B_KetteOeffnen;
    b.datei_schreiben = B_DateiSchreiben;
    b.datei_lesen = B_DateiLesen;
    b.kette_schliessen = B_KetteSchliessen;
    return b;
}

void psb_win_broker_setzen(psb_win *w, psb_broker *br)
{
    w->br = br;
}

HANDLE psb_win_job_ereignis(const psb_win *w)
{
    return w->fertig;
}

/* ------------------------------------------------------------------------------------------ */
/* Named Pipe und Gegenueber                                                                  */
/* ------------------------------------------------------------------------------------------ */
int psb_win_pipe_name_gueltig(const wchar_t *name)
{
    size_t p = wcslen(PSB_PIPE_PRAEFIX), i;
    if (name == NULL || wcslen(name) != p + 32 || wcsncmp(name, PSB_PIPE_PRAEFIX, p) != 0) {
        return 0;
    }
    for (i = p; i < p + 32; ++i) {
        if (!((name[i] >= L'0' && name[i] <= L'9') || (name[i] >= L'a' && name[i] <= L'f'))) {
            return 0;
        }
    }
    return 1;
}

/* SID des eigenen Benutzers als Text (LocalFree). */
static wchar_t *EigeneSidText(void)
{
    HANDLE t;
    union {
        TOKEN_USER tu;
        unsigned char roh[SECURITY_MAX_SID_SIZE + sizeof(TOKEN_USER)];
    } puffer;
    DWORD l = 0;
    wchar_t *text = NULL;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &t)) {
        return NULL;
    }
    if (GetTokenInformation(t, TokenUser, &puffer, sizeof puffer, &l)) {
        if (!ConvertSidToStringSidW(puffer.tu.User.Sid, &text)) {
            text = NULL;
        }
    }
    CloseHandle(t);
    return text;
}

HANDLE psb_win_pipe_anlegen(const wchar_t *name, char *f, size_t fn)
{
    wchar_t *sid, sddl[256];
    SECURITY_ATTRIBUTES sa;
    PSECURITY_DESCRIPTOR sd = NULL;
    HANDLE h;
    if (!psb_win_pipe_name_gueltig(name)) {
        Meldung(f, fn, "Pipe-Name ungueltig");
        return INVALID_HANDLE_VALUE;
    }
    sid = EigeneSidText();
    if (sid == NULL) {
        Meldung(f, fn, "eigene SID nicht lesbar");
        return INVALID_HANDLE_VALUE;
    }
    /* Geschuetzte DACL: nur der eigene Benutzer und SYSTEM; kein Eintrag fuer AppContainer. */
    if (swprintf(sddl, 256, L"D:P(A;;GA;;;%ls)(A;;GA;;;SY)", sid) < 0 ||
        !ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, SDDL_REVISION_1, &sd, NULL)) {
        LocalFree(sid);
        Meldung(f, fn, "Sicherheitsbeschreibung nicht erzeugbar");
        return INVALID_HANDLE_VALUE;
    }
    LocalFree(sid);
    sa.nLength = sizeof sa;
    sa.lpSecurityDescriptor = sd;
    sa.bInheritHandle = FALSE;
    h = CreateNamedPipeW(name, PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                         PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 1,
                         PSB_MAX_NACHRICHT + 4, PSB_MAX_NACHRICHT + 4, 0, &sa);
    LocalFree(sd);
    if (h == INVALID_HANDLE_VALUE) {
        Meldung(f, fn, "Pipe nicht angelegt (Fehler %lu)", (unsigned long)GetLastError());
    }
    return h;
}

static int GleicherBenutzerOhneAppContainer(HANDLE prozess)
{
    HANDLE t1 = NULL, t2 = NULL;
    union {
        TOKEN_USER tu;
        unsigned char roh[SECURITY_MAX_SID_SIZE + sizeof(TOKEN_USER)];
    } a, b;
    DWORD l = 0, ac = 1;
    int ok = 0;
    if (OpenProcessToken(prozess, TOKEN_QUERY, &t1) && OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &t2) &&
        GetTokenInformation(t1, TokenUser, &a, sizeof a, &l) && GetTokenInformation(t2, TokenUser, &b, sizeof b, &l) &&
        GetTokenInformation(t1, TokenIsAppContainer, &ac, sizeof ac, &l)) {
        ok = EqualSid(a.tu.User.Sid, b.tu.User.Sid) && ac == 0;
    }
    if (t1 != NULL) CloseHandle(t1);
    if (t2 != NULL) CloseHandle(t2);
    return ok;
}

HANDLE psb_win_eltern_pruefen(DWORD pid, char *f, size_t fn)
{
    HANDLE snap, h;
    PROCESSENTRY32W pe;
    DWORD eigene = GetCurrentProcessId(), eltern = 0;
    FILETIME c1, c2, x, k, u;
    int gefunden = 0;
    snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (snap == INVALID_HANDLE_VALUE) {
        Meldung(f, fn, "Prozessliste nicht lesbar");
        return NULL;
    }
    pe.dwSize = sizeof pe;
    if (Process32FirstW(snap, &pe)) {
        do {
            if (pe.th32ProcessID == eigene) {
                eltern = pe.th32ParentProcessID;
                gefunden = 1;
                break;
            }
        } while (Process32NextW(snap, &pe));
    }
    CloseHandle(snap);
    if (!gefunden || eltern != pid || pid == 0) {
        Meldung(f, fn, "angegebener Elternprozess ist nicht der Elternprozess");
        return NULL;
    }
    h = OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (h == NULL) {
        Meldung(f, fn, "Elternprozess nicht oeffenbar (Fehler %lu)", (unsigned long)GetLastError());
        return NULL;
    }
    /* Die PID koennte nach dem Ende des echten Elternprozesses neu vergeben worden sein: der echte
     * Elternprozess ist aelter als wir. */
    if (!GetProcessTimes(h, &c1, &x, &k, &u) || !GetProcessTimes(GetCurrentProcess(), &c2, &x, &k, &u) ||
        CompareFileTime(&c1, &c2) >= 0) {
        Meldung(f, fn, "Elternprozess ist juenger als der Broker (PID neu vergeben?)");
        CloseHandle(h);
        return NULL;
    }
    if (WaitForSingleObject(h, 0) != WAIT_TIMEOUT) {
        Meldung(f, fn, "Elternprozess laeuft nicht mehr");
        CloseHandle(h);
        return NULL;
    }
    if (!GleicherBenutzerOhneAppContainer(h)) {
        Meldung(f, fn, "Elternprozess laeuft als anderer Benutzer oder im AppContainer");
        CloseHandle(h);
        return NULL;
    }
    return h;
}
