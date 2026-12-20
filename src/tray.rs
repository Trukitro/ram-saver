//! Icono en la bandeja: uso de RAM a la vista, avisos y menú rápido.
//!
//! Vive en su propio hilo con una ventana oculta, que también recibe la señal de
//! «ya estoy abierto» cuando se lanza el programa por segunda vez.

use crate::engine::win::{Handle, wide};
use std::{
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicIsize, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WAIT_OBJECT_0, WPARAM},
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW,
        Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        Threading::{PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject},
    },
    UI::{Shell::*, WindowsAndMessaging::*},
};

const CLASS: &str = "RamSaverTray";
const WM_ICON: u32 = WM_APP + 1;
const WM_OPEN: u32 = WM_APP + 2;
const WM_QUIT_APP: u32 = WM_APP + 5;
const WM_REFRESH: u32 = WM_APP + 3;
const WM_NOTICE: u32 = WM_APP + 4;
/// Elegir el icono con el teclado; windows-sys no la define.
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Open,
    QuickFix,
    ToggleAlerts,
    ToggleMini,
    Quit,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub tip: String,
    /// La RAM está por encima del límite elegido: cambia el icono.
    pub high: bool,
    /// Lo que se puede liberar sin riesgo; vacío si no hay nada.
    pub quick: String,
    pub alerts: bool,
    pub mini: bool,
    /// Porcentaje que se dibuja en el icono, si el usuario lo quiere.
    pub number: Option<u32>,
}

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static STATUS: Mutex<Option<Status>> = Mutex::new(None);
static NOTICE: Mutex<Option<(String, String)>> = Mutex::new(None);
static HANDLER: OnceLock<fn(Event)> = OnceLock::new();

pub fn start(handler: fn(Event)) {
    let _ = HANDLER.set(handler);
    std::thread::spawn(|| unsafe { run() });
}

/// Quita el icono; si no, Windows lo deja como un fantasma hasta pasar el ratón.
pub fn stop() {
    let hwnd = WINDOW.load(Ordering::Acquire);
    if hwnd != 0 {
        unsafe { SendMessageTimeoutW(hwnd as HWND, WM_CLOSE, 0, 0, SMTO_ABORTIFHUNG, 1000, null_mut()) };
    }
}

/// Quita el icono directamente, sin pasar por su hilo: para cuando la app se está cayendo.
pub fn remove_icon() {
    let hwnd = WINDOW.load(Ordering::Acquire);
    if hwnd != 0 {
        unsafe { Shell_NotifyIconW(NIM_DELETE, &data(hwnd as HWND)) };
    }
}

pub fn is_active() -> bool {
    WINDOW.load(Ordering::Acquire) != 0
}

pub fn update(status: Status) {
    let mut current = STATUS.lock().unwrap();
    if current.as_ref() != Some(&status) {
        *current = Some(status);
        drop(current);
        post(WM_REFRESH);
    }
}

pub fn notify(title: String, body: String) {
    *NOTICE.lock().unwrap() = Some((title, body));
    post(WM_NOTICE);
}

/// Pide a la copia que ya está abierta que muestre su ventana.
pub fn open_running() {
    unsafe {
        let hwnd = FindWindowW(wide(CLASS).as_ptr(), null());
        if !hwnd.is_null() {
            AllowSetForegroundWindow(ASFW_ANY);
            PostMessageW(hwnd, WM_OPEN, 0, 0);
        }
    }
}

/// Pide a la copia abierta que salga y espera a que termine (lo usa el instalador).
pub fn quit_running() {
    unsafe {
        let hwnd = FindWindowW(wide(CLASS).as_ptr(), null());
        if hwnd.is_null() {
            return;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let process = Handle::process(pid, PROCESS_SYNCHRONIZE | PROCESS_TERMINATE);
        PostMessageW(hwnd, WM_QUIT_APP, 0, 0);
        if let Some(p) = process
            && WaitForSingleObject(p.0, 5000) != WAIT_OBJECT_0
        {
            TerminateProcess(p.0, 0);
            WaitForSingleObject(p.0, 2000);
        }
    }
}

fn post(message: u32) {
    let hwnd = WINDOW.load(Ordering::Acquire);
    if hwnd != 0 {
        unsafe { PostMessageW(hwnd as HWND, message, 0, 0) };
    }
}

fn emit(event: Event) {
    if let Some(handler) = HANDLER.get() {
        handler(event);
    }
}

unsafe fn run() {
    unsafe {
        let class = wide(CLASS);
        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(procedure);
        wc.hInstance = GetModuleHandleW(null());
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        // Ventana normal, nunca visible: las de solo mensajes no se enteran de que el Explorador se reinició.
        let hwnd = CreateWindowExW(0, class.as_ptr(), null(), 0, 0, 0, 0, 0, null_mut(), null_mut(), wc.hInstance, null());
        if hwnd.is_null() {
            return;
        }
        let created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        TASKBAR_CREATED.store(created, Ordering::Relaxed);
        // Como administrador, Windows bloquearía los mensajes del Explorador.
        for message in [created, WM_ICON, WM_OPEN, WM_QUIT_APP] {
            ChangeWindowMessageFilterEx(hwnd, message, MSGFLT_ALLOW, null_mut());
        }
        WINDOW.store(hwnd as isize, Ordering::Release);
        show(hwnd, NIM_ADD);
        // Un aviso pudo llegar antes de que hubiera ventana.
        PostMessageW(hwnd, WM_NOTICE, 0, 0);

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_ICON => match (l as u32) & 0xFFFF {
                NIN_SELECT | NIN_KEYSELECT | NIN_BALLOONUSERCLICK => emit(Event::Open),
                WM_CONTEXTMENU => menu(hwnd, w),
                _ => {}
            },
            WM_OPEN => emit(Event::Open),
            WM_QUIT_APP => emit(Event::Quit),
            WM_REFRESH => show(hwnd, NIM_MODIFY),
            WM_NOTICE => notice(hwnd),
            WM_DESTROY => {
                WINDOW.store(0, Ordering::Release);
                Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
                PostQuitMessage(0);
            }
            m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => show(hwnd, NIM_ADD),
            _ => return DefWindowProcW(hwnd, message, w, l),
        }
        0
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut d: NOTIFYICONDATAW = unsafe { zeroed() };
    d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = 1;
    d
}

/// Copia el texto dejando siempre el NUL final.
fn put(text: &str, out: &mut [u16]) {
    let max = out.len() - 1;
    for (slot, c) in out[..max].iter_mut().zip(text.encode_utf16()) {
        *slot = c;
    }
}

unsafe fn show(hwnd: HWND, action: NOTIFY_ICON_MESSAGE) {
    unsafe {
        let status = STATUS.lock().unwrap().clone().unwrap_or_default();
        let mut d = data(hwnd);
        d.uFlags = NIF_ICON | NIF_TIP | NIF_SHOWTIP | NIF_MESSAGE;
        d.uCallbackMessage = WM_ICON;
        let number = status.number.map(|n| number_icon(n, status.high)).filter(|i| !i.is_null());
        d.hIcon = number.unwrap_or_else(|| icon(status.high));
        put(if status.tip.is_empty() { "RAM Saver" } else { &status.tip }, &mut d.szTip);
        // Al iniciar sesión la barra puede no estar lista: entonces llega TaskbarCreated.
        if Shell_NotifyIconW(action, &d) != 0 && action == NIM_ADD {
            d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &d);
        }
        // Windows se queda con una copia.
        if let Some(i) = number {
            DestroyIcon(i);
        }
    }
}

/// Iconos 1 (normal) y 2 (aviso), incrustados por build.rs desde los SVG.
unsafe fn icon(high: bool) -> HICON {
    unsafe {
        let (w, h) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        let id = if high { 2usize } else { 1 } as *const u16;
        LoadImageW(GetModuleHandleW(null()), id, IMAGE_ICON, w, h, LR_SHARED) as HICON
    }
}

/// Icono con el porcentaje, legible en barras claras y oscuras.
unsafe fn number_icon(pct: u32, high: bool) -> HICON {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
    let color = match (high, light_taskbar()) {
        (true, false) => 0xF5B942,
        (true, true) => 0xB45309,
        (false, false) => 0xFFFFFF,
        (false, true) => 0x1A1F27,
    };
    unsafe {
        let Some((bitmap, _)) = draw_number(&pct.min(99).to_string(), size, color) else { return null_mut() };
        let mask = CreateBitmap(size, size, 1, 1, null());
        let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: bitmap };
        let icon = CreateIconIndirect(&info);
        DeleteObject(mask);
        DeleteObject(bitmap);
        icon
    }
}

/// Dibuja el texto y lo convierte en transparencia. Devuelve también los píxeles.
unsafe fn draw_number(text: &str, size: i32, color: u32) -> Option<(HBITMAP, Vec<u32>)> {
    unsafe {
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            ..zeroed()
        };
        let mut bits = null_mut();
        let dc = CreateCompatibleDC(null_mut());
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() || bits.is_null() {
            DeleteDC(dc);
            return None;
        }
        let face = wide("Segoe UI");
        let font = CreateFontW(-size * 13 / 16, 0, 0, 0, 700, 0, 0, 0, 0, 0, 0, ANTIALIASED_QUALITY as u32, 0, face.as_ptr());
        let old = (SelectObject(dc, bitmap), SelectObject(dc, font));
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0xFFFFFF);
        // Las cifras anchas se juntan un poco para que quepan dos.
        SetTextCharacterExtra(dc, -(size / 24));
        let mut area = RECT { left: -size, top: -(size / 8), right: size * 2, bottom: size };
        let label = wide(text);
        DrawTextW(dc, label.as_ptr(), -1, &mut area, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        GdiFlush();
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
        for p in pixels.iter_mut() {
            // Lo blanco que quedó es la opacidad; el color va multiplicado por ella.
            let a = *p & 0xFF;
            let mix = |shift: u32| ((color >> shift & 0xFF) * a / 255) << shift;
            *p = a << 24 | mix(16) | mix(8) | mix(0);
        }
        let copy = pixels.to_vec();
        SelectObject(dc, old.0);
        SelectObject(dc, old.1);
        DeleteObject(font);
        DeleteDC(dc);
        Some((bitmap, copy))
    }
}

fn light_taskbar() -> bool {
    let (mut value, mut size) = (0u32, 4u32);
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide("SystemUsesLightTheme");
    let out = &mut value as *mut u32 as *mut std::ffi::c_void;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, null_mut(), out, &mut size)
    };
    r == 0 && value == 1
}

unsafe fn notice(hwnd: HWND) {
    let Some((title, body)) = NOTICE.lock().unwrap().take() else { return };
    let mut d = data(hwnd);
    d.uFlags = NIF_INFO;
    d.dwInfoFlags = NIIF_USER | NIIF_RESPECT_QUIET_TIME;
    put(&title, &mut d.szInfoTitle);
    put(&body, &mut d.szInfo);
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
}

unsafe fn menu(hwnd: HWND, at: WPARAM) {
    const OPEN: usize = 1;
    const QUICK: usize = 2;
    const ALERTS: usize = 3;
    const QUIT: usize = 4;
    const MINI: usize = 5;
    let status = STATUS.lock().unwrap().clone().unwrap_or_default();
    let quick = match status.quick.as_str() {
        "" => "Nada que liberar".to_owned(),
        q => format!("Liberar {q}…"),
    };
    let chosen = unsafe {
        let menu = CreatePopupMenu();
        let add = |flags, id, text: &str| AppendMenuW(menu, flags, id, wide(text).as_ptr());
        add(MF_STRING, OPEN, "Abrir RAM Saver");
        add(if status.quick.is_empty() { MF_GRAYED } else { MF_STRING }, QUICK, &quick);
        add(MF_SEPARATOR, 0, "");
        add(if status.alerts { MF_CHECKED } else { MF_STRING }, ALERTS, "Avisarme si la RAM se llena");
        add(if status.mini { MF_CHECKED } else { MF_STRING }, MINI, "Mostrar el widget");
        add(MF_SEPARATOR, 0, "");
        add(MF_STRING, QUIT, "Salir");
        SetMenuDefaultItem(menu, OPEN as u32, 0);
        // Sin esto el menú no se cierra al hacer clic fuera.
        SetForegroundWindow(hwnd);
        let p = POINT { x: (at & 0xFFFF) as i16 as i32, y: (at >> 16 & 0xFFFF) as i16 as i32 };
        let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, hwnd, null());
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        chosen as usize
    };
    match chosen {
        OPEN => emit(Event::Open),
        QUICK => emit(Event::QuickFix),
        ALERTS => emit(Event::ToggleAlerts),
        MINI => emit(Event::ToggleMini),
        QUIT => emit(Event::Quit),
        _ => {}
    }
}

// ── Cuándo avisar ───────────────────────────────────────────────────────

/// Evita avisos por picos de un segundo y avisos repetidos.
#[derive(Default)]
pub struct Alarm {
    since: Option<Instant>,
    fired: Option<Instant>,
    /// Ya se avisó y la RAM todavía no ha bajado de verdad.
    waiting: bool,
}

impl Alarm {
    const SUSTAINED: Duration = Duration::from_secs(10);
    const PAUSE: Duration = Duration::from_secs(10 * 60);
    /// Debe bajar esto por debajo del límite para poder volver a avisar.
    const MARGIN: f32 = 4.0;

    pub fn check(&mut self, pct: f32, limit: f32, now: Instant) -> bool {
        if pct < limit - Self::MARGIN {
            self.waiting = false;
        }
        if pct < limit {
            self.since = None;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        let paused = self.fired.is_some_and(|t| now.duration_since(t) < Self::PAUSE);
        if self.waiting || paused || now.duration_since(since) < Self::SUSTAINED {
            return false;
        }
        self.fired = Some(now);
        self.waiting = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_fits_in_the_icon() {
        for size in [16, 20, 24, 32] {
            let (bitmap, px) = unsafe { draw_number("88", size, 0xFFFFFF) }.unwrap();
            unsafe { DeleteObject(bitmap) };
            let alpha = |x: i32, y: i32| px[(y * size + x) as usize] >> 24;
            let inked = px.iter().filter(|p| **p >> 24 > 128).count();
            assert!(inked as i32 > size * size / 8, "{size}: {inked}");
            // Arriba y abajo queda aire: el texto no está cortado.
            assert!((0..size).all(|x| alpha(x, 0) < 40 && alpha(x, size - 1) < 40), "{size}");
            if std::env::var("SHOW").is_ok() {
                for y in 0..size {
                    println!("{}", (0..size).map(|x| [' ', '.', '+', '#'][alpha(x, y) as usize / 64]).collect::<String>());
                }
            }
        }
    }

    #[test]
    fn warns_once_per_episode() {
        let (mut a, t) = (Alarm::default(), Instant::now());
        let mut at = |s: u64, pct: f32| a.check(pct, 85.0, t + Duration::from_secs(s));
        assert!(!at(0, 90.0), "un pico no avisa");
        assert!(!at(4, 70.0));
        assert!(!at(6, 90.0));
        assert!(!at(12, 90.0));
        assert!(at(16, 90.0), "10 s seguidos por encima");
        assert!(!at(30, 95.0), "no repite");
        assert!(!at(700, 84.0), "bajar un poco no rearma");
        assert!(!at(720, 90.0));
        assert!(!at(740, 90.0));
        assert!(!at(760, 60.0));
        assert!(!at(770, 90.0));
        assert!(at(781, 90.0), "nuevo episodio tras bajar de verdad");
        assert!(!at(800, 60.0));
        assert!(!at(810, 90.0));
        assert!(!at(830, 90.0), "pausa mínima entre avisos");
    }

    #[test]
    fn long_texts_keep_their_terminator() {
        let mut out = [0u16; 8];
        put("demasiado largo", &mut out);
        assert_eq!(out[7], 0);
        assert_eq!(out[6], b'a' as u16);
    }
}
