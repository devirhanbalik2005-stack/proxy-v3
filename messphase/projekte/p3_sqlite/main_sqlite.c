/* Messphase: Programm gegen die SQLite-Amalgamation (sqlite3.c aus libsqlite3-sys, gepinnt durch Cargo.lock). */
#include <stdio.h>
#include "sqlite3.h"

int main(void)
{
    sqlite3 *db = NULL;
    sqlite3_stmt *st = NULL;
    int i;
    long long summe = 0;
    if (sqlite3_open(":memory:", &db) != SQLITE_OK) return 1;
    sqlite3_exec(db, "CREATE TABLE t(a INTEGER, b TEXT)", NULL, NULL, NULL);
    sqlite3_exec(db, "BEGIN", NULL, NULL, NULL);
    sqlite3_prepare_v2(db, "INSERT INTO t VALUES(?, ?)", -1, &st, NULL);
    for (i = 0; i < 1000; ++i) {
        sqlite3_bind_int(st, 1, i);
        sqlite3_bind_text(st, 2, "x", -1, SQLITE_STATIC);
        sqlite3_step(st);
        sqlite3_reset(st);
    }
    sqlite3_finalize(st);
    sqlite3_exec(db, "COMMIT", NULL, NULL, NULL);
    sqlite3_prepare_v2(db, "SELECT sum(a), count(*) FROM t", -1, &st, NULL);
    if (sqlite3_step(st) == SQLITE_ROW) {
        summe = sqlite3_column_int64(st, 0);
        printf("summe %lld anzahl %d\n", summe, sqlite3_column_int(st, 1));
    }
    sqlite3_finalize(st);
    printf("version %s\n", sqlite3_libversion());
    sqlite3_close(db);
    return 0;
}
