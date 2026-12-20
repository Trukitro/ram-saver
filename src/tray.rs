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
    Foundation::{HWND, LPARAM, LRESULT, POINT, WAIT_OBJECT_0, WPARAM},
    System::{
        LibraryLoader::GetModuleHandleW,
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
        d.hIcon = icon(status.high);
        put(if status.tip.is_empty() { "RAM Saver" } else { &status.tip }, &mut d.szTip);
        // Al iniciar sesión la barra puede no estar lista: entonces llega TaskbarCreated.
        if Shell_NotifyIconW(action, &d) != 0 && action == NIM_ADD {
            d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &d);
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
