#include <stdint.h>
#include <string.h>

#include "clib/core.h"
#include "clib_test.h"
#include "clib_test_core.h"

CLIB_TEST(append_inhalt_und_wachstum)
{
    ClibTestAllocator t;
    ClibAllocator a;
    ClibBuffer b;
    unsigned char bytes[300];
    size_t i;

    for (i = 0; i < sizeof bytes; i++)
    {
        bytes[i] = (unsigned char)(i * 7u);
    }
    clib_test_allocator_init(&t);
    a = clib_test_as_allocator(&t);
    CLIB_ASSERT_EQ_INT(Clib_BufferInit(&b, &a), CLIB_OK);
    CLIB_EXPECT_EQ_INT(Clib_BufferAppend(&b, NULL, 0), CLIB_OK);
    CLIB_EXPECT_TRUE(b.data == NULL);
    for (i = 0; i < sizeof bytes; i += 3)
    {
        CLIB_ASSERT_EQ_INT(Clib_BufferAppend(&b, bytes + i, 3), CLIB_OK);
    }
    CLIB_EXPECT_EQ_UINT(b.size, 300);
    CLIB_EXPECT_TRUE(b.capacity >= 300);
    CLIB_EXPECT_TRUE(memcmp(b.data, bytes, 300) == 0);
    Clib_BufferFree(&b);
    CLIB_EXPECT_TRUE(clib_test_allocator_is_clean(&t));
}

CLIB_TEST(append_fehler_laesst_puffer)
{
    ClibTestAllocator t;
    ClibAllocator a;
    ClibBuffer b;
    unsigned char *alt;

    clib_test_allocator_init_failing(&t, 1);
    a = clib_test_as_allocator(&t);
    CLIB_ASSERT_EQ_INT(Clib_BufferInit(&b, &a), CLIB_OK);
    CLIB_ASSERT_EQ_INT(Clib_BufferAppend(&b, "abcd", 4), CLIB_OK);
    alt = b.data;
    CLIB_EXPECT_EQ_INT(Clib_BufferAppend(&b, "efgh", 4), CLIB_ERR_NO_MEMORY);
    CLIB_EXPECT_EQ_INT(Clib_BufferAppend(&b, "x", SIZE_MAX), CLIB_ERR_OVERFLOW);
    CLIB_EXPECT_EQ_INT(Clib_BufferAppend(&b, NULL, 2), CLIB_ERR_NULL_ARG);
    CLIB_EXPECT_EQ_INT(Clib_BufferAppend(NULL, "x", 1), CLIB_ERR_NULL_ARG);
    CLIB_EXPECT_TRUE(b.data == alt);
    CLIB_EXPECT_EQ_UINT(b.size, 4);
    CLIB_EXPECT_EQ_UINT(b.capacity, 4);
    CLIB_EXPECT_TRUE(memcmp(b.data, "abcd", 4) == 0);
    Clib_BufferFree(&b);
    CLIB_EXPECT_TRUE(clib_test_allocator_is_clean(&t));
}

CLIB_TEST_MAIN(
    CLIB_TEST_ENTRY(append_inhalt_und_wachstum),
    CLIB_TEST_ENTRY(append_fehler_laesst_puffer)
)
