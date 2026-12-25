#define CINTERFACE
#include <stdbool.h>
#include <stddef.h>
#include <stdio.h>
#include <windows.h>
#include <GameInput.h>

#define FIELD(name) printf(#name "=%zu\n", offsetof(GameInputDeviceInfo, name))
#define SIZE(type) printf(#type "=%zu\n", sizeof(type))
#define SLOTS(type) printf("vtable." #type "=%zu\n", sizeof(type##Vtbl) / sizeof(void *))
#define SLOT(type, method) printf("slot." #type "." #method "=%zu\n", offsetof(type##Vtbl, method) / sizeof(void *))

int main(void)
{
    SIZE(GameInputDeviceInfo);
    SIZE(GameInputGamepadState);
    SIZE(GameInputRumbleParams);
    SIZE(GameInputBatteryState);
    FIELD(deviceId);
    FIELD(deviceFamily);
    FIELD(supportedInput);
    FIELD(supportedRumbleMotors);
    FIELD(gamepadInfo);
    FIELD(displayName);
    FIELD(supportedSystemButtons);
    SLOTS(IGameInput);
    SLOTS(IGameInputReading);
    SLOTS(IGameInputDevice);
    SLOT(IGameInput, RegisterReadingCallback);
    SLOT(IGameInput, FindDeviceFromId);
    SLOT(IGameInput, SetFocusPolicy);
    SLOT(IGameInputReading, GetGamepadState);
    SLOT(IGameInputDevice, SetRumbleState);
    SLOT(IGameInputDevice, AcquireExclusiveRawDeviceAccess);
    return 0;
}
