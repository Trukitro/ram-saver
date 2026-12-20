//! Utilidades comunes sobre la API de Windows.

use std::{ffi::c_void, mem::size_of, ptr::{null, null_mut}};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_NOT_ALL_ASSIGNED, GetLastError, HANDLE, LUID},
    Security::{
        AdjustTokenPrivileges, GetTokenInformation, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
        SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION, TOKEN_PRIVILEGES, TOKEN_QUERY,
        TokenElevation,
    },
    System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken},
    UI::{
        Shell::{QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState},
        WindowsAndMessaging::{FindWindowW, SetForegroundWindow},
    },
};

/// HANDLE que se cierra solo.
pub struct Handle(pub HANDLE);

impl Handle {
    pub fn process(pid: u32, access: u32) -> Option<Self> {
        let h = unsafe { OpenProcess(access, 0, pid) };
        (!h.is_null()).then_some(Self(h))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Convierte un buffer UTF-16 hasta el primer NUL.
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// # Safety
/// `p` debe ser nulo o apuntar a una cadena UTF-16 terminada en NUL.
pub unsafe fn from_pwstr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    unsafe {
        while *p.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
    }
}

pub fn bring_to_front(title: &str) {
    unsafe {
        let hwnd = FindWindowW(null(), wide(title).as_ptr());
        if !hwnd.is_null() {
            SetForegroundWindow(hwnd);
        }
    }
}

fn process_token(access: u32) -> Option<Handle> {
    let mut token: HANDLE = null_mut();
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut token) };
    (ok != 0).then_some(Handle(token))
}

/// Hay un juego, un vídeo o una presentación a pantalla completa.
pub fn is_fullscreen() -> bool {
    let mut state = 0;
    let ok = unsafe { SHQueryUserNotificationState(&mut state) } == 0;
    ok && matches!(state, QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
}

pub fn is_elevated() -> bool {
    let Some(token) = process_token(TOKEN_QUERY) else { return false };
    let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut n = 0;
    let ok = unsafe {
        GetTokenInformation(
            token.0,
            TokenElevation,
            &mut e as *mut _ as *mut c_void,
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut n,
        )
    };
    ok != 0 && e.TokenIsElevated != 0
}

/// Activa un privilegio del token (solo funciona si la app corre como administrador).
pub fn enable_privilege(name: &str) -> bool {
    let Some(token) = process_token(TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY) else { return false };
    let mut luid = LUID { LowPart: 0, HighPart: 0 };
    unsafe {
        if LookupPrivilegeValueW(null_mut(), wide(name).as_ptr(), &mut luid) == 0 {
            return false;
        }
        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }],
        };
        AdjustTokenPrivileges(token.0, 0, &tp, 0, null_mut(), null_mut()) != 0
            && GetLastError() != ERROR_NOT_ALL_ASSIGNED
    }
}
