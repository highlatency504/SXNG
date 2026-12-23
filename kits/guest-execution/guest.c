#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

#define CLOCK_SERVICE UINT64_C(1)
#define TLS_INITIAL UINT32_C(0x53584E47)
#define TLS_ATTACHED UINT32_C(0x544C5321)

typedef struct {
    void *context;
    uint64_t (WINAPI *monotonic_ns)(void *);
} SxngServicesV1;

typedef struct {
    uint32_t process_id;
    uint32_t marker;
    uint64_t value;
} SxngObservationV1;

__declspec(thread) static volatile uint32_t thread_marker = TLS_INITIAL;

BOOL WINAPI DllMain(HINSTANCE module, DWORD reason, LPVOID reserved) {
    (void)module;
    (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) {
        if (thread_marker != TLS_INITIAL) {
            return FALSE;
        }
        thread_marker = TLS_ATTACHED;
#ifdef REJECT_ATTACH
        return FALSE;
#endif
    }
    return TRUE;
}

__declspec(dllexport) uint64_t WINAPI sxng_guest_required_services_v1(void) {
#ifdef REQUIRE_UNAVAILABLE
    return CLOCK_SERVICE | UINT64_C(8);
#else
    return CLOCK_SERVICE;
#endif
}

#ifndef OMIT_ENTRY
__declspec(dllexport) uint32_t WINAPI sxng_guest_entry_v1(
    const SxngServicesV1 *services,
    SxngObservationV1 *observation
) {
#ifdef REQUIRE_UNAVAILABLE
    (void)services;
    (void)observation;
    ExitProcess(73);
#else
    if (thread_marker != TLS_ATTACHED) {
        return 81;
    }
    uint64_t first = services->monotonic_ns(services->context);
    uint64_t second = services->monotonic_ns(services->context);
    if (second < first) {
        return 82;
    }
    observation->process_id = GetCurrentProcessId();
    observation->marker = thread_marker;
    observation->value = second;
    return 7;
#endif
}
#endif
