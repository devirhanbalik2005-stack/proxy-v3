/* rm_main.c - Einstieg; unter Windows mit Argumenten in UTF-16. */
#include "rm.h"

#ifdef _WIN32
#include <stdlib.h>
#include <windows.h>

int wmain(int argc, wchar_t **argv)
{
    char **a = calloc((size_t)argc + 1, sizeof *a);
    int i, r = 1;
    bool gut = a != NULL;
    for (i = 0; gut && i < argc; ++i) {
        int n = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, argv[i], -1, NULL, 0, NULL, NULL);
        a[i] = n > 0 ? malloc((size_t)n) : NULL;
        gut = a[i] != NULL &&
              WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, argv[i], -1, a[i], n, NULL, NULL) == n;
    }
    if (gut) {
        r = rm_programm(argc, a);
    } else {
        fputs("proxy-ressourcen: Argumente nicht lesbar\n", stderr);
    }
    for (i = 0; a != NULL && i < argc; ++i) {
        free(a[i]);
    }
    free(a);
    return r;
}
#else
int main(int argc, char **argv)
{
    return rm_programm(argc, argv);
}
#endif
