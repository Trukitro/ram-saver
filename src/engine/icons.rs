//! Icono real de cada programa, en RGBA.

use super::win::wide;
use std::{
    mem::{size_of, zeroed},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
        DeleteObject, SelectObject,
    },
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
    UI::{
        Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW},
        WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx},
    },
};

pub const SIZE: usize = 32;

/// El Shell necesita COM para leer los iconos de los accesos directos.
pub fn init_thread() {
    unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
}

/// Devuelve 32×32 píxeles RGBA, o None si el archivo no tiene icono.
pub fn load(path: &str) -> Option<Vec<u8>> {
    if path.is_empty() {
        return None;
    }
    unsafe {
        let mut info: SHFILEINFOW = zeroed();
        let r = SHGetFileInfoW(
            wide(path).as_ptr(),
            0,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if r == 0 || info.hIcon.is_null() {
            return None;
        }
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIZE as i32,
            biHeight: -(SIZE as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..zeroed()
        };
        let dc = CreateCompatibleDC(null_mut());
        let mut bits = null_mut();
        let dib = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut out = None;
        if !dib.is_null() && !bits.is_null() {
            let old = SelectObject(dc, dib);
            DrawIconEx(dc, 0, 0, info.hIcon, SIZE as i32, SIZE as i32, 0, null_mut(), DI_NORMAL);
            let mut px = std::slice::from_raw_parts(bits as *const u8, SIZE * SIZE * 4).to_vec();
            // Los iconos antiguos no traen canal alfa.
            let opaque = px.chunks_exact(4).all(|p| p[3] == 0);
            for p in px.chunks_exact_mut(4) {
                p.swap(0, 2);
                if opaque && (p[0] | p[1] | p[2]) != 0 {
                    p[3] = 255;
                }
            }
            SelectObject(dc, old);
            out = Some(px);
        }
        DeleteObject(dib);
        DeleteDC(dc);
        DestroyIcon(info.hIcon);
        out
    }
}
