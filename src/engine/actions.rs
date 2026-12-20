//! Todo lo que modifica el sistema vive aquí, con sus salvaguardas.
//!
//! Antes de tocar un proceso se comprueba siempre que sigue siendo el mismo
//! (PID + hora de creación) y que Windows no lo considera crítico.

use super::{
    analyze::{App, MB, Target, human, note_closed},
    classify::Safety,
    memory::{self, SYSTEM_MEMORY_LIST_INFORMATION},
    process::{ProcessReader, creation_time, is_critical},
    win::{Handle, enable_privilege, wide},
};
use crate::journal::{self, Origin};
use crate::lang::{t, tr};
use std::{
    ffi::c_void,
    mem::size_of,
    ptr::{null, null_mut},
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, WAIT_TIMEOUT},
    Storage::Packaging::Appx::GetApplicationUserModelId,
    System::{
        ProcessStatus::EmptyWorkingSet,
        Threading::{
            MEMORY_PRIORITY_INFORMATION, MEMORY_PRIORITY_LOW, MEMORY_PRIORITY_NORMAL,
            PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
            PROCESS_SET_QUOTA, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, ProcessMemoryPriority, ProcessPowerThrottling,
            SetProcessInformation, TerminateProcess, WaitForSingleObject,
        },
    },
    UI::{
        Shell::ShellExecuteW,
        WindowsAndMessaging::{
            GetWindowThreadProcessId, IsWindow, IsWindowVisible, PostMessageW, SW_SHOWNORMAL, WM_CLOSE,
        },
    },
};

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtSetSystemInformation(class: i32, info: *const c_void, len: u32) -> i32;
}

// Comandos de SystemMemoryListInformation.
const FLUSH_MODIFIED: u32 = 3;
const PURGE_STANDBY: u32 = 4;
const PURGE_LOW_PRIORITY_STANDBY: u32 = 5;

#[derive(Debug, Clone)]
pub struct Outcome {
    pub ok: bool,
    pub message: String,
}

pub fn done(message: impl Into<String>) -> Outcome {
    Outcome { ok: true, message: message.into() }
}
pub fn failed(message: impl Into<String>) -> Outcome {
    Outcome { ok: false, message: message.into() }
}

/// Abre un proceso solo si sigue siendo exactamente el que vimos.
fn open_verified(t: Target, access: u32) -> Option<Handle> {
    let h = Handle::process(t.pid, access | PROCESS_QUERY_LIMITED_INFORMATION)?;
    (creation_time(&h) == t.created).then_some(h)
}

pub fn is_alive(t: Target) -> bool {
    // Los procesos elevados solo dejan consultar, no esperar: si existe con la misma
    // identidad y no podemos esperar por él, lo damos por vivo.
    let Some(h) = open_verified(t, 0) else { return false };
    match Handle::process(t.pid, PROCESS_SYNCHRONIZE) {
        Some(w) => unsafe { WaitForSingleObject(w.0, 0) == WAIT_TIMEOUT },
        None => {
            drop(h);
            true
        }
    }
}

/// Finaliza un proceso, salvo que haya cambiado de identidad o sea crítico.
pub fn kill(t: Target) {
    if !is_critical(t.pid)
        && let Some(h) = open_verified(t, PROCESS_TERMINATE)
    {
        unsafe { TerminateProcess(h.0, 1) };
    }
}

fn has_open_window(hwnds: &[isize]) -> bool {
    hwnds.iter().any(|&h| unsafe { IsWindow(h as HWND) != 0 && IsWindowVisible(h as HWND) != 0 })
}

/// Cierra un programa.
///
/// Primero lo pide con educación (como pulsar la X) y da tiempo a guardar. Si el
/// programa deja una ventana abierta —normalmente «¿quieres guardar?»— se respeta,
/// salvo que el usuario haya elegido forzar.
pub fn close(app: &App, force: bool, origin: Origin) -> Outcome {
    // Hay que averiguarlo mientras sigue abierto.
    let launch = launcher(app);
    let (outcome, freed) = close_inner(app, force);
    journal::closed(app, if freed > 0 { launch } else { String::new() }, origin, freed, &outcome);
    outcome
}

/// Lo que hay que ejecutar para volver a abrir un programa.
pub fn launcher(app: &App) -> String {
    // Solos no abren nada útil: sin el archivo con el que se lanzaron no sirven.
    const HOSTS: &[&str] =
        &["python.exe", "pythonw.exe", "java.exe", "javaw.exe", "node.exe", "wscript.exe", "cscript.exe", "mshta.exe"];
    if HOSTS.contains(&app.exe.to_lowercase().as_str()) {
        return String::new();
    }
    if !app.path.to_lowercase().contains(r"\windowsapps\") {
        // Una pieza de Windows sin ventana no se abre a mano: Windows la lanza cuando la necesita.
        return if app.windows && app.hwnds.is_empty() { String::new() } else { app.path.clone() };
    }
    // Las apps de la Store solo se pueden abrir por su identificador.
    let id = app.members.iter().find_map(|m| {
        let h = open_verified(m.target, 0)?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let status = unsafe { GetApplicationUserModelId(h.0, &mut len, buf.as_mut_ptr()) };
        (status == 0).then(|| super::win::from_wide(&buf))
    });
    id.map(|id| format!(r"shell:AppsFolder\{id}")).unwrap_or_default()
}

/// Vuelve a abrir un programa cerrado.
pub fn launch(name: &str, target: &str) -> Outcome {
    let store = target.starts_with(r"shell:AppsFolder\");
    if target.contains('"') || !store && !std::path::Path::new(target).is_file() {
        return failed(
            tr!("No se encontró {name}: puede que se haya actualizado o desinstalado." => "{name} wasn't found: it may have been updated or uninstalled."),
        );
    }
    // A través del Explorador: así se abre sin permisos de administrador aunque RAM Saver los tenga.
    use std::os::windows::process::CommandExt;
    match std::process::Command::new("explorer.exe").raw_arg(format!("\"{target}\"")).spawn() {
        Ok(_) => done(tr!("Abriendo {name}…" => "Opening {name}…")),
        Err(e) => failed(tr!("No se pudo abrir {name}: {e}" => "Couldn't open {name}: {e}")),
    }
}

/// Devuelve también los bytes recuperados.
fn close_inner(app: &App, force: bool) -> (Outcome, u64) {
    if app.safety == Safety::Protected || app.members.iter().any(|m| is_critical(m.target.pid)) {
        return (
            failed(
                tr!("{} está protegido: cerrarlo podría bloquear Windows." => "{} is protected: closing it could freeze Windows.", app.name),
            ),
            0,
        );
    }
    let targets = app.targets();
    let closed_at = note_closed(&app.key);

    if !force && !app.hwnds.is_empty() {
        for &h in &app.hwnds {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(h as HWND, &mut pid) };
            // Las apps de la Store usan una ventana de ApplicationFrameHost.
            if pid != 0 {
                unsafe { PostMessageW(h as HWND, WM_CLOSE, 0, 0) };
            }
        }
        // Más margen a los programas que pueden estar guardando al salir.
        let patience = Duration::from_secs(if app.safety == Safety::Safe { 3 } else { 8 });
        let start = Instant::now();
        while start.elapsed() < patience && targets.iter().any(|&t| is_alive(t)) {
            sleep(Duration::from_millis(150));
        }
        if has_open_window(&app.hwnds) {
            let message = tr!("{} sigue abierto: puede estar preguntándote si quieres guardar. Mira su ventana." => "{} is still open: it may be asking whether to save. Check its window.", app.name);
            return (failed(message), 0);
        }
    }

    targets.iter().for_each(|&t| kill(t));
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) && targets.iter().any(|&t| is_alive(t)) {
        sleep(Duration::from_millis(80));
    }

    let alive = targets.iter().filter(|&&t| is_alive(t)).count();
    let freed: u64 = targets.iter().filter(|&&t| !is_alive(t)).map(|t| t.private).sum();
    let outcome = if alive == 0 && !app.path.is_empty() && reopened(app, closed_at) {
        return (
            failed(
                tr!("{} se cerró, pero se volvió a abrir solo: otro programa lo mantiene activo. Desactívalo en sus ajustes." => "{} closed but reopened on its own: another program keeps it running. Turn it off in its settings.", app.name),
            ),
            0,
        );
    } else if alive == 0 {
        done(tr!("{} cerrado. Recuperaste {}." => "{} closed. You got back {}.", app.name, human(freed)))
    } else if alive < targets.len() {
        done(
            tr!("{} cerrado en parte: {} recuperados, {alive} procesos siguen activos." => "{} partly closed: {} recovered, {alive} processes still running.", app.name, human(freed)),
        )
    } else {
        failed(
            tr!("Windows no permitió cerrar {}. Prueba como administrador." => "Windows didn't allow closing {}. Try as administrator.", app.name),
        )
    };
    (outcome, freed)
}

/// Algunos programas tienen un vigilante que los reabre al momento.
fn reopened(app: &App, closed_at: i64) -> bool {
    sleep(Duration::from_millis(1500));
    let mut reader = ProcessReader::new();
    reader.read().iter().any(|p| p.created >= closed_at && p.windows.is_empty() && p.path == app.path)
}

pub fn close_many(apps: &[App], origin: Origin) -> Outcome {
    let before: u64 = apps.iter().map(|a| a.private).sum();
    let outcomes: Vec<(String, u64, bool)> = std::thread::scope(|s| {
        let jobs: Vec<_> = apps.iter().map(|a| (a, s.spawn(|| close(a, false, origin).ok))).collect();
        jobs.into_iter().map(|(a, j)| (a.name.clone(), a.private, j.join().unwrap_or(false))).collect()
    });
    let freed: u64 = outcomes.iter().filter(|o| o.2).map(|o| o.1).sum();
    let open: Vec<&str> = outcomes.iter().filter(|o| !o.2).map(|o| o.0.as_str()).collect();
    match (freed, open.is_empty()) {
        (_, true) => done(tr!("Listo: recuperaste {}." => "Done: you got back {}.", human(before))),
        (0, _) => failed(tr!("No se pudo cerrar: {}." => "Couldn't close: {}.", open.join(", "))),
        _ => done(
            tr!("Recuperaste {}. Siguen abiertos: {}." => "You got back {}. Still open: {}.", human(freed), open.join(", ")),
        ),
    }
}

/// Finaliza un único proceso de un programa.
pub fn end_process(app: &App, pid: u32) -> Outcome {
    let Some(m) = app.members.iter().find(|m| m.target.pid == pid) else {
        return failed(t("Ese proceso ya no existe.", "That process no longer exists."));
    };
    // Sin clave ni ruta: que el programa repare una de sus partes no es «reabrirse».
    let one = App {
        members: vec![m.clone()],
        hwnds: vec![],
        name: m.label.clone(),
        key: String::new(),
        path: String::new(),
        ..app.clone()
    };
    journal::note(&app.name, Some(app), Origin::User, close_inner(&one, true).0)
}

fn trim(targets: &[Target]) {
    for &t in targets {
        if let Some(h) = open_verified(t, PROCESS_SET_QUOTA) {
            unsafe { EmptyWorkingSet(h.0) };
        }
    }
}

/// Modo eficiente: menos CPU y, sobre todo, sus páginas son las primeras que Windows
/// recupera cuando falta memoria. Es reversible y no cierra nada.
pub fn set_efficiency(app: &App, on: bool) -> Outcome {
    if app.safety == Safety::Protected {
        return failed(tr!("{} está protegido." => "{} is protected.", app.name));
    }
    let power = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
        StateMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
    };
    let mem =
        MEMORY_PRIORITY_INFORMATION { MemoryPriority: if on { MEMORY_PRIORITY_LOW } else { MEMORY_PRIORITY_NORMAL } };
    let mut changed = 0;
    for t in app.targets() {
        let Some(h) = open_verified(t, PROCESS_SET_INFORMATION) else { continue };
        let ok = unsafe {
            SetProcessInformation(
                h.0,
                ProcessPowerThrottling,
                &power as *const _ as *const c_void,
                size_of_val(&power) as u32,
            ) & SetProcessInformation(
                h.0,
                ProcessMemoryPriority,
                &mem as *const _ as *const c_void,
                size_of_val(&mem) as u32,
            )
        };
        changed += (ok != 0) as usize;
    }
    match (changed, on) {
        (0, _) => failed(
            tr!("Windows no permitió cambiar {}. Prueba como administrador." => "Windows didn't allow changing {}. Try as administrator.", app.name),
        ),
        (_, true) => done(
            tr!("{} en modo eficiente: cederá su memoria antes que el resto." => "{} is in efficiency mode: it will give up its memory before the rest.", app.name),
        ),
        (_, false) => done(tr!("{} vuelve a su prioridad normal." => "{} is back to its normal priority.", app.name)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// Pide a los programas en segundo plano que suelten lo que no usan.
    Gentle,
    /// Además vacía la caché de baja prioridad (administrador).
    Deep,
    /// Además escribe páginas pendientes y vacía toda la caché (administrador).
    Full,
}

/// Los programas a los que el nivel Suave pide que suelten memoria.
pub fn background(apps: &[App]) -> impl Iterator<Item = &App> {
    apps.iter().filter(|a| !a.windows && a.safety != Safety::Protected && !a.foreground && !a.busy && a.audio.is_none())
}

pub fn optimize(level: Level, apps: &[App]) -> Outcome {
    let before = memory::read();
    for app in background(apps) {
        trim(&app.targets());
    }

    if level != Level::Gentle {
        if !enable_privilege("SeProfileSingleProcessPrivilege") {
            return failed(t(
                "Este nivel necesita abrir RAM Saver como administrador.",
                "This level requires opening RAM Saver as administrator.",
            ));
        }
        let commands: &[u32] =
            if level == Level::Deep { &[PURGE_LOW_PRIORITY_STANDBY] } else { &[FLUSH_MODIFIED, PURGE_STANDBY] };
        for command in commands {
            let status = unsafe {
                NtSetSystemInformation(
                    SYSTEM_MEMORY_LIST_INFORMATION,
                    command as *const u32 as *const c_void,
                    size_of::<u32>() as u32,
                )
            };
            if status < 0 {
                return failed(
                    tr!("Windows rechazó la limpieza de caché (0x{:08X})." => "Windows rejected clearing the cache (0x{:08X}).", status as u32),
                );
            }
        }
    }

    // Windows tarda un instante en mover las páginas: medimos el resultado real.
    sleep(Duration::from_millis(900));
    let after = memory::read();
    let gained = after.available.saturating_sub(before.available);
    let dropped_cache = before.cached.saturating_sub(after.cached);
    if gained > 20 * MB {
        done(tr!("Memoria disponible: {} más que antes." => "Available memory: {} more than before.", human(gained)))
    } else if level != Level::Gentle && dropped_cache > 20 * MB {
        done(tr!("Se vaciaron {} de caché." => "Cleared {} of cache.", human(dropped_cache)))
    } else {
        done(t(
            "Ya estaba bien: no había memoria que mereciera la pena liberar.",
            "It was already fine: there was no memory worth freeing.",
        ))
    }
}

fn shell(verb: &str, file: &str, params: &str) -> bool {
    let r = unsafe {
        ShellExecuteW(
            null_mut(),
            wide(verb).as_ptr(),
            wide(file).as_ptr(),
            if params.is_empty() { null() } else { wide(params).as_ptr() },
            null(),
            SW_SHOWNORMAL,
        )
    };
    r as usize > 32
}

/// Abre una carpeta o una dirección propia de la app.
pub fn open_folder(target: &str) {
    shell("open", target, "");
}

/// Muestra el ejecutable seleccionado en el Explorador.
pub fn open_location(path: &str) {
    // Una ruta de Windows no puede contener comillas; si las trae, no es de fiar.
    if !path.is_empty() && !path.contains('"') {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{path}\"")).spawn();
    }
}

/// Vuelve a abrir la app pidiendo permisos de administrador (ventana de Windows).
pub fn relaunch_as_admin() -> bool {
    std::env::current_exe().is_ok_and(|exe| shell("runas", &exe.to_string_lossy(), "--relaunch"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::analyze::Analyzer;
    use std::process::Command;

    /// Lanza un proceso inofensivo propio y devuelve su App.
    fn victim() -> (std::process::Child, App) {
        let child =
            Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        sleep(Duration::from_millis(300));
        let snap = Analyzer::new().snapshot();
        let mut app = snap.apps.into_iter().find(|a| a.members.iter().any(|m| m.target.pid == child.id())).unwrap();
        app.members.retain(|m| m.target.pid == child.id());
        // Otro test puede lanzar ping a la vez: no es que este se haya reabierto.
        app.path.clear();
        (child, app)
    }

    /// Solo como administrador: `cargo test -- --ignored admin`.
    #[test]
    #[ignore]
    fn admin_deep_and_full_clear_cache() {
        assert!(crate::engine::win::is_elevated(), "hay que ejecutarla como administrador");
        let apps = Analyzer::new().snapshot().apps;
        for level in [Level::Deep, Level::Full] {
            let before = memory::read();
            let r = optimize(level, &apps);
            let after = memory::read();
            eprintln!(
                "{level:?}: {} | caché {} -> {} | disponible {} -> {}",
                r.message,
                human(before.cached),
                human(after.cached),
                human(before.available),
                human(after.available)
            );
            assert!(r.ok, "{}", r.message);
        }
    }

    #[test]
    fn deep_without_admin_says_why() {
        if crate::engine::win::is_elevated() {
            return;
        }
        let r = optimize(Level::Deep, &[]);
        assert!(!r.ok && (r.message.contains("administrador") || r.message.contains("administrator")), "{}", r.message);
    }

    #[test]
    fn protected_is_refused_and_caution_is_closed() {
        let (mut child, mut app) = victim();
        // ping.exe vive en C:\Windows: protegido.
        assert_eq!(app.safety, Safety::Protected);
        assert!(!close(&app, true, Origin::User).ok);
        assert!(child.try_wait().unwrap().is_none(), "no debía cerrarse");

        app.safety = Safety::Caution;
        // Identidad equivocada: simula un PID reciclado.
        let real = app.members[0].target.created;
        app.members[0].target.created = real + 1;
        close(&app, true, Origin::User);
        assert!(child.try_wait().unwrap().is_none(), "un PID reciclado no debe cerrarse");

        app.members[0].target.created = real;
        let r = close(&app, true, Origin::User);
        assert!(r.ok, "{}", r.message);
        assert!(child.wait().is_ok());
    }

    #[test]
    fn efficiency_mode_is_reversible() {
        let (mut child, mut app) = victim();
        app.safety = Safety::Caution;
        assert!(set_efficiency(&app, true).ok);
        assert!(set_efficiency(&app, false).ok);
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn trimming_returns_idle_memory() {
        let script =
            "$x = New-Object byte[] 200MB; for ($i=0; $i -lt $x.Length; $i+=4096) { $x[$i]=1 }; Start-Sleep 60";
        let mut child = Command::new("powershell").args(["-NoProfile", "-Command", script]).spawn().unwrap();
        let mut analyzer = Analyzer::new();
        let mut find = || {
            let members = analyzer.snapshot().apps.into_iter().flat_map(|a| a.members);
            members.map(|m| m.target).find(|t| t.pid == child.id())
        };
        let start = Instant::now();
        let big = loop {
            match find() {
                Some(t) if t.private > 200 * MB => break t,
                _ => assert!(start.elapsed() < Duration::from_secs(30), "no llegó a reservar"),
            }
            sleep(Duration::from_millis(200));
        };
        trim(&[big]);
        let after = find().unwrap().private;
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(after < big.private / 4, "{} -> {}", human(big.private), human(after));
    }
}
