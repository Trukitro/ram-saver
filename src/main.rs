#![windows_subsystem = "windows"]

mod clock;
mod engine;
mod game;
mod history;
mod journal;
mod lang;
mod mini;
mod rules;
mod settings;
mod store;
mod tray;
mod treemap;
mod ui;
mod update;
mod verdict;

use engine::win::wide;
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError},
    System::Threading::CreateMutexW,
};

fn main() -> Result<(), slint::PlatformError> {
    let has = |flag: &str| std::env::args().any(|a| a == flag);
    if has("--report") {
        report();
        return Ok(());
    }
    if has("--quit") {
        tray::quit_running();
        return Ok(());
    }
    store::guard_against_crashes();
    // Una sola ventana; al reabrir como administrador la anterior se está cerrando.
    if already_running() && !has("--relaunch") {
        if !has(engine::startup::TRAY_FLAG) {
            tray::open_running();
        }
        return Ok(());
    }
    lang::settle();
    ui::run(has(engine::startup::TRAY_FLAG))
}

fn already_running() -> bool {
    unsafe {
        CreateMutexW(std::ptr::null(), 0, wide("Local\\RamSaver").as_ptr());
        GetLastError() == ERROR_ALREADY_EXISTS
    }
}

/// `ram-saver --report | more`: el mismo análisis en texto, sin ventana.
fn report() {
    use engine::analyze::{Analyzer, human};
    use lang::{t, tr};
    let mut analyzer = Analyzer::new();
    analyzer.snapshot();
    std::thread::sleep(std::time::Duration::from_secs(1));
    let s = analyzer.snapshot();
    let m = &s.memory;
    println!(
        "{}",
        tr!("RAM en uso: {} de {} ({:.0} %)" => "RAM in use: {} of {} ({:.0} %)", human(m.used()), human(m.total), m.used_pct())
    );
    let (programs, windows, shared) = (human(s.programs_bytes), human(s.windows_bytes), human(s.shared_bytes));
    println!("{}: {programs}", t("Programas", "Programs"));
    println!("Windows: {windows}");
    println!("{}: {shared}\n", t("Núcleo y compartida", "Kernel and shared"));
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
