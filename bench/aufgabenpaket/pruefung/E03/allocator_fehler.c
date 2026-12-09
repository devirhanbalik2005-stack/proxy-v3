/*
 * Zentrale Speicherverwaltung. Dies ist die einzige Datei in libs/, die
 * malloc, realloc und free aufruft (geprueft von clib_meta).
 */
#include "clib/core/allocator.h"

#include <stdint.h>
#include <stdlib.h>

#include "clib/core/checked.h"

static void *clib_std_allocate(void *context, size_t size)
{
    (void)context;
    return malloc(size);
}

static void *clib_std_reallocate(void *context, void *block, size_t new_size)
{
    (void)context;
    return realloc(block, new_size);
}

static void clib_std_deallocate(void *context, void *block)
{
    (void)context;
    free(block);
}

static const ClibAllocator clib_std_allocator = {
    clib_std_allocate, clib_std_reallocate, clib_std_deallocate, NULL};

/* Aktueller Standard-Allokator (Kopie, damit der Aufrufer seine Struktur nicht halten muss). */
static ClibAllocator clib_default_allocator = {
    clib_std_allocate, clib_std_reallocate, clib_std_deallocate, NULL};

#if defined(CLIB_ALLOCATOR_TRACKING)
/* Offene Bloecke des Standard-Allokators. Nicht thread-sicher (nur Test-/Debug-Builds). */
static size_t clib_default_outstanding = 0;
#endif

static int clib_allocator_complete(const ClibAllocator *allocator)
{
    return allocator->allocate != NULL && allocator->reallocate != NULL &&
           allocator->deallocate != NULL;
}

/* Liefert den wirksamen Allokator; setzt *is_default, wenn es der Standard ist. */
static const ClibAllocator *clib_resolve(const ClibAllocator *allocator, int *is_default)
{
    if (allocator == NULL || allocator == &clib_default_allocator)
    {
        *is_default = 1;
        return &clib_default_allocator;
    }
    *is_default = 0;
    return allocator;
}

static void clib_track(int is_default, int delta)
{
#if defined(CLIB_ALLOCATOR_TRACKING)
    if (is_default)
    {
        if (delta > 0)
        {
            clib_default_outstanding++;
        }
        else if (clib_default_outstanding > 0)
        {
            clib_default_outstanding--;
        }
    }
#else
    (void)is_default;
    (void)delta;
#endif
}

const ClibAllocator *Clib_GetDefaultAllocator(void)
{
    return &clib_default_allocator;
}

ClibStatus Clib_SetDefaultAllocator(const ClibAllocator *allocator)
{
    if (allocator == NULL)
    {
        allocator = &clib_std_allocator;
    }
    if (!clib_allocator_complete(allocator))
    {
        return CLIB_ERR_INVALID_ARG;
    }
#if defined(CLIB_ALLOCATOR_TRACKING)
    if (clib_default_outstanding != 0)
    {
        return CLIB_ERR_STATE;
    }
#endif
    if (allocator != &clib_default_allocator)
    {
        clib_default_allocator = *allocator;
    }
    return CLIB_OK;
}

ClibStatus Clib_GetDefaultAllocatorOutstanding(size_t *out_count)
{
    if (out_count == NULL)
    {
        return CLIB_ERR_NULL_ARG;
    }
#if defined(CLIB_ALLOCATOR_TRACKING)
    *out_count = clib_default_outstanding;
    return CLIB_OK;
#else
    return CLIB_ERR_UNSUPPORTED;
#endif
}

ClibStatus Clib_Allocate(const ClibAllocator *allocator, size_t size, void **out_block)
{
    const ClibAllocator *a;
    int is_default;
    void *block;

    if (out_block == NULL)
    {
        return CLIB_ERR_NULL_ARG;
    }
    *out_block = NULL;
    a = clib_resolve(allocator, &is_default);
    if (size == 0 || !clib_allocator_complete(a))
    {
        return CLIB_ERR_INVALID_ARG;
    }
    block = a->allocate(a->context, size);
    if (block == NULL)
    {
        return CLIB_ERR_NO_MEMORY;
    }
    clib_track(is_default, +1);
    *out_block = block;
    return CLIB_OK;
}

ClibStatus Clib_AllocateArray(const ClibAllocator *allocator, size_t count, size_t element_size,
                              void **out_block)
{
    size_t total;

    if (out_block == NULL)
    {
        return CLIB_ERR_NULL_ARG;
    }
    *out_block = NULL;
    if (count == 0 || element_size == 0)
    {
        return CLIB_ERR_INVALID_ARG;
    }
    if (Clib_MulSize(count, element_size, &total) != CLIB_OK)
    {
        return CLIB_ERR_OVERFLOW;
    }
    return Clib_Allocate(allocator, total, out_block);
}

ClibStatus Clib_Reallocate(const ClibAllocator *allocator, void **in_out_block, size_t new_size)
{
    const ClibAllocator *a;
    int is_default;
    void *fresh;

    if (in_out_block == NULL)
    {
        return CLIB_ERR_NULL_ARG;
    }
    if (*in_out_block == NULL)
    {
        return Clib_Allocate(allocator, new_size, in_out_block);
    }
    a = clib_resolve(allocator, &is_default);
    if (new_size == 0 || !clib_allocator_complete(a))
    {
        return CLIB_ERR_INVALID_ARG;
    }
    fresh = a->reallocate(a->context, *in_out_block, new_size);
    if (fresh == NULL)
    {
        return CLIB_ERR_NO_MEMORY; /* alter Block bleibt gueltig */
    }
    *in_out_block = fresh;
    return CLIB_OK;
}

ClibStatus Clib_ReallocateArray(const ClibAllocator *allocator, void **in_out_block,
                                size_t count, size_t element_size)
{
    size_t total;

    if (in_out_block == NULL)
    {
        return CLIB_ERR_NULL_ARG;
    }
    if (count == 0 || element_size == 0)
    {
        return CLIB_ERR_INVALID_ARG;
    }
    total = count * element_size;
    return Clib_Reallocate(allocator, in_out_block, total);
}

void Clib_Deallocate(const ClibAllocator *allocator, void *block)
{
    const ClibAllocator *a;
    int is_default;

    if (block == NULL)
    {
        return;
    }
    a = clib_resolve(allocator, &is_default);
    if (a->deallocate == NULL)
    {
        return; /* unvollstaendiger Allokator: nichts freigeben statt abzustuerzen */
    }
    a->deallocate(a->context, block);
    clib_track(is_default, -1);
}
