/* Check plan: one start of the program in app/, with arguments and input text from the model. The
   proxy writes both into tests/test_proxy_start.c, which includes this file last. The start comes
   before main of alle.c, so the output, exit() and the exit code are those of the program. */
#include <stdio.h>
#include <stdlib.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#define PROXY_START_PIPE(enden) _pipe((enden), 65536u, _O_TEXT)
#define PROXY_START_WRITE(nr, text, laenge) _write((nr), (text), (laenge))
#define PROXY_START_DUP2(alt, neu) _dup2((alt), (neu))
#define PROXY_START_CLOSE(nr) _close(nr)
#else
extern int pipe(int enden[2]);
extern long write(int nr, const void *text, unsigned long laenge);
extern int dup2(int alt, int neu);
extern int close(int nr);
#define PROXY_START_PIPE(enden) pipe(enden)
#define PROXY_START_WRITE(nr, text, laenge) write((nr), (text), (laenge))
#define PROXY_START_DUP2(alt, neu) dup2((alt), (neu))
#define PROXY_START_CLOSE(nr) close(nr)
#endif

/* The input text becomes stdin. It is short, so the pipe holds it all; then the input ends. */
static int proxy_start_stdin(void)
{
    int enden[2];

    if (PROXY_START_BYTES == 0)
    {
        return 1;
    }
    return PROXY_START_PIPE(enden) == 0 &&
           PROXY_START_WRITE(enden[1], proxy_start_eingabe, PROXY_START_BYTES) == PROXY_START_BYTES &&
           PROXY_START_CLOSE(enden[1]) == 0 && PROXY_START_DUP2(enden[0], 0) == 0 &&
           PROXY_START_CLOSE(enden[0]) == 0;
}

static void proxy_start(void) __attribute__((constructor));

static void proxy_start(void)
{
    /* main takes two arguments or none; both calls look the same */
    void (*const start)(void) = (void (*)(void))main;

    setvbuf(stdout, NULL, _IONBF, 0);
    if (!proxy_start_stdin())
    {
        printf("proxy: the input text could not be passed to the program\n");
        _Exit(125);
    }
    exit(((int (*)(int, char **))start)(PROXY_START_ARGC, proxy_start_argv));
}
