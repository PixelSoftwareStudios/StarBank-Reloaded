/* Read-only root-child ownership proof without a window manager or WM_STATE.
 * https://www.x.org/releases/current/doc/libX11/libX11/libX11.html
 * No focus, pointer, input, or window mutation is performed here.
 */
#include <X11/Xlib.h>
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

static int parse_window(const char *text, Window *window) {
    if (text[0] < '1' || text[0] > '9') return 0;
    uint32_t value = 0;
    for (const char *next = text; *next != '\0'; ++next) {
        if (*next < '0' || *next > '9') return 0;
        const uint32_t digit = (uint32_t)(*next - '0');
        if (value > (UINT32_MAX - digit) / 10) return 0;
        value = value * 10 + digit;
    }
    *window = (Window)value;
    return 1;
}

int main(int argc, char **argv) {
    Window expected = None;
    if (argc != 2 || !parse_window(argv[1], &expected)) {
        fputs("Expected one canonical positive decimal uint32 window ID.\n", stderr);
        return 2;
    }
    Display *display = XOpenDisplay(NULL);
    if (display == NULL) {
        fputs("Unable to open the fixture X11 display.\n", stderr);
        return 1;
    }
    const int screen = DefaultScreen(display);
    const Window root = RootWindow(display, screen);
    Window observed_root = None, child = None, focus = None;
    int root_x = 0, root_y = 0, window_x = 0, window_y = 0, revert = 0;
    unsigned int buttons = 0;
    const Bool same_screen = XQueryPointer(display, root, &observed_root, &child,
        &root_x, &root_y, &window_x, &window_y, &buttons);
    XGetInputFocus(display, &focus, &revert);
    const unsigned int core_buttons = Button1Mask | Button2Mask | Button3Mask |
        Button4Mask | Button5Mask;
    const int admitted = same_screen && observed_root == root &&
        child == expected && focus == expected && root_x >= 0 && root_y >= 0 &&
        (buttons & core_buttons) == 0;
    XCloseDisplay(display);
    if (!admitted) {
        fputs("Pointer ownership/focus is unproven or a core pointer button is held.\n", stderr);
        return 1;
    }
    return printf("X=%d\nY=%d\nSCREEN=%d\nWINDOW=%" PRIu32 "\n",
        root_x, root_y, screen, (uint32_t)child) < 0 ? 1 : 0;
}
