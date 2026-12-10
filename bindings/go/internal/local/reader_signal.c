#include "plasmite.h"

#if defined(_WIN32)
#include <windows.h>
#else
#include <dlfcn.h>
#endif

extern void plsGoReaderChanged(uint64_t token, bool removed);

bool pls_go_watch_reader(pls_reader_t *reader, uint64_t token) {
    typedef bool (*watch_fn)(const pls_reader_t *, void (*)(uint64_t, bool), uint64_t);
#if defined(_WIN32)
    HMODULE library = GetModuleHandleW(L"plasmite2.dll");
    watch_fn watch = library ? (watch_fn)GetProcAddress(library, "pls_internal_reader_watch") : NULL;
#else
    watch_fn watch = (watch_fn)dlsym(RTLD_DEFAULT, "pls_internal_reader_watch");
#endif
    return watch && watch(reader, plsGoReaderChanged, token);
}
