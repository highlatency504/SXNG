#include <windows.h>

#ifdef USE_MEMORY
__declspec(dllimport) BOOL WINAPI XMemFreePhysicalPages(size_t, const size_t *);
#endif

#ifndef VALUE
#define VALUE 1
#endif

#ifdef REJECT_ATTACH
BOOL WINAPI DllMain(HINSTANCE module, DWORD reason, LPVOID reserved) {
    (void)module;
    (void)reserved;
    return reason != DLL_PROCESS_ATTACH;
}
#endif

__declspec(dllexport) int WINAPI sxng_lab_present(void) {
    int value = VALUE;
#ifdef USE_MEMORY
#ifdef SKIP_MEMORY
    if (GetTickCount64() == 0)
#endif
    value += XMemFreePhysicalPages(0, NULL);
#endif
    return value;
}

#ifdef GUEST
__declspec(dllexport) UINT64 WINAPI sxng_guest_required_services_v1(void) {
    return 0;
}

__declspec(dllexport) UINT32 WINAPI sxng_guest_entry_v1(const void *services, void *observation) {
    (void)services;
    (void)observation;
    return (UINT32)sxng_lab_present();
}
#endif
