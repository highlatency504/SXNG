use std::{ffi::c_void, ptr, thread, time::Duration};

use anyhow::{Context, Result, ensure};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    Graphics::{
        Dwm::DwmFlush,
        Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
            DIB_RGB_COLORS, DeleteDC, DeleteObject, SelectObject,
        },
    },
    Storage::Xps::{PRINT_WINDOW_FLAGS, PW_CLIENTONLY, PrintWindow},
    UI::WindowsAndMessaging::{
        AdjustWindowRectEx, GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetWindowLongW, IsWindow,
        PW_RENDERFULLCONTENT, PostMessageW, SET_WINDOW_POS_FLAGS, SHOW_WINDOW_CMD, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOZORDER, SetWindowPos, ShowWindow, WINDOW_EX_STYLE, WINDOW_STYLE,
        WM_CLOSE,
    },
};

pub fn client(hwnd: HWND) -> Result<(u32, u32)> {
    let mut rect = RECT::default();
    unsafe { GetClientRect(hwnd, &mut rect) }.context("client rectangle")?;
    Ok((
        (rect.right - rect.left) as u32,
        (rect.bottom - rect.top) as u32,
    ))
}

pub fn resize(hwnd: HWND, width: u32, height: u32) -> Result<()> {
    let mut frame = RECT {
        left: 0,
        top: 0,
        right: width as i32,
        bottom: height as i32,
    };
    unsafe {
        let style = WINDOW_STYLE(GetWindowLongW(hwnd, GWL_STYLE) as u32);
        let extended = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
        AdjustWindowRectEx(&mut frame, style, false, extended)?;
        let flags: SET_WINDOW_POS_FLAGS = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            frame.right - frame.left,
            frame.bottom - frame.top,
            flags,
        )?;
    }
    Ok(())
}

pub fn show(hwnd: HWND, command: SHOW_WINDOW_CMD) {
    let _ = unsafe { ShowWindow(hwnd, command) };
}

pub fn request_close(hwnd: HWND) -> Result<()> {
    unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }?;
    Ok(())
}

pub fn exists(hwnd: HWND) -> bool {
    unsafe { IsWindow(Some(hwnd)) }.as_bool()
}

pub fn settle() {
    for _ in 0..3 {
        if unsafe { DwmFlush() }.is_err() {
            thread::sleep(Duration::from_millis(16));
        }
    }
}

pub fn capture(hwnd: HWND, width: u32, height: u32) -> Result<Option<Vec<u8>>> {
    ensure!(width > 0 && height > 0, "empty capture");
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let context = CreateCompatibleDC(None);
        ensure!(!context.is_invalid(), "memory device context");
        let mut bits: *mut c_void = ptr::null_mut();
        let bitmap =
            match CreateDIBSection(Some(context), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bitmap) => bitmap,
                Err(error) => {
                    let _ = DeleteDC(context);
                    return Err(error.into());
                }
            };
        let previous = SelectObject(context, bitmap.into());
        let flags = PRINT_WINDOW_FLAGS(PW_CLIENTONLY.0 | PW_RENDERFULLCONTENT);
        let printed = PrintWindow(hwnd, context, flags).as_bool();
        let pixels = printed.then(|| {
            std::slice::from_raw_parts(bits.cast::<u8>(), (width * height * 4) as usize).to_vec()
        });
        SelectObject(context, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(context);
        Ok(pixels)
    }
}
