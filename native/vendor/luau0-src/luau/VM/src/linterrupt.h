// attn (native/vendor/luau0-src.patch): built-in loops that can outlast a script's time limit
// call the host's interrupt, as match() in lstrlib.cpp does, so the host can stop them.
#pragma once

#include "lstate.h"

#include <string.h>

// The interrupt's gc argument from a built-in's loop: unlike a safepoint (-1), which comes every few
// instructions and which a host samples, it comes about every 10 us of work, so a host can read its
// clock at each one. rune-luau's watchdog does (crates/rune-luau/src/watchdog.rs).
#define LUAI_INTERRUPTBUILTIN -2

// Loop steps between two interrupts: elements in a table or result loop, bytes in a byte loop, and
// bytes of one memcpy, memmove or memset. Each is about 10 us of the cheapest loop of its kind
// (table.sort's comparisons, string.upper's bytes, buffer.fill's bytes) and more for the others,
// up to 0.2 ms for string.split's pieces: on ai-sandbox (2026-12-05) a cut landed within that past
// its limit, and the checks cost at most 15% of a call that runs to its end.
#define LUAI_INTERRUPTITEMS 4096
#define LUAI_INTERRUPTBYTES 16384
#define LUAI_INTERRUPTCOPY 262144

inline void luaI_interrupt(lua_State* L)
{
    void (*interrupt)(lua_State*, int) = L->global->cb.interrupt;

    if (LUAU_UNLIKELY(!!interrupt))
    {
        // this interrupt is not yieldable
        L->nCcalls++;
        interrupt(L, LUAI_INTERRUPTBUILTIN);
        L->nCcalls--;
    }
}

inline void luaI_interruptitems(lua_State* L, size_t step)
{
    if ((step & (LUAI_INTERRUPTITEMS - 1)) == 0)
        luaI_interrupt(L);
}

inline void luaI_interruptbytes(lua_State* L, size_t step)
{
    if ((step & (LUAI_INTERRUPTBYTES - 1)) == 0)
        luaI_interrupt(L);
}

inline void luaI_memcpy(lua_State* L, void* dst, const void* src, size_t size)
{
    for (size_t done = 0; done < size; done += LUAI_INTERRUPTCOPY)
    {
        luaI_interrupt(L);
        size_t chunk = size - done < LUAI_INTERRUPTCOPY ? size - done : LUAI_INTERRUPTCOPY;
        memcpy((char*)dst + done, (const char*)src + done, chunk);
    }
}

inline void luaI_memmove(lua_State* L, void* dst, const void* src, size_t size)
{
    if (dst <= src)
    {
        for (size_t done = 0; done < size; done += LUAI_INTERRUPTCOPY)
        {
            luaI_interrupt(L);
            size_t chunk = size - done < LUAI_INTERRUPTCOPY ? size - done : LUAI_INTERRUPTCOPY;
            memmove((char*)dst + done, (const char*)src + done, chunk);
        }
    }
    else
    {
        for (size_t left = size; left > 0;)
        {
            luaI_interrupt(L);
            size_t chunk = left < LUAI_INTERRUPTCOPY ? left : LUAI_INTERRUPTCOPY;
            left -= chunk;
            memmove((char*)dst + left, (const char*)src + left, chunk);
        }
    }
}

inline void luaI_memset(lua_State* L, void* dst, int value, size_t size)
{
    for (size_t done = 0; done < size; done += LUAI_INTERRUPTCOPY)
    {
        luaI_interrupt(L);
        size_t chunk = size - done < LUAI_INTERRUPTCOPY ? size - done : LUAI_INTERRUPTCOPY;
        memset((char*)dst + done, value, chunk);
    }
}
