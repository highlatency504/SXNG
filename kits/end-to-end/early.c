#include <windows.h>

__declspec(dllimport) int WINAPI sxng_lab_present(void);

int main(void) {
    return 0x40 + sxng_lab_present();
}
