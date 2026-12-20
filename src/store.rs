//! Carpeta de datos (`%LOCALAPPDATA%\RAM Saver`), registro de errores y recuperación.

use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::SYSTEMTIME,
    System::{
        Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter},
        SystemInformation::GetLocalTime,
        Threading::{GetCurrentProcess, TerminateProcess},
    },
};

const LOG_LIMIT: u64 = 256 * 1024;
/// Si falla nada más abrirse, reabrirla solo repetiría el fallo sin parar.
const MIN_UPTIME: Duration = Duration::from_secs(60);

static START: OnceLock<Instant> = OnceLock::new();
static CRASHED: AtomicBool = AtomicBool::new(false);

pub fn dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let dir = base.join("RAM Saver");
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Escribe en un archivo aparte y lo cambia de golpe: un corte de luz no deja datos a medias.
pub fn write_atomic(name: &str, data: &[u8]) -> io::Result<()> {
    let path = dir().join(name);
    let temp = path.with_extension("tmp");
    let mut file = fs::File::create(&temp)?;
    file.write_all(data)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temp, path)
}

pub fn log(text: &str) {
    let path = dir().join("errores.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() > LOG_LIMIT) {
        let _ = fs::rename(&path, path.with_extension("old.log"));
    }
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(
            file,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}  v{}  {text}",
            t.wYear,
            t.wMonth,
            t.wDay,
            t.wHour,
            t.wMinute,
            t.wSecond,
            env!("CARGO_PKG_VERSION")
        );
    }
}

/// Si la app se cae, lo anota y se vuelve a abrir en la bandeja.
pub fn guard_against_crashes() {
    let _ = START.set(Instant::now());
    std::panic::set_hook(Box::new(|info| crashed(&info.to_string())));
    unsafe { SetUnhandledExceptionFilter(Some(on_exception)) };
}

unsafe extern "system" fn on_exception(info: *const EXCEPTION_POINTERS) -> i32 {
    let record = unsafe { (*info).ExceptionRecord };
    if !record.is_null() {
        let (code, address) = unsafe { ((*record).ExceptionCode, (*record).ExceptionAddress) };
        crashed(&format!("excepción {code:#x} en {address:?}"));
    }
    0 // EXCEPTION_CONTINUE_SEARCH
}

fn crashed(what: &str) {
    // El pánico termina también en una excepción: solo cuenta el primero.
    if CRASHED.swap(true, Ordering::SeqCst) {
        return;
    }
    log(what);
    if START.get().is_some_and(|s| s.elapsed() > MIN_UPTIME)
        && let Ok(exe) = std::env::current_exe()
    {
        let _ = std::process::Command::new(exe).args([crate::engine::startup::TRAY_FLAG, "--relaunch"]).spawn();
    }
    // Sin esperar al informe de errores de Windows, que dejaría el proceso colgado un buen rato.
    crate::tray::remove_icon();
    unsafe { TerminateProcess(GetCurrentProcess(), 1) };
}
