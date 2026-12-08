/* mdll.c - Test-DLL der CI-Messphase S-1 (W^X: Laden einer selbst abgelegten DLL). KEIN Produktionscode. */
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>

__declspec(dllexport) int mess_dll_wert(void)
{
    return 42;
}

BOOL WINAPI DllMain(HINSTANCE h, DWORD grund, LPVOID r)
{
    (void)h;
    (void)grund;
    (void)r;
    return TRUE;
}
