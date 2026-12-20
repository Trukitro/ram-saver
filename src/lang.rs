//! Español o inglés. Cada texto lleva los dos idiomas juntos, en el sitio donde se usa.
//!
//! Las tablas (programas conocidos, etiquetas del núcleo…) solo tienen español y se
//! traducen con `lookup`, desde `lang/en.tsv`. La interfaz usa `lang/en/LC_MESSAGES`.

use crate::{settings::LANGUAGE, store};
use std::{collections::HashMap, sync::OnceLock};
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;

/// El idioma de Windows.
const AUTO: u32 = 0;
pub const SPANISH: u32 = 1;
pub const ENGLISH: u32 = 2;
pub const UNDECIDED: u32 = 3;

/// Quien ya usaba la app la tenía en español: no se le cambia el idioma al actualizar.
pub fn settle() {
    if LANGUAGE.get() == UNDECIDED {
        LANGUAGE.set(if store::dir().join("historial.tsv").exists() { SPANISH } else { AUTO });
    }
}

pub fn english() -> bool {
    static SYSTEM: OnceLock<bool> = OnceLock::new();
    if cfg!(test) {
        return false;
    }
    match LANGUAGE.get() {
        SPANISH => false,
        ENGLISH => true,
        _ => *SYSTEM.get_or_init(|| unsafe { GetUserDefaultUILanguage() } & 0x3FF != 0x0A),
    }
}

pub fn t(es: &'static str, en: &'static str) -> &'static str {
    if english() { en } else { es }
}

/// `format!` en los dos idiomas: `tr!("Quedan {}" => "{} left", n)`.
macro_rules! tr {
    ($es:literal => $en:literal $($rest:tt)*) => {
        if $crate::lang::english() { format!($en $($rest)*) } else { format!($es $($rest)*) }
    };
}
pub(crate) use tr;

pub fn lookup(es: &'static str) -> &'static str {
    if english() { table().get(es).copied().unwrap_or(es) } else { es }
}

fn table() -> &'static HashMap<&'static str, &'static str> {
    static TABLE: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    TABLE.get_or_init(|| include_str!("../lang/en.tsv").lines().filter_map(|l| l.split_once('\t')).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{engine::kb, verdict};

    #[test]
    fn every_table_text_has_english() {
        let known = kb::APPS.iter().map(|k| k.what);
        let services = kb::OPTIONAL_SERVICES.iter().map(|s| s.what);
        let bands = verdict::BANDS.iter().map(|b| b.1);
        let missing: Vec<_> = known.chain(services).chain(bands).filter(|s| !table().contains_key(s)).collect();
        assert!(missing.is_empty(), "{missing:?}");
        // Los nombres propios no se traducen; lo que lleva tildes casi seguro que sí.
        let names = kb::APPS.iter().map(|k| k.name).chain(kb::OPTIONAL_SERVICES.iter().map(|s| s.title));
        let missing: Vec<_> = names.filter(|s| !s.is_ascii() && !table().contains_key(s)).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn every_interface_text_has_english() {
        let po = include_str!("../lang/en/LC_MESSAGES/ram-saver.po");
        for file in [include_str!("../ui/app.slint"), include_str!("../ui/widgets.slint")] {
            for text in file.split("@tr(\"").skip(1) {
                let text = text.split('"').next().unwrap();
                assert!(po.contains(&format!("msgid \"{text}\"\n")), "{text}");
            }
        }
    }
}
