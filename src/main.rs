#![windows_subsystem = "windows"]

mod engine;
mod ui;

use engine::win::wide;
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError},
    System::Threading::CreateMutexW,
    UI::WindowsAndMessaging::{FindWindowW, SW_RESTORE, SetForegroundWindow, ShowWindow},
};

fn main() -> Result<(), slint::PlatformError> {
    let has = |flag: &str| std::env::args().any(|a| a == flag);
    if has("--report") {
        report();
        return Ok(());
    }
    // Una sola ventana; al reabrir como administrador la anterior se está cerrando.
    if already_running() && !has("--relaunch") {
        return Ok(());
    }
    ui::run()
}

fn already_running() -> bool {
    unsafe {
        CreateMutexW(std::ptr::null(), 0, wide("Local\\RamSaver").as_ptr());
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return false;
        }
        let hwnd = FindWindowW(std::ptr::null(), wide("RAM Saver").as_ptr());
        if !hwnd.is_null() {
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
        true
    }
}

/// `ram-saver --report | more`: el mismo análisis en texto, sin ventana.
fn report() {
    use engine::analyze::{Analyzer, human};
    let mut analyzer = Analyzer::new();
    analyzer.snapshot();
    std::thread::sleep(std::time::Duration::from_secs(1));
    let s = analyzer.snapshot();
    let m = &s.memory;
    println!("RAM en uso: {} de {} ({:.0} %)", human(m.used()), human(m.total), m.used_pct());
    println!(
        "Programas {} | Windows {} | Núcleo y compartida {}\n",
        human(s.programs_bytes),
        human(s.windows_bytes),
        human(s.shared_bytes)
    );
    for a in s.apps.iter().take(40) {
        let origin = if a.windows { "Windows" } else { "" };
        println!("{:>8}  {:<10} {origin:<8} {}", human(a.private), format!("{:?}", a.safety), a.name);
        if let Some(audio) = a.audio {
            println!("{:>30}{}", "", audio.status());
        }
    }
    println!();
    for i in &s.issues {
        println!("[{:?}] {} — {}", i.severity, i.title, i.detail);
    }
}
