//! Widget flotante: el uso de RAM siempre a la vista, sin abrir la app.

use crate::{
    engine::win::wide,
    settings::{MINI_X, MINI_Y},
    tray,
    ui::{MiniWindow, Theme, light_theme, on_tray},
};
use slint::{ComponentHandle, PhysicalPosition};
use std::{cell::RefCell, fmt::Write, mem::size_of_val, ptr::null, time::Duration};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::{
        Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute},
        Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint},
    },
    UI::WindowsAndMessaging::{
        FindWindowW, GWL_EXSTYLE, GetWindowLongPtrW, SPI_GETWORKAREA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, SystemParametersInfoW, WS_EX_APPWINDOW,
        WS_EX_TOOLWINDOW,
    },
};

const TITLE: &str = "RAM Saver mini";

pub struct Reading {
    pub pct: f32,
    pub free: String,
    pub high: bool,
    /// Lecturas recientes, de 0 a 1.
    pub recent: Vec<f32>,
    /// Hay algo a pantalla completa: no debe verse.
    pub hidden: bool,
}

thread_local! {
    static WINDOW: RefCell<Option<MiniWindow>> = const { RefCell::new(None) };
}

/// Actualiza el widget, lo crea si hace falta o lo quita (`None`).
pub fn show(reading: Option<Reading>) {
    let Some(r) = reading else {
        if let Some(w) = WINDOW.take() {
            let _ = w.hide();
        }
        return;
    };
    if WINDOW.with_borrow(|w| w.is_none()) {
        WINDOW.set(create().ok());
    }
    WINDOW.with_borrow(|w| {
        let Some(w) = w else { return };
        w.global::<Theme>().set_light(light_theme());
        w.set_pct(r.pct.round() as i32);
        w.set_free(r.free.into());
        w.set_high(r.high);
        w.set_line(line(&r.recent).into());
        match (r.hidden, w.window().is_visible()) {
            (true, true) => _ = w.hide(),
            (false, false) => appear(w),
            _ => {}
        }
    });
}

fn create() -> Result<MiniWindow, slint::PlatformError> {
    let w = MiniWindow::new()?;
    w.on_opened(|| on_tray(tray::Event::Open));
    // Aplazado: no se puede destruir la ventana desde su propio clic.
    w.on_closed(|| _ = slint::invoke_from_event_loop(|| on_tray(tray::Event::ToggleMini)));
    let weak = w.as_weak();
    w.on_moved(move |dx, dy| {
        let Some(w) = weak.upgrade() else { return };
        let (at, scale) = (w.window().position(), w.window().scale_factor());
        let to = PhysicalPosition::new(at.x + (dx * scale).round() as i32, at.y + (dy * scale).round() as i32);
        w.window().set_position(to);
    });
    let weak = w.as_weak();
    w.on_dropped(move || {
        let Some(w) = weak.upgrade() else { return };
        let at = w.window().position();
        MINI_X.set(at.x as u32);
        MINI_Y.set(at.y as u32);
    });
    Ok(w)
}

fn appear(w: &MiniWindow) {
    let _ = w.show();
    let weak = w.as_weak();
    // La ventana de Windows existe un instante después de mostrarla.
    slint::Timer::single_shot(Duration::from_millis(40), move || {
        let Some(w) = weak.upgrade() else { return };
        w.window().set_position(place(w.window().size()));
        unsafe {
            let hwnd = FindWindowW(null(), wide(TITLE).as_ptr());
            if hwnd.is_null() {
                return;
            }
            // Sin botón en la barra de tareas ni en Alt+Tab.
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let style = style & !(WS_EX_APPWINDOW as isize) | WS_EX_TOOLWINDOW as isize;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
            let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED;
            SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, keep);
            let round = DWMWCP_ROUND;
            let attribute = DWMWA_WINDOW_CORNER_PREFERENCE as u32;
            DwmSetWindowAttribute(hwnd, attribute, &round as *const _ as *const _, size_of_val(&round) as u32);
        }
    });
}

/// Donde lo dejó el usuario, si esa pantalla sigue conectada; si no, junto al reloj.
fn place(size: slint::PhysicalSize) -> PhysicalPosition {
    let (x, y) = (MINI_X.get(), MINI_Y.get());
    let center = POINT { x: x as i32 + size.width as i32 / 2, y: y as i32 + size.height as i32 / 2 };
    if (x, y) != (u32::MAX, u32::MAX) && !unsafe { MonitorFromPoint(center, MONITOR_DEFAULTTONULL) }.is_null() {
        return PhysicalPosition::new(x as i32, y as i32);
    }
    let mut area = RECT { left: 0, top: 0, right: 800, bottom: 600 };
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut area as *mut RECT as *mut _, 0) };
    PhysicalPosition::new(area.right - size.width as i32 - 12, area.bottom - size.height as i32 - 12)
}

/// Comandos SVG en un lienzo de 94 x 22. La escala se ajusta a lo reciente, con un mínimo de 10 puntos.
fn line(values: &[f32]) -> String {
    let (low, high) = values.iter().fold((1.0f32, 0.0f32), |(l, h), v| (l.min(*v), h.max(*v)));
    let mid = (low + high) / 2.0;
    let half = ((high - low) / 2.0).max(0.05);
    let mut out = String::new();
    for (i, v) in values.iter().enumerate() {
        let x = 94.0 - (values.len() - 1 - i) as f32 * 94.0 / 59.0;
        let y = 11.0 - (v - mid) / half * 10.0;
        let _ = write!(out, "{}{x:.1} {y:.1} ", if i == 0 { 'M' } else { 'L' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_stays_inside_the_canvas() {
        assert_eq!(line(&[]), "");
        let l = line(&[0.2, 0.9, 0.4]);
        assert!(l.starts_with("M90.8 21.0 L92.4 1.0 "), "{l}");
        // Un uso estable se ve plano, no como una montaña.
        assert!(line(&[0.50, 0.501]).contains("10.9"));
    }
}
