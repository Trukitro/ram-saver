//! Preferencias del usuario, en `HKCU\Software\RAM Saver`.

use crate::engine::win::wide;
use std::{
    ffi::c_void,
    ptr::null_mut,
    sync::atomic::{AtomicU32, Ordering},
};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW,
};

const KEY: &str = r"Software\RAM Saver";

pub struct Setting {
    name: &'static str,
    default: u32,
    /// Copia en memoria: el muestreo la consulta cada 2 s.
    value: AtomicU32,
}

const UNREAD: u32 = u32::MAX;

/// Porcentaje de RAM a partir del cual se avisa.
pub static ALERT_LIMIT: Setting = Setting::new("AlertLimit", 85);
pub static ALERTS: Setting = Setting::new("Alerts", 1);
pub static CLOSE_TO_TRAY: Setting = Setting::new("CloseToTray", 1);
pub static CHECK_UPDATES: Setting = Setting::new("CheckUpdates", 1);
pub static SAVE_HISTORY: Setting = Setting::new("SaveHistory", 1);
pub static GAME_MODE: Setting = Setting::new("GameMode", 0);
/// Dibujar el porcentaje en el icono de la bandeja en lugar del logo.
pub static TRAY_NUMBER: Setting = Setting::new("TrayNumber", 1);
pub static MINI: Setting = Setting::new("Mini", 0);
/// 0: como Windows; 1: claro; 2: oscuro.
pub static THEME: Setting = Setting::new("Theme", 0);
/// Ver `lang`.
pub static LANGUAGE: Setting = Setting::new("Language", crate::lang::UNDECIDED);
/// Posición del widget en píxeles, como enteros con signo. `u32::MAX`: aún no se ha movido.
pub static MINI_X: Setting = Setting::new("MiniX", u32::MAX);
pub static MINI_Y: Setting = Setting::new("MiniY", u32::MAX);
/// Ya se explicó que al cerrar la ventana la app sigue en la bandeja.
pub static TRAY_HINT_SHOWN: Setting = Setting::new("TrayHintShown", 0);

impl Setting {
    const fn new(name: &'static str, default: u32) -> Self {
        Self { name, default, value: AtomicU32::new(UNREAD) }
    }

    pub fn get(&self) -> u32 {
        let cached = self.value.load(Ordering::Relaxed);
        if cached != UNREAD {
            return cached;
        }
        let (mut data, mut len) = (0u32, 4u32);
        let found = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(KEY).as_ptr(),
                wide(self.name).as_ptr(),
                RRF_RT_REG_DWORD,
                null_mut(),
                &mut data as *mut u32 as *mut c_void,
                &mut len,
            )
        } == 0;
        let value = if found { data } else { self.default };
        self.value.store(value, Ordering::Relaxed);
        value
    }

    pub fn on(&self) -> bool {
        self.get() != 0
    }

    pub fn set(&self, value: u32) {
        self.value.store(value, Ordering::Relaxed);
        let data = &value as *const u32 as *const c_void;
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, wide(KEY).as_ptr(), wide(self.name).as_ptr(), REG_DWORD, data, 4) };
    }
}
