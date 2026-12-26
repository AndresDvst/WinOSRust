use std::mem::{size_of, zeroed};
use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::S_OK;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, ReleaseDC,
};
use windows_sys::Win32::UI::Shell::SHDefExtractIconW;
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

use crate::windows::wide;

const MAX_SIDE: i32 = 256;

pub fn exe_icon(path: &Path, index: i32, size: u32) -> Option<(u32, u32, Vec<u8>)> {
    let mut icon: HICON = null_mut();
    let found =
        unsafe { SHDefExtractIconW(wide(path).as_ptr(), index, 0, &mut icon, null_mut(), size) };
    if found != S_OK || icon.is_null() {
        return None;
    }
    let mut info: ICONINFO = unsafe { zeroed() };
    let pixels = if unsafe { GetIconInfo(icon, &mut info) } != 0 {
        let pixels = rgba(info.hbmColor, info.hbmMask);
        unsafe {
            DeleteObject(info.hbmColor);
            DeleteObject(info.hbmMask);
        }
        pixels
    } else {
        None
    };
    unsafe { DestroyIcon(icon) };
    pixels
}

fn rgba(color: HBITMAP, mask: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
    if color.is_null() {
        return None;
    }
    let mut bitmap: BITMAP = unsafe { zeroed() };
    let read = unsafe {
        GetObjectW(
            color,
            size_of::<BITMAP>() as i32,
            (&mut bitmap as *mut BITMAP).cast(),
        )
    };
    let (width, height) = (bitmap.bmWidth, bitmap.bmHeight);
    if read == 0 || !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
        return None;
    }
    let dc = unsafe { GetDC(null_mut()) };
    if dc.is_null() {
        return None;
    }
    let bits = |source: HBITMAP| {
        let mut info: BITMAPINFO = unsafe { zeroed() };
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..unsafe { zeroed() }
        };
        let mut buf = vec![0u8; (width * height * 4) as usize];
        let lines = unsafe {
            GetDIBits(
                dc,
                source,
                0,
                height as u32,
                buf.as_mut_ptr().cast(),
                &mut info,
                DIB_RGB_COLORS,
            )
        };
        (lines == height).then_some(buf)
    };
    let pixels = bits(color);
    let hidden = if mask.is_null() { None } else { bits(mask) };
    unsafe { ReleaseDC(null_mut(), dc) };
    let mut pixels = pixels?;
    let alpha = pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
    for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        p.swap(0, 2);
        if !alpha {
            p[3] = match &hidden {
                Some(m) if m[i * 4] != 0 => 0,
                _ => 255,
            };
        }
    }
    Some((width as u32, height as u32, pixels))
}
