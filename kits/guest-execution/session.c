#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <string.h>

#define TLS_INITIAL UINT32_C(0x53584E47)
#define TLS_MAIN UINT32_C(0x4D41494E)
#define TLS_ATTACH UINT32_C(0x4348494C)
#define TLS_WORKER UINT32_C(0x574F524B)

enum {
    OK = 0, INVALID_HANDLE = 2, TIMEOUT = 4, WRONG_THREAD = 6,
    INVALID_PATH = 7, ALREADY_EXISTS = 8, ACCESS_DENIED = 10,
    FILE_READ_EXISTING = 1, FILE_CREATE_NEW = 2,
};

typedef uint32_t (WINAPI *ThreadEntry)(uint64_t);

typedef struct {
    void *context;
    uint64_t (WINAPI *monotonic_ns)(void *);
    uint32_t (WINAPI *thread_start)(void *, ThreadEntry, uint64_t, uint32_t *);
    uint32_t (WINAPI *thread_wait)(void *, uint32_t, uint32_t, uint32_t *);
    uint32_t (WINAPI *file_open)(void *, const uint8_t *, uint32_t, uint32_t, uint32_t *);
    uint32_t (WINAPI *file_read)(void *, uint32_t, uint8_t *, uint32_t, uint32_t *);
    uint32_t (WINAPI *file_write)(void *, uint32_t, const uint8_t *, uint32_t, uint32_t *);
    uint32_t (WINAPI *file_close)(void *, uint32_t);
} SxngServicesV1;

typedef struct {
    uint32_t process_id;
    uint32_t marker;
    uint64_t value;
} SxngObservationV1;

_Static_assert(sizeof(SxngServicesV1) == 64, "Unexpected service ABI layout");
_Static_assert(sizeof(SxngObservationV1) == 16, "Unexpected observation ABI layout");

__declspec(thread) static volatile uint32_t thread_marker = TLS_INITIAL;
static volatile LONG worker_detaches;
static HANDLE worker_release;
static const SxngServicesV1 *owner_services;

BOOL WINAPI DllMain(HINSTANCE module, DWORD reason, LPVOID reserved) {
    (void)module;
    (void)reserved;
    if (reason == DLL_THREAD_ATTACH && thread_marker == TLS_INITIAL) {
        thread_marker = TLS_ATTACH;
    } else if (reason == DLL_THREAD_DETACH && thread_marker == TLS_WORKER) {
        InterlockedIncrement(&worker_detaches);
    }
    return TRUE;
}

__declspec(dllexport) uint64_t WINAPI sxng_guest_required_services_v1(void) {
    return UINT64_C(6);
}

static uint32_t WINAPI tls_worker(uint64_t owner_thread) {
    if (WaitForSingleObject(worker_release, 3000) != WAIT_OBJECT_0 ||
        thread_marker != TLS_ATTACH || GetCurrentThreadId() == owner_thread ||
        owner_services->file_close(owner_services->context, 0) != WRONG_THREAD) {
        return 0;
    }
    thread_marker = TLS_WORKER;
    return thread_marker;
}

static uint32_t WINAPI background_worker(uint64_t argument) {
    Sleep((DWORD)argument);
    return thread_marker;
}

static uint32_t verify_tls(const SxngServicesV1 *services) {
    if (thread_marker != TLS_INITIAL) return 41;
    thread_marker = TLS_MAIN;
    owner_services = services;
    worker_release = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!worker_release) return 42;

    uint32_t worker;
    uint32_t child_marker;
    void *context = services->context;
    if (services->thread_start(context, tls_worker, GetCurrentThreadId(), &worker) != OK) {
        CloseHandle(worker_release);
        return 43;
    }
    uint32_t poll = services->thread_wait(context, worker, 0, &child_marker);
    SetEvent(worker_release);
    if (services->thread_wait(context, worker, 5000, &child_marker) != OK) return 44;
    CloseHandle(worker_release);
    if (poll != TIMEOUT || child_marker != TLS_WORKER || thread_marker != TLS_MAIN ||
        InterlockedCompareExchange(&worker_detaches, 0, 0) != 1) return 45;
    if (services->thread_wait(context, worker, 0, &child_marker) != INVALID_HANDLE) return 46;
    return OK;
}

static uint32_t open_file(const SxngServicesV1 *services, const char *name, uint32_t mode, uint32_t *id) {
    return services->file_open(services->context, (const uint8_t *)name, (uint32_t)strlen(name), mode, id);
}

static uint32_t verify_paths(const SxngServicesV1 *services) {
    static const char *invalid[] = {
        "../sentinel.bin", "..\\sentinel.bin", "nested/child.bin", "C:\\sentinel.bin",
        "\\\\server\\file.bin", "seed.bin:other", "NUL.txt", "com1.log", "seed.bin.",
    };
    uint32_t ignored;
    for (size_t i = 0; i < sizeof(invalid) / sizeof(*invalid); ++i) {
        if (open_file(services, invalid[i], FILE_CREATE_NEW, &ignored) != INVALID_PATH) return 51;
    }
#ifdef CHECK_ALIAS
    if (open_file(services, "alias.bin", FILE_READ_EXISTING, &ignored) != INVALID_PATH) return 52;
    if (open_file(services, "alias.bin", FILE_CREATE_NEW, &ignored) != ALREADY_EXISTS) return 53;
#endif
    return OK;
}

static uint32_t transfer(const SxngServicesV1 *services, SxngObservationV1 *observation) {
    void *context = services->context;
    uint8_t bytes[256];
    uint8_t readback[257];
    uint32_t input, output, length, count;
    if (open_file(services, "seed.bin", FILE_READ_EXISTING, &input) != OK) return 61;
    if (services->file_read(context, input, bytes, sizeof(bytes), &length) != OK || length == 0) return 62;
    if (services->file_write(context, input, bytes, 1, &count) != ACCESS_DENIED) return 63;

    uint32_t opened = open_file(services, "result.bin", FILE_CREATE_NEW, &output);
    if (opened == ALREADY_EXISTS) {
        uint32_t worker;
        if (services->thread_start(context, background_worker, 100, &worker) != OK) return 64;
        return 91;
    }
    if (opened != OK) return 65;

    if (services->file_write(context, output, bytes, length, &count) != OK || count != length) return 66;
    if (services->file_close(context, output) != OK) return 67;
    if (services->file_read(context, output, readback, 1, &count) != INVALID_HANDLE) return 68;
    if (open_file(services, "result.bin", FILE_READ_EXISTING, &output) != OK) return 69;
    if (services->file_read(context, output, readback, sizeof(readback), &count) != OK ||
        count != length || memcmp(bytes, readback, length) != 0) return 70;
    if (services->file_read(context, output, readback, 1, &count) != OK || count != 0) return 71;
    if (services->file_close(context, output) != OK || services->file_close(context, input) != OK) return 72;
    observation->value = length;
    return OK;
}

__declspec(dllexport) uint32_t WINAPI sxng_guest_entry_v1(
    const SxngServicesV1 *services,
    SxngObservationV1 *observation
) {
    uint32_t status = verify_tls(services);
    if (status != OK) return status;
    observation->process_id = GetCurrentProcessId();
    observation->marker = thread_marker;
    status = verify_paths(services);
    if (status != OK) return status;
    status = transfer(services, observation);
    return status == OK ? 7 : status;
}
