#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#define IMPORT __declspec(dllimport)
#define KIND_GAMEPAD UINT32_C(0x40000)
#define WIDTH 720
#define HEIGHT 420

typedef struct { uint32_t buttons; float left_trigger, right_trigger, left_x, left_y, right_x, right_y; } Gamepad;
typedef struct Object { void **table; } Object;
typedef HRESULT (WINAPI *CurrentReading)(Object *, uint32_t, void *, Object **);
typedef BOOLEAN (WINAPI *GamepadStateOf)(Object *, Gamepad *);
typedef ULONG (WINAPI *Release)(Object *);

IMPORT HRESULT WINAPI GameInputCreate(Object **);
IMPORT HRESULT WINAPI SxngInputSelectSource(uint32_t);
IMPORT HRESULT WINAPI SxngInputReplayConnect(uint32_t, const Gamepad *);
IMPORT HRESULT WINAPI SxngInputReplayKey(uint32_t, uint32_t, uint32_t);

static HANDLE incoming, outgoing;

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

static int call(uint8_t opcode, void *payload, uint32_t length, void *result, uint32_t capacity) {
    uint32_t size = 1 + length, status;
    return transfer(1, &size, sizeof(size)) && transfer(1, &opcode, 1) && transfer(1, payload, length) &&
           transfer(0, &size, sizeof(size)) && size >= sizeof(status) && size - sizeof(status) <= capacity &&
           transfer(0, &status, sizeof(status)) && status == 0 && transfer(0, result, size - sizeof(status));
}

static int finish(uint32_t marker, uint64_t value, int code) {
    uint8_t body[12];
    memcpy(body, &marker, 4);
    memcpy(body + 4, &value, 8);
    return call(6, body, sizeof(body), NULL, 0) ? code : 90;
}

static int sample(Object *input, Gamepad *state) {
    Object *reading = NULL;
    memset(state, 0, sizeof(*state));
    if (((CurrentReading)input->table[4])(input, KIND_GAMEPAD, NULL, &reading) != S_OK) return 0;
    ((GamepadStateOf)reading->table[22])(reading, state);
    ((Release)reading->table[2])(reading);
    return 1;
}

static uint64_t packed(const Gamepad *state) {
    const float values[] = {state->left_x, state->left_y, state->left_trigger, state->right_trigger};
    uint64_t result = 0;
    for (int index = 0; index < 4; ++index)
        result |= (uint64_t)(uint16_t)(int16_t)lroundf(values[index] * 10000.0f) << (index * 16);
    return result;
}

#ifdef WINDOWED
static Object *device;
static Gamepad shown;
static uint32_t seen;
static uint64_t peak;
static int connected;

static void stick(HDC canvas, int x, int y, float horizontal, float vertical, int pressed) {
    const int radius = 70, knob = 16;
    const int left = x + (int)(horizontal * radius), top = y - (int)(vertical * radius);
    SelectObject(canvas, GetStockObject(DC_PEN));
    SelectObject(canvas, GetStockObject(DC_BRUSH));
    SetDCPenColor(canvas, RGB(74, 86, 98));
    SetDCBrushColor(canvas, RGB(18, 23, 29));
    Ellipse(canvas, x - radius, y - radius, x + radius, y + radius);
    SetDCPenColor(canvas, RGB(34, 227, 221));
    SetDCBrushColor(canvas, pressed ? RGB(34, 227, 221) : RGB(12, 74, 78));
    Ellipse(canvas, left - knob, top - knob, left + knob, top + knob);
}

static void bar(HDC canvas, int x, int y, float value) {
    RECT frame = {x, y, x + 200, y + 14}, level = {x, y, x + (int)(value * 200), y + 14};
    SetDCBrushColor(canvas, RGB(38, 46, 55));
    FillRect(canvas, &frame, GetStockObject(DC_BRUSH));
    SetDCBrushColor(canvas, RGB(34, 227, 221));
    FillRect(canvas, &level, GetStockObject(DC_BRUSH));
}

static void paint(HDC canvas) {
    static const struct { const wchar_t *name; uint32_t bit; } BUTTONS[] = {
        {L"A", 0x4}, {L"B", 0x8}, {L"X", 0x10}, {L"Y", 0x20}, {L"LB", 0x400}, {L"RB", 0x800}, {L"View", 0x2},
        {L"Menu", 0x1}, {L"Up", 0x40}, {L"Down", 0x80}, {L"Left", 0x100}, {L"Right", 0x200},
    };
    RECT area = {0, 0, WIDTH, HEIGHT};
    wchar_t text[96];
    SetDCBrushColor(canvas, RGB(10, 13, 17));
    FillRect(canvas, &area, GetStockObject(DC_BRUSH));
    SetBkMode(canvas, TRANSPARENT);
    SelectObject(canvas, GetStockObject(DEFAULT_GUI_FONT));
    SetTextColor(canvas, RGB(196, 206, 212));
    swprintf(text, 96, connected ? L"SXNG input check   LX %+.2f  LY %+.2f  RX %+.2f  RY %+.2f" : L"No controller", shown.left_x,
             shown.left_y, shown.right_x, shown.right_y);
    TextOutW(canvas, 30, 24, text, (int)wcslen(text));
    bar(canvas, 60, 70, shown.left_trigger);
    bar(canvas, WIDTH - 260, 70, shown.right_trigger);
    stick(canvas, 160, 190, shown.left_x, shown.left_y, (shown.buttons & 0x1000) != 0);
    stick(canvas, WIDTH - 160, 190, shown.right_x, shown.right_y, (shown.buttons & 0x2000) != 0);
    for (int index = 0; index < 12; ++index) {
        const int pressed = (shown.buttons & BUTTONS[index].bit) != 0;
        RECT cell = {30 + index * 55, 310, 30 + index * 55 + 49, 346};
        SetDCBrushColor(canvas, pressed ? RGB(34, 227, 221) : RGB(26, 32, 39));
        FillRect(canvas, &cell, GetStockObject(DC_BRUSH));
        SetTextColor(canvas, pressed ? RGB(6, 20, 22) : RGB(196, 206, 212));
        DrawTextW(canvas, BUTTONS[index].name, -1, &cell, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    }
    SetTextColor(canvas, RGB(140, 152, 160));
    TextOutW(canvas, 30, 376, L"Alt+Tab releases the mouse. Alt+F4 closes this window.", 54);
}

static LRESULT CALLBACK procedure(HWND window, UINT message, WPARAM first, LPARAM second) {
    if (message == WM_TIMER) {
        Gamepad state;
        connected = sample(device, &state);
        seen |= state.buttons;
        if (fabsf(state.right_x) * 10000.0f > (float)peak) peak = (uint64_t)(fabsf(state.right_x) * 10000.0f);
        if (memcmp(&state, &shown, sizeof(state)) != 0) {
            shown = state;
            InvalidateRect(window, NULL, FALSE);
        }
        return 0;
    }
    if (message == WM_PAINT) {
        PAINTSTRUCT work;
        HDC target = BeginPaint(window, &work), canvas = CreateCompatibleDC(target);
        HBITMAP bitmap = CreateCompatibleBitmap(target, WIDTH, HEIGHT);
        HGDIOBJ previous = SelectObject(canvas, bitmap);
        paint(canvas);
        BitBlt(target, 0, 0, WIDTH, HEIGHT, canvas, 0, 0, SRCCOPY);
        SelectObject(canvas, previous);
        DeleteObject(bitmap);
        DeleteDC(canvas);
        EndPaint(window, &work);
        return 0;
    }
    if (message == WM_ERASEBKGND) return 1;
    if (message == WM_DESTROY) PostQuitMessage(0);
    return DefWindowProcW(window, message, first, second);
}

static int present(Object *input) {
    WNDCLASSW type = {0};
    RECT frame = {0, 0, WIDTH, HEIGHT};
    MSG message;
    const DWORD style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    type.lpfnWndProc = procedure;
    type.hInstance = GetModuleHandleW(NULL);
    type.hCursor = LoadCursorW(NULL, (LPCWSTR)IDC_ARROW);
    type.lpszClassName = L"SxngInputCheck";
    RegisterClassW(&type);
    AdjustWindowRect(&frame, style, FALSE);
    device = input;
    HWND window = CreateWindowExW(0, type.lpszClassName, L"SXNG input check", style, CW_USEDEFAULT, CW_USEDEFAULT,
                                  frame.right - frame.left, frame.bottom - frame.top, NULL, NULL, type.hInstance, NULL);
    if (window == NULL) return 0;
    ShowWindow(window, SW_SHOWNORMAL);
    SetTimer(window, 1, 10, NULL);
    while (GetMessageW(&message, NULL, 0, 0) > 0) {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    return 1;
}
#endif

int main(void) {
    uint8_t hello[14] = {'S', 'X', 'N', 'G', 1, 0, 0};
    uint64_t services;
    Object *input = NULL;
    HRESULT result;
    incoming = GetStdHandle(STD_INPUT_HANDLE);
    outgoing = GetStdHandle(STD_OUTPUT_HANDLE);
    if (!call(0, hello, sizeof(hello), &services, sizeof(services))) return 91;
#ifdef WINDOWED
    result = GameInputCreate(&input);
    if (result != S_OK) return finish((uint32_t)result, 0, 1);
    const int presented = present(input);
    ((Release)input->table[2])(input);
    return finish(seen, peak, presented ? 0 : 2);
#else
    const Gamepad pressed = {0x4, 0.45f, 0.0f, 0.3f, 0.4f, 0.0f, 0.0f};
    Gamepad state;
    SxngInputSelectSource(1);
    result = GameInputCreate(&input);
    if (result != S_OK) return finish((uint32_t)result, 0, 1);
    if (SxngInputReplayConnect(0, &pressed) != S_OK) return finish(0, 0, 2);
    const HRESULT keyboard = SxngInputReplayKey(0x39, 0, 0x20);
    if (!sample(input, &state)) return finish(0, 0, 3);
    ((Release)input->table[2])(input);
    return finish(state.buttons | (keyboard == S_OK ? UINT32_C(0x80000000) : 0), packed(&state), 0);
#endif
}
