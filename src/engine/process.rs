//! Enumeración de procesos.
//!
//! Se usa `NtQuerySystemInformation`: una sola llamada devuelve todos los procesos
//! con su memoria privada real, sin abrir cada uno ni necesitar administrador.

use super::win::{Handle, from_wide, wide};
use crate::lang::t;
use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    mem::{size_of, zeroed},
    ptr::null_mut,
};
use windows_sys::{
    Wdk::System::SystemInformation::NtQuerySystemInformation,
    Win32::{
        Foundation::{HWND, LPARAM, UNICODE_STRING},
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        Storage::FileSystem::{
            GetFileVersionInfoSizeW, GetFileVersionInfoW, GetLogicalDriveStringsW, QueryDosDeviceW, VerQueryValueW,
        },
        System::Threading::{IsProcessCritical, PROCESS_QUERY_LIMITED_INFORMATION},
        UI::WindowsAndMessaging::{
            EnumChildWindows, EnumWindows, GWL_EXSTYLE, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW,
            GetWindowTextW, GetWindowThreadProcessId, IsHungAppWindow, IsWindowVisible, WS_EX_TOOLWINDOW,
        },
    },
};

const SYSTEM_PROCESS_INFORMATION_CLASS: i32 = 5;
const SYSTEM_PROCESS_ID_INFORMATION: i32 = 88;
const PROCESS_COMMAND_LINE: i32 = 60;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(h: *mut c_void, class: i32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
}

#[repr(C)]
struct RawProcess {
    next: u32,
    threads: u32,
    working_set_private: i64,
    hard_faults: u32,
    threads_peak: u32,
    cycles: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: UNICODE_STRING,
    base_priority: i32,
    pid: usize,
    parent: usize,
    handles: u32,
    session: u32,
    unique_key: usize,
    peak_virtual: usize,
    virtual_size: usize,
    page_faults: u32,
    peak_working_set: usize,
    working_set: usize,
    quota_peak_paged: usize,
    quota_paged: usize,
    quota_peak_nonpaged: usize,
    quota_nonpaged: usize,
    pagefile: usize,
    peak_pagefile: usize,
    private_pages: usize,
}

#[repr(C)]
struct RawProcessPath {
    pid: usize,
    name: UNICODE_STRING,
}

#[derive(Clone, Debug, Default)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    pub path: String,
    pub created: i64,
    /// Tiempo de CPU acumulado, en unidades de 100 ns.
    pub cpu_time: i64,
    /// RAM física que solo usa este proceso: es lo que se recupera al cerrarlo.
    pub private: u64,
    pub critical: bool,
    /// Qué hace dentro de su programa (pestaña, extensión, gráficos...).
    pub role: &'static str,
    pub windows: Vec<isize>,
    pub title: String,
    pub hung: bool,
    pub foreground: bool,
}

#[derive(Clone, Debug, Default)]
pub struct FileMeta {
    pub description: String,
    pub company: String,
}

/// Datos que no cambian durante la vida de un proceso o ejecutable.
#[derive(Default)]
pub struct ProcessReader {
    static_info: HashMap<(u32, i64), (String, bool, &'static str)>,
    meta: HashMap<String, FileMeta>,
    drives: Vec<(String, String)>,
}

#[derive(Default)]
struct WindowInfo {
    handles: Vec<isize>,
    title: String,
    hung: bool,
}

impl ProcessReader {
    pub fn new() -> Self {
        Self { drives: dos_drives(), ..Default::default() }
    }

    pub fn read(&mut self) -> Vec<Process> {
        let buf = query_processes();
        let mut windows = visible_windows();
        let foreground = foreground_pid();
        let mut out = Vec::with_capacity(300);
        let mut offset = 0usize;

        while offset + size_of::<RawProcess>() <= buf.len() * 8 {
            let raw = unsafe { &*((buf.as_ptr() as *const u8).add(offset) as *const RawProcess) };
            let pid = raw.pid as u32;
            if pid != 0 {
                let name = unsafe { unicode(&raw.image_name) };
                let (path, critical, role) = self
                    .static_info
                    .entry((pid, raw.create_time))
                    .or_insert_with(|| (image_path(pid, &self.drives), is_critical(pid), role_of(&command_line(pid))))
                    .clone();
                let win = windows.remove(&pid).unwrap_or_default();
                out.push(Process {
                    pid,
                    parent: raw.parent as u32,
                    name: if name.is_empty() { "System".into() } else { name },
                    path,
                    created: raw.create_time,
                    cpu_time: raw.user_time + raw.kernel_time,
                    private: raw.working_set_private.max(0) as u64,
                    critical,
                    role,
                    windows: win.handles,
                    title: win.title,
                    hung: win.hung,
                    foreground: pid == foreground,
                });
            }
            if raw.next == 0 {
                break;
            }
            offset += raw.next as usize;
        }

        let alive: HashSet<_> = out.iter().map(|p| (p.pid, p.created)).collect();
        self.static_info.retain(|k, _| alive.contains(k));
        out
    }

    pub fn meta(&mut self, path: &str) -> FileMeta {
        if path.is_empty() {
            return FileMeta::default();
        }
        if let Some(m) = self.meta.get(path) {
            return m.clone();
        }
        let m = file_meta(path);
        self.meta.insert(path.to_owned(), m.clone());
        m
    }
}

/// Buffer de u64 para garantizar la alineación de las estructuras.
fn query_processes() -> Vec<u64> {
    let mut len = 1usize << 17;
    for _ in 0..8 {
        let mut buf = vec![0u64; len];
        let mut needed = 0u32;
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_PROCESS_INFORMATION_CLASS,
                buf.as_mut_ptr() as *mut c_void,
                (len * 8) as u32,
                &mut needed,
            )
        };
        if status >= 0 {
            return buf;
        }
        if status != STATUS_INFO_LENGTH_MISMATCH {
            break;
        }
        len = (needed as usize / 8 + 8192).max(len * 2);
    }
    Vec::new()
}

unsafe fn unicode(s: &UNICODE_STRING) -> String {
    if s.Buffer.is_null() || s.Length == 0 {
        return String::new();
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(s.Buffer, s.Length as usize / 2) })
}

/// Ruta del ejecutable de cualquier proceso, incluso los de otros usuarios.
fn image_path(pid: u32, drives: &[(String, String)]) -> String {
    let mut buf = vec![0u16; 2048];
    let mut info = RawProcessPath {
        pid: pid as usize,
        name: UNICODE_STRING { Length: 0, MaximumLength: (buf.len() * 2) as u16, Buffer: buf.as_mut_ptr() },
    };
    let status = unsafe {
        NtQuerySystemInformation(
            SYSTEM_PROCESS_ID_INFORMATION,
            &mut info as *mut _ as *mut c_void,
            size_of::<RawProcessPath>() as u32,
            null_mut(),
        )
    };
    if status < 0 {
        return String::new();
    }
    let nt = unsafe { unicode(&info.name) };
    for (device, letter) in drives {
        if let Some(rest) = nt.strip_prefix(device.as_str())
            && rest.starts_with('\\')
        {
            return format!("{letter}{rest}");
        }
    }
    // "Registry", "MemCompression"... no tienen ejecutable en disco.
    if nt.starts_with('\\') { nt } else { String::new() }
}

/// Traducción `\Device\HarddiskVolumeN` -> `C:`.
fn dos_drives() -> Vec<(String, String)> {
    let mut buf = [0u16; 512];
    let n = unsafe { GetLogicalDriveStringsW(buf.len() as u32, buf.as_mut_ptr()) } as usize;
    buf[..n.min(buf.len())]
        .split(|&c| c == 0)
        .filter(|s| !s.is_empty())
        .filter_map(|s| {
            let letter = String::from_utf16_lossy(&s[..2]);
            let mut target = [0u16; 512];
            let n = unsafe { QueryDosDeviceW(wide(&letter).as_ptr(), target.as_mut_ptr(), 512) };
            (n > 0).then(|| (from_wide(&target), letter))
        })
        .collect()
}

/// Windows marca como críticos los procesos cuya muerte provoca pantalla azul.
pub fn is_critical(pid: u32) -> bool {
    let Some(h) = Handle::process(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return false };
    let mut critical = 0;
    unsafe { IsProcessCritical(h.0, &mut critical) != 0 && critical != 0 }
}

fn command_line(pid: u32) -> String {
    let Some(h) = Handle::process(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return String::new() };
    let mut needed = 0u32;
    unsafe {
        NtQueryInformationProcess(h.0, PROCESS_COMMAND_LINE, null_mut(), 0, &mut needed);
        if needed == 0 || needed > 1 << 17 {
            return String::new();
        }
        let mut buf = vec![0u64; needed as usize / 8 + 1];
        let len = (buf.len() * 8) as u32;
        let p = buf.as_mut_ptr() as *mut c_void;
        if NtQueryInformationProcess(h.0, PROCESS_COMMAND_LINE, p, len, &mut needed) < 0 {
            return String::new();
        }
        unicode(&*(p as *const UNICODE_STRING))
    }
}

/// Qué hace un proceso con ese papel y qué pasa si se cierra solo él.
pub fn role_help(role: &str) -> &'static str {
    match role {
        "Extensión" => t(
            "Una extensión instalada en el navegador. Si lo cierras, esa extensión deja de funcionar hasta que reinicies el navegador.",
            "An extension installed in the browser. If you end it, that extension stops working until you restart the browser.",
        ),
        "Pestaña o contenido web" => t(
            "Muestra una página o parte de la ventana. Si lo cierras, esa parte se queda en blanco o con un error hasta que la recargues.",
            "Shows a page or part of the window. If you end it, that part goes blank or shows an error until you reload it.",
        ),
        "Gráficos (GPU)" => t(
            "Dibuja la ventana con la tarjeta gráfica. Si lo cierras, la ventana parpadea y el proceso se vuelve a abrir solo.",
            "Draws the window using the graphics card. If you end it, the window flickers and the process reopens on its own.",
        ),
        "Conexión de red" => t(
            "Gestiona las conexiones y descargas. Si lo cierras, se cortan las descargas y las páginas que estaban cargando; vuelve a abrirse solo.",
            "Handles connections and downloads. If you end it, downloads and loading pages are cut off; it reopens on its own.",
        ),
        "Audio" => t(
            "Reproduce y graba el sonido. Si lo cierras, el sonido o la llamada se cortan un momento y vuelve a abrirse solo.",
            "Plays and records sound. If you end it, sound or calls cut out for a moment and it reopens on its own.",
        ),
        "Almacenamiento" => t(
            "Guarda datos de las páginas, como sesiones y archivos sin conexión. Si lo cierras, puede que tengas que volver a iniciar sesión.",
            "Stores page data such as sessions and offline files. If you end it, you may have to sign in again.",
        ),
        "Cámara" => t(
            "Usa la cámara para una videollamada o una página. Si lo cierras, la cámara se apaga.",
            "Uses the camera for a video call or a page. If you end it, the camera turns off.",
        ),
        "Servicio auxiliar" => t(
            "Hace una tarea de apoyo, como abrir archivos o comprobar datos. Suele volver a abrirse solo cuando hace falta.",
            "Does a support task, such as opening files or checking data. It usually reopens on its own when needed.",
        ),
        "Informe de errores" => t(
            "Solo actúa si el programa falla, para enviar un informe. Cerrarlo no afecta a nada.",
            "Only acts if the program crashes, to send a report. Ending it doesn't affect anything.",
        ),
        _ => "",
    }
}

/// Los navegadores y apps Electron se dividen en procesos con un papel declarado.
fn role_of(command: &str) -> &'static str {
    let Some((_, rest)) = command.split_once("--type=") else { return "" };
    match rest.split([' ', '"']).next().unwrap_or_default() {
        "renderer" if command.contains("--extension-process") => "Extensión",
        "renderer" => "Pestaña o contenido web",
        "gpu-process" => "Gráficos (GPU)",
        "utility" if command.contains("network.mojom") => "Conexión de red",
        "utility" if command.contains("audio.mojom") => "Audio",
        "utility" if command.contains("storage.mojom") => "Almacenamiento",
        "utility" if command.contains("video_capture.mojom") => "Cámara",
        "utility" => "Servicio auxiliar",
        "crashpad-handler" => "Informe de errores",
        _ => "",
    }
}

pub fn file_meta(path: &str) -> FileMeta {
    let w = wide(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(w.as_ptr(), null_mut());
        if size == 0 {
            return FileMeta::default();
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(w.as_ptr(), 0, size, data.as_mut_ptr() as *mut c_void) == 0 {
            return FileMeta::default();
        }
        let mut ptr = null_mut();
        let mut len = 0u32;
        let mut langs: Vec<(u16, u16)> = Vec::new();
        if VerQueryValueW(
            data.as_ptr() as *const c_void,
            wide("\\VarFileInfo\\Translation").as_ptr(),
            &mut ptr,
            &mut len,
        ) != 0
            && len >= 4
        {
            let p = ptr as *const u16;
            langs.push((p.read_unaligned(), p.add(1).read_unaligned()));
        }
        langs.extend([(0x0409, 0x04b0), (0x0409, 0x04e4), (0, 0x04b0)]);

        let get = |field: &str| -> String {
            for (lang, code) in &langs {
                let query = wide(&format!("\\StringFileInfo\\{lang:04x}{code:04x}\\{field}"));
                let mut ptr = null_mut();
                let mut len = 0u32;
                if VerQueryValueW(data.as_ptr() as *const c_void, query.as_ptr(), &mut ptr, &mut len) != 0 && len > 1 {
                    let s = from_wide(std::slice::from_raw_parts(ptr as *const u16, len as usize));
                    if !s.trim().is_empty() {
                        return s.trim().to_owned();
                    }
                }
            }
            String::new()
        };
        FileMeta { description: get("FileDescription"), company: get("CompanyName") }
    }
}

fn foreground_pid() -> u32 {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() { 0 } else { real_owner(hwnd) }
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Las apps de la Store viven dentro de un marco de ApplicationFrameHost:
/// buscamos el proceso real que pinta el contenido.
fn real_owner(hwnd: HWND) -> u32 {
    let pid = window_pid(hwnd);
    if class_name(hwnd) != "ApplicationFrameWindow" {
        return pid;
    }
    unsafe extern "system" fn find(child: HWND, lparam: LPARAM) -> i32 {
        if class_name(child) == "Windows.UI.Core.CoreWindow" {
            unsafe { *(lparam as *mut u32) = window_pid(child) };
            return 0;
        }
        1
    }
    let mut inner = 0u32;
    unsafe { EnumChildWindows(hwnd, Some(find), &mut inner as *mut u32 as LPARAM) };
    if inner != 0 { inner } else { pid }
}

fn visible_windows() -> HashMap<u32, WindowInfo> {
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) == 0 || GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 {
                return 1;
            }
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, &mut cloaked as *mut _ as *mut c_void, 4);
            let mut title = [0u16; 256];
            let n = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
            if cloaked != 0 || n == 0 || class_name(hwnd) == "Progman" {
                return 1;
            }
            let map = &mut *(lparam as *mut HashMap<u32, WindowInfo>);
            let info = map.entry(real_owner(hwnd)).or_default();
            info.handles.push(hwnd as isize);
            info.hung |= IsHungAppWindow(hwnd) != 0;
            if info.title.is_empty() {
                info.title = String::from_utf16_lossy(&title[..n as usize]);
            }
        }
        1
    }
    let mut map: HashMap<u32, WindowInfo> = HashMap::new();
    unsafe { EnumWindows(Some(each), &mut map as *mut _ as LPARAM) };
    map
}

/// Proceso vivo con esa identidad exacta (evita actuar sobre un PID reciclado).
pub fn creation_time(handle: &Handle) -> i64 {
    use windows_sys::Win32::{Foundation::FILETIME, System::Threading::GetProcessTimes};
    unsafe {
        let mut t: [FILETIME; 4] = zeroed();
        let [c, e, k, u] = &mut t;
        if GetProcessTimes(handle.0, c, e, k, u) == 0 {
            return 0;
        }
        ((t[0].dwHighDateTime as i64) << 32) | t[0].dwLowDateTime as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_from_command_line() {
        assert_eq!(role_of(r#""chrome.exe" --type=renderer --extension-process --lang=es"#), "Extensión");
        assert_eq!(role_of("chrome.exe --type=gpu-process"), "Gráficos (GPU)");
        assert_eq!(role_of("chrome.exe"), "");
        assert_eq!(
            role_of("chrome.exe --type=utility --utility-sub-type=storage.mojom.StorageService"),
            "Almacenamiento"
        );
    }

    #[test]
    fn every_role_is_explained() {
        let roles = [
            "--extension-process",
            "renderer",
            "gpu-process",
            "network.mojom",
            "audio.mojom",
            "storage.mojom",
            "video_capture.mojom",
            "utility",
            "crashpad-handler",
        ];
        for r in roles {
            let ty = if r.contains("mojom") {
                "utility --utility-sub-type=".to_owned() + r
            } else if r.starts_with("--") {
                "renderer ".to_owned() + r
            } else {
                r.to_owned()
            };
            let role = role_of(&format!("x.exe --type={ty}"));
            assert!(!role.is_empty() && !role_help(role).is_empty(), "{r}");
        }
    }
}
