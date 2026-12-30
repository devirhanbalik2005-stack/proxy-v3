#include "rechnen.h"
#include <stdio.h>
#include <string.h>

int main(void)
{
    char t[16];
    snprintf(t, sizeof t, "%d", summe(40, 2));
    return strcmp(t, "42") == 0 ? 0 : 1;
}
