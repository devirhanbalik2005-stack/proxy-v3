#include <stdio.h>
#include <string.h>
#include "p1.h"

static char puffer[64];

const char *p1_text(int n)
{
    int i;
    puffer[0] = '\0';
    for (i = 0; i < n; ++i) {
        size_t l = strlen(puffer);
        snprintf(puffer + l, sizeof puffer - l, "%d-", i * i);
    }
    return puffer;
}
