import ctypes as c
from ctypes import wintypes as w
import os

from check_abi import PTR, bind


class BitmapInfo(c.Structure):
    _fields_ = [
        ("size", w.DWORD), ("width", w.LONG), ("height", w.LONG),
        ("planes", w.WORD), ("bits", w.WORD), ("compression", w.DWORD),
        ("image_size", w.DWORD), ("x_density", w.LONG), ("y_density", w.LONG),
        ("colors_used", w.DWORD), ("important", w.DWORD), ("palette", w.DWORD),
    ]


def presentation_window():
    user = c.WinDLL("user32", use_last_error=True)
    find = bind(user, "FindWindowExW", PTR, PTR, PTR, w.LPCWSTR, w.LPCWSTR)
    process = bind(user, "GetWindowThreadProcessId", w.DWORD, PTR, c.POINTER(w.DWORD))
    handle = None
    while handle := find(None, handle, "SxngPresentationWindow", None):
        owner = w.DWORD()
        if process(handle, c.byref(owner)) and owner.value == os.getpid():
            return handle
    return None


def capture_client(handle):
    user = c.WinDLL("user32", use_last_error=True)
    gdi = c.WinDLL("gdi32", use_last_error=True)
    client = bind(user, "GetClientRect", w.BOOL, PTR, c.POINTER(w.RECT))
    print_window = bind(user, "PrintWindow", w.BOOL, PTR, PTR, w.UINT)
    create_dc = bind(gdi, "CreateCompatibleDC", PTR, PTR)
    delete_dc = bind(gdi, "DeleteDC", w.BOOL, PTR)
    create_bitmap = bind(gdi, "CreateDIBSection", PTR, PTR, PTR, w.UINT, c.POINTER(PTR), PTR, w.DWORD)
    select_object = bind(gdi, "SelectObject", PTR, PTR, PTR)
    delete_object = bind(gdi, "DeleteObject", w.BOOL, PTR)
    rectangle = w.RECT()
    if not client(handle, c.byref(rectangle)):
        raise c.WinError(c.get_last_error())
    width, height = rectangle.right, rectangle.bottom
    info = BitmapInfo(40, width, -height, 1, 32)
    context = create_dc(None)
    if not context:
        raise c.WinError(c.get_last_error())
    try:
        pixels = PTR()
        bitmap = create_bitmap(context, c.byref(info), 0, c.byref(pixels), None, 0)
        if not bitmap:
            raise c.WinError(c.get_last_error())
        try:
            previous = select_object(context, bitmap)
            if not previous or previous == PTR(-1).value:
                raise c.WinError(c.get_last_error())
            try:
                if not print_window(handle, context, 3):
                    return None
                return width, height, c.string_at(pixels, width * height * 4)
            finally:
                select_object(context, previous)
        finally:
            delete_object(bitmap)
    finally:
        delete_dc(context)
