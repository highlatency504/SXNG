#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <string.h>

enum {
    HELLO = 0, CLOCK = 1, FILE_OPEN = 2, FILE_READ = 3,
    FILE_WRITE = 4, FILE_CLOSE = 5, FINISH = 6,
    INVALID_PATH = 7, ALREADY_EXISTS = 8,
    MODE_READ = 1, MODE_CREATE = 2,
};

#define TLS_INITIAL UINT32_C(0x58454E47)
#define TLS_MAIN UINT32_C(0x4D41494E)
#define TLS_WORKER UINT32_C(0x574F524B)

__declspec(thread) static volatile uint32_t tls = TLS_INITIAL;
static HANDLE outgoing;
static HANDLE incoming;

static int send_all(const void *buffer, uint32_t length) {
    const uint8_t *next = buffer;
    while (length != 0) {
        DWORD count;
        if (!WriteFile(outgoing, next, length, &count, NULL) || count == 0) return 0;
        next += count;
        length -= count;
    }
    return 1;
}

static int receive_all(void *buffer, uint32_t length) {
    uint8_t *next = buffer;
    while (length != 0) {
        DWORD count;
        if (!ReadFile(incoming, next, length, &count, NULL) || count == 0) return 0;
        next += count;
        length -= count;
    }
    return 1;
}

static uint32_t call(uint8_t opcode, const void *payload, uint32_t length, void *result, uint32_t capacity, uint32_t *received) {
    uint32_t frame = 1 + length;
    uint32_t status;
    const uint32_t status_size = sizeof(status);
    if (!send_all(&frame, sizeof(frame)) || !send_all(&opcode, sizeof(opcode)) || !send_all(payload, length) ||
        !receive_all(&frame, sizeof(frame)) || frame < status_size || frame - status_size > capacity ||
        !receive_all(&status, sizeof(status))) return UINT32_MAX;
    *received = frame - status_size;
    return receive_all(result, *received) ? status : UINT32_MAX;
}

static uint32_t open_file(const char *name, uint32_t mode, uint32_t *id) {
    uint8_t payload[68];
    uint32_t length = (uint32_t)strlen(name);
    uint32_t received;
    memcpy(payload, &mode, sizeof(mode));
    memcpy(payload + sizeof(mode), name, length);
    uint32_t status = call(FILE_OPEN, payload, length + (uint32_t)sizeof(mode), id, sizeof(*id), &received);
    return status == 0 && received != sizeof(*id) ? UINT32_MAX : status;
}

static int write_file(uint32_t id, const void *buffer, uint32_t length) {
    uint8_t payload[260];
    uint32_t count;
    uint32_t received;
    memcpy(payload, &id, sizeof(id));
    memcpy(payload + sizeof(id), buffer, length);
    return call(FILE_WRITE, payload, length + (uint32_t)sizeof(id), &count, sizeof(count), &received) == 0 &&
        received == sizeof(count) && count == length;
}

static int read_file(uint32_t id, uint8_t *buffer, uint32_t capacity, uint32_t *length) {
    uint32_t payload[] = {id, capacity};
    return call(FILE_READ, payload, sizeof(payload), buffer, capacity, length) == 0;
}

static int close_file(uint32_t id) {
    uint32_t received;
    return call(FILE_CLOSE, &id, sizeof(id), NULL, 0, &received) == 0 && received == 0;
}

static DWORD WINAPI worker(LPVOID ignored) {
    (void)ignored;
    if (tls != TLS_INITIAL) return 0;
    tls = TLS_WORKER;
    return tls;
}

static int verify_tls(void) {
    if (tls != TLS_INITIAL) return 0;
    tls = TLS_MAIN;
    HANDLE thread = CreateThread(NULL, 0, worker, NULL, 0, NULL);
    if (!thread) return 0;
    DWORD child = 0;
    int ended = WaitForSingleObject(thread, 3000) == WAIT_OBJECT_0 && GetExitCodeThread(thread, &child);
    CloseHandle(thread);
    return ended && child == TLS_WORKER && tls == TLS_MAIN;
}

static int copy_files(void) {
    uint32_t id;
    uint32_t count;
    uint32_t length;
    uint8_t bytes[256];
    uint8_t readback[256];
    if (open_file("seed.bin", MODE_READ, &id) != 0 || !read_file(id, bytes, sizeof(bytes), &length) || !close_file(id)) return 61;
    uint32_t status = open_file("result.bin", MODE_CREATE, &id);
    if (status == ALREADY_EXISTS) return 91;
    if (status != 0 || !write_file(id, bytes, length) || !close_file(id)) return 63;
    if (open_file("result.bin", MODE_READ, &id) != 0 || !read_file(id, readback, sizeof(readback), &count) ||
        count != length || memcmp(bytes, readback, length) != 0 || !close_file(id)) return 64;
    if (open_file("../outside.bin", MODE_CREATE, &id) != INVALID_PATH) return 65;

    uint32_t pid = GetCurrentProcessId();
    if (open_file("pid.bin", MODE_CREATE, &id) != 0 || !write_file(id, &pid, sizeof(pid))) return 66;
    return 7;
}

int main(void) {
    incoming = GetStdHandle(STD_INPUT_HANDLE);
    outgoing = GetStdHandle(STD_OUTPUT_HANDLE);
    char variant[24] = {0};
    GetEnvironmentVariableA("SXNG_LAB_VARIANT", variant, sizeof(variant));
    uint8_t hello[14] = {'S', 'X', 'N', 'G', 1, 0, 5};
    if (strcmp(variant, "version") == 0) hello[4] = 2;
    if (strcmp(variant, "unknown-service") == 0) hello[6] = 7;
    if (strcmp(variant, "frame") == 0) {
        uint32_t oversized = UINT32_MAX;
        uint32_t response;
        return send_all(&oversized, sizeof(oversized)) && receive_all(&response, sizeof(response));
    }
    uint32_t received;
    uint64_t services;
    if (call(HELLO, hello, sizeof(hello), &services, sizeof(services), &received) != 0 ||
        received != sizeof(services) || services != 5) return 51;
    if (!verify_tls()) return 52;

    uint64_t first, second;
    if (call(CLOCK, NULL, 0, &first, sizeof(first), &received) != 0 || received != sizeof(first) ||
        call(CLOCK, NULL, 0, &second, sizeof(second), &received) != 0 || received != sizeof(second) || second < first) return 53;
    int code = copy_files();
    uint8_t observation[12];
    uint32_t marker = tls;
    memcpy(observation, &marker, sizeof(marker));
    memcpy(observation + sizeof(marker), &second, sizeof(second));
    if (call(FINISH, observation, sizeof(observation), NULL, 0, &received) != 0 || received != 0) return 54;
    if (strcmp(variant, "stall") == 0) Sleep(INFINITE);
    return code;
}
