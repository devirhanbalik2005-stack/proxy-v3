#include <stddef.h>
#include <string.h>

#include "clib/core/allocator.h"
#include "clib_test.h"

static int g_realloc_fehlschlag = 0;

static void *t_allocate(void *context, size_t size)
{
    (void)context;
    return Clib_GetDefaultAllocator()->allocate(Clib_GetDefaultAllocator()->context, size);
}

static void *t_reallocate(void *context, void *block, size_t new_size)
{
    (void)context;
    if (g_realloc_fehlschlag)
    {
        return NULL;
    }
    return Clib_GetDefaultAllocator()->reallocate(Clib_GetDefaultAllocator()->context, block, new_size);
}

static void t_deallocate(void *context, void *block)
{
    (void)context;
    Clib_GetDefaultAllocator()->deallocate(Clib_GetDefaultAllocator()->context, block);
}

static const ClibAllocator k_test = {t_allocate, t_reallocate, t_deallocate, NULL};

CLIB_TEST(alter_block_bleibt_gueltig)
{
    unsigned char *p = NULL;
    void *alt;

    CLIB_ASSERT_EQ_INT(Clib_AllocateArray(&k_test, 8, 1, (void **)&p), CLIB_OK);
    memset(p, 0xAB, 8);
    alt = p;
    g_realloc_fehlschlag = 1;
    CLIB_EXPECT_EQ_INT(Clib_ReallocateArray(&k_test, (void **)&p, 1024, 1), CLIB_ERR_NO_MEMORY);
    CLIB_EXPECT_TRUE(p == alt);
    CLIB_EXPECT_EQ_INT(Clib_Reallocate(&k_test, (void **)&p, 2048), CLIB_ERR_NO_MEMORY);
    CLIB_EXPECT_TRUE(p == alt);
    g_realloc_fehlschlag = 0;
    if (p != NULL)
    {
        CLIB_EXPECT_EQ_UINT(p[7], 0xAB);
        Clib_Deallocate(&k_test, p);
    }
}

CLIB_TEST_MAIN(CLIB_TEST_ENTRY(alter_block_bleibt_gueltig))
