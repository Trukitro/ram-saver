//! Decide si algo se puede cerrar y lo explica en lenguaje claro.
//!
//! Regla de oro: ante la duda, nunca decir "seguro".

use super::kb;
use crate::lang::t;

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
    /// Motivo en dos o tres palabras, para la lista.
    pub tag: &'static str,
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
    let v = |safety, windows, tag, reason| Verdict { safety, windows, reason, tag, impostor: false };

    if f.is_self {
        return v(Protected, false, t("Esta app", "This app"), t("Es esta misma aplicación.", "It's this very app."));
    }
    if !f.path.is_empty() && !sys_dir && kb::CORE_NAMES.contains(&exe.as_str()) {
        return Verdict {
            safety: Caution,
            windows: false,
            impostor: true,
            tag: t("Sospechoso", "Suspicious"),
            reason: t(
                "Usa el nombre de un proceso de Windows, pero está fuera de la carpeta de Windows. Analízalo con tu antivirus.",
                "It uses the name of a Windows process but is outside the Windows folder. Scan it with your antivirus.",
            ),
        };
    }
    if f.critical {
        return v(
            Protected,
            true,
            t("Crítico", "Critical"),
            t(
                "Windows lo marca como crítico: cerrarlo provoca una pantalla azul.",
                "Windows marks it as critical: closing it causes a blue screen.",
            ),
        );
    }
    if made_by(kb::SECURITY_VENDORS) {
        return v(
            Protected,
            false,
            t("Antivirus", "Antivirus"),
            t(
                "Es tu programa de seguridad. Cerrarlo te deja sin protección.",
                "It's your security software. Closing it leaves you unprotected.",
            ),
        );
    }

    let windows = sys_dir || f.path.is_empty() || known.is_some_and(|k| k.windows) || is_defender(f.path);
    if let Some(k) = known {
        let reason = match k.safety {
            Safe => t(
                "Cerrarlo no afecta a Windows. Puedes volver a abrirlo cuando quieras.",
                "Closing it doesn't affect Windows. You can reopen it whenever you want.",
            ),
            Caution => t(
                "Puede tener trabajo en marcha. Guarda lo que necesites antes de cerrarlo.",
                "It may have work in progress. Save what you need before closing it.",
            ),
            Protected if windows => t("Windows lo necesita para funcionar bien.", "Windows needs it to work properly."),
            Protected => t("El equipo lo necesita para funcionar bien.", "The computer needs it to work properly."),
        };
        let tag = match k.safety {
            Safe => "",
            Caution => t("Puede tener trabajo", "May have work"),
            Protected => t("Necesario", "Needed"),
        };
        return v(k.safety, windows, tag, reason);
    }
    if f.path.is_empty() {
        return v(
            Protected,
            true,
            t("Sistema", "System"),
            t(
                "No tiene ejecutable propio: es un componente interno del sistema.",
                "It has no executable of its own: it's an internal system component.",
            ),
        );
    }
    if windows {
        return v(
            Protected,
            true,
            "Windows",
            t(
                "Componente de Windows. Es mejor dejar que el sistema lo gestione.",
                "Windows component. It's best to let the system manage it.",
            ),
        );
    }
    if f.has_service && made_by(kb::DRIVER_VENDORS) {
        return v(
            Protected,
            false,
            "Driver",
            t(
                "Forma parte de un driver. Cerrarlo puede afectar a la pantalla, el sonido o la red.",
                "It's part of a driver. Closing it may affect the display, sound or network.",
            ),
        );
    }
    if f.has_service {
        return v(
            Caution,
            false,
            t("Es un servicio", "It's a service"),
            t(
                "Es un servicio instalado por un programa. Ese programa puede dejar de funcionar.",
                "It's a service installed by a program. That program may stop working.",
            ),
        );
    }
    if f.has_window {
        return v(
            Caution,
            false,
            t("Ventana abierta", "Window open"),
            t(
                "Tiene una ventana abierta. Guarda tu trabajo antes de cerrarlo.",
                "It has an open window. Save your work before closing it.",
            ),
        );
    }
    if is_updater(&exe) {
        return v(
            Safe,
            false,
            t("Actualizador", "Updater"),
            t(
                "Es un actualizador en segundo plano. Se volverá a ejecutar cuando haga falta.",
                "It's a background updater. It will run again when needed.",
            ),
        );
    }
    v(
        Caution,
        false,
        t("Desconocido", "Unknown"),
        t(
            "No lo tenemos catalogado. Ciérralo solo si sabes para qué sirve.",
            "We don't have it cataloged. Close it only if you know what it's for.",
        ),
    )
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
            let v =
                classify(&Facts { has_window, has_service, ..facts("raro.exe", r"C:\Program Files\Raro\raro.exe") });
            assert_eq!(v.safety, Safety::Caution);
        }
    }

    #[test]
    fn every_caution_says_why_in_short() {
        let cases = [
            Facts { has_window: true, ..facts("raro.exe", r"C:\Apps\raro.exe") },
            Facts { has_service: true, ..facts("raro.exe", r"C:\Apps\raro.exe") },
            facts("raro.exe", r"C:\Apps\raro.exe"),
            facts("svchost.exe", r"C:\Temp\svchost.exe"),
        ];
        for f in cases {
            let v = classify(&f);
            assert!(v.safety == Safety::Caution && !v.tag.is_empty() && v.tag.chars().count() <= 20, "{}", v.tag);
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
