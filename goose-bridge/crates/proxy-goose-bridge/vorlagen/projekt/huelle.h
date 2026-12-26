/* Check plan: one test program. Its main gets a name of its own, so that all of them fit into the one
   program that the check run starts. The compiler still sees main, with all warnings. */
#define PROGRAMM_TEXT_(x) #x
#define PROGRAMM_TEXT(x) PROGRAMM_TEXT_(x)
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wstrict-prototypes"
int main() __asm__("main_" PROGRAMM_TEXT(PROGRAMM_NR));
#pragma GCC diagnostic pop
#include PROGRAMM_DATEI
