#include "clib/core/status.h"
#include "clib_test.h"

static const ClibStatus k_alle[] = {
    CLIB_OK, CLIB_ERR_NULL_ARG, CLIB_ERR_INVALID_ARG, CLIB_ERR_OUT_OF_RANGE, CLIB_ERR_NO_MEMORY,
    CLIB_ERR_OVERFLOW, CLIB_ERR_NOT_FOUND, CLIB_ERR_EMPTY, CLIB_ERR_FULL, CLIB_ERR_UNSUPPORTED,
    CLIB_ERR_STATE, CLIB_ERR_BUFFER_TOO_SMALL, CLIB_ERR_IO, CLIB_ERR_FORMAT, CLIB_ERR_VERSION,
    CLIB_ERR_DB_SCHEMA, CLIB_ERR_DB_TYPE, CLIB_ERR_DB_NOT_NULL, CLIB_ERR_DB_DUPLICATE,
    CLIB_ERR_DB_FOREIGN_KEY, CLIB_ERR_DB_QUERY,
};

CLIB_TEST(rundweg_fuer_alle_codes)
{
    size_t i;

    for (i = 0; i < sizeof k_alle / sizeof k_alle[0]; i++)
    {
        ClibStatus s = (ClibStatus)-1;
        CLIB_EXPECT_EQ_INT(Clib_StatusFromName(Clib_StatusName(k_alle[i]), &s), CLIB_OK);
        CLIB_EXPECT_EQ_INT(s, k_alle[i]);
    }
}

CLIB_TEST(unbekannt_und_null)
{
    ClibStatus s = CLIB_ERR_FULL;

    CLIB_EXPECT_EQ_INT(Clib_StatusFromName("clib_ok", &s), CLIB_ERR_NOT_FOUND);
    CLIB_EXPECT_EQ_INT(Clib_StatusFromName("CLIB_OK ", &s), CLIB_ERR_NOT_FOUND);
    CLIB_EXPECT_EQ_INT(Clib_StatusFromName("", &s), CLIB_ERR_NOT_FOUND);
    CLIB_EXPECT_EQ_INT(Clib_StatusFromName("CLIB_STATUS_UNKNOWN", &s), CLIB_ERR_NOT_FOUND);
    CLIB_EXPECT_EQ_INT(Clib_StatusFromName("CLIB_ERR", &s), CLIB_ERR_NOT_FOUND);
    CLIB_EXPECT_EQ_INT(s, CLIB_ERR_FULL);
    CLIB_EXPECT_EQ_INT(Clib_StatusFromName(NULL, &s), CLIB_ERR_NULL_ARG);
    CLIB_EXPECT_EQ_INT(Clib_StatusFromName("CLIB_OK", NULL), CLIB_ERR_NULL_ARG);
}

CLIB_TEST_MAIN(
    CLIB_TEST_ENTRY(rundweg_fuer_alle_codes),
    CLIB_TEST_ENTRY(unbekannt_und_null)
)
