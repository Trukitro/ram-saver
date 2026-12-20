//! Pestañas de los navegadores basados en Chromium.
//!
//! Se leen con UI Automation, la misma vía que usan los lectores de pantalla: no hace
//! falta instalar extensiones ni reiniciar el navegador. Solo se mira la barra de
//! pestañas; nunca se entra en el contenido de las páginas.

use super::{
    actions::{Outcome, done, failed, is_alive, kill},
    analyze::{GB, MB, Target, human},
    process::class_name,
};
use crate::lang::{t, tr};
use std::{
    collections::HashSet,
    thread::sleep,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
        System::Ole::{SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetUBound, SafeArrayUnaccessData},
        UI::Accessibility::*,
    },
    core::Result,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
};

const BROWSERS: &[&str] = &["chrome.exe", "msedge.exe", "brave.exe", "vivaldi.exe", "opera.exe"];

pub fn is_browser(exe: &str) -> bool {
    BROWSERS.iter().any(|b| b.eq_ignore_ascii_case(exe))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    /// Identificador que Windows da al elemento mientras exista.
    pub id: String,
    pub title: String,
    /// La que declara el propio navegador; falta si aún no la ha medido.
    pub memory: Option<u64>,
}

struct Found {
    tab: Tab,
    element: IUIAutomationElement,
}

/// Ventanas del navegador, incluidas las de otros escritorios virtuales.
fn browser_windows(pids: &HashSet<u32>) -> Vec<isize> {
    struct Ctx<'a>(&'a HashSet<u32>, Vec<isize>);
    unsafe extern "system" fn each(hwnd: *mut std::ffi::c_void, lparam: isize) -> i32 {
        unsafe {
            let ctx = &mut *(lparam as *mut Ctx);
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if ctx.0.contains(&pid)
                && IsWindowVisible(hwnd) != 0
                && GetWindowTextLengthW(hwnd) > 0
                && class_name(hwnd) == "Chrome_WidgetWin_1"
            {
                ctx.1.push(hwnd as isize);
            }
        }
        1
    }
    let mut ctx = Ctx(pids, Vec::new());
    unsafe { EnumWindows(Some(each), &mut ctx as *mut Ctx as isize) };
    ctx.1
}

fn runtime_id(e: &IUIAutomationElement) -> Result<String> {
    unsafe {
        let array = e.GetRuntimeId()?;
        let mut data = std::ptr::null_mut();
        let len = SafeArrayGetUBound(array, 1)? + 1;
        SafeArrayAccessData(array, &mut data)?;
        let ids = std::slice::from_raw_parts(data as *const i32, len.max(0) as usize);
        let id = ids.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(".");
        let _ = SafeArrayUnaccessData(array);
        let _ = SafeArrayDestroy(array);
        Ok(id)
    }
}

/// Recorre la ventana sin entrar jamás en la página: una web podría fingir pestañas.
fn find_tabs(uia: &IUIAutomation, window: isize) -> Result<Vec<Found>> {
    unsafe {
        let all = uia.CreateTrueCondition()?;
        let cache = uia.CreateCacheRequest()?;
        for p in [UIA_ControlTypePropertyId, UIA_NamePropertyId, UIA_ClassNamePropertyId] {
            cache.AddProperty(p)?;
        }
        let mut out = Vec::new();
        let mut pending = vec![(uia.ElementFromHandle(HWND(window as *mut _))?, 0)];
        let mut visited = 0;
        while let Some((parent, depth)) = pending.pop() {
            let Ok(children) = parent.FindAllBuildCache(TreeScope_Children, &all, &cache) else { continue };
            for i in 0..children.Length()? {
                let e = children.GetElement(i)?;
                visited += 1;
                let kind = e.CachedControlType()?;
                let class = e.CachedClassName()?.to_string();
                if kind == UIA_DocumentControlTypeId || class == "Chrome_RenderWidgetHostHWND" {
                    continue;
                }
                if kind == UIA_TabItemControlTypeId {
                    let (title, memory) = parse_name(&e.CachedName()?.to_string());
                    if let Ok(id) = runtime_id(&e) {
                        out.push(Found { tab: Tab { id, title, memory }, element: e });
                    }
                } else if depth < 16 && visited < 1500 {
                    pending.push((e, depth + 1));
                }
            }
        }
        Ok(out)
    }
}

/// «Título - Uso de memoria - 844 MB» → título y memoria.
fn parse_name(name: &str) -> (String, Option<u64>) {
    let plain = || (name.trim().to_owned(), None);
    let lower = name.to_lowercase();
    let Some(at) = lower.rfind("memor").or_else(|| lower.rfind("mémoire")) else { return plain() };
    // Al pasar a minúsculas algún carácter puede cambiar de tamaño.
    let (Some(head), Some(tail)) = (name.get(..at), name.get(at..)) else { return plain() };
    let Some(cut) = head.rfind(" - ") else { return plain() };
    let Some(size) = parse_size(tail) else { return plain() };
    (name[..cut].trim().to_owned(), Some(size))
}

fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim().replace('\u{a0}', " ");
    let (number, unit) = match text.strip_suffix("MB") {
        Some(n) => (n, MB),
        None => (text.strip_suffix("GB")?, GB),
    };
    let number = number.trim().rsplit(' ').next()?.replace(',', ".");
    number.parse::<f64>().ok().filter(|n| *n >= 0.0).map(|n| (n * unit as f64) as u64)
}

fn automation() -> Result<IUIAutomation> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
    }
}

fn find_all(uia: &IUIAutomation, targets: &[Target]) -> Vec<Found> {
    let pids = targets.iter().map(|t| t.pid).collect();
    browser_windows(&pids).into_iter().flat_map(|w| find_tabs(uia, w).unwrap_or_default()).collect()
}

/// Debe llamarse fuera del hilo de la interfaz: pregunta a otro proceso y puede tardar.
pub fn list(targets: &[Target]) -> Vec<Tab> {
    let Ok(uia) = automation() else { return Vec::new() };
    let mut tabs: Vec<Tab> = find_all(&uia, targets).into_iter().map(|f| f.tab).collect();
    tabs.sort_by_key(|t| std::cmp::Reverse(t.memory));
    tabs
}

/// Pulsa el botón de cerrar de la pestaña, igual que harías tú.
fn press_close(uia: &IUIAutomation, tab: &IUIAutomationElement) -> Result<bool> {
    unsafe {
        let button = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &UIA_ButtonControlTypeId.0.into())?;
        let press = || -> Result<bool> {
            let buttons = tab.FindAll(TreeScope_Children, &button)?;
            let n = buttons.Length()?;
            if n == 0 {
                return Ok(false);
            }
            // Puede haber también uno de silenciar: se busca el de cerrar; si no se distingue, es el último.
            let mut close = buttons.GetElement(n - 1)?;
            for i in 0..n {
                let b = buttons.GetElement(i)?;
                if b.CurrentClassName()?.to_string().contains("Close") {
                    close = b;
                }
            }
            let pattern: IUIAutomationInvokePattern = close.GetCurrentPatternAs(UIA_InvokePatternId)?;
            pattern.Invoke()?;
            Ok(true)
        };
        if press()? {
            return Ok(true);
        }
        // Las pestañas muy estrechas esconden el botón hasta que se activan.
        let select: IUIAutomationSelectionItemPattern = tab.GetCurrentPatternAs(UIA_SelectionItemPatternId)?;
        select.Select()?;
        sleep(Duration::from_millis(250));
        press()
    }
}

/// Cierra solo las pestañas elegidas y finaliza solo las extensiones elegidas.
pub fn close_selected(all: &[Target], tabs: &[Tab], extensions: &[Target]) -> Outcome {
    let mut pending: Vec<&Tab> = tabs.iter().collect();
    if !tabs.is_empty() {
        let Ok(uia) = automation() else {
            return failed(t("Windows no permitió leer las pestañas.", "Windows didn't allow reading the tabs."));
        };
        // Se vuelve a leer ahora: si una pestaña cambió de página, no es la que elegiste.
        for found in find_all(&uia, all) {
            if tabs.iter().any(|t| t.id == found.tab.id && t.title == found.tab.title) {
                let _ = press_close(&uia, &found.element);
                sleep(Duration::from_millis(60));
            }
        }
        sleep(Duration::from_millis(500));
        let left: HashSet<String> = find_all(&uia, all).into_iter().map(|f| f.tab.id).collect();
        pending.retain(|t| left.contains(&t.id));
    }
    extensions.iter().for_each(|&t| kill(t));

    // La memoria vuelve cuando terminan los procesos que había detrás.
    let start = Instant::now();
    let mut freed = 0;
    while start.elapsed() < Duration::from_secs(3) {
        let now = all.iter().filter(|&&t| !is_alive(t)).map(|t| t.private).sum();
        if now > 0 && now == freed {
            break;
        }
        freed = now;
        sleep(Duration::from_millis(500));
    }
    let gained = if freed > 0 { tr!(" Recuperaste {}." => " You got back {}.", human(freed)) } else { String::new() };
    match pending.len() {
        0 => done(tr!("Listo.{gained}" => "Done.{gained}")),
        n => failed(format!(
            "{n} {}{gained}",
            if n == 1 {
                t(
                    "pestaña sigue abierta: puede haber cambiado de página o estar pidiéndote confirmación.",
                    "tab is still open: it may have changed page or be asking you to confirm.",
                )
            } else {
                t(
                    "pestañas siguen abiertas: pueden haber cambiado de página o estar pidiéndote confirmación.",
                    "tabs are still open: they may have changed page or be asking you to confirm.",
                )
            },
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_memory_from_tab_names() {
        let cases = [
            ("Inicio - YouTube - High memory usage - 844 MB", "Inicio - YouTube", Some(844 * MB)),
            ("Correo - Memory usage - 1.5 GB", "Correo", Some(1536 * MB)),
            ("Correo - Uso de memoria: 271 MB", "Correo", Some(271 * MB)),
            ("Correo - Uso elevado de memoria - 1,5 GB", "Correo", Some(1536 * MB)),
            ("Nueva pestaña", "Nueva pestaña", None),
            // Un título que habla de memoria no es una medida.
            ("Comprar memoria RAM", "Comprar memoria RAM", None),
            ("Kingston - 16 GB", "Kingston - 16 GB", None),
        ];
        for (name, title, memory) in cases {
            assert_eq!(parse_name(name), (title.to_owned(), memory), "{name}");
        }
    }
}
