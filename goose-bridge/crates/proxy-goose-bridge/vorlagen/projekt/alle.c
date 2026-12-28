/* Check plan: runs the test programs listed in programme.inc, stops at the first failure. */
#include <stdio.h>
#include <stdlib.h>

typedef void (*Start)(void);
typedef struct Programm
{
    const char *datei;
    Start start;
} Programm;

#define PROGRAMM(nr, name, datei) extern void main_##nr(void);
#include "programme.inc"
#undef PROGRAMM

/* The last entry is empty */
static const Programm programme[] = {
#define PROGRAMM(nr, name, datei) {datei, main_##nr},
#include "programme.inc"
#undef PROGRAMM
    {NULL, NULL}};

static int fertig;

static void ende(void)
{
    if (!fertig)
    {
        printf("FAILED: a test called exit before all tests ran\n");
        _Exit(1);
    }
}

int main(int argc, char **argv)
{
    const Programm *p;
    int anzahl = 0;

    setvbuf(stdout, NULL, _IONBF, 0);
    atexit(ende);
    for (p = programme; p->datei != NULL; p++)
    {
        /* The proxy names the test program that crashed by the line without its end */
        printf("[ RUN  ] %s\n", p->datei);
        if (((int (*)(int, char **))p->start)(argc, argv) != 0)
        {
            printf("FAILED: %s\n", p->datei);
            fertig = 1;
            return 1;
        }
        printf("[  OK  ] %s\n", p->datei);
        anzahl++;
    }
    fertig = 1;
    if (anzahl == 0)
    {
        printf("FAILED: there is no test program in tests/\n");
        return 1;
    }
    printf("test programs passed: %d\n", anzahl);
    return 0;
}
