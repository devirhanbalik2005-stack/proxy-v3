#include <string.h>

#include "clib/core/allocator.h"
#include "clib_test.h"

static void *fail_allocate(void *context, size_t size)
{
    (void)context;
    (void)size;
    return NULL;
}

static void *fail_reallocate(void *context, void *block, size_t new_size)
{
    (void)context;
    (void)block;
    (void)new_size;
    return NULL;
}

static void fail_deallocate(void *context, void *block)
{
    (void)context;
    (void)block;
}

static const ClibAllocator k_fail = {fail_allocate, fail_reallocate, fail_deallocate, NULL};

static size_t offen(void)
{
    size_t n = 0;
    (void)Clib_GetDefaultAllocatorOutstanding(&n);
    return n;
}

CLIB_TEST(kopie_und_freigabe)
{
    unsigned char quelle[300];
    unsigned char *kopie = NULL;
    size_t i;
    size_t vorher = offen();

    for (i = 0; i < sizeof quelle; i++)
    {
        quelle[i] = (unsigned char)(i * 7u);
    }
    CLIB_ASSERT_EQ_INT(Clib_DuplicateBytes(NULL, quelle, sizeof quelle, (void **)&kopie), CLIB_OK);
    CLIB_ASSERT_TRUE(kopie != NULL);
    CLIB_EXPECT_TRUE(kopie != quelle);
    CLIB_EXPECT_EQ_INT(memcmp(kopie, quelle, sizeof quelle), 0);
    CLIB_EXPECT_EQ_UINT(offen(), vorher + 1);
    Clib_Deallocate(NULL, kopie);
    CLIB_EXPECT_EQ_UINT(offen(), vorher);
}

CLIB_TEST(fehler)
{
    const char q[] = "x";
    void *p = (void *)&p;

    CLIB_EXPECT_EQ_INT(Clib_DuplicateBytes(NULL, q, 1, NULL), CLIB_ERR_NULL_ARG);
    CLIB_EXPECT_EQ_INT(Clib_DuplicateBytes(NULL, NULL, 1, &p), CLIB_ERR_NULL_ARG);
    CLIB_EXPECT_TRUE(p == NULL);
    p = (void *)&p;
    CLIB_EXPECT_EQ_INT(Clib_DuplicateBytes(NULL, q, 0, &p), CLIB_ERR_INVALID_ARG);
    CLIB_EXPECT_TRUE(p == NULL);
    p = (void *)&p;
    CLIB_EXPECT_EQ_INT(Clib_DuplicateBytes(&k_fail, q, 1, &p), CLIB_ERR_NO_MEMORY);
    CLIB_EXPECT_TRUE(p == NULL);
}

CLIB_TEST_MAIN(
    CLIB_TEST_ENTRY(kopie_und_freigabe),
    CLIB_TEST_ENTRY(fehler)
)
