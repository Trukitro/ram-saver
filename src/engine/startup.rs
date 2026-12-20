//! Programas que arrancan con Windows.
//!
//! Se desactivan igual que lo hace el Administrador de tareas (clave
//! `StartupApproved`): no se borra nada y siempre se puede volver a activar.

use super::win::{from_wide, wide};
use crate::lang::{t, tr};
use std::{
    ffi::c_void,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{Foundation::ERROR_SUCCESS, System::Registry::*};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

#[derive(Clone, Debug, PartialEq)]
pub struct StartupItem {
    /// Nombre del valor en el registro o del acceso directo.
    pub id: String,
    pub exe: String,
    pub enabled: bool,
    /// Afecta a todos los usuarios: cambiarlo exige administrador.
    pub machine: bool,
    approved_key: &'static str,
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

fn root(machine: bool) -> HKEY {
    if machine { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER }
}

fn open(machine: bool, path: &str) -> Option<Key> {
    let mut k = null_mut();
    let r = unsafe { RegOpenKeyExW(root(machine), wide(path).as_ptr(), 0, KEY_READ, &mut k) };
    (r == ERROR_SUCCESS).then_some(Key(k))
}

fn values(key: &Key) -> Vec<(String, u32, Vec<u8>)> {
    let mut out = Vec::new();
    for i in 0.. {
        let mut name = [0u16; 512];
        let mut name_len = name.len() as u32;
        let mut data = vec![0u8; 8192];
        let mut data_len = data.len() as u32;
        let mut kind = 0;
        let r = unsafe {
            RegEnumValueW(
                key.0,
                i,
                name.as_mut_ptr(),
                &mut name_len,
                null(),
                &mut kind,
                data.as_mut_ptr(),
                &mut data_len,
            )
        };
        if r != ERROR_SUCCESS {
            break;
        }
        data.truncate(data_len as usize);
        out.push((String::from_utf16_lossy(&name[..name_len as usize]), kind, data));
    }
    out
}

/// Primer byte par = activado, impar = desactivado; sin registro = activado.
fn is_enabled(machine: bool, sub: &str, id: &str) -> bool {
    open(machine, &format!("{APPROVED}\\{sub}"))
        .and_then(|k| values(&k).into_iter().find(|(n, _, _)| n.eq_ignore_ascii_case(id)))
        .is_none_or(|(_, _, d)| d.first().is_none_or(|b| b & 1 == 0))
}

/// Extrae el ejecutable de una línea de comandos del registro.
fn exe_of(command: &str) -> String {
    let c = command.trim();
    if let Some(rest) = c.strip_prefix('"') {
        return rest.split('"').next().unwrap_or("").to_owned();
    }
    match c.to_lowercase().find(".exe") {
        Some(i) if c.is_char_boundary(i + 4) => c[..i + 4].to_owned(),
        _ => c.split(' ').next().unwrap_or("").to_owned(),
    }
}

fn expand(s: &str) -> String {
    use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
    let mut buf = vec![0u16; 2048];
    let n = unsafe { ExpandEnvironmentStringsW(wide(s).as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    if n == 0 { s.to_owned() } else { from_wide(&buf) }
}

/// Ejecutables que Windows ha reconocido como juegos (los apunta la barra de juego).
pub fn known_games() -> Vec<String> {
    const STORE: &str = r"System\GameConfigStore\Children";
    let Some(key) = open(false, STORE) else { return vec![] };
    let mut out = Vec::new();
    for i in 0.. {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        let r =
            unsafe { RegEnumKeyExW(key.0, i, name.as_mut_ptr(), &mut len, null(), null_mut(), null_mut(), null_mut()) };
        if r != 0 {
            break;
        }
        let Some(child) = open(false, &format!(r"{STORE}\{}", from_wide(&name))) else { continue };
        let found = values(&child).into_iter().find(|v| v.0 == "MatchedExeFullPath");
        out.extend(found.map(|(_, _, data)| {
            let wide: Vec<u16> = data.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
            from_wide(&wide)
        }));
    }
    out
}

pub fn list() -> Vec<StartupItem> {
    let mut out = Vec::new();
    for (machine, path, approved_key) in [(false, RUN, "Run"), (true, RUN, "Run"), (true, RUN32, "Run32")] {
        let Some(key) = open(machine, path) else { continue };
        for (id, kind, data) in values(&key) {
            if id.is_empty() || (kind != REG_SZ && kind != REG_EXPAND_SZ) {
                continue;
            }
            let text: Vec<u16> = data.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
            let exe = exe_of(&expand(&from_wide(&text)));
            let enabled = is_enabled(machine, approved_key, &id);
            out.push(StartupItem { id, exe, enabled, machine, approved_key });
        }
    }
    let folder = r"Microsoft\Windows\Start Menu\Programs\Startup";
    for (machine, var) in [(false, "APPDATA"), (true, "ProgramData")] {
        let Some(dir) = std::env::var_os(var).map(|v| PathBuf::from(v).join(folder)) else { continue };
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            if id.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let enabled = is_enabled(machine, "StartupFolder", &id);
            let exe = entry.path().to_string_lossy().into_owned();
            out.push(StartupItem { id, exe, enabled, machine, approved_key: "StartupFolder" });
        }
    }
    out.sort_by_key(|i| (!i.enabled, i.id.to_lowercase()));
    out
}

pub fn set_enabled(item: &StartupItem, enabled: bool) -> Result<(), String> {
    let path = wide(&format!("{APPROVED}\\{}", item.approved_key));
    let mut data = [0u8; 12];
    data[0] = if enabled { 2 } else { 3 };
    unsafe {
        let mut k = null_mut();
        let mut r =
            RegCreateKeyExW(root(item.machine), path.as_ptr(), 0, null(), 0, KEY_SET_VALUE, null(), &mut k, null_mut());
        if r == ERROR_SUCCESS {
            let k = Key(k);
            r = RegSetValueExW(
                k.0,
                wide(&item.id).as_ptr(),
                0,
                REG_BINARY,
                data.as_ptr() as *const c_void as *const u8,
                12,
            );
        }
        match r {
            ERROR_SUCCESS => Ok(()),
            5 => Err(t(
                "Este programa arranca para todos los usuarios: abre RAM Saver como administrador.",
                "This program starts for all users: open RAM Saver as administrator.",
            )
            .into()),
            e => Err(tr!("Windows rechazó el cambio (código {e})." => "Windows rejected the change (code {e}).")),
        }
    }
}

/// Abre RAM Saver directamente en la bandeja.
pub const TRAY_FLAG: &str = "--tray";
const OWN_ID: &str = "RAM Saver";

/// ¿Arranca RAM Saver con Windows?
pub fn autostart() -> bool {
    let listed = open(false, RUN).is_some_and(|k| values(&k).iter().any(|(id, ..)| id == OWN_ID));
    listed && is_enabled(false, "Run", OWN_ID)
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    let (key, name) = (wide(RUN), wide(OWN_ID));
    let status = if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let command = wide(&format!("\"{}\" {TRAY_FLAG}", exe.display()));
        let bytes = (command.len() * 2) as u32;
        // Si se desactivó desde el Administrador de tareas, también hay que volver a permitirlo.
        let own =
            StartupItem { id: OWN_ID.into(), exe: String::new(), enabled: false, machine: false, approved_key: "Run" };
        set_enabled(&own, true)?;
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                command.as_ptr() as *const c_void,
                bytes,
            )
        }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) }
    };
    // 2: no existía, que es lo que se quería.
    if status == ERROR_SUCCESS || (!on && status == 2) {
        Ok(())
    } else {
        Err(tr!("Windows rechazó el cambio (código {status})." => "Windows rejected the change (code {status})."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_command_lines() {
        assert_eq!(exe_of(r#""C:\A b\x.exe" --min"#), r"C:\A b\x.exe");
        assert_eq!(exe_of(r"C:\Program Files\x.exe /tray"), r"C:\Program Files\x.exe");
        assert_eq!(exe_of("rundll32 foo"), "rundll32");
    }

    #[test]
    fn toggling_is_reversible() {
        let id = "RamSaverPrueba";
        let item =
            StartupItem { id: id.into(), exe: String::new(), enabled: true, machine: false, approved_key: "Run" };
        assert!(is_enabled(false, "Run", id));
        set_enabled(&item, false).unwrap();
        assert!(!is_enabled(false, "Run", id));
        set_enabled(&item, true).unwrap();
        assert!(is_enabled(false, "Run", id));
        let key = wide(&format!("{APPROVED}\\Run"));
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), wide(id).as_ptr()) };
    }
}
