//! Decide si algo se puede cerrar y lo explica en lenguaje claro.
//!
//! Regla de oro: ante la duda, nunca decir "seguro".

use super::kb;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Safety {
    /// Se puede cerrar sin consecuencias para Windows ni para tu trabajo.
    Safe,
    /// Puede haber algo sin guardar o no lo reconocemos.
    Caution,
    /// Windows, drivers o antivirus: no se ofrece cerrarlo.
    #[default]
    Protected,
}

/// Lo que hay que saber de un programa para clasificarlo.
#[derive(Default)]
pub struct Facts<'a> {
    pub exe: &'a str,
    pub path: &'a str,
    pub company: &'a str,
    pub critical: bool,
    pub has_window: bool,
    pub has_service: bool,
    pub is_self: bool,
}

#[derive(Debug, Clone)]
pub struct Verdict {
    pub safety: Safety,
    pub windows: bool,
    pub reason: &'static str,
    /// Usa el nombre de un proceso de Windows pero está en otra carpeta.
    pub impostor: bool,
}

pub fn in_windows_dir(path: &str) -> bool {
    static ROOT: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()).to_lowercase() + "\\"
    });
    path.to_lowercase().starts_with(ROOT.as_str())
}

pub fn classify(f: &Facts) -> Verdict {
    use Safety::*;
    let exe = f.exe.to_lowercase();
    let company = f.company.to_lowercase();
    let made_by = |vendors: &[&str]| vendors.iter().any(|v| company.starts_with(v));
    let known = kb::find(&exe);
    let sys_dir = in_windows_dir(f.path);
    let v = |safety, windows, reason| Verdict { safety, windows, reason, impostor: false };

    if f.is_self {
        return v(Protected, false, "Es esta misma aplicación.");
    }
    if !f.path.is_empty() && !sys_dir && kb::CORE_NAMES.contains(&exe.as_str()) {
        return Verdict {
            safety: Caution,
            windows: false,
            impostor: true,
            reason: "Usa el nombre de un proceso de Windows, pero está fuera de la carpeta de Windows. Analízalo con tu antivirus.",
        };
    }
    if f.critical {
        return v(Protected, true, "Windows lo marca como crítico: cerrarlo provoca una pantalla azul.");
    }
    if made_by(kb::SECURITY_VENDORS) {
        return v(Protected, false, "Es tu programa de seguridad. Cerrarlo te deja sin protección.");
    }

    let windows = sys_dir || f.path.is_empty() || known.is_some_and(|k| k.windows) || is_defender(f.path);
    if let Some(k) = known {
        let reason = match k.safety {
            Safe => "Cerrarlo no afecta a Windows. Puedes volver a abrirlo cuando quieras.",
            Caution => "Puede tener trabajo en marcha. Guarda lo que necesites antes de cerrarlo.",
            Protected if windows => "Windows lo necesita para funcionar bien.",
            Protected => "El equipo lo necesita para funcionar bien.",
        };
        return v(k.safety, windows, reason);
    }
    if f.path.is_empty() {
        return v(Protected, true, "No tiene ejecutable propio: es un componente interno del sistema.");
    }
    if windows {
        return v(Protected, true, "Componente de Windows. Es mejor dejar que el sistema lo gestione.");
    }
    if f.has_service && made_by(kb::DRIVER_VENDORS) {
        return v(Protected, false, "Forma parte de un driver. Cerrarlo puede afectar a la pantalla, el sonido o la red.");
    }
    if f.has_service {
        return v(Caution, false, "Es un servicio instalado por un programa. Ese programa puede dejar de funcionar.");
    }
    if f.has_window {
        return v(Caution, false, "Tiene una ventana abierta. Guarda tu trabajo antes de cerrarlo.");
    }
    if is_updater(&exe) {
        return v(Safe, false, "Es un actualizador en segundo plano. Se volverá a ejecutar cuando haga falta.");
    }
    v(Caution, false, "No lo tenemos catalogado. Ciérralo solo si sabes para qué sirve.")
}

fn is_updater(exe: &str) -> bool {
    ["updater", "update.exe", "crashhandler", "crash_handler"].iter().any(|s| exe.contains(s))
}

fn is_defender(path: &str) -> bool {
    path.to_lowercase().contains(r"\programdata\microsoft\windows defender\")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts<'a>(exe: &'a str, path: &'a str) -> Facts<'a> {
        Facts { exe, path, ..Default::default() }
    }

    #[test]
    fn core_windows_is_protected() {
        for exe in kb::CORE_NAMES {
            let path = format!(r"C:\Windows\System32\{exe}");
            let v = classify(&facts(exe, &path));
            assert_eq!(v.safety, Safety::Protected, "{exe}");
            assert!(v.windows && !v.impostor);
        }
    }

    #[test]
    fn impostor_is_flagged() {
        for path in [r"C:\Users\x\AppData\Local\Temp\svchost.exe", r"C:\WindowsFake\svchost.exe"] {
            let v = classify(&facts("svchost.exe", path));
            assert!(v.impostor && !v.windows);
        }
    }

    #[test]
    fn critical_flag_always_wins_over_knowledge_base() {
        let v = classify(&Facts { critical: true, ..facts("spotify.exe", r"C:\Apps\spotify.exe") });
        assert_eq!(v.safety, Safety::Protected);
    }

    #[test]
    fn unknown_programs_are_never_safe() {
        for (has_window, has_service) in [(false, false), (true, false), (false, true)] {
            let v = classify(&Facts { has_window, has_service, ..facts("raro.exe", r"C:\Program Files\Raro\raro.exe") });
            assert_eq!(v.safety, Safety::Caution);
        }
    }

    #[test]
    fn antivirus_is_protected_and_known_apps_are_safe() {
        let v = classify(&Facts { company: "Malwarebytes Inc.", ..facts("mbam.exe", r"C:\Program Files\MB\mbam.exe") });
        assert_eq!(v.safety, Safety::Protected);
        assert_eq!(classify(&facts("Spotify.exe", r"C:\Apps\Spotify.exe")).safety, Safety::Safe);
    }

    #[test]
    fn knowledge_base_has_no_duplicates_and_is_lowercase() {
        let mut seen = std::collections::HashSet::new();
        for k in kb::APPS {
            assert_eq!(k.exe, k.exe.to_lowercase());
            assert!(seen.insert(k.exe), "duplicado: {}", k.exe);
        }
    }
}
