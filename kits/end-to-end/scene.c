#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

#ifndef TITLE_BUILD
#define TITLE_BUILD 1
#endif

#define IMPORT __declspec(dllimport)
#define PAGE_BYTES ((size_t)65536)
#define TEXTURE_WIDTH 128
#define TEXTURE_HEIGHT 64
#define TEXTURE_BYTES (TEXTURE_WIDTH * TEXTURE_HEIGHT * 4)
#define FRAME_WIDTH 96
#define FRAME_HEIGHT 64
#define FRAME_BYTES (FRAME_WIDTH * FRAME_HEIGHT * 4)
#define SPRITE 8
#define MAX_PAGES 16
#define MAX_SLOTS 64
#define MAX_STEPS 256
#define COMPLETE UINT32_C(0x53434E45)
#define SAVE_MAGIC UINT32_C(0x56415331)
#define ASSET_MAGIC UINT32_C(0x54584531)

enum {
    HELLO = 0, CLOCK = 1, FILE_OPEN = 2, FILE_READ = 3, FILE_WRITE = 4, FILE_CLOSE = 5, FINISH = 6,
    NOT_FOUND = 9, MODE_READ = 1, MODE_CREATE = 2,
};

enum { GREETING = 1, MEMORY, ASSET, TEXTURE, RESTORE, INTERACTION, AUDIO_MEMORY, FRAME, SAVE, PROBE };

typedef struct { uint32_t flags, table_pages, preserved; uint64_t low, high; } VirtualConfig;
typedef struct {
    uint32_t dimension;
    uint64_t alignment, width;
    uint32_t height;
    uint16_t layers, mips;
    uint32_t format, samples, quality, layout, flags;
} TextureDesc;
typedef struct { uint32_t magic, run; int32_t x, y; uint32_t steps, build, checksum; } SaveRecord;
typedef struct { int8_t dx, dy; } Step;

IMPORT HRESULT WINAPI D3D12ConfigureVirtualMemoryX(VirtualConfig *);
IMPORT void *WINAPI XMemVirtualAlloc(void *, size_t, uint32_t, uint64_t, uint32_t);
IMPORT BOOL WINAPI XMemAllocatePhysicalPages(uint64_t, size_t *, size_t *);
IMPORT BOOL WINAPI XMemFreePhysicalPages(size_t, const size_t *);
IMPORT void *WINAPI XMemMapPhysicalPages(void *, size_t, const size_t *);
IMPORT HRESULT WINAPI XGCreateTextureComputer(const TextureDesc *, void **);
IMPORT HRESULT WINAPI DStorageGetFactory(const GUID *, void **);
IMPORT HRESULT WINAPI ApuCreateHeap(uint32_t, uint32_t);
IMPORT HRESULT WINAPI ApuAlloc(void **, uint32_t *, uint32_t, uint32_t, uint32_t);
IMPORT void *WINAPI ApuMapApuAddress(uint32_t);
IMPORT void WINAPI ApuFree(void *);
IMPORT HRESULT WINAPI XApuConnect(const void *, void *, void **);
IMPORT HRESULT WINAPI XDspConnectWithMaximumStreamLimit(void *, uint32_t, uint32_t, uint32_t, uint32_t, void **);

static const GUID FACTORY = {0x62959d11, 0xd45f, 0x4884, {0xa0, 0xa3, 0xf7, 0x86, 0x2e, 0xa2, 0x43, 0xae}};
static const GUID STORAGE_FILE = {0x43704f9f, 0x27c6, 0x4a9f, {0x88, 0x15, 0xd1, 0x65, 0x27, 0x89, 0x4d, 0xf4}};
static const GUID STORAGE_QUEUE = {0xcfdbd83f, 0x9e06, 0x4fda, {0x8e, 0xa5, 0x69, 0x04, 0x21, 0x37, 0xf4, 0x9b}};

static HANDLE incoming, outgoing;
static uint8_t asset[8 + TEXTURE_BYTES];
static uint8_t resolved[TEXTURE_BYTES];
static uint8_t frame[FRAME_BYTES];
static uint8_t request[4 + 65536];
static uint8_t *tiled, *alias;
static size_t pages[MAX_PAGES];
static size_t page_count;
static uint64_t detail;

static int transfer(int writing, void *buffer, uint32_t length) {
    uint8_t *next = buffer;
    while (length != 0) {
        DWORD count;
        BOOL done = writing ? WriteFile(outgoing, next, length, &count, NULL) : ReadFile(incoming, next, length, &count, NULL);
        if (!done || count == 0) return 0;
        next += count;
        length -= count;
    }
    return 1;
}

static uint32_t call(uint8_t opcode, void *payload, uint32_t length, void *result, uint32_t capacity, uint32_t *received) {
    uint32_t size = 1 + length, status;
    if (!transfer(1, &size, sizeof(size)) || !transfer(1, &opcode, 1) || !transfer(1, payload, length) ||
        !transfer(0, &size, sizeof(size)) || size < sizeof(status) || size - sizeof(status) > capacity ||
        !transfer(0, &status, sizeof(status))) return UINT32_MAX;
    *received = size - (uint32_t)sizeof(status);
    return transfer(0, result, *received) ? status : UINT32_MAX;
}

static uint32_t open_file(const char *name, uint32_t mode, uint32_t *id) {
    uint32_t received, length = (uint32_t)strlen(name);
    memcpy(request, &mode, 4);
    memcpy(request + 4, name, length);
    return call(FILE_OPEN, request, 4 + length, id, sizeof(*id), &received);
}

static int close_file(uint32_t id) {
    uint32_t received;
    return call(FILE_CLOSE, &id, sizeof(id), NULL, 0, &received) == 0;
}

static uint32_t load(const char *name, void *buffer, uint32_t capacity, uint32_t *length) {
    uint32_t id, status = open_file(name, MODE_READ, &id);
    if (status != 0) return status;
    uint32_t arguments[] = {id, capacity};
    status = call(FILE_READ, arguments, sizeof(arguments), buffer, capacity, length);
    return close_file(id) ? status : UINT32_MAX;
}

static uint32_t store(const char *name, const void *buffer, uint32_t length) {
    uint32_t id, count, received, status = open_file(name, MODE_CREATE, &id);
    if (status != 0) return status;
    memcpy(request, &id, 4);
    memcpy(request + 4, buffer, length);
    status = call(FILE_WRITE, request, 4 + length, &count, sizeof(count), &received);
    if (!close_file(id)) return UINT32_MAX;
    return status == 0 && count != length ? UINT32_MAX : status;
}

static uint32_t checksum(const void *buffer, size_t length) {
    const uint8_t *bytes = buffer;
    uint32_t hash = UINT32_C(2166136261);
    for (size_t index = 0; index < length; ++index) hash = (hash ^ bytes[index]) * UINT32_C(16777619);
    return hash;
}

static void named(char *output, const char *prefix, uint32_t number) {
    size_t length = strlen(prefix);
    memcpy(output, prefix, length);
    for (int digit = 3; digit >= 0; --digit, number /= 10) output[length + digit] = (char)('0' + number % 10);
    memcpy(output + length + 4, ".bin", 5);
}

static int fail(uint64_t code) {
    detail = code;
    return 0;
}

static void *method(void *object, unsigned slot) {
    return (*(void ***)object)[slot];
}

typedef uint32_t (WINAPI *Release)(void *);
#define RELEASE(object, slot) ((Release)method((object), (slot)))(object)

static int greeting(void) {
    uint8_t hello[14] = {'S', 'X', 'N', 'G', 1, 0, 5};
    uint64_t services, first, second;
    uint32_t received;
    if (call(HELLO, hello, sizeof(hello), &services, sizeof(services), &received) != 0 || (services & 5) != 5) return fail(1);
    if (call(CLOCK, NULL, 0, &first, sizeof(first), &received) != 0 ||
        call(CLOCK, NULL, 0, &second, sizeof(second), &received) != 0 || second < first) return fail(2);
    return 1;
}

static int memory(void) {
    VirtualConfig config = {0, 4, 0, 0, 0};
    HRESULT result = D3D12ConfigureVirtualMemoryX(&config);
    if (FAILED(result)) return fail((uint32_t)result);
    const uint32_t placeholder = 0x42000;
    tiled = XMemVirtualAlloc(NULL, MAX_PAGES * PAGE_BYTES, placeholder, 7, PAGE_NOACCESS);
    if (!tiled) return fail(GetLastError());
    alias = XMemVirtualAlloc(NULL, MAX_PAGES * PAGE_BYTES, placeholder, 7, PAGE_NOACCESS);
    if (!alias) return fail(GetLastError());
    if ((uint64_t)tiled < config.low || (uint64_t)tiled + MAX_PAGES * PAGE_BYTES - 1 > config.high) return fail(1);
    return 1;
}

static int stream(void) {
    typedef HRESULT (WINAPI *OpenFile)(void *, const wchar_t *, const GUID *, void **);
    typedef HANDLE (WINAPI *GetHandle)(void *);
    void *factory, *file;
    HRESULT result = DStorageGetFactory(&FACTORY, &factory);
    if (FAILED(result)) return fail((uint32_t)result);
    result = ((OpenFile)method(factory, 4))(factory, L"scene.pak", &STORAGE_FILE, &file);
    if (FAILED(result)) return RELEASE(factory, 2), fail((uint32_t)result);
    HANDLE handle = ((GetHandle)method(file, 4))(file);
    DWORD count = 0;
    BOOL read = handle != INVALID_HANDLE_VALUE && ReadFile(handle, asset, sizeof(asset), &count, NULL);
    DWORD error = GetLastError();
    if (handle != INVALID_HANDLE_VALUE) CloseHandle(handle);
    RELEASE(file, 2);
    RELEASE(factory, 2);
    if (!read) return fail(error);
    uint32_t header[2];
    memcpy(header, asset, sizeof(header));
    if (count != sizeof(asset) || header[0] != ASSET_MAGIC || header[1] != checksum(asset + 8, TEXTURE_BYTES)) return fail(1);
    return 1;
}

static int texture(void) {
    typedef HRESULT (WINAPI *GetLayout)(void *, void *);
    typedef HRESULT (WINAPI *CopyInto)(void *, void *, uint32_t, uint32_t, const void *, uint32_t, uint32_t);
    typedef HRESULT (WINAPI *CopyFrom)(void *, void *, uint32_t, uint32_t, uint32_t, const void *, uint32_t, uint32_t);
    TextureDesc desc = {3, 0, TEXTURE_WIDTH, TEXTURE_HEIGHT, 1, 1, 28, 1, 0, 0x109, 0};
    static uint64_t layout[0x1B40 / 8];
    void *computer;
    HRESULT result = XGCreateTextureComputer(&desc, &computer);
    if (FAILED(result)) return fail((uint32_t)result);
    result = ((GetLayout)method(computer, 2))(computer, layout);
    page_count = (size_t)((layout[0] + PAGE_BYTES - 1) / PAGE_BYTES);
    if (FAILED(result) || page_count == 0 || page_count > MAX_PAGES) return RELEASE(computer, 1), fail((uint32_t)result);
    size_t count = page_count;
    if (!XMemAllocatePhysicalPages(0, &count, pages) || count != page_count ||
        XMemMapPhysicalPages(tiled, page_count, pages) != tiled ||
        XMemMapPhysicalPages(alias, page_count, pages) != alias) return RELEASE(computer, 1), fail(GetLastError());
    result = ((CopyInto)method(computer, 8))(computer, tiled, 0, 0, asset + 8, TEXTURE_WIDTH * 4, TEXTURE_BYTES);
    if (SUCCEEDED(result))
        result = ((CopyFrom)method(computer, 9))(computer, resolved, 0, 0, 0, alias, TEXTURE_WIDTH * 4, TEXTURE_BYTES);
    RELEASE(computer, 1);
    if (FAILED(result)) return fail((uint32_t)result);
    if (memcmp(tiled, asset + 8, TEXTURE_BYTES) == 0) return fail(1);
    if (memcmp(resolved, asset + 8, TEXTURE_BYTES) != 0) return fail(2);
    return 1;
}

static int restore(SaveRecord *state) {
    memset(state, 0, sizeof(*state));
    for (uint32_t slot = 1; slot <= MAX_SLOTS; ++slot) {
        char name[24];
        SaveRecord record;
        uint32_t length;
        named(name, "slot-", slot);
        uint32_t status = load(name, &record, sizeof(record), &length);
        if (status == NOT_FOUND) return 1;
        if (status != 0) return fail(status);
        if (length != sizeof(record) || record.magic != SAVE_MAGIC || record.run != slot ||
            record.checksum != checksum(&record, offsetof(SaveRecord, checksum))) return fail(0x100 + slot);
        *state = record;
    }
    return fail(0x200);
}

static int32_t clamp(int32_t value, int32_t limit) {
    return value < 0 ? 0 : value > limit ? limit : value;
}

static int interact(SaveRecord *state) {
    char name[24];
    Step steps[MAX_STEPS];
    uint32_t length;
    ++state->run;
    named(name, "input-", state->run);
    uint32_t status = load(name, steps, sizeof(steps), &length);
    if (status == NOT_FOUND) return 1;
    if (status != 0 || length % sizeof(Step) != 0) return fail(status);
    for (uint32_t index = 0; index < length / sizeof(Step); ++index) {
        state->x = clamp(state->x + steps[index].dx, FRAME_WIDTH - SPRITE);
        state->y = clamp(state->y + steps[index].dy, FRAME_HEIGHT - SPRITE);
        ++state->steps;
    }
    return 1;
}

static int compose(const SaveRecord *state) {
    for (int32_t y = 0; y < FRAME_HEIGHT; ++y) {
        for (int32_t x = 0; x < FRAME_WIDTH; ++x) {
            uint8_t *pixel = frame + (y * FRAME_WIDTH + x) * 4;
            memcpy(pixel, resolved + (y * TEXTURE_WIDTH + (x + (int32_t)state->steps) % TEXTURE_WIDTH) * 4, 4);
            if (x >= state->x && x < state->x + SPRITE && y >= state->y && y < state->y + SPRITE)
                for (int channel = 0; channel < 3; ++channel) pixel[channel] = (uint8_t)(255 - pixel[channel]);
        }
    }
    char name[24];
    named(name, "frame-", state->run);
    uint32_t status = store(name, frame, sizeof(frame));
    return status == 0 ? 1 : fail(status);
}

static int save(SaveRecord *state) {
    char name[24];
    state->magic = SAVE_MAGIC;
    state->build = TITLE_BUILD;
    state->checksum = checksum(state, offsetof(SaveRecord, checksum));
    named(name, "slot-", state->run);
    uint32_t status = store(name, state, sizeof(*state));
    return status == 0 ? 1 : fail(status);
}

static int audio_memory(void) {
    void *host = NULL;
    uint32_t address = 0;
    HRESULT result = ApuCreateHeap(65536, 0);
    if (SUCCEEDED(result)) result = ApuAlloc(&host, &address, 4096, 256, 0);
    if (FAILED(result)) return fail((uint32_t)result);
    int mapped = address % 256 == 0 && ApuMapApuAddress(address) == host;
    ApuFree(host);
    return mapped ? 1 : fail(1);
}

static HRESULT create_queue(void) {
    typedef HRESULT (WINAPI *CreateQueue)(void *, const void *, const GUID *, void **);
    const struct { uint32_t source; uint16_t capacity; int8_t priority; const char *name; void *device; }
        desc = {0, 128, 0, "scene", NULL};
    void *factory, *queue = NULL;
    HRESULT result = DStorageGetFactory(&FACTORY, &factory);
    if (FAILED(result)) return result;
    result = ((CreateQueue)method(factory, 10))(factory, &desc, &STORAGE_QUEUE, &queue);
    RELEASE(factory, 2);
    return result;
}

static int probe(const char *service) {
    static uint64_t scratch[2][512];
    void *object = NULL;
    HRESULT result = E_INVALIDARG;
    if (strcmp(service, "apu") == 0) result = XApuConnect(scratch[0], scratch[1], &object);
    if (strcmp(service, "dsp") == 0) result = XDspConnectWithMaximumStreamLimit(scratch[0], 1, 0, 0, 0, &object);
    if (strcmp(service, "queue") == 0) result = create_queue();
    return fail((uint32_t)result);
}

static uint32_t session(void) {
    SaveRecord state;
    char service[16];
    if (!greeting()) return GREETING;
    if (GetEnvironmentVariableA("SXNG_LAB_PROBE", service, sizeof(service)) != 0) return probe(service), PROBE;
    if (!memory()) return MEMORY;
    if (!stream()) return ASSET;
    if (!texture()) return TEXTURE;
    if (!restore(&state)) return RESTORE;
    if (!interact(&state)) return INTERACTION;
    if (!audio_memory()) return AUDIO_MEMORY;
    if (!compose(&state)) return FRAME;
    if (!save(&state)) return SAVE;
    detail = checksum(frame, sizeof(frame));
    return 0;
}

static void release_memory(void) {
    if (page_count != 0) {
        XMemMapPhysicalPages(tiled, page_count, NULL);
        XMemMapPhysicalPages(alias, page_count, NULL);
        XMemFreePhysicalPages(page_count, pages);
    }
}

int main(void) {
    incoming = GetStdHandle(STD_INPUT_HANDLE);
    outgoing = GetStdHandle(STD_OUTPUT_HANDLE);
    uint32_t phase = session();
    release_memory();
    uint8_t observation[12];
    uint32_t received, marker = phase == 0 ? COMPLETE : phase;
    memcpy(observation, &marker, 4);
    memcpy(observation + 4, &detail, 8);
    if (call(FINISH, observation, sizeof(observation), NULL, 0, &received) != 0) return 100;
    return (int)phase;
}
