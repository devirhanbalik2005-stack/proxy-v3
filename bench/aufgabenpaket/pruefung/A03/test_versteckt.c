#include <stdint.h>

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

CLIB_TEST(zeroed_inhalt_und_freigabe)
{
    unsigned char *p = NULL;
    size_t i;
    size_t vorher = offen();
    int alle_null = 1;

    CLIB_ASSERT_EQ_INT(Clib_AllocateArrayZeroed(NULL, 1000, 3, (void **)&p), CLIB_OK);
    CLIB_ASSERT_TRUE(p != NULL);
    for (i = 0; i < 3000; i++)
    {
        if (p[i] != 0)
        {
            alle_null = 0;
        }
    }
    CLIB_EXPECT_TRUE(alle_null);
    CLIB_EXPECT_EQ_UINT(offen(), vorher + 1);
    Clib_Deallocate(NULL, p);
    CLIB_EXPECT_EQ_UINT(offen(), vorher);
}

CLIB_TEST(zeroed_fehler)
{
    void *p = (void *)&p;

    CLIB_EXPECT_EQ_INT(Clib_AllocateArrayZeroed(NULL, 4, 4, NULL), CLIB_ERR_NULL_ARG);
    CLIB_EXPECT_EQ_INT(Clib_AllocateArrayZeroed(NULL, 0, 4, &p), CLIB_ERR_INVALID_ARG);
    CLIB_EXPECT_TRUE(p == NULL);
    p = (void *)&p;
    CLIB_EXPECT_EQ_INT(Clib_AllocateArrayZeroed(NULL, 4, 0, &p), CLIB_ERR_INVALID_ARG);
    CLIB_EXPECT_TRUE(p == NULL);
    p = (void *)&p;
    CLIB_EXPECT_EQ_INT(Clib_AllocateArrayZeroed(NULL, SIZE_MAX / 2 + 1, 2, &p), CLIB_ERR_OVERFLOW);
    CLIB_EXPECT_TRUE(p == NULL);
    p = (void *)&p;
    CLIB_EXPECT_EQ_INT(Clib_AllocateArrayZeroed(&k_fail, 4, 4, &p), CLIB_ERR_NO_MEMORY);
    CLIB_EXPECT_TRUE(p == NULL);
}

CLIB_TEST_MAIN(
    CLIB_TEST_ENTRY(zeroed_inhalt_und_freigabe),
    CLIB_TEST_ENTRY(zeroed_fehler)
)
