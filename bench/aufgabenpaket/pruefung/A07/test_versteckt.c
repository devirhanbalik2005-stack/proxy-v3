#include "clib/core/version.h"
#include "clib_test.h"

CLIB_TEST(gueltige_texte)
{
    long n = -5;

    CLIB_EXPECT_EQ_INT(Clib_ParseVersion("0.1.0", &n), CLIB_OK);
    CLIB_EXPECT_EQ_INT(n, 100);
    CLIB_EXPECT_EQ_INT(Clib_ParseVersion("1.2.3", &n), CLIB_OK);
    CLIB_EXPECT_EQ_INT(n, 10203);
    CLIB_EXPECT_EQ_INT(Clib_ParseVersion("12.34.56", &n), CLIB_OK);
    CLIB_EXPECT_EQ_INT(n, 123456);
    CLIB_EXPECT_EQ_INT(Clib_ParseVersion("9999.99.99", &n), CLIB_OK);
    CLIB_EXPECT_EQ_INT(n, 99999999L);
    CLIB_EXPECT_EQ_INT(Clib_ParseVersion("0.0.0", &n), CLIB_OK);
    CLIB_EXPECT_EQ_INT(n, 0);
    CLIB_EXPECT_EQ_INT(Clib_ParseVersion(Clib_GetVersion(), &n), CLIB_OK);
    CLIB_EXPECT_EQ_INT(n, Clib_GetVersionNumber());
}

CLIB_TEST(ungueltige_texte)
{
    static const char *const k_falsch[] = {
        "", "1", "1.2", "1.2.3.4", "1..3", ".1.2", "1.2.", "a.b.c", "1.2.3 ", " 1.2.3",
        "-1.2.3", "+1.2.3", "1.100.0", "1.2.100", "10000.0.0", "1.2.3x", "1,2,3",
    };
    size_t i;
    long n = 4711;

    for (i = 0; i < sizeof k_falsch / sizeof k_falsch[0]; i++)
    {
        CLIB_EXPECT_EQ_INT(Clib_ParseVersion(k_falsch[i], &n), CLIB_ERR_FORMAT);
    }
    CLIB_EXPECT_EQ_INT(n, 4711);
    CLIB_EXPECT_EQ_INT(Clib_ParseVersion(NULL, &n), CLIB_ERR_NULL_ARG);
    CLIB_EXPECT_EQ_INT(Clib_ParseVersion("1.2.3", NULL), CLIB_ERR_NULL_ARG);
}

CLIB_TEST_MAIN(
    CLIB_TEST_ENTRY(gueltige_texte),
    CLIB_TEST_ENTRY(ungueltige_texte)
)
