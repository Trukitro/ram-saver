//! Puente entre el motor y la interfaz.
//!
//! Un hilo lee el sistema y envía instantáneas; las acciones corren en su propio
//! hilo. La interfaz nunca espera a Windows.

use crate::engine::{
    actions::{self, Level, Outcome},
    analyze::{Analyzer, App, Fix, MB, Severity, Snapshot, human},
    classify::Safety,
    icons, kb,
    kernel::{self, Section},
    memory::{self, ratio},
    modules, services,
    startup::{self, StartupItem},
    tabs::{self, Tab},
    win,
};
use crate::lang::{lookup, t, tr};
use crate::{
    clock, game,
    history::{self, DAY, History, Recorder, Sample},
    journal::{self, Kind, Origin},
    lang, mini,
    rules::{self, Action},
    settings::{
        ALERT_LIMIT, ALERTS, CHECK_UPDATES, CLOSE_TO_TRAY, GAME_MODE, LANGUAGE, MINI, SAVE_HISTORY, THEME,
        TRAY_HINT_SHOWN, TRAY_NUMBER,
    },
    store,
    tray::{self, Alarm, Status},
    treemap::{self, Rect},
    update::{self, Release},
    verdict,
};
use slint::{
    CloseRequestResponse, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer,
    VecModel,
};
use std::{
    cell::RefCell,
    cmp::Reverse,
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant},
};

slint::include_modules!();

const TICK: Duration = Duration::from_secs(2);
/// 150 muestras × 2 s = 5 minutos.
const HISTORY: usize = 150;
/// Leer las pestañas pregunta al navegador: solo con su ficha abierta y sin prisa.
const TABS_EVERY: Duration = Duration::from_secs(10);
/// El desglose del núcleo recorre la memoria de todos los procesos: solo con su página abierta.
const KERNEL_EVERY: Duration = Duration::from_secs(30);
const RESORT_EVERY: Duration = Duration::from_secs(8);
static MINIMIZED: AtomicBool = AtomicBool::new(false);

type IconData = (String, Option<Vec<u8>>);

struct Update {
    snapshot: Snapshot,
    history: Vec<f32>,
    icons: Vec<IconData>,
    startup: Option<Vec<StartupItem>>,
}

enum Pending {
    Close { key: String, force: bool },
    EndProcess { key: String, pid: u32 },
    QuickFix,
    StopService(String),
    Parts,
    ClearHistory,
    ClearLog,
    GameList(game::List),
}

#[derive(Default)]
struct Models {
    rows: Rc<VecModel<AppRow>>,
    issues: Rc<VecModel<IssueRow>>,
    members: Rc<VecModel<MemberRow>>,
    parts: Rc<VecModel<PartRow>>,
    kernel: Rc<VecModel<KernelRow>>,
    kernel_tabs: Rc<VecModel<KernelTab>>,
    hist_peaks: Rc<VecModel<HistTick>>,
    log: Rc<VecModel<LogRow>>,
    map: Rc<VecModel<MapCell>>,
    bands: Rc<VecModel<HistTick>>,
    slots: Rc<VecModel<SlotRow>>,
    rules: Rc<VecModel<RuleRow>>,
    hist_ticks: Rc<VecModel<HistTick>>,
    hist_episodes: Rc<VecModel<HistRow>>,
    hist_apps: Rc<VecModel<HistRow>>,
    startup: Rc<VecModel<StartupRow>>,
    services: Rc<VecModel<ServiceRow>>,
    picks: Rc<VecModel<PickRow>>,
    history: Rc<VecModel<f32>>,
}

struct State {
    ui: slint::Weak<AppWindow>,
    refresh: Sender<()>,
    snapshot: Snapshot,
    startup: Vec<StartupItem>,
    icons: HashMap<String, Image>,
    models: Models,
    selected: String,
    efficient: HashSet<String>,
    /// Pestañas del navegador cuya ficha está abierta.
    tabs: Vec<Tab>,
    tabs_read: Option<Instant>,
    tabs_loading: bool,
    checked: HashSet<String>,
    kernel: Vec<Section>,
    kernel_read: Option<Instant>,
    /// Programa, periodo y minuto del gráfico del panel.
    chart_drawn: RefCell<(String, i32, u32)>,
    /// Módulos de RAM: no cambian con el PC encendido.
    board: Option<modules::Board>,
    /// Tamaño del mapa en pantalla.
    map_size: (f32, f32),
    /// Minuto del último dibujo del historial.
    hist_drawn: u32,
    kernel_loading: bool,
    order: Vec<String>,
    last_sort: Instant,
    pending: Option<Pending>,
    /// Nombre del juego en marcha.
    playing: String,
    update: Option<Release>,
    toast_timer: Timer,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Acceso al estado desde el hilo de la interfaz.
fn with(f: impl FnOnce(&mut State, &Logic)) {
    STATE.with(|s| {
        if let Ok(mut guard) = s.try_borrow_mut()
            && let Some(state) = guard.as_mut()
            && let Some(ui) = state.ui.upgrade()
        {
            f(state, &ui.global::<Logic>());
        }
    })
}

/// `hidden`: empieza solo con el icono de la bandeja.
pub fn run(hidden: bool) -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    select_language();
    ui.global::<Theme>().set_light(light_theme());
    let (tx, rx) = mpsc::channel();
    let models = Models::default();

    let l = ui.global::<Logic>();
    l.set_admin(win::is_elevated());
    l.set_rows(models.rows.clone().into());
    l.set_issues(models.issues.clone().into());
    l.set_members(models.members.clone().into());
    l.set_parts(models.parts.clone().into());
    l.set_kernel_tabs(models.kernel_tabs.clone().into());
    l.set_rules(models.rules.clone().into());
    l.set_need_bands(models.bands.clone().into());
    l.set_slots(models.slots.clone().into());
    l.set_map(models.map.clone().into());
    l.set_log(models.log.clone().into());
    l.set_hist_peaks(models.hist_peaks.clone().into());
    l.set_hist_ticks(models.hist_ticks.clone().into());
    l.set_hist_episodes(models.hist_episodes.clone().into());
    l.set_hist_apps(models.hist_apps.clone().into());
    l.set_kernel(models.kernel.clone().into());
    l.set_startup(models.startup.clone().into());
    l.set_services(models.services.clone().into());
    l.set_picks(models.picks.clone().into());
    l.set_history(models.history.clone().into());
    l.set_seconds_per_sample(TICK.as_secs() as i32);
    l.set_autostart(startup::autostart());
    show_settings(&l);
    connect(&l);
    ui.window().on_close_requested(close_requested);

    STATE.set(Some(State {
        ui: ui.as_weak(),
        refresh: tx,
        snapshot: Snapshot::default(),
        startup: Vec::new(),
        icons: HashMap::new(),
        models,
        selected: String::new(),
        efficient: HashSet::new(),
        tabs: Vec::new(),
        tabs_read: None,
        tabs_loading: false,
        checked: HashSet::new(),
        kernel: Vec::new(),
        kernel_read: None,
        chart_drawn: RefCell::default(),
        board: None,
        map_size: (0.0, 0.0),
        hist_drawn: 0,
        kernel_loading: false,
        order: Vec::new(),
        last_sort: Instant::now(),
        pending: None,
        playing: String::new(),
        update: None,
        toast_timer: Timer::default(),
    }));

    MINIMIZED.store(hidden, Ordering::Relaxed);
    history::open(SAVE_HISTORY.on());
    journal::open();
    rules::open();
    game::open();
    tray::start(|event| {
        let _ = slint::invoke_from_event_loop(move || on_tray(event));
    });
    std::thread::spawn(move || sampler(rx));
    std::thread::spawn(update_watch);
    if !hidden {
        ui.show()?;
        Timer::single_shot(Duration::from_millis(1), follow_theme);
    }
    let result = slint::run_event_loop_until_quit();
    mini::show(None);
    tray::stop();
    result
}

// ── Bandeja y ajustes ───────────────────────────────────────────────────

fn select_language() {
    // El español es el idioma del código: se elige con el texto vacío.
    let _ = slint::select_bundled_translation(if lang::english() { "en" } else { "" });
}

pub fn light_theme() -> bool {
    match THEME.get() {
        1 => true,
        2 => false,
        _ => win::is_light("AppsUseLightTheme"),
    }
}

/// Aplica el tema elegido; se repite en cada lectura por si cambia el de Windows.
fn follow_theme() {
    with(|s, _| {
        if let Some(ui) = s.ui.upgrade() {
            ui.global::<Theme>().set_light(light_theme());
            win::set_title_bar("RAM Saver", light_theme());
        }
    });
}

fn show_settings(l: &Logic) {
    l.set_alerts(ALERTS.on());
    l.set_alert_limit(ALERT_LIMIT.get() as i32);
    l.set_close_to_tray(CLOSE_TO_TRAY.on());
    l.set_game_mode(GAME_MODE.on());
    l.set_tray_number(TRAY_NUMBER.on());
    l.set_mini(MINI.on());
    l.set_theme(THEME.get() as i32);
    l.set_language(LANGUAGE.get() as i32);
    l.set_save_history(SAVE_HISTORY.on());
    l.set_check_updates(CHECK_UPDATES.on());
    l.set_version(env!("CARGO_PKG_VERSION").into());
}

/// Busca versiones nuevas al poco de abrir y después una vez al día.
fn update_watch() {
    std::thread::sleep(Duration::from_secs(20));
    loop {
        if CHECK_UPDATES.on() {
            // Sin conexión no se molesta: se volverá a intentar mañana.
            let found = update::check().ok().flatten();
            let _ = slint::invoke_from_event_loop(move || with(|s, l| s.offer_update(l, found)));
        }
        std::thread::sleep(Duration::from_secs(24 * 3600));
    }
}

fn close_requested() -> CloseRequestResponse {
    if !CLOSE_TO_TRAY.on() || !tray::is_active() {
        let _ = slint::quit_event_loop();
        return CloseRequestResponse::HideWindow;
    }
    MINIMIZED.store(true, Ordering::Relaxed);
    if !TRAY_HINT_SHOWN.on() {
        TRAY_HINT_SHOWN.set(1);
        tray::notify(
            t("RAM Saver sigue aquí", "RAM Saver is still here").into(),
            t(
                "Te avisará si la RAM se llena. Para salir del todo: clic derecho en el icono y Salir.",
                "It will notify you if RAM fills up. To quit completely: right-click the icon and choose Quit.",
            )
            .into(),
        );
    }
    CloseRequestResponse::HideWindow
}

pub fn on_tray(event: tray::Event) {
    match event {
        tray::Event::Open => show_window(None),
        tray::Event::QuickFix => {
            show_window(Some(0));
            // Fuera de `with`: el propio botón vuelve a pedir el estado.
            let ui = STATE.with_borrow(|s| s.as_ref().and_then(|s| s.ui.upgrade()));
            if let Some(ui) = ui {
                ui.global::<Logic>().invoke_open_quick_fix();
            }
        }
        tray::Event::ToggleAlerts => with(|s, l| {
            ALERTS.set(!ALERTS.on() as u32);
            show_settings(l);
            let _ = s.refresh.send(());
        }),
        tray::Event::ToggleMini => with(|s, l| {
            MINI.set(!MINI.on() as u32);
            show_settings(l);
            let _ = s.refresh.send(());
        }),
        tray::Event::Quit => {
            let _ = slint::quit_event_loop();
        }
    }
}

fn show_window(page: Option<i32>) {
    with(|s, l| {
        let Some(ui) = s.ui.upgrade() else { return };
        if let Some(page) = page {
            l.set_page(page);
        }
        MINIMIZED.store(false, Ordering::Relaxed);
        let _ = ui.show();
        ui.window().set_minimized(false);
        let _ = s.refresh.send(());
    });
    // La ventana se crea de nuevo al mostrarla: se trae al frente cuando ya existe.
    Timer::single_shot(Duration::from_millis(60), || {
        follow_theme();
        win::bring_to_front("RAM Saver");
    });
}

/// Texto del aviso: cuánto queda, quién gasta más y qué se puede hacer.
fn alert_text(s: &Snapshot) -> (String, String) {
    let mut body = tr!("Quedan {} libres." => "{} free.", human(s.memory.available));
    if let Some(top) = s.apps.iter().find(|a| !a.windows) {
        body += &tr!(" Lo que más gasta: {} ({})." => " Top user: {} ({}).", top.name, human(top.private));
    }
    let quick: u64 = s.quick_wins().map(|a| a.private).sum();
    if quick > 0 {
        body += &tr!(" Puedes liberar {} sin riesgo." => " You can safely free up {}.", human(quick));
    }
    (tr!("RAM al {:.0} %" => "RAM at {:.0} %", s.memory.used_pct()), body)
}

fn tray_status(m: &memory::MemoryStatus, quick: u64) -> Status {
    Status {
        tip: tr!("RAM Saver\n{:.0} % en uso · quedan {}" => "RAM Saver\n{:.0} % in use · {} left", m.used_pct(), human(m.available)),
        high: ALERTS.on() && m.used_pct() >= ALERT_LIMIT.get() as f32,
        quick: if quick > 0 { human(quick) } else { String::new() },
        alerts: ALERTS.on(),
        mini: MINI.on(),
        number: TRAY_NUMBER.on().then(|| m.used_pct().round() as u32),
    }
}

// ── Hilo de muestreo ────────────────────────────────────────────────────

fn sampler(rx: mpsc::Receiver<()>) {
    icons::init_thread();
    let mut analyzer = Analyzer::new();
    let mut history: VecDeque<f32> = VecDeque::with_capacity(HISTORY);
    let mut sent_icons: HashSet<String> = HashSet::new();
    let mut tick = 0u32;
    let mut forced = true;
    let mut alarm = Alarm::default();
    let mut quick = 0;
    let mut recorder = Recorder::default();
    let mut watch = rules::Watch::default();
    let mut games = game::Watch::default();
    let mut apps: Vec<App> = Vec::new();

    loop {
        #[cfg(debug_assertions)]
        if std::env::var("RAMSAVER_CRASH_AT").is_ok_and(|s| Some(tick) == s.parse().ok()) {
            panic!("fallo de prueba");
        }
        let now = memory::read();
        let warn = ALERTS.on() && alarm.check(now.used_pct(), ALERT_LIMIT.get() as f32, Instant::now());
        // Minimizada apenas trabaja: solo apunta el uso total y analiza cada 10 s.
        let full = forced || warn || !MINIMIZED.load(Ordering::Relaxed) || tick.is_multiple_of(5);
        if !forced || history.is_empty() {
            if history.len() == HISTORY {
                history.pop_front();
            }
            history.push_back(now.used_pct() / 100.0);
        }
        if full {
            let snapshot = analyzer.snapshot();
            apps.clone_from(&snapshot.apps);
            // Para probar con la sesión bloqueada, donde nada puede estar en primer plano.
            #[cfg(debug_assertions)]
            if let Ok(exe) = std::env::var("RAMSAVER_FOREGROUND") {
                apps.iter_mut().for_each(|a| a.foreground = a.exe.eq_ignore_ascii_case(&exe));
            }
            for (rule, app) in watch.check(&rules::all(), &apps, Instant::now()) {
                std::thread::spawn(move || apply_rule(rule, app));
            }
            quick = snapshot.quick_wins().map(|a| a.private).sum();
            if warn {
                let (title, body) = alert_text(&snapshot);
                tray::notify(title, body);
            }
            let startup = (forced || tick.is_multiple_of(5)).then(startup::list);
            let logged = journal::entries().into_iter().map(|e| e.path);
            if GAME_MODE.on() {
                match games.check(&apps, Instant::now()) {
                    Some(game::Change::Started(key)) => game_started(key, apps.clone()),
                    Some(game::Change::Ended) => game_ended(apps.clone(), true),
                    None => {}
                }
            }
            let logged: Vec<String> = logged.chain(rules::all().into_iter().map(|r| r.path)).collect();
            let paths = snapshot.apps.iter().map(|a| &a.path);
            let paths = paths.chain(startup.iter().flatten().map(|s| &s.exe)).chain(&logged);
            let mut icons = Vec::new();
            for path in paths {
                if !path.is_empty() && sent_icons.insert(path.clone()) {
                    icons.push((path.clone(), icons::load(path)));
                }
            }
            let update = Update { snapshot, history: history.iter().copied().collect(), icons, startup };
            if slint::invoke_from_event_loop(move || apply(update)).is_err() {
                return;
            }
        }
        let reading = MINI.on().then(|| mini::Reading {
            pct: now.used_pct(),
            free: tr!("{} libres" => "{} free", human(now.available)),
            high: ALERTS.on() && now.used_pct() >= ALERT_LIMIT.get() as f32,
            recent: history.iter().rev().take(60).rev().copied().collect(),
            hidden: win::is_fullscreen(),
        });
        let _ = slint::invoke_from_event_loop(move || {
            follow_theme();
            mini::show(reading);
        });
        recorder.add(clock::now(), now.used_pct(), &apps);
        tray::update(tray_status(&now, quick));
        tick = tick.wrapping_add(1);
        forced = match rx.recv_timeout(TICK) {
            Ok(()) => true,
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => return,
        };
    }
}

fn game_started(key: String, apps: Vec<App>) {
    let name = apps.iter().find(|a| a.key == key).map(|a| a.name.clone()).unwrap_or_default();
    let _ = slint::invoke_from_event_loop(move || {
        with(|s, l| {
            s.playing = name;
            s.render_game(l);
            let slowed = s.efficient.clone();
            std::thread::spawn(move || {
                let slow = game::enter(&key, &apps, &slowed);
                let _ = slint::invoke_from_event_loop(move || {
                    with(|s, l| {
                        s.efficient.extend(slow);
                        s.render_game(l);
                    });
                });
            });
        });
    });
}

/// `over`: el juego terminó; si no, solo se restaura lo que se había tocado.
fn game_ended(apps: Vec<App>, over: bool) {
    std::thread::spawn(move || {
        let (outcome, freed) = game::leave(&apps);
        let _ = slint::invoke_from_event_loop(move || {
            with(|s, l| {
                s.efficient.retain(|k| !freed.contains(k));
                if over {
                    s.playing.clear();
                }
                s.render_game(l);
                if let Some(o) = outcome {
                    if over {
                        tray::notify(t("Fin de la partida", "Game over").into(), o.message.clone());
                    }
                    s.toast(l, &o);
                }
            });
        });
    });
}

fn apply_rule(rule: rules::Rule, app: App) {
    match rule.action {
        Action::None => {}
        Action::Warn => {
            let idle = app
                .idle_secs
                .filter(|s| *s >= 60)
                .map(|s| tr!(" Sin usar desde hace {} min." => " Unused for {} min.", s / 60));
            let body = tr!("Regla: {}.{}" => "Rule: {}.{}", rule.describe().to_lowercase(), idle.unwrap_or_default());
            tray::notify(tr!("{} usa {}" => "{} uses {}", app.name, human(app.private)), body);
        }
        Action::Efficient => {
            let outcome = journal::note(&app.name, Some(&app), Origin::Rule, actions::set_efficiency(&app, true));
            if outcome.ok {
                let _ = slint::invoke_from_event_loop(move || with(|s, _| _ = s.efficient.insert(app.key)));
            }
        }
        Action::Close => {
            let outcome = actions::close(&app, false, Origin::Rule);
            let title = if outcome.ok {
                t("Regla aplicada", "Rule applied")
            } else {
                t("No se pudo aplicar una regla", "A rule couldn't be applied")
            };
            let hint = if outcome.ok {
                t(" Puedes reabrirlo en Historial > Acciones.", " You can reopen it in History > Actions.")
            } else {
                ""
            };
            tray::notify(title.into(), outcome.message + hint);
        }
    }
}

fn apply(u: Update) {
    with(|s, l| {
        if let Some(ui) = s.ui.upgrade() {
            let w = ui.window();
            MINIMIZED.store(w.is_minimized() || !w.is_visible(), Ordering::Relaxed);
        }
        for (path, data) in u.icons {
            if let Some(px) = data {
                let n = icons::SIZE as u32;
                let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&px, n, n);
                s.icons.insert(path, Image::from_rgba8(buf));
            }
        }
        s.snapshot = u.snapshot;
        if let Some(st) = u.startup {
            s.startup = st;
        }
        s.models.history.set_vec(u.history);
        l.set_ready(true);
        s.render_overview(l);
        s.render_issues();
        s.render_apps(l, false);
        s.render_detail(l);
        s.render_startup(l);
        s.render_services();
        s.refresh_kernel(l);
        s.render_map(l);
        if l.get_page() == 8 {
            s.render_game(l);
            s.render_rules();
        }
        if s.hist_drawn != clock::now() || l.get_hist_tab() == 1 {
            s.render_history(l);
        }
    });
}

/// Actualiza un modelo tocando solo las filas que cambian: sin parpadeos y sin perder el scroll.
fn sync<T: Clone + PartialEq + 'static>(model: &VecModel<T>, new: Vec<T>) {
    let old = model.row_count();
    let len = new.len();
    for (i, row) in new.into_iter().enumerate() {
        if i >= old {
            model.push(row);
        } else if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
    for i in (len..old).rev() {
        model.remove(i);
    }
}

// ── Del motor a la pantalla ─────────────────────────────────────────────

impl State {
    fn icon(&self, path: &str) -> Image {
        self.icons.get(path).cloned().unwrap_or_default()
    }

    fn render_overview(&self, l: &Logic) {
        let s = &self.snapshot;
        let m = &s.memory;
        let pct = m.used_pct();
        let available = human(m.available);
        let using = tr!("{} de {} en uso." => "{} of {} in use.", human(m.used()), human(m.total));
        let (headline, advice) = match pct {
            p if p < 60.0 => (
                t("Tu PC va holgado", "Your PC has room to spare"),
                tr!("Quedan {available} disponibles. No necesitas cerrar nada." => "{available} available. You don't need to close anything."),
            ),
            p if p < 78.0 => (
                t("Uso normal", "Normal usage"),
                tr!("Quedan {available} disponibles para lo que abras." => "{available} available for whatever you open."),
            ),
            p if p < 88.0 => (
                t("Empieza a ir justo", "Getting tight"),
                tr!("Quedan {available}. Cerrar algo te dará margen." => "{available} left. Closing something will give you headroom."),
            ),
            _ => (
                t("La RAM está casi llena", "RAM is almost full"),
                tr!("Solo quedan {available}. Cierra algo para que el PC no vaya lento." => "Only {available} left. Close something so the PC doesn't slow down."),
            ),
        };
        l.set_optimize_now(ModelRc::new(VecModel::from(optimize_preview(s))));
        let quick: Vec<&App> = s.quick_wins().collect();
        let r = |b| ratio(b, m.total);
        let free = m.available.saturating_sub(m.cached);
        l.set_overview(Overview {
            used_pct: pct.round() as i32,
            headline: headline.into(),
            advice: format!("{using} {advice}").into(),
            programs: human(s.programs_bytes).into(),
            programs_ratio: r(s.programs_bytes),
            windows: human(s.windows_bytes).into(),
            windows_ratio: r(s.windows_bytes),
            shared: human(s.shared_bytes).into(),
            shared_ratio: r(s.shared_bytes),
            cache: human(m.cached).into(),
            cache_ratio: r(m.cached),
            free: human(free).into(),
            free_ratio: r(free),
            quick_bytes: human(quick.iter().map(|a| a.private).sum()).into(),
            quick_count: quick.len() as i32,
            commit: tr!(
                "Reservado por los programas: {} de {} (RAM + archivo de paginación)." => "Reserved by programs: {} of {} (RAM + page file).",
                human(m.commit),
                human(m.commit_limit)
            )
            .into(),
            kernel: t("Drivers, gráficos y archivos. Ver desglose", "Drivers, graphics and files. See breakdown").into(),
        });
        let me = std::process::id();
        let own = s.apps.iter().flat_map(|a| &a.members).find(|m| m.target.pid == me);
        l.set_self_mem(own.map_or("—".into(), |m| human(m.target.private)).into());
    }

    fn render_issues(&self) {
        let rows = self.snapshot.issues.iter().map(|i| IssueRow {
            severity: match i.severity {
                Severity::Critical => 0,
                Severity::Warning => 1,
                Severity::Tip => 2,
            },
            title: i.title.as_str().into(),
            detail: i.detail.as_str().into(),
            fix: i.fix as i32,
            action: match i.fix {
                Fix::CloseSafe => t("Cerrar", "Close"),
                Fix::Review => t("Revisar", "Review"),
                Fix::ForceClose => t("Forzar cierre", "Force close"),
                Fix::OpenLocation => t("Ver archivo", "Show file"),
                Fix::GoOptimize => t("Optimizar", "Optimize"),
                Fix::None => "",
            }
            .into(),
            key: i.app_key.as_str().into(),
            icon: self.snapshot.app(&i.app_key).map(|a| self.icon(&a.path)).unwrap_or_default(),
        });
        sync(&self.models.issues, rows.collect());
    }

    fn render_apps(&mut self, l: &Logic, resort: bool) {
        let page = l.get_page();
        if page != 1 && page != 2 {
            return;
        }
        let query = l.get_search().to_lowercase();
        let apps: Vec<&App> = self
            .snapshot
            .apps
            .iter()
            .filter(|a| a.windows == (page == 2))
            .filter(|a| a.name.to_lowercase().contains(&query) || a.exe.to_lowercase().contains(&query))
            .collect();
        let count = |s| apps.iter().filter(|a| a.safety == s).count() as i32;
        l.set_count_all(apps.len() as i32);
        l.set_count_safe(count(Safety::Safe));
        l.set_count_review(count(Safety::Caution));
        l.set_count_protected(count(Safety::Protected));

        // La lista no se reordena mientras el ratón está encima: evita cerrar lo que no era.
        let hovering = !l.get_hover_key().is_empty();
        if resort || (!hovering && self.last_sort.elapsed() > RESORT_EVERY) {
            self.last_sort = Instant::now();
            self.order = apps.iter().map(|a| a.key.clone()).collect();
        }
        let rank: HashMap<&str, usize> = self.order.iter().enumerate().map(|(i, k)| (k.as_str(), i)).collect();
        let max = apps.iter().map(|a| a.private).max().unwrap_or(1);

        let sections = [
            (Safety::Safe, 1, t("Puedes cerrarlos sin problema", "You can close these safely")),
            (Safety::Caution, 2, t("Revísalos antes de cerrarlos", "Check these before closing")),
            (Safety::Protected, 3, t("No los cierres", "Don't close these")),
        ];
        let filter = l.get_filter();
        let mut rows = Vec::new();
        for (safety, id, title) in sections {
            let mut group: Vec<&App> = apps.iter().copied().filter(|a| a.safety == safety).collect();
            if group.is_empty() || (filter != 0 && filter != id) {
                continue;
            }
            group.sort_by_key(|a| (rank.get(a.key.as_str()).copied().unwrap_or(usize::MAX), Reverse(a.private)));
            rows.push(AppRow {
                header: title.into(),
                sub: human(group.iter().map(|a| a.private).sum()).into(),
                ..Default::default()
            });
            rows.extend(group.iter().map(|a| AppRow {
                header: SharedString::new(),
                key: a.key.as_str().into(),
                name: a.name.as_str().into(),
                sub: a.what.as_str().into(),
                mem: human(a.private).into(),
                ratio: ratio(a.private, max),
                trend: trend(a.trend).into(),
                trend_tip: trend_tip(a.trend).into(),
                growing: a.leak.is_some(),
                safety: safety_code(a.safety),
                tag: a.tag.into(),
                why: a.reason.into(),
                icon: self.icon(&a.path),
            }));
        }
        sync(&self.models.rows, rows);
    }

    fn render_detail(&mut self, l: &Logic) {
        let Some(a) = self.snapshot.app(&self.selected) else {
            self.selected.clear();
            l.set_detail(Detail::default());
            l.set_has_parts(false);
            return;
        };
        l.set_detail(Detail {
            key: a.key.as_str().into(),
            name: a.name.as_str().into(),
            company: if a.company.is_empty() { a.exe.as_str() } else { a.company.as_str() }.into(),
            // El motivo ya cuenta lo del audio: no se repite debajo.
            what: a.audio.and_then(|au| a.what.strip_prefix(au.status())).unwrap_or(&a.what).trim().into(),
            reason: a.reason.into(),
            safety: safety_code(a.safety),
            mem: human(a.private).into(),
            cpu: format!("{:.1} %", a.cpu).into(),
            activity: match a.idle_secs {
                _ if a.foreground => t("Ahora", "Now").into(),
                Some(s) if s < 60 => t("Hace poco", "Recently").into(),
                Some(s) => tr!("Hace {} min" => "{} min ago", s / 60).into(),
                None if a.hwnds.is_empty() => t("Sin ventana", "No window").into(),
                None => "—".into(),
            },
            path: if a.path.starts_with('\\') { "" } else { a.path.as_str() }.into(),
            efficient: self.efficient.contains(&a.key),
            rule: rules::get(&a.key).map(|r| r.describe()).unwrap_or_default().into(),
            icon: self.icon(&a.path),
        });
        let members = a.members.iter().map(|m| MemberRow {
            pid: m.target.pid as i32,
            label: m.label.as_str().into(),
            what: m.what.as_str().into(),
            mem: human(m.target.private).into(),
        });
        sync(&self.models.members, members.collect());
        self.render_app_chart(l);

        let browser = tabs::is_browser(&a.exe);
        l.set_has_parts(browser);
        if browser {
            self.refresh_tabs(false);
            self.render_parts(l);
        }
    }

    fn render_app_chart(&self, l: &Logic) {
        let Some(a) = self.snapshot.app(&self.selected) else { return };
        // Solo hay un punto nuevo por minuto: no se redibuja en cada lectura.
        let drawn = (a.key.clone(), l.get_app_range(), clock::now());
        if self.chart_drawn.replace(drawn.clone()) == drawn {
            return;
        }
        let length = [60, DAY, 7 * DAY][l.get_app_range().clamp(0, 2) as usize];
        let start = clock::now() - length;
        let empty = ModelRc::new(VecModel::<HistPoint>::default());
        let drawn = history::with(|h| {
            let id = h.app_id(&a.key)?;
            let used = |s: &Sample| s.apps.iter().find(|u| u.0 == id).map(|u| u.1);
            let of = |from: u32| h.since(from).iter().filter(|s| used(s).is_some()).cloned().collect::<Vec<_>>();
            let samples = of(start);
            let max = samples.iter().filter_map(&used).max()?;
            let mb = |s: &Sample| used(s).unwrap_or_default();
            let points =
                hist_points(&samples, start, length, |s| mb(s) as f32 / max as f32, |s| human(mb(s) as u64 * MB));
            let day: Vec<(u32, u32)> = of(clock::now() - DAY).iter().map(|s| (s.minute, mb(s))).collect();
            let leak = history::slow_leak(&day);
            Some((points, tr!("Máximo {}" => "Peak {}", human(max as u64 * MB)), leak))
        });
        let (points, max, leak) = match drawn.flatten() {
            Some((points, max, leak)) => (ModelRc::new(VecModel::from(points)), max, leak),
            None => (empty, String::new(), None),
        };
        let leak = leak.map(|(mb, minutes)| {
            let (size, time) = (human(mb as u64 * MB), clock::span(minutes));
            tr!("Posible fuga: creció {size} en {time} sin soltarlos. Reiniciar el programa los recupera." => "Possible leak: it grew {size} in {time} without releasing it. Restarting the program gets it back.")
        });
        l.set_app_points(points);
        l.set_app_max(max.into());
        l.set_app_leak(leak.unwrap_or_default().into());
    }

    fn refresh_kernel(&mut self, l: &Logic) {
        let fresh = self.kernel_read.is_some_and(|t| t.elapsed() < KERNEL_EVERY);
        let hidden = l.get_page() != 5 || MINIMIZED.load(Ordering::Relaxed);
        if hidden || fresh || self.kernel_loading || self.snapshot.apps.is_empty() {
            return;
        }
        self.kernel_loading = true;
        let (apps, total) = (self.snapshot.apps.clone(), self.snapshot.shared_bytes);
        std::thread::spawn(move || {
            let sections = kernel::read(&apps, total);
            let _ = slint::invoke_from_event_loop(move || {
                with(|s, l| {
                    s.kernel_loading = false;
                    s.kernel_read = Some(Instant::now());
                    l.set_kernel_total(human(total).into());
                    s.kernel = sections;
                    s.render_kernel(l);
                });
            });
        });
    }

    fn render_history(&mut self, l: &Logic) {
        if l.get_page() != 7 {
            return;
        }
        if l.get_hist_tab() == 1 {
            return self.render_log(l);
        }
        if l.get_hist_tab() == 2 {
            return self.render_need(l);
        }
        let now = clock::now();
        self.hist_drawn = now;
        let days = [1, 7, 30][l.get_hist_range().clamp(0, 2) as usize];
        let start = now - days * DAY;
        let limit = ALERT_LIMIT.get() as f32;
        l.set_hist_limit(limit / 100.0);
        sync(&self.models.hist_ticks, time_ticks(start, days));
        history::with(|h| self.render_samples(l, h, h.since(start), start, days * DAY, limit));
    }

    fn render_map(&self, l: &Logic) {
        let (w, h) = self.map_size;
        if l.get_page() != 9 || w < 1.0 || h < 1.0 || self.snapshot.apps.is_empty() {
            return;
        }
        let (s, m) = (&self.snapshot, &self.snapshot.memory);
        let mut groups: Vec<(i32, u64)> = vec![(0, s.programs_bytes), (1, s.windows_bytes), (2, s.shared_bytes)];
        if !l.get_map_used() {
            groups.extend([(3, m.cached), (4, m.available.saturating_sub(m.cached))]);
        }
        groups.sort_by_key(|g| Reverse(g.1));
        let total: u64 = groups.iter().map(|g| g.1).sum();
        // Por debajo de esto un bloque sería una raya: se agrupan.
        let least = (total as f64 * 420.0 / (w * h) as f64) as u64;
        let values: Vec<f32> = groups.iter().map(|g| g.1 as f32).collect();
        let mut cells = Vec::new();
        for (&(group, bytes), area) in groups.iter().zip(treemap::layout(&values, Rect { x: 0.0, y: 0.0, w, h })) {
            let cell = |r: Rect, key: &str, name: String, bytes: u64, what: &str, icon: Image| MapCell {
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
                group,
                key: key.into(),
                name: name.into(),
                size: human(bytes).into(),
                what: what.into(),
                icon,
            };
            if group >= 2 {
                let (name, what) = match group {
                    2 => (
                        t("Núcleo y compartida", "Kernel and shared"),
                        t(
                            "Drivers, gráficos y archivos. Clic para ver el desglose.",
                            "Drivers, graphics and files. Click for the breakdown.",
                        ),
                    ),
                    3 => (
                        t("Caché", "Cache"),
                        t(
                            "Archivos recientes. Windows la cede al instante si hace falta.",
                            "Recent files. Windows releases it instantly when needed.",
                        ),
                    ),
                    _ => (t("Libre", "Free"), t("Sin usar ahora mismo.", "Not in use right now.")),
                };
                cells.push(cell(area, "", name.into(), bytes, what, Image::default()));
                continue;
            }
            let (big, small): (Vec<&App>, Vec<&App>) =
                s.apps.iter().filter(|a| a.windows == (group == 1)).partition(|a| a.private >= least);
            let rest: u64 = small.iter().map(|a| a.private).sum();
            let mut values: Vec<f32> = big.iter().map(|a| a.private as f32).collect();
            if rest > 0 {
                values.push(rest as f32);
            }
            let rects = treemap::layout(&values, area);
            for (a, r) in big.iter().zip(&rects) {
                cells.push(cell(*r, &a.key, a.name.clone(), a.private, &a.what, self.icon(&a.path)));
            }
            if let (true, Some(r)) = (rest > 0, rects.last()) {
                let name = tr!("Otros {}" => "{} others", small.len());
                cells.push(cell(
                    *r,
                    "",
                    name,
                    rest,
                    t("Programas pequeños, juntos en un bloque.", "Small programs, grouped in one block."),
                    Image::default(),
                ));
            }
        }
        sync(&self.models.map, cells);
    }

    fn render_need(&mut self, l: &Logic) {
        self.hist_drawn = clock::now();
        let board = self.board.get_or_insert_with(modules::read);
        let total = self.snapshot.memory.total / MB;
        let start = clock::now().saturating_sub(30 * DAY);
        let Some(v) = history::with(|h| verdict::judge(h.since(start), total, board)) else { return };
        l.set_need(v.need as i32);
        l.set_need_title(v.title.into());
        l.set_need_why(v.why.into());
        l.set_need_how(v.how.into());
        let bands = verdict::BANDS.iter().zip(v.bands);
        sync(&self.models.bands, bands.map(|(b, x)| HistTick { x, y: 0.0, label: lookup(b.1).into() }).collect());
        l.set_slots_note(
            if board.max_mb > 0 {
                tr!("Admite hasta {} GB" => "Supports up to {} GB", board.max_mb / 1024)
            } else {
                String::new()
            }
            .into(),
        );
        let slots = board.slots.iter().map(|s| SlotRow {
            label: s.label.as_str().into(),
            size: if s.mb > 0 { format!("{} GB", s.mb as f32 / 1024.0) } else { String::new() }.into(),
            what: match (s.kind, s.speed) {
                ("", _) => t("Memoria", "Memory").into(),
                (kind, 0) => kind.into(),
                (kind, speed) => tr!("{kind} a {speed} MT/s" => "{kind} at {speed} MT/s").into(),
            },
            part: [s.maker.as_str(), s.part.as_str()].join(" ").trim().into(),
            free: s.mb == 0,
        });
        sync(&self.models.slots, slots.collect());
    }

    fn render_log(&self, l: &Logic) {
        let all = journal::entries();
        let month = clock::now().saturating_sub(30 * DAY);
        let freed: u64 = all.iter().filter(|e| e.minute >= month).map(|e| e.mb as u64 * MB).sum();
        l.set_log_freed(
            tr!("{} recuperados en los últimos 30 días." => "{} recovered in the last 30 days.", human(freed)).into(),
        );
        let rows = all.iter().take(100).map(|e| LogRow {
            name: e.name.as_str().into(),
            sub: match (e.kind, e.ok) {
                (Kind::Close, true) => tr!("{} · Cerrado" => "{} · Closed", clock::moment(e.minute)),
                _ => format!("{} · {}", clock::moment(e.minute), e.message),
            }
            .into(),
            value: if e.mb > 0 { human(e.mb as u64 * MB).into() } else { SharedString::new() },
            origin: match e.origin {
                Origin::User => "",
                Origin::Rule => t("Regla", "Rule"),
                Origin::Game => t("Modo juego", "Game mode"),
            }
            .into(),
            ok: e.ok,
            // Si ya está abierto otra vez, no hay nada que reabrir.
            launch: if self.snapshot.app(&e.key).is_none() { e.launch.as_str().into() } else { SharedString::new() },
            icon: self.icon(&e.path),
        });
        sync(&self.models.log, rows.collect());
    }

    fn render_samples(&self, l: &Logic, h: &History, samples: &[Sample], start: u32, length: u32, limit: f32) {
        let minutes: u32 = samples.iter().map(|s| s.span).sum();
        let pct = |v: f32| SharedString::from(if minutes == 0 { "—".into() } else { format!("{v:.0} %") });
        let average = samples.iter().map(|s| s.avg * s.span as f32).sum::<f32>() / minutes.max(1) as f32;
        let peak = samples.iter().max_by(|a, b| a.peak.total_cmp(&b.peak));
        let critical: u32 = samples.iter().filter(|s| s.avg >= limit).map(|s| s.span).sum();
        l.set_hist_avg(pct(average));
        l.set_hist_peak(pct(peak.map_or(0.0, |s| s.peak)));
        l.set_hist_peak_when(peak.map_or(String::new(), |s| clock::moment(s.minute)).into());
        l.set_hist_critical(clock::span(critical).into());

        let size = |mb: u32| human(mb as u64 * MB);
        let who = |s: &Sample| {
            let top = s.apps.iter().take(2).map(|&(i, mb)| format!("{} {}", h.app_name(i), size(mb)));
            top.collect::<Vec<_>>().join(" · ")
        };
        // Modelo nuevo cada vez: la línea se dibuja a partir de él y solo así se entera del cambio.
        let points = hist_points(samples, start, length, |s| s.avg / 100.0, who);
        l.set_hist_points(ModelRc::new(VecModel::from(points)));

        let row = |i: u16, name: String, sub: String, value: String, ratio: f32| {
            let app = self.snapshot.app(h.app_key(i));
            HistRow {
                key: app.map_or("", |a| a.key.as_str()).into(),
                name: name.into(),
                sub: sub.into(),
                value: value.into(),
                ratio,
                icon: app.map(|a| self.icon(&a.path)).unwrap_or_default(),
            }
        };
        let episodes = history::episodes(samples, limit);
        let peaks = episodes.iter().map(|e| HistTick {
            x: (e.peak_at - start) as f32 / length as f32,
            y: e.peak / 100.0,
            label: SharedString::new(),
        });
        sync(&self.models.hist_peaks, peaks.collect());
        let rows = episodes.iter().rev().take(8).map(|e| {
            let when = tr!("{}, durante {}" => "{}, for {}", clock::moment(e.start), clock::span(e.minutes));
            let (i, name) = match e.top {
                Some((i, mb)) => (i, format!("{} ({})", h.app_name(i), size(mb))),
                None => (u16::MAX, "RAM llena".into()),
            };
            row(i, name, when, format!("{:.0} %", e.peak), 0.0)
        });
        sync(&self.models.hist_episodes, rows.collect());

        let mut totals: HashMap<u16, u64> = HashMap::new();
        for s in samples {
            s.apps.iter().for_each(|&(i, mb)| *totals.entry(i).or_default() += mb as u64 * s.span as u64);
        }
        let mut totals: Vec<(u16, u64)> = totals.into_iter().collect();
        totals.sort_by_key(|t| (Reverse(t.1), t.0));
        let max = totals.first().map_or(1, |t| t.1);
        let rows = totals.iter().take(8).map(|&(i, t)| {
            let mean = human(t / minutes.max(1) as u64 * MB);
            row(i, h.app_name(i).into(), String::new(), mean, ratio(t, max))
        });
        sync(&self.models.hist_apps, rows.collect());
    }

    fn set_rule(&mut self, l: &Logic, rule: rules::Rule) {
        if let Err(e) = rules::set(rule) {
            self.toast(
                l,
                &Outcome {
                    ok: false,
                    message: tr!("No se pudo guardar la regla: {e}" => "Couldn't save the rule: {e}"),
                },
            );
        }
        self.render_rules();
        self.render_detail(l);
        let _ = self.refresh.send(());
    }

    fn render_game(&self, l: &Logic) {
        let names = |list| game::picks(list).into_iter().map(|p| p.name).collect::<Vec<_>>().join(", ");
        l.set_game_close(names(game::List::Close).into());
        l.set_game_slow(names(game::List::Slow).into());
        l.set_game_list(names(game::List::Games).into());
        let held = game::held();
        l.set_game_held(held.is_some_and(|n| n > 0));
        let what = match held {
            None => t("Preparando los programas…", "Preparing programs…").into(),
            Some(0) => t("Nada que cerrar ni frenar.", "Nothing to close or slow down.").into(),
            Some(n) => {
                tr!("{} hasta que termines." => "{} until you finish.", plural(n, t("programa en pausa", "program paused"), t("programas en pausa", "programs paused")))
            }
        };
        l.set_game_now(
            if self.playing.is_empty() {
                String::new()
            } else {
                tr!("Jugando a {}. {what}" => "Playing {}. {what}", self.playing)
            }
            .into(),
        );
    }

    /// Programas abiertos que se pueden elegir, más los ya elegidos aunque estén cerrados.
    fn open_game_list(&mut self, l: &Logic, list: game::List) {
        let chosen = game::picks(list);
        let is_chosen = |key: &str| chosen.iter().any(|p| p.key == key);
        let open = self.snapshot.apps.iter().filter(|a| {
            let useful = !a.hwnds.is_empty() || a.private > 20 * MB && list != game::List::Games;
            is_chosen(&a.key) || useful && a.safety != Safety::Protected && !a.windows
        });
        let mut picks: Vec<PickRow> = open
            .map(|a| PickRow {
                key: a.key.as_str().into(),
                name: a.name.as_str().into(),
                what: a.what.as_str().into(),
                mem: human(a.private).into(),
                checked: is_chosen(&a.key),
                icon: self.icon(&a.path),
            })
            .collect();
        let closed = chosen.iter().filter(|p| self.snapshot.app(&p.key).is_none());
        picks.extend(closed.map(|p| PickRow {
            key: p.key.as_str().into(),
            name: p.name.as_str().into(),
            what: t("Ahora está cerrado.", "It's closed right now.").into(),
            mem: SharedString::new(),
            checked: true,
            icon: self.icon(&p.path),
        }));
        picks.sort_by_key(|p| !p.checked);
        self.models.picks.set_vec(picks);
        let (title, body) = match list {
            game::List::Close => (
                t("Cerrar al jugar", "Close while gaming"),
                t(
                    "Si alguno pregunta por guardar, se quedará abierto. Al salir del juego se reabren.",
                    "If one asks to save, it stays open. They reopen when you quit the game.",
                ),
            ),
            game::List::Slow => (
                t("Frenar al jugar", "Slow down while gaming"),
                t(
                    "Siguen abiertos, pero ceden su RAM y su CPU al juego.",
                    "They stay open but give their RAM and CPU to the game.",
                ),
            ),
            game::List::Games => (
                t("Añadir juegos", "Add games"),
                t(
                    "Abre antes el juego para que aparezca en la lista.",
                    "Open the game first so it shows up in the list.",
                ),
            ),
        };
        self.ask(l, Pending::GameList(list), title.into(), body.into(), t("Guardar", "Save"), false);
    }

    fn save_game_list(&mut self, l: &Logic, list: game::List) {
        let old = game::picks(list);
        let chosen = self.models.picks.iter().filter(|p| p.checked).map(|p| game::Pick {
            list,
            path: match self.snapshot.app(&p.key) {
                Some(app) => app.path.clone(),
                None => old.iter().find(|o| p.key == o.key).map(|o| o.path.clone()).unwrap_or_default(),
            },
            key: p.key.into(),
            name: p.name.into(),
        });
        if let Err(e) = game::set_picks(list, chosen.collect()) {
            self.toast(l, &Outcome { ok: false, message: tr!("No se pudo guardar: {e}" => "Couldn't save: {e}") });
        }
        self.render_game(l);
    }

    fn render_rules(&self) {
        let rows = rules::all().into_iter().map(|r| RuleRow {
            what: r.describe().into(),
            icon: self.icon(&r.path),
            key: r.key.into(),
            name: r.name.into(),
        });
        sync(&self.models.rules, rows.collect());
    }

    fn render_kernel(&self, l: &Logic) {
        if l.get_page() != 5 {
            return;
        }
        let tabs = self.kernel.iter().map(|s| KernelTab { name: s.tab.into(), mem: human(s.total()).into() });
        sync(&self.models.kernel_tabs, tabs.collect());

        let filter = l.get_filter() as usize;
        let mut rows = Vec::new();
        for s in self.kernel.iter().enumerate().filter(|(i, _)| filter == 0 || filter == i + 1).map(|(_, s)| s) {
            let max = s.items.iter().map(|i| i.bytes).max().unwrap_or(1);
            rows.push(KernelRow {
                header: s.title.into(),
                mem: human(s.total()).into(),
                tip: s.tip.into(),
                ..Default::default()
            });
            rows.extend(s.items.iter().map(|i| KernelRow {
                header: SharedString::new(),
                key: i.app_key.as_str().into(),
                name: i.name.as_str().into(),
                sub: i.what.as_str().into(),
                mem: human(i.bytes).into(),
                ratio: ratio(i.bytes, max),
                icon: self.snapshot.app(&i.app_key).map(|a| self.icon(&a.path)).unwrap_or_default(),
                tip: SharedString::new(),
            }));
        }
        sync(&self.models.kernel, rows);
    }

    /// Cambia de ficha, olvidando lo que se eligió en la anterior.
    fn select(&mut self, l: &Logic, key: &str) {
        self.selected = key.into();
        self.tabs.clear();
        self.tabs_read = None;
        self.checked.clear();
        self.render_detail(l);
    }

    fn refresh_tabs(&mut self, now: bool) {
        let fresh = !now && self.tabs_read.is_some_and(|t| t.elapsed() < TABS_EVERY);
        if fresh || self.tabs_loading {
            return;
        }
        let Some(app) = self.snapshot.app(&self.selected) else { return };
        let (key, targets) = (app.key.clone(), app.targets());
        self.tabs_loading = true;
        std::thread::spawn(move || {
            let found = tabs::list(&targets);
            let _ = slint::invoke_from_event_loop(move || {
                with(|s, l| {
                    s.tabs_loading = false;
                    if s.selected == key {
                        s.tabs = found;
                        s.tabs_read = Some(Instant::now());
                        s.render_parts(l);
                    }
                });
            });
        });
    }

    fn render_parts(&mut self, l: &Logic) {
        let Some(app) = self.snapshot.app(&self.selected) else { return };
        let extensions: Vec<_> = app.members.iter().filter(|m| m.role == EXTENSION).collect();
        let ids: HashSet<String> =
            self.tabs.iter().map(|t| t.id.clone()).chain(extensions.iter().map(|m| extension_id(m.target))).collect();
        self.checked.retain(|c| ids.contains(c));

        let row = |kind, id: String, label: &str, mem: String, tip: &str| PartRow {
            kind,
            checked: self.checked.contains(&id),
            id: id.into(),
            label: label.into(),
            mem: mem.into(),
            tip: tip.into(),
        };
        let sum = |role: &str| app.members.iter().filter(|m| m.role == role).map(|m| m.target.private).sum::<u64>();
        let in_tabs: u64 = self.tabs.iter().filter_map(|t| t.memory).sum();

        let mut rows = Vec::new();
        let title = match self.tabs.len() {
            0 if self.tabs_read.is_none() => t("Leyendo pestañas…", "Reading tabs…").into(),
            0 => t("No se ve ninguna pestaña", "No tabs visible").into(),
            n => tr!("Pestañas ({n})" => "Tabs ({n})"),
        };
        let tabs_tip = if self.tabs.iter().any(|t| t.memory.is_none()) {
            t(
                "Cada pestaña abierta; al cerrarla, el resto del navegador sigue igual. Para ver cuánto gasta cada una, activa en el navegador Configuración > Rendimiento > mostrar el uso de memoria de las pestañas.",
                "Each open tab; closing one leaves the rest of the browser as it is. To see how much each one uses, turn on Settings > Performance > show tab memory usage in the browser.",
            )
        } else {
            t(
                "Cada pestaña abierta y lo que dice el navegador que gasta. Al cerrarla, el resto del navegador sigue igual.",
                "Each open tab and what the browser says it uses. Closing one leaves the rest of the browser as it is.",
            )
        };
        rows.push(row(0, String::new(), &title, if in_tabs > 0 { human(in_tabs) } else { String::new() }, tabs_tip));
        for tab in &self.tabs {
            rows.push(row(
                1,
                tab.id.clone(),
                &tab.title,
                tab.memory.map_or(t("sin medir", "not measured").into(), human),
                "",
            ));
        }
        if !extensions.is_empty() {
            let title = tr!("Extensiones ({})" => "Extensions ({})", extensions.len());
            let tip = t(
                "El navegador no dice qué extensión es cada proceso. Para ver sus nombres, pulsa Mayús+Esc en el navegador (su administrador de tareas). Si cierras una, deja de funcionar hasta que reinicies el navegador.",
                "The browser doesn't say which extension each process is. To see their names, press Shift+Esc in the browser (its task manager). If you end one, it stops working until you restart the browser.",
            );
            rows.push(row(0, String::new(), &title, human(sum(EXTENSION)), tip));
            for (i, m) in extensions.iter().enumerate() {
                rows.push(row(
                    2,
                    extension_id(m.target),
                    &tr!("Extensión {}" => "Extension {}", i + 1),
                    human(m.target.private),
                    "",
                ));
            }
        }
        // Las pestañas ya están dentro de los procesos web: se muestra solo la diferencia.
        let web = sum(WEB).saturating_sub(in_tabs);
        let engine = app.private.saturating_sub(sum(WEB) + sum(EXTENSION));
        rows.push(row(
            0,
            String::new(),
            t("Lo que necesita el navegador", "What the browser needs"),
            human(web + engine),
            t(
                "Lo que el navegador usa mientras esté abierto, aparte de tus pestañas. Solo se libera cerrándolo entero.",
                "What the browser uses while it's open, apart from your tabs. It's only freed by closing it completely.",
            ),
        ));
        rows.push(row(
            3,
            String::new(),
            t("Motor, gráficos y red", "Engine, graphics and network"),
            human(engine),
            t(
                "El proceso principal, el que dibuja en pantalla con la tarjeta gráfica y el que gestiona la red y las descargas.",
                "The main process, the one that draws on screen with the graphics card and the one that handles network and downloads.",
            ),
        ));
        if web > 0 {
            rows.push(row(
                3,
                String::new(),
                t("Páginas sin medir y otros", "Unmeasured pages and others"),
                human(web),
                t(
                    "Pestañas cuyo gasto no informa el navegador, páginas en segundo plano y procesos de apoyo.",
                    "Tabs whose usage the browser doesn't report, background pages and helper processes.",
                ),
            ));
        }

        l.set_parts_selected(self.checked.len() as i32);
        sync(&self.models.parts, rows);
    }

    fn close_parts(&mut self, l: &Logic) {
        let Some(app) = self.snapshot.app(&self.selected).cloned() else { return };
        let all = app.targets();
        let chosen: Vec<Tab> = self.tabs.iter().filter(|t| self.checked.contains(&t.id)).cloned().collect();
        let extensions: Vec<_> = app
            .members
            .iter()
            .filter(|m| m.role == EXTENSION && self.checked.contains(&extension_id(m.target)))
            .map(|m| m.target)
            .collect();
        self.run_then(
            l,
            t("Cerrando lo que elegiste…", "Closing what you chose…").into(),
            move || {
                journal::note(&app.name, Some(&app), Origin::User, tabs::close_selected(&all, &chosen, &extensions))
            },
            |s, _| {
                s.checked.clear();
                s.refresh_tabs(true);
            },
        );
    }

    fn render_startup(&self, l: &Logic) {
        l.set_startup_enabled(self.startup.iter().filter(|s| s.enabled).count() as i32);
        let rows = self.startup.iter().map(|s| {
            let exe = s.exe.rsplit('\\').next().unwrap_or_default();
            let name = s.id.trim_end_matches(".lnk").trim_start_matches("electron.app.").trim();
            let running = self
                .snapshot
                .apps
                .iter()
                .find(|a| a.path.eq_ignore_ascii_case(&s.exe) || (!a.windows && a.name.eq_ignore_ascii_case(name)));
            let what = match (kb::find(exe), running) {
                (Some(k), _) => lookup(k.what),
                (None, Some(a)) => a.what.as_str(),
                _ => s.exe.as_str(),
            };
            StartupRow {
                name: name.into(),
                sub: if s.machine {
                    tr!("Todos los usuarios · {what}" => "All users · {what}")
                } else {
                    what.to_owned()
                }
                .into(),
                mem: running.map_or(String::new(), |a| tr!("usa {} ahora" => "using {} now", human(a.private))).into(),
                enabled: s.enabled,
                icon: self.icon(running.map_or(&s.exe, |a| &a.path)),
            }
        });
        sync(&self.models.startup, rows.collect());
    }

    fn render_services(&self) {
        let rows = self.snapshot.services.iter().map(|s| {
            let info = &kb::OPTIONAL_SERVICES[s.info];
            ServiceRow {
                name: info.name.into(),
                title: lookup(info.title).into(),
                what: lookup(info.what).into(),
                mem: s.private.map_or(String::new(), human).into(),
            }
        });
        sync(&self.models.services, rows.collect());
    }

    fn picked(&self) -> Vec<App> {
        let keys = self.models.picks.iter().filter(|p| p.checked).map(|p| p.key);
        // Con el diálogo abierto puede haber entrado una llamada: esa ya no se cierra.
        keys.filter_map(|k| self.snapshot.app(&k).filter(|a| a.audio.is_none()).cloned()).collect()
    }

    fn render_pick_total(&self, l: &Logic) {
        let total: u64 = self.picked().iter().map(|a| a.private).sum();
        l.set_pick_total(if total == 0 { String::new() } else { human(total) }.into());
    }

    fn ask(&mut self, l: &Logic, pending: Pending, title: String, body: String, primary: &str, danger: bool) {
        let kind = match pending {
            Pending::QuickFix => 2,
            Pending::GameList(_) => 3,
            _ => 1,
        };
        self.pending = Some(pending);
        l.set_dialog(Dialog { kind, title: title.into(), body: body.into(), primary: primary.into(), danger });
    }

    fn offer_update(&mut self, l: &Logic, found: Option<Release>) {
        l.set_update(found.as_ref().map(|r| r.version.as_str()).unwrap_or_default().into());
        self.update = found;
    }

    fn toast(&self, l: &Logic, o: &Outcome) {
        l.set_toast_ok(o.ok);
        l.set_toast(o.message.as_str().into());
        self.toast_timer.start(slint::TimerMode::SingleShot, Duration::from_secs(7), || {
            with(|_, l| l.set_toast(SharedString::new()));
        });
    }

    /// Ejecuta una acción sin bloquear la ventana.
    fn run(&self, l: &Logic, label: String, job: impl FnOnce() -> Outcome + Send + 'static) {
        self.run_then(l, label, job, |_, _| {});
    }

    fn run_then(
        &self,
        l: &Logic,
        label: String,
        job: impl FnOnce() -> Outcome + Send + 'static,
        after: impl FnOnce(&mut State, bool) + Send + 'static,
    ) {
        if !l.get_busy().is_empty() {
            return;
        }
        l.set_busy(label.into());
        std::thread::spawn(move || {
            let outcome = job();
            let _ = slint::invoke_from_event_loop(move || {
                with(|s, l| {
                    l.set_busy(SharedString::new());
                    after(s, outcome.ok);
                    s.toast(l, &outcome);
                    let _ = s.refresh.send(());
                });
            });
        });
    }

    fn close(&mut self, l: &Logic, key: &str, force: bool) {
        let Some(app) = self.snapshot.app(key).cloned() else { return };
        // Lo seguro se cierra sin preguntar; lo demás siempre se confirma.
        if app.safety == Safety::Safe && !force && !app.keep {
            self.start_close(l, app, false);
            return;
        }
        let (title, verb) = if force {
            (tr!("¿Forzar el cierre de {}?" => "Force close {}?", app.name), t("Forzar cierre", "Force close"))
        } else {
            (tr!("¿Cerrar {}?" => "Close {}?", app.name), t("Cerrar", "Close"))
        };
        let body = if force {
            t(
                "Se cerrará al instante y perderás lo que no hayas guardado.",
                "It will close instantly and you'll lose anything unsaved.",
            )
            .to_owned()
        } else if app.hwnds.is_empty() {
            tr!("{} No tiene ventana, así que se detendrá directamente." => "{} It has no window, so it will be stopped directly.", app.reason)
        } else {
            tr!("{} Si el programa te pregunta si quieres guardar, esperaremos tu respuesta." => "{} If the program asks whether to save, we'll wait for your answer.", app.reason)
        };
        let body = if app.keep {
            tr!("Lo marcaste como «nunca cerrar». {body}" => "You marked it as “never close”. {body}")
        } else {
            body
        };
        self.ask(l, Pending::Close { key: key.into(), force }, title, body, verb, force);
    }

    fn start_close(&self, l: &Logic, app: App, force: bool) {
        self.run(l, tr!("Cerrando {}…" => "Closing {}…", app.name), move || {
            actions::close(&app, force, Origin::User)
        });
    }

    /// Abre la ficha de un programa en su página.
    fn review(&mut self, l: &Logic, key: &str) {
        let Some(windows) = self.snapshot.app(key).map(|a| a.windows) else { return };
        l.set_page(if windows { 2 } else { 1 });
        l.set_filter(0);
        l.set_search(SharedString::new());
        self.render_apps(l, true);
        self.select(l, key);
    }
}

// Papeles que asigna engine::process a los procesos de un navegador.
const EXTENSION: &str = "Extensión";
const WEB: &str = "Pestaña o contenido web";

fn extension_id(t: crate::engine::analyze::Target) -> String {
    format!("ext:{}:{}", t.pid, t.created)
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn safety_code(s: Safety) -> i32 {
    match s {
        Safety::Safe => 0,
        Safety::Caution => 1,
        Safety::Protected => 2,
    }
}

fn trend(bytes: i64) -> String {
    let size = bytes.unsigned_abs();
    match bytes {
        _ if size < 25 * MB => String::new(),
        b if b > 0 => format!("+{}", human(size)),
        _ => format!("−{}", human(size)),
    }
}

/// Qué haría ahora cada nivel de Optimizar, para decidir antes de pulsar.
fn optimize_preview(s: &Snapshot) -> Vec<SharedString> {
    let m = &s.memory;
    let count = actions::background(&s.apps).count();
    let gentle = match count {
        0 => t(
            "Ahora mismo no hay programas en segundo plano a los que pedírselo.",
            "Right now there are no background programs to ask.",
        )
        .into(),
        n => {
            tr!("Ahora: se lo pediría a {n} programas en segundo plano. No se cierra ninguno." => "Now: it would ask {n} background programs. None of them closes.")
        }
    };
    let deep = match m.low_priority {
        Some(low) => {
            tr!("Ahora: descartaría unos {} de caché poco útil." => "Now: it would discard about {} of little-used cache.", human(low))
        }
        None => {
            tr!("Ahora hay {} de caché; descartaría la parte menos útil." => "There's {} of cache now; it would discard the least useful part.", human(m.cached))
        }
    };
    let full = match m.modified {
        0 => tr!("Ahora: vaciaría {} de caché." => "Now: it would empty {} of cache.", human(m.cached)),
        w => {
            tr!("Ahora: guardaría {} en disco y vaciaría {} de caché." => "Now: it would save {} to disk and empty {} of cache.", human(w), human(m.cached))
        }
    };
    vec![gentle.into(), deep.into(), full.into()]
}

fn trend_tip(bytes: i64) -> String {
    let size = human(bytes.unsigned_abs());
    if bytes > 0 {
        tr!("Ha subido {size} en los últimos 10 minutos." => "It went up {size} in the last 10 minutes.")
    } else {
        tr!("Ha bajado {size} en los últimos 10 minutos." => "It went down {size} in the last 10 minutes.")
    }
}

// ── De la pantalla al motor ─────────────────────────────────────────────

fn connect(l: &Logic) {
    l.on_hist_path(|points, w, h, area| hist_path(&points, w, h, area));
    l.on_hist_index(|points, x| hist_index(&points, x));
    l.on_toggle_tray_number(|| {
        with(|s, l| {
            TRAY_NUMBER.set(!TRAY_NUMBER.on() as u32);
            show_settings(l);
            let _ = s.refresh.send(());
        });
    });
    l.on_set_theme(|choice| {
        THEME.set(choice as u32);
        with(|_, l| show_settings(l));
        follow_theme();
    });
    l.on_set_language(|choice| {
        LANGUAGE.set(choice as u32);
        select_language();
        with(|s, l| {
            show_settings(l);
            // Los textos que ya se calcularon están en el otro idioma.
            s.kernel_read = None;
            s.kernel.clear();
            s.hist_drawn = 0;
            let _ = s.refresh.send(());
        });
    });
    l.on_toggle_mini(|| on_tray(tray::Event::ToggleMini));
    l.on_toggle_save_history(|| {
        with(|_, l| {
            SAVE_HISTORY.set(!SAVE_HISTORY.on() as u32);
            history::set_saving(SAVE_HISTORY.on());
            show_settings(l);
        });
    });
    l.on_toggle_game_mode(|| {
        with(|s, l| {
            GAME_MODE.set(!GAME_MODE.on() as u32);
            show_settings(l);
            if !GAME_MODE.on() {
                game_ended(s.snapshot.apps.clone(), true);
            }
        });
    });
    l.on_pick_game_list(|i| {
        let list = [game::List::Close, game::List::Slow, game::List::Games][i.clamp(0, 2) as usize];
        with(|s, l| s.open_game_list(l, list));
    });
    l.on_end_game(|| with(|s, _| game_ended(s.snapshot.apps.clone(), false)));
    l.on_edit_rule(|key| {
        with(|s, l| {
            let rule = rules::get(&key).unwrap_or_else(|| rules::Rule {
                key: key.to_string(),
                name: s.snapshot.app(&key).map(|a| a.name.clone()).unwrap_or_default(),
                ..Default::default()
            });
            l.set_rule(Rule {
                key,
                name: rule.name.into(),
                keep: rule.keep,
                action: rule.action as i32,
                mem: rule.mem_mb as i32,
                idle: rule.idle_min as i32,
            });
        });
    });
    l.on_save_rule(|| {
        with(|s, l| {
            let r = l.get_rule();
            l.set_rule(Rule::default());
            let path = match (s.snapshot.app(&r.key), rules::get(&r.key)) {
                (Some(app), _) => app.path.clone(),
                (None, old) => old.map(|o| o.path).unwrap_or_default(),
            };
            s.set_rule(
                l,
                rules::Rule {
                    key: r.key.into(),
                    name: r.name.into(),
                    path,
                    keep: r.keep,
                    action: Action::from_code(r.action),
                    mem_mb: r.mem.max(0) as u32,
                    idle_min: r.idle.max(0) as u32,
                },
            );
        });
    });
    l.on_delete_rule(|key| {
        with(|s, l| s.set_rule(l, rules::Rule { key: key.into(), ..Default::default() }));
    });
    l.on_clear_log(|| {
        with(|s, l| {
            let body = t(
                "Ya no podrás reabrir desde aquí lo que se cerró. No se puede deshacer.",
                "You won't be able to reopen closed programs from here. This can't be undone.",
            );
            s.ask(
                l,
                Pending::ClearLog,
                t("¿Borrar el registro?", "Clear the log?").into(),
                body.into(),
                t("Borrar", "Clear"),
                true,
            );
        });
    });
    l.on_map_resized(|w, h| {
        // Llega desde dentro del cálculo del tamaño: se redibuja al terminar.
        let _ = slint::invoke_from_event_loop(move || {
            with(|s, l| {
                s.map_size = (w, h);
                s.render_map(l);
            });
        });
    });
    l.on_reopen(|name, target| {
        with(|s, l| {
            s.run(l, tr!("Abriendo {name}…" => "Opening {name}…"), move || actions::launch(&name, &target))
        });
    });
    l.on_clear_history(|| {
        with(|s, l| {
            let body = t(
                "Se borrará todo lo guardado. No se puede deshacer.",
                "Everything saved will be deleted. This can't be undone.",
            );
            s.ask(
                l,
                Pending::ClearHistory,
                t("¿Borrar el historial?", "Clear the history?").into(),
                body.into(),
                t("Borrar", "Clear"),
                true,
            );
        });
    });
    l.on_chart(|points, w, h, area| chart(&points, w, h, area));

    l.on_view_changed(|| {
        with(|s, l| {
            l.set_hover_key(SharedString::new());
            s.render_apps(l, true);
            s.render_kernel(l);
            s.refresh_kernel(l);
            s.render_history(l);
            s.render_app_chart(l);
            s.render_rules();
            s.render_game(l);
            s.render_map(l);
        });
    });
    l.on_select(|key| {
        with(|s, l| {
            s.select(l, &key);
        });
    });
    l.on_open_app(|key| with(|s, l| s.review(l, &key)));
    l.on_close_app(|key| with(|s, l| s.close(l, &key, false)));
    l.on_force_app(|key| with(|s, l| s.close(l, &key, true)));
    l.on_end_member(|pid| {
        with(|s, l| {
            let pid = pid as u32;
            let Some(app) = s.snapshot.app(&s.selected) else { return };
            let Some(m) = app.members.iter().find(|m| m.target.pid == pid) else { return };
            let title = tr!("¿Finalizar «{}»?" => "End “{}”?", m.label);
            let body = tr!("Es solo una parte de {}. {}" => "It's only one part of {}. {}", app.name, m.what);
            let pending = Pending::EndProcess { key: app.key.clone(), pid };
            s.ask(l, pending, title, body, t("Finalizar", "End"), true);
        });
    });
    l.on_toggle_part(|i| {
        with(|s, l| {
            let Some(p) = s.models.parts.row_data(i as usize).filter(|p| p.kind == 1 || p.kind == 2) else { return };
            let id = p.id.to_string();
            if !s.checked.remove(&id) {
                s.checked.insert(id);
            }
            s.render_parts(l);
        });
    });
    l.on_close_parts(|| {
        with(|s, l| {
            let extensions = s.checked.iter().filter(|c| c.starts_with("ext:")).count();
            let pages = s.checked.len() - extensions;
            let mut what = Vec::new();
            let mut body = String::new();
            if pages > 0 {
                what.push(plural(pages, t("pestaña", "tab"), t("pestañas", "tabs")));
                body += t(
                    "Perderás lo que estés escribiendo en ellas. Puedes recuperarlas con Ctrl+Shift+T. ",
                    "You'll lose anything you're typing in them. You can get them back with Ctrl+Shift+T. ",
                );
            }
            if extensions > 0 {
                what.push(plural(extensions, t("extensión", "extension"), t("extensiones", "extensions")));
                body += t(
                    "Las extensiones dejarán de funcionar hasta que las recargues o reinicies el navegador.",
                    "Extensions will stop working until you reload them or restart the browser.",
                );
            }
            if !what.is_empty() {
                let title = tr!("¿Cerrar {}?" => "Close {}?", what.join(t(" y ", " and ")));
                s.ask(l, Pending::Parts, title, body.trim().into(), t("Cerrar", "Close"), false);
            }
        });
    });
    l.on_toggle_efficiency(|| {
        with(|s, l| {
            let Some(app) = s.snapshot.app(&s.selected).cloned() else { return };
            let on = !s.efficient.contains(&app.key);
            let key = app.key.clone();
            let job = move || journal::note(&app.name, Some(&app), Origin::User, actions::set_efficiency(&app, on));
            s.run_then(l, t("Aplicando…", "Applying…").into(), job, move |s, ok| {
                if ok && on {
                    s.efficient.insert(key);
                } else if ok {
                    s.efficient.remove(&key);
                }
            });
        });
    });
    l.on_open_location(|| {
        with(|s, _| {
            if let Some(a) = s.snapshot.app(&s.selected) {
                actions::open_location(&a.path);
            }
        });
    });
    l.on_run_fix(|fix, key| {
        with(|s, l| match fix {
            f if f == Fix::CloseSafe as i32 => s.close(l, &key, false),
            f if f == Fix::ForceClose as i32 => s.close(l, &key, true),
            f if f == Fix::GoOptimize as i32 => l.set_page(4),
            f if f == Fix::OpenLocation as i32 => {
                if let Some(a) = s.snapshot.app(&key) {
                    actions::open_location(&a.path);
                }
            }
            _ => s.review(l, &key),
        });
    });
    l.on_open_quick_fix(|| {
        with(|s, l| {
            let picks: Vec<_> = s
                .snapshot
                .quick_wins()
                .map(|a| PickRow {
                    key: a.key.as_str().into(),
                    name: a.name.as_str().into(),
                    what: a.what.as_str().into(),
                    mem: human(a.private).into(),
                    checked: true,
                    icon: s.icon(&a.path),
                })
                .collect();
            s.models.picks.set_vec(picks);
            s.render_pick_total(l);
            let body = t(
                "Están en segundo plano y Windows no los necesita. Desmarca los que quieras conservar.",
                "They're in the background and Windows doesn't need them. Uncheck the ones you want to keep.",
            );
            s.ask(
                l,
                Pending::QuickFix,
                t("Cerrar lo que no estás usando", "Close what you're not using").into(),
                body.into(),
                t("Liberar", "Free up"),
                false,
            );
        });
    });
    l.on_toggle_pick(|i| {
        with(|s, l| {
            if let Some(mut p) = s.models.picks.row_data(i as usize) {
                p.checked = !p.checked;
                s.models.picks.set_row_data(i as usize, p);
                s.render_pick_total(l);
            }
        });
    });
    l.on_dialog_accept(|| {
        with(|s, l| {
            l.set_dialog(Dialog::default());
            match s.pending.take() {
                Some(Pending::Close { key, force }) => {
                    if let Some(app) = s.snapshot.app(&key).cloned() {
                        s.start_close(l, app, force);
                    }
                }
                Some(Pending::EndProcess { key, pid }) => {
                    if let Some(app) = s.snapshot.app(&key).cloned() {
                        s.run(l, t("Finalizando…", "Ending…").into(), move || actions::end_process(&app, pid));
                    }
                }
                Some(Pending::QuickFix) => {
                    let apps = s.picked();
                    s.run(l, tr!("Cerrando {} programas…" => "Closing {} programs…", apps.len()), move || {
                        actions::close_many(&apps, Origin::User)
                    });
                }
                Some(Pending::StopService(name)) => {
                    s.run(l, t("Deteniendo el servicio…", "Stopping the service…").into(), move || {
                        match services::stop(&name) {
                            Ok(()) => Outcome {
                                ok: true,
                                message: t(
                                    "Servicio detenido hasta el próximo reinicio.",
                                    "Service stopped until the next restart.",
                                )
                                .into(),
                            },
                            Err(message) => Outcome { ok: false, message },
                        }
                    });
                }
                Some(Pending::ClearHistory) => {
                    history::clear();
                    s.render_history(l);
                }
                Some(Pending::GameList(list)) => s.save_game_list(l, list),
                Some(Pending::ClearLog) => {
                    journal::clear();
                    s.render_history(l);
                }
                Some(Pending::Parts) => s.close_parts(l),
                None => {}
            }
        });
    });
    l.on_optimize(|level| {
        with(|s, l| {
            let level = [Level::Gentle, Level::Deep, Level::Full][level.clamp(0, 2) as usize];
            let apps = s.snapshot.apps.clone();
            s.run(l, t("Optimizando la memoria…", "Optimizing memory…").into(), move || {
                journal::note(
                    t("Optimizar la memoria", "Optimize memory"),
                    None,
                    Origin::User,
                    actions::optimize(level, &apps),
                )
            });
        });
    });
    l.on_toggle_startup(|i| {
        with(|s, l| {
            let Some(item) = s.startup.get(i as usize).cloned() else { return };
            let on = !item.enabled;
            match startup::set_enabled(&item, on) {
                Ok(()) => {
                    s.startup[i as usize].enabled = on;
                    s.render_startup(l);
                }
                Err(message) => s.toast(l, &Outcome { ok: false, message }),
            }
        });
    });
    l.on_stop_service(|name| {
        with(|s, l| {
            let Some(info) = kb::OPTIONAL_SERVICES.iter().find(|o| name == o.name) else { return };
            let title = tr!("¿Detener {}?" => "Stop {}?", lookup(info.title));
            s.ask(l, Pending::StopService(name.into()), title, lookup(info.what).into(), t("Detener", "Stop"), false);
        });
    });
    l.on_toggle_alerts(|| on_tray(tray::Event::ToggleAlerts));
    l.on_set_alert_limit(|limit| {
        with(|s, l| {
            ALERT_LIMIT.set(limit as u32);
            show_settings(l);
            let _ = s.refresh.send(());
        });
    });
    l.on_toggle_close_to_tray(|| {
        with(|_, l| {
            CLOSE_TO_TRAY.set(!CLOSE_TO_TRAY.on() as u32);
            show_settings(l);
        });
    });
    l.on_toggle_autostart(|| {
        with(|s, l| {
            if let Err(message) = startup::set_autostart(!l.get_autostart()) {
                s.toast(l, &Outcome { ok: false, message });
            }
            l.set_autostart(startup::autostart());
            let _ = s.refresh.send(());
        });
    });
    l.on_test_alert(|| {
        with(|s, _| {
            let (title, body) = alert_text(&s.snapshot);
            tray::notify(title, body);
        });
    });
    l.on_toggle_check_updates(|| {
        with(|_, l| {
            CHECK_UPDATES.set(!CHECK_UPDATES.on() as u32);
            show_settings(l);
        });
    });
    l.on_check_update(|| {
        with(|s, l| {
            if !l.get_busy().is_empty() {
                return;
            }
            l.set_busy(t("Preguntando a GitHub…", "Asking GitHub…").into());
            std::thread::spawn(|| {
                let found = update::check();
                let _ = slint::invoke_from_event_loop(move || {
                    with(|s, l| {
                        l.set_busy(SharedString::new());
                        let outcome = match &found {
                            Ok(Some(r)) => Outcome { ok: true, message: tr!("Hay una versión nueva: {}." => "A new version is available: {}.", r.version) },
                            Ok(None) => Outcome { ok: true, message: t("Ya tienes la última versión.", "You already have the latest version.").into() },
                            Err(e) => Outcome { ok: false, message: e.clone() },
                        };
                        s.toast(l, &outcome);
                        if let Ok(found) = found {
                            s.offer_update(l, found);
                        }
                    });
                });
            });
            let _ = s;
        });
    });
    l.on_install_update(|| {
        with(|s, l| {
            let Some(release) = s.update.clone() else { return };
            s.run(l, tr!("Descargando la versión {}…" => "Downloading version {}…", release.version), move || {
                match update::download(&release).and_then(|setup| update::install(&setup)) {
                    Ok(()) => Outcome {
                        ok: true,
                        message: t(
                            "Instalando. RAM Saver se abrirá de nuevo solo.",
                            "Installing. RAM Saver will reopen on its own.",
                        )
                        .into(),
                    },
                    Err(message) => Outcome { ok: false, message },
                }
            });
        });
    });
    l.on_open_data(|| actions::open_folder(&store::dir().to_string_lossy()));
    l.on_open_site(|| actions::open_folder("https://github.com/Trukitro/ram-saver"));
    l.on_relaunch_admin(|| {
        if actions::relaunch_as_admin() {
            let _ = slint::quit_event_loop();
        }
    });
}

/// Puntos para dibujar, agrupando los que no cabrían en pantalla.
fn hist_points(
    samples: &[Sample],
    start: u32,
    length: u32,
    y: impl Fn(&Sample) -> f32,
    who: impl Fn(&Sample) -> String,
) -> Vec<HistPoint> {
    let bucket = (length / 360).max(1);
    let mut out = Vec::new();
    let mut last_end: Option<u32> = None;
    for group in samples.chunk_by(|a, b| a.minute / bucket == b.minute / bucket) {
        let Some(s) = history::merge(group) else { continue };
        out.push(HistPoint {
            x: (s.minute - start) as f32 / length as f32,
            y: y(&s).clamp(0.0, 1.0),
            gap: last_end.is_none_or(|e| s.minute > e + bucket.max(10)),
            when: clock::moment(s.minute).into(),
            who: who(&s).into(),
        });
        last_end = group.last().map(|s| s.minute + s.span);
    }
    out
}

/// Marcas del eje: cada 4 horas, cada día o cada 5 días.
fn time_ticks(start: u32, days: u32) -> Vec<HistTick> {
    let (step, label): (u32, fn(u32) -> String) = match days {
        1 => (4 * 60, clock::hour),
        7 => (DAY, clock::weekday),
        _ => (5 * DAY, clock::date),
    };
    let align = step.min(DAY);
    let first = start + (align - clock::minute_of_day(start) % align) % align;
    let ticks = (0..).map(|i| first + i * step).take_while(|t| *t < start + days * DAY);
    ticks.map(|t| HistTick { x: (t - start) as f32 / (days * DAY) as f32, y: 0.0, label: label(t).into() }).collect()
}

fn hist_path(points: &ModelRc<HistPoint>, w: f32, h: f32, area: bool) -> SharedString {
    use std::fmt::Write;
    let mut out = String::with_capacity(points.row_count() * 14);
    let mut last = None;
    for p in points.iter() {
        let (x, y) = (w * p.x, h * (1.0 - p.y));
        if !p.gap {
            let _ = write!(out, "L{x:.1} {y:.1} ");
        } else if area {
            if let Some(end) = last {
                let _ = write!(out, "L{end:.1} {h:.1} Z ");
            }
            let _ = write!(out, "M{x:.1} {h:.1} L{x:.1} {y:.1} ");
        } else {
            let _ = write!(out, "M{x:.1} {y:.1} ");
        }
        last = Some(x);
    }
    if let (true, Some(end)) = (area, last) {
        let _ = write!(out, "L{end:.1} {h:.1} Z");
    }
    out.into()
}

/// Punto más cercano a la posición del ratón.
fn hist_index(points: &ModelRc<HistPoint>, x: f32) -> i32 {
    let distance = |i: &usize| points.row_data(*i).map_or(f32::MAX, |p| (p.x - x).abs());
    (0..points.row_count()).min_by(|a, b| distance(a).total_cmp(&distance(b))).unwrap_or(0) as i32
}

/// Comandos SVG de la línea (o el área) del historial, en píxeles.
fn chart(points: &ModelRc<f32>, w: f32, h: f32, area: bool) -> SharedString {
    use std::fmt::Write;
    let n = points.row_count();
    if n < 2 || w <= 0.0 {
        return SharedString::new();
    }
    let mut out = String::with_capacity(n * 14);
    for (i, p) in points.iter().enumerate() {
        let (x, y) = (w * i as f32 / (n - 1) as f32, h * (1.0 - p.clamp(0.0, 1.0)));
        let _ = write!(out, "{}{x:.1} {y:.1} ", if i == 0 { 'M' } else { 'L' });
    }
    if area {
        let _ = write!(out, "L{w:.1} {h:.1} L0 {h:.1} Z");
    }
    out.into()
}
