#ifndef PRUEFEN_H
#define PRUEFEN_H

#include <stdio.h>

/* Stops the test program with exit code 1 when the condition is false. */
#define PRUEFE(bedingung)                                                         \
    do                                                                            \
    {                                                                             \
        if (!(bedingung))                                                         \
        {                                                                         \
            printf("%s:%d: check failed: %s\n", __FILE__, __LINE__, #bedingung); \
            return 1;                                                             \
        }                                                                         \
    } while (0)

#endif
