#include "clib/core/allocator.h"
#include "clib_test.h"

static size_t offen(void)
{
    size_t n = 0;
    (void)Clib_GetDefaultAllocatorOutstanding(&n);
    return n;
}

CLIB_TEST(groesse_null_ist_ungueltig)
{
    void *p = (void *)&p;
    size_t vorher = offen();

    CLIB_EXPECT_EQ_INT(Clib_Allocate(NULL, 0, &p), CLIB_ERR_INVALID_ARG);
    CLIB_EXPECT_TRUE(p == NULL);
    CLIB_EXPECT_EQ_UINT(offen(), vorher);
    p = (void *)&p;
    CLIB_EXPECT_EQ_INT(Clib_Reallocate(NULL, &p, 0), CLIB_ERR_INVALID_ARG);
    p = NULL;
    CLIB_EXPECT_EQ_INT(Clib_Reallocate(NULL, &p, 0), CLIB_ERR_INVALID_ARG);
    CLIB_EXPECT_TRUE(p == NULL);
    CLIB_EXPECT_EQ_UINT(offen(), vorher);
}

CLIB_TEST_MAIN(CLIB_TEST_ENTRY(groesse_null_ist_ungueltig))
