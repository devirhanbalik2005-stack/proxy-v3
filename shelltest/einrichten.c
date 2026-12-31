/*
 * proxy-shell-einrichten: Container und Geraet NUL fuer den Test der Projekt-Shell (ADR-048, Punkt 8).
 *
 *   container-anlegen     legt das AppContainer-Profil proxy.shelltest fuer diesen Benutzer an, nennt SID und Ordner
 *   container-zeigen      nennt SID und Ordner, aendert nichts
 *   container-entfernen   entfernt das Profil samt seinem Ordner
 *   nul-zeigen            zeigt die Rechte des Geraets NUL, aendert nichts
 *   nul-freigeben         gibt NUL fuer genau diesen Container frei (Administrator)
 *   nul-zuruecknehmen     entfernt genau diesen Eintrag wieder (Administrator)
 *
 * Name und damit SID stehen fest im Programm: Fuer einen anderen Container oder fuer alle gibt es keinen Weg.
 * Andere Eintraege in den Rechten von NUL bleiben, wie sie sind.
 */
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <aclapi.h>
#include <objbase.h>
#include <sddl.h>
#include <stdio.h>
#include <userenv.h>
#include <wchar.h>

static const wchar_t *const CONTAINER = L"proxy.shelltest";

static int Fehler(const char *was, unsigned long code)
{
    fprintf(stderr, "FEHLER: %s (0x%08lX)%s\n", was, code,
            code == ERROR_ACCESS_DENIED ? "; dafuer braucht es eine PowerShell als Administrator" : "");
    return 1;
}

static int ContainerZeigen(PSID sid)
{
    wchar_t *text = NULL, *ordner = NULL;
    if (!ConvertSidToStringSidW(sid, &text)) {
        return Fehler("SID nicht lesbar", GetLastError());
    }
    if (FAILED(GetAppContainerFolderPath(text, &ordner)) || GetFileAttributesW(ordner) == INVALID_FILE_ATTRIBUTES) {
        printf("CONTAINER fehlt\n");
        LocalFree(text);
        CoTaskMemFree(ordner);
        return 3;
    }
    printf("NAME=%ls\nSID=%ls\nORDNER=%ls\n", CONTAINER, text, ordner);
    LocalFree(text);
    CoTaskMemFree(ordner);
    return 0;
}

static int ContainerAnlegen(PSID sid)
{
    PSID neu = NULL;
    HRESULT hr = CreateAppContainerProfile(CONTAINER, L"Proxy Shelltest", L"Test der Projekt-Shell (ADR-049)", NULL, 0, &neu);
    if (SUCCEEDED(hr)) {
        FreeSid(neu);
        printf("angelegt\n");
    } else if (hr == HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS)) {
        printf("war schon da\n");
    } else {
        return Fehler("Container nicht angelegt", (unsigned long)hr);
    }
    return ContainerZeigen(sid);
}

static int ContainerEntfernen(void)
{
    HRESULT hr = DeleteAppContainerProfile(CONTAINER);
    if (FAILED(hr)) {
        return Fehler("Container nicht entfernt", (unsigned long)hr);
    }
    printf("entfernt\n");
    return 0;
}

/* Anzahl der Eintraege fuer sid; -1 bei einem Fehler */
static int Eintraege(PACL acl, PSID sid)
{
    DWORD i;
    int n = 0;
    if (acl == NULL) {
        return -1;
    }
    for (i = 0; i < acl->AceCount; ++i) {
        ACCESS_ALLOWED_ACE *a = NULL;
        if (!GetAce(acl, i, (void **)&a)) {
            return -1;
        }
        if ((a->Header.AceType == ACCESS_ALLOWED_ACE_TYPE || a->Header.AceType == ACCESS_DENIED_ACE_TYPE) &&
            EqualSid((PSID)&a->SidStart, sid)) {
            ++n;
        }
    }
    return n;
}

static DWORD NulLesen(HANDLE h, PACL *acl, PSECURITY_DESCRIPTOR *sd)
{
    return GetSecurityInfo(h, SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION, NULL, NULL, acl, NULL, sd);
}

static int NulAusgeben(HANDLE h, PSID sid, const char *wann, int *n)
{
    PACL acl = NULL;
    PSECURITY_DESCRIPTOR sd = NULL;
    wchar_t *text = NULL;
    DWORD f = NulLesen(h, &acl, &sd);
    if (f != ERROR_SUCCESS) {
        return Fehler("Rechte von NUL nicht lesbar", f);
    }
    *n = Eintraege(acl, sid);
    if (*n < 0 || !ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, SDDL_REVISION_1, DACL_SECURITY_INFORMATION, &text, NULL)) {
        LocalFree(sd);
        return Fehler("Rechte von NUL nicht darstellbar", GetLastError());
    }
    printf("%s=%ls\n", wann, text);
    LocalFree(text);
    LocalFree(sd);
    return 0;
}

static int Nul(PSID sid, int frei, int aendern)
{
    EXPLICIT_ACCESSW e;
    PACL alt = NULL, neu = NULL;
    PSECURITY_DESCRIPTOR sd = NULL;
    DWORD f;
    int n = 0, c;
    HANDLE h = CreateFileW(L"\\\\.\\NUL", READ_CONTROL | (aendern ? WRITE_DAC : 0), FILE_SHARE_READ | FILE_SHARE_WRITE, NULL,
                           OPEN_EXISTING, 0, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        return Fehler("NUL laesst sich nicht oeffnen", GetLastError());
    }
    c = NulAusgeben(h, sid, aendern ? "VORHER" : "RECHTE", &n);
    if (c != 0 || !aendern) {
        if (c == 0) {
            printf("NUL %s\n", n > 0 ? "freigegeben" : "nicht freigegeben");
        }
        CloseHandle(h);
        return c;
    }
    if ((n > 0) == (frei != 0)) {
        printf("nichts zu tun\n");
        CloseHandle(h);
        return 0;
    }
    f = NulLesen(h, &alt, &sd);
    if (f == ERROR_SUCCESS) {
        ZeroMemory(&e, sizeof e);
        e.grfAccessPermissions = FILE_GENERIC_READ | FILE_GENERIC_WRITE | FILE_GENERIC_EXECUTE;
        e.grfAccessMode = frei ? GRANT_ACCESS : REVOKE_ACCESS;
        e.Trustee.TrusteeForm = TRUSTEE_IS_SID;
        e.Trustee.ptstrName = (LPWSTR)sid;
        f = SetEntriesInAclW(1, &e, alt, &neu);
    }
    if (f == ERROR_SUCCESS) {
        f = SetSecurityInfo(h, SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION, NULL, NULL, neu, NULL);
    }
    LocalFree(neu);
    LocalFree(sd);
    if (f != ERROR_SUCCESS) {
        CloseHandle(h);
        return Fehler("Rechte von NUL nicht geaendert", f);
    }
    c = NulAusgeben(h, sid, "NACHHER", &n);
    CloseHandle(h);
    if (c == 0 && (n > 0) != (frei != 0)) {
        return Fehler("Aenderung ohne Wirkung", 0);
    }
    if (c == 0) {
        printf("NUL %s\n", frei ? "freigegeben" : "nicht freigegeben");
    }
    return c;
}

int wmain(int argc, wchar_t **argv)
{
    static const struct {
        const wchar_t *name;
        int nr;
    } befehle[] = {{L"container-anlegen", 1}, {L"container-zeigen", 2}, {L"container-entfernen", 3},
                   {L"nul-zeigen", 4},        {L"nul-freigeben", 5},    {L"nul-zuruecknehmen", 6}};
    PSID sid = NULL;
    HRESULT hr;
    size_t i;
    int nr = 0, c;
    for (i = 0; argc == 2 && i < sizeof befehle / sizeof befehle[0]; ++i) {
        if (wcscmp(argv[1], befehle[i].name) == 0) {
            nr = befehle[i].nr;
        }
    }
    if (nr == 0) {
        fprintf(stderr, "Aufruf: proxy-shell-einrichten container-anlegen|container-zeigen|container-entfernen|"
                        "nul-zeigen|nul-freigeben|nul-zuruecknehmen\n");
        return 2;
    }
    hr = DeriveAppContainerSidFromAppContainerName(CONTAINER, &sid);
    if (FAILED(hr)) {
        return Fehler("SID nicht bestimmbar", (unsigned long)hr);
    }
    c = nr == 1   ? ContainerAnlegen(sid)
        : nr == 2 ? ContainerZeigen(sid)
        : nr == 3 ? ContainerEntfernen()
                  : Nul(sid, nr == 5, nr != 4);
    FreeSid(sid);
    return c;
}
