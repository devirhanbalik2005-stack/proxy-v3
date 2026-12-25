/* rm_windows.h - Namen der Leistungszaehler; getrennt, damit Tests feste Texte geben koennen. */
#ifndef RM_WINDOWS_H
#define RM_WINDOWS_H

#include "rm.h"

#include <wchar.h>

/* `0,3` ist Kern 3 der Gruppe 0. Die Summen `_Total` und `0,_Total` sind keine Kerne. */
bool rm_windows_kern(const wchar_t *name, unsigned *gruppe, unsigned *nummer);

#endif
