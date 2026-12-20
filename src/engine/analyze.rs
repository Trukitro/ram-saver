//! Agrupa procesos en programas, sigue su evolución y detecta problemas.

use super::{
    audio::{self, Audio},
    classify::{Facts, Safety, classify, in_windows_dir},
    kb,
    memory::{self, MemoryStatus, ratio},
    process::{self, Process, ProcessReader},
    services::{self, Service},
    tabs::is_browser,
};
use crate::lang::{lookup, t, tr};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const MB: u64 = 1024 * 1024;
pub const GB: u64 = 1024 * MB;
const HISTORY_STEP: Duration = Duration::from_secs(10);
const HISTORY_LEN: usize = 60;
/// Entre dos canciones, o al silenciarse un momento, el programa sigue en uso.
const AUDIO_HOLD: Duration = Duration::from_secs(30);

/// Procesos auxiliares que pertenecen al programa que los lanzó.
#[rustfmt::skip]
const ATTACHED: &[&str] = &[
    "msedgewebview2.exe", "conhost.exe", "openconsole.exe", "crashpad_handler.exe", "qtwebengineprocess.exe",
    "steamwebhelper.exe", "epicwebhelper.exe",
];
/// Padres que lanzan de todo: no son "dueños" de sus hijos.
const GENERIC_PARENTS: &[&str] = &["explorer.exe", "svchost.exe", "services.exe", "userinit.exe", "sihost.exe"];

/// Identidad exacta de un proceso: el PID solo no basta porque Windows los recicla.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub pid: u32,
    pub created: i64,
    pub private: u64,
}

#[derive(Clone, Debug)]
pub struct Member {
    pub target: Target,
    pub label: String,
    /// Qué hace este proceso y qué pasa si se cierra solo él.
    pub what: String,
    pub role: &'static str,
}

#[derive(Clone, Debug, Default)]
pub struct App {
    pub key: String,
    pub name: String,
    pub exe: String,
    pub path: String,
    pub company: String,
    pub what: String,
    pub reason: &'static str,
    /// El motivo en dos o tres palabras.
    pub tag: &'static str,
    pub safety: Safety,
    pub windows: bool,
    pub impostor: bool,
    pub private: u64,
    /// Porcentaje de toda la CPU.
    pub cpu: f32,
    /// Está trabajando: usa más del 5 % de un núcleo (música, llamada, descarga...).
    pub busy: bool,
    /// Lanzó otro programa que sigue abierto (p. ej. Steam con un juego en marcha).
    pub has_guest: bool,
    /// Está sonando o en una llamada.
    pub audio: Option<Audio>,
    /// Lo cerramos y algo lo volvió a abrir: no tiene sentido insistir.
    pub reopens: bool,
    /// El usuario pidió no cerrarlo ni sugerirlo nunca.
    pub keep: bool,
    pub members: Vec<Member>,
    pub hwnds: Vec<isize>,
    pub hung: bool,
    /// Segundos desde la última vez en primer plano (None: nunca desde que miramos).
    pub idle_secs: Option<u64>,
    pub foreground: bool,
    /// Crecimiento sostenido de memoria, en bytes, si parece una fuga.
    pub leak: Option<u64>,
    /// Cambio de memoria en los últimos minutos.
    pub trend: i64,
}

impl App {
    pub fn targets(&self) -> Vec<Target> {
        self.members.iter().map(|m| m.target).collect()
    }
    /// Se puede cerrar ya sin molestar: seguro, sin actividad y no es lo que usas ahora.
    pub fn quick_win(&self) -> bool {
        self.safety == Safety::Safe
            && !self.foreground
            && !self.busy
            && !self.has_guest
            && !self.reopens
            && !self.keep
            && self.audio.is_none()
            && self.idle_secs.is_none_or(|s| s > 60)
            && self.private > 15 * MB
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Critical,
    Warning,
    Tip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fix {
    CloseSafe,
    Review,
    ForceClose,
    OpenLocation,
    GoOptimize,
    None,
}

#[derive(Clone, Debug)]
pub struct Issue {
    pub severity: Severity,
    pub title: String,
    pub detail: String,
    pub fix: Fix,
    pub app_key: String,
}

#[derive(Clone, Debug)]
pub struct OptionalServiceState {
    pub info: usize,
    /// RAM del proceso, solo si el servicio no lo comparte con otros.
    pub private: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub memory: MemoryStatus,
    pub apps: Vec<App>,
    pub issues: Vec<Issue>,
    pub services: Vec<OptionalServiceState>,
    pub programs_bytes: u64,
    pub windows_bytes: u64,
    /// Núcleo, drivers y memoria compartida: lo que no pertenece a ningún proceso.
    pub shared_bytes: u64,
}

impl Snapshot {
    pub fn app(&self, key: &str) -> Option<&App> {
        self.apps.iter().find(|a| a.key == key)
    }
    pub fn quick_wins(&self) -> impl Iterator<Item = &App> {
        self.apps.iter().filter(|a| a.quick_win())
    }
}

/// Momento en que se pidió cerrar cada programa (FILETIME).
static CLOSED: Mutex<BTreeMap<String, i64>> = Mutex::new(BTreeMap::new());

/// Anota el cierre y devuelve la hora, comparable con la de creación de los procesos.
pub fn note_closed(key: &str) -> i64 {
    const UNIX_TO_FILETIME: i64 = 116_444_736_000_000_000;
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let now = UNIX_TO_FILETIME + (since.as_nanos() / 100) as i64;
    if !key.is_empty() {
        CLOSED.lock().unwrap().insert(key.to_owned(), now);
    }
    now
}

/// Sus procesos son todos nuevos y aparecieron menos de un minuto después de cerrarlo.
fn was_reopened(key: &str, members: &[&Process]) -> bool {
    const MINUTE: i64 = 600_000_000;
    let Some(closed) = CLOSED.lock().unwrap().get(key).copied() else { return false };
    let first = members.iter().map(|p| p.created).min().unwrap_or(0);
    first >= closed && first - closed < MINUTE
}

pub struct Analyzer {
    reader: ProcessReader,
    cpu: HashMap<(u32, i64), i64>,
    last_read: Instant,
    history: HashMap<String, VecDeque<u64>>,
    last_history: Option<Instant>,
    last_foreground: HashMap<String, Instant>,
    last_audio: HashMap<String, (Audio, Instant)>,
    cores: f32,
}

impl Analyzer {
    pub fn new() -> Self {
        Self {
            reader: ProcessReader::new(),
            cpu: HashMap::new(),
            last_read: Instant::now(),
            history: HashMap::new(),
            last_history: None,
            last_foreground: HashMap::new(),
            last_audio: HashMap::new(),
            cores: std::thread::available_parallelism().map_or(1, |n| n.get()) as f32,
        }
    }

    pub fn snapshot(&mut self) -> Snapshot {
        let memory = memory::read();
        let procs = self.reader.read();
        let services = services::running();
        let now = Instant::now();

        let cpu = self.cpu_usage(&procs, now);
        let mut apps = self.group(&procs, &services, &cpu, now);
        self.track(&mut apps, now);
        let kept = crate::rules::kept();
        apps.iter_mut().for_each(|a| a.keep = kept.contains(&a.key));
        apps.sort_by_key(|a| Reverse(a.private));

        let sum = |w: bool| apps.iter().filter(|a| a.windows == w).map(|a| a.private).sum::<u64>();
        let (windows_bytes, programs_bytes) = (sum(true), sum(false));
        Snapshot {
            issues: find_issues(&apps, &memory),
            services: optional_services(&services, &procs),
            shared_bytes: memory.used().saturating_sub(windows_bytes + programs_bytes),
            programs_bytes,
            windows_bytes,
            memory,
            apps,
        }
    }

    fn cpu_usage(&mut self, procs: &[Process], now: Instant) -> HashMap<u32, f32> {
        let elapsed = now.duration_since(self.last_read).as_secs_f32().max(0.05);
        self.last_read = now;
        let mut usage = HashMap::with_capacity(procs.len());
        let mut next = HashMap::with_capacity(procs.len());
        for p in procs {
            let id = (p.pid, p.created);
            if let Some(prev) = self.cpu.get(&id) {
                let secs = (p.cpu_time - prev).max(0) as f32 / 1e7;
                usage.insert(p.pid, secs / elapsed / self.cores * 100.0);
            }
            next.insert(id, p.cpu_time);
        }
        self.cpu = next;
        usage
    }

    fn group(&mut self, procs: &[Process], services: &[Service], cpu: &HashMap<u32, f32>, now: Instant) -> Vec<App> {
        let by_pid: HashMap<u32, &Process> = procs.iter().map(|p| (p.pid, p)).collect();
        let mut hosted: HashMap<u32, Vec<&Service>> = HashMap::new();
        for s in services {
            hosted.entry(s.pid).or_default().push(s);
        }
        let hosts: HashSet<String> = procs
            .iter()
            .filter(|p| !p.path.is_empty() && !in_windows_dir(&p.path))
            .filter_map(|p| {
                let parent = by_pid.get(&p.parent).filter(|x| x.created <= p.created)?;
                let (child, host) = (group_key(owner(p, &by_pid)), group_key(owner(parent, &by_pid)));
                (child != host).then_some(host)
            })
            .collect();
        let mut groups: HashMap<String, Vec<&Process>> = HashMap::new();
        for p in procs {
            groups.entry(group_key(owner(p, &by_pid))).or_default().push(p);
        }

        let me = std::process::id();
        let sounds = audio::read();
        let mut apps = Vec::with_capacity(groups.len());
        for (key, mut members) in groups {
            members.sort_by_key(|p| Reverse(p.private));
            // El proceso representativo es el dueño, no un auxiliar más pesado.
            let main = members.iter().find(|p| group_key(p) == key).copied().unwrap_or(members[0]);
            // En navegadores y apps Electron el principal es el que no declara papel.
            let lead = members.iter().find(|p| p.role.is_empty() && group_key(p) == key).map_or(main.pid, |p| p.pid);
            let meta = self.reader.meta(&main.path);
            let mut verdict = classify(&Facts {
                exe: &main.name,
                path: &main.path,
                company: &meta.company,
                critical: members.iter().any(|p| p.critical),
                has_window: members.iter().any(|p| !p.windows.is_empty()),
                has_service: members.iter().any(|p| hosted.contains_key(&p.pid)),
                is_self: members.iter().any(|p| p.pid == me),
            });
            let known = if verdict.impostor { None } else { kb::find(&main.name) };
            let stem = main.name.strip_suffix(".exe").unwrap_or(&main.name);
            let name = match known {
                Some(k) => lookup(k.name).to_owned(),
                None if !verdict.impostor && !meta.description.is_empty() => meta.description.clone(),
                None => stem.to_owned(),
            };
            let reopens = members.iter().all(|p| p.windows.is_empty()) && was_reopened(&key, &members);
            let heard = members.iter().filter_map(|p| sounds.get(&p.pid)).max().copied();
            let audio = self.hold_audio(&key, heard, now);
            let mut what = match known {
                _ if reopens => t(
                    "Se vuelve a abrir solo al cerrarlo: desactívalo en sus ajustes.",
                    "It reopens on its own when closed: turn it off in its settings.",
                )
                .into(),
                Some(k) => lookup(k.what).to_owned(),
                None => {
                    let company = meta.company.trim_end_matches('.');
                    let service = members.iter().any(|p| hosted.contains_key(&p.pid));
                    let place = home_folder(&main.path)
                        .map(|f| tr!(" Está en la carpeta «{}»." => " It's in the “{}” folder.", f))
                        .unwrap_or_default();
                    match (company.is_empty(), service) {
                        (true, _) => tr!("No dice quién lo hizo.{place}" => "It doesn't say who made it.{place}"),
                        (false, true) => {
                            tr!("Servicio en segundo plano de {company}.{place}" => "Background service by {company}.{place}")
                        }
                        (false, false) => tr!("Programa de {company}.{place}" => "Program by {company}.{place}"),
                    }
                }
            };
            if let Some(audio) = audio
                && verdict.safety != Safety::Protected
            {
                // Lo que normalmente es seguro deja de serlo mientras suena o estás hablando.
                verdict.safety = Safety::Caution;
                verdict.reason = audio.reason();
                verdict.tag = audio.tag();
                what = format!("{} {what}", audio.status());
            }
            let foreground = members.iter().any(|p| p.foreground);
            if foreground {
                self.last_foreground.insert(key.clone(), now);
            }
            let cpu: f32 = members.iter().filter_map(|p| cpu.get(&p.pid)).sum();
            apps.push(App {
                reopens,
                keep: false,
                audio,
                name,
                what,
                exe: main.name.clone(),
                path: main.path.clone(),
                company: meta.company,
                reason: verdict.reason,
                tag: verdict.tag,
                safety: verdict.safety,
                windows: verdict.windows,
                impostor: verdict.impostor,
                private: members.iter().map(|p| p.private).sum(),
                busy: cpu * self.cores > 5.0,
                has_guest: hosts.contains(&key),
                cpu,
                hwnds: members.iter().flat_map(|p| p.windows.iter().copied()).collect(),
                hung: members.iter().any(|p| p.hung),
                idle_secs: self.last_foreground.get(&key).map(|t| now.duration_since(*t).as_secs()),
                foreground,
                leak: None,
                trend: 0,
                members: members
                    .iter()
                    .map(|p| Member {
                        target: Target { pid: p.pid, created: p.created, private: p.private },
                        label: member_label(p, &hosted),
                        what: member_what(p, &hosted, lead),
                        role: p.role,
                    })
                    .collect(),
                key,
            });
        }
        apps
    }

    fn hold_audio(&mut self, key: &str, heard: Option<Audio>, now: Instant) -> Option<Audio> {
        let recent = self.last_audio.get(key).filter(|(_, t)| now.duration_since(*t) < AUDIO_HOLD).copied();
        match (heard, recent) {
            (Some(h), Some((r, _))) if r > h => Some(r),
            (Some(h), _) => {
                self.last_audio.insert(key.to_owned(), (h, now));
                Some(h)
            }
            (None, Some((r, _))) => Some(r),
            (None, None) => {
                self.last_audio.remove(key);
                None
            }
        }
    }

    /// Guarda el historial y marca crecimientos sospechosos.
    fn track(&mut self, apps: &mut [App], now: Instant) {
        if self.last_history.is_none_or(|t| now.duration_since(t) >= HISTORY_STEP) {
            self.last_history = Some(now);
            let mut next = HashMap::with_capacity(apps.len());
            for app in apps.iter() {
                let mut h = self.history.remove(&app.key).unwrap_or_default();
                if h.len() == HISTORY_LEN {
                    h.pop_front();
                }
                h.push_back(app.private);
                next.insert(app.key.clone(), h);
            }
            self.history = next;
        }
        for app in apps {
            if let Some(h) = self.history.get(&app.key) {
                app.leak = detect_leak(h);
                app.trend = app.private as i64 - h[0] as i64;
            }
        }
    }
}

/// Una fuga no es "usa mucho", es "no para de crecer": exigimos al menos 4 minutos,
/// +200 MB, +35 % y que casi nunca baje.
fn detect_leak(h: &VecDeque<u64>) -> Option<u64> {
    if h.len() < 24 {
        return None;
    }
    let (first, last) = (h[0], h[h.len() - 1]);
    let growth = last.checked_sub(first)?;
    let rising = h.iter().zip(h.iter().skip(1)).filter(|(a, b)| b >= a).count();
    // La segunda mitad también debe crecer: descarta programas que solo estaban cargando.
    let second_half = last.saturating_sub(h[h.len() / 2]);
    let steady = rising * 100 >= (h.len() - 1) * 80;
    (growth > 200 * MB && growth * 100 > first * 35 && second_half * 3 > growth && steady).then_some(growth)
}

fn owner<'a>(p: &'a Process, by_pid: &HashMap<u32, &'a Process>) -> &'a Process {
    let mut cur = p;
    for _ in 0..8 {
        if !ATTACHED.contains(&cur.name.to_lowercase().as_str()) {
            return cur;
        }
        match by_pid.get(&cur.parent) {
            // Un padre más joven que el hijo es un PID reutilizado.
            Some(parent)
                if parent.created <= cur.created && !GENERIC_PARENTS.contains(&parent.name.to_lowercase().as_str()) =>
            {
                cur = parent
            }
            _ => return cur,
        }
    }
    cur
}

fn group_key(p: &Process) -> String {
    let origin = if p.path.is_empty() || in_windows_dir(&p.path) { "win" } else { "app" };
    format!("{origin}:{}", p.name.to_lowercase())
}

fn member_label(p: &Process, hosted: &HashMap<u32, Vec<&Service>>) -> String {
    match hosted.get(&p.pid) {
        Some(s) if s.len() == 1 => s[0].display.clone(),
        Some(s) => tr!("{} y {} más" => "{} and {} more", s[0].display, s.len() - 1),
        None if !p.title.is_empty() => p.title.clone(),
        None if !p.role.is_empty() => lookup(p.role).into(),
        None => p.name.clone(),
    }
}

/// La carpeta que identifica a un programa: la que cuelga de «Archivos de programa»
/// o de AppData, no la última (suele llamarse «bin» o ser una versión).
fn home_folder(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('\\').collect();
    let lower: Vec<String> = parts.iter().map(|p| p.to_lowercase()).collect();
    let roots = ["program files", "program files (x86)", "programs", "local", "roaming", "programdata"];
    let at = lower.iter().rposition(|p| roots.contains(&p.as_str()));
    let folder = match at {
        Some(i) if i + 2 < parts.len() => parts[i + 1],
        _ if parts.len() >= 2 => parts[parts.len() - 2],
        _ => return None,
    };
    (!folder.is_empty() && !folder.ends_with(':')).then(|| folder.to_owned())
}

fn member_what(p: &Process, hosted: &HashMap<u32, Vec<&Service>>, main: u32) -> String {
    let what = match () {
        _ if hosted.contains_key(&p.pid) => t(
            "Servicio que instaló este programa. Si lo cierras, el programa puede dejar de funcionar hasta reiniciar el PC.",
            "A service this program installed. If you end it, the program may stop working until you restart the PC.",
        ),
        _ if !p.role.is_empty() => process::role_help(p.role),
        _ if p.pid == main => t(
            "Proceso principal. Si lo cierras, se cierra el programa entero.",
            "Main process. If you end it, the whole program closes.",
        ),
        _ if !p.windows.is_empty() => t(
            "Tiene una ventana abierta. Si lo cierras, se pierde lo que no esté guardado en ella.",
            "It has an open window. If you end it, anything unsaved in it is lost.",
        ),
        _ => "",
    };
    match what {
        "" => {
            tr!("Proceso de apoyo ({}). No sabemos qué hace; si lo cierras, el programa podría fallar." => "Helper process ({}). We don't know what it does; if you end it, the program might fail.", p.name)
        }
        w => w.into(),
    }
}

fn optional_services(running: &[Service], procs: &[Process]) -> Vec<OptionalServiceState> {
    let state = |(info, o): (usize, &kb::OptionalService)| {
        let s = running.iter().find(|s| s.name.eq_ignore_ascii_case(o.name))?;
        let alone = running.iter().filter(|x| x.pid == s.pid).count() == 1;
        let private = procs.iter().find(|p| alone && p.pid == s.pid).map(|p| p.private);
        Some(OptionalServiceState { info, private })
    };
    kb::OPTIONAL_SERVICES.iter().enumerate().filter_map(state).collect()
}

fn find_issues(apps: &[App], m: &MemoryStatus) -> Vec<Issue> {
    let mut out = Vec::new();
    let mut add = |severity, title: String, detail: String, fix, app_key: &str| {
        out.push(Issue { severity, title, detail, fix, app_key: app_key.into() })
    };

    if m.commit_pct() > 90.0 {
        add(
            Severity::Critical,
            t("Windows está a punto de quedarse sin memoria", "Windows is about to run out of memory").into(),
            tr!(
                "Está comprometido el {:.0} % del límite (RAM + archivo de paginación). Cierra ya los programas pesados." => "{:.0} % of the limit is committed (RAM + page file). Close heavy programs now.",
                m.commit_pct()
            ),
            Fix::GoOptimize,
            "",
        );
    } else if m.used_pct() > 88.0 {
        add(
            Severity::Warning,
            t("La RAM está casi llena", "RAM is almost full").into(),
            t(
                "Windows empieza a usar el disco como memoria y todo va más lento.",
                "Windows starts using the disk as memory and everything slows down.",
            )
            .into(),
            Fix::GoOptimize,
            "",
        );
    }
    if m.nonpaged > (2 * GB).max(m.total / 10) {
        add(
            Severity::Warning,
            t("Un driver podría estar acumulando memoria", "A driver may be piling up memory").into(),
            tr!(
                "El núcleo retiene {} que no puede liberar. Actualiza los drivers de red y gráfica, y reinicia el PC." => "The kernel holds {} it can't release. Update your network and graphics drivers and restart the PC.",
                human(m.nonpaged)
            ),
            Fix::None,
            "",
        );
    }

    for a in apps {
        let closable = a.safety != Safety::Protected;
        if a.impostor {
            add(
                Severity::Critical,
                tr!("«{}» puede no ser lo que dice" => "“{}” may not be what it claims", a.exe),
                t(
                    "Usa el nombre de un proceso de Windows, pero está en otra carpeta. Analízalo con tu antivirus.",
                    "It uses the name of a Windows process but is in another folder. Scan it with your antivirus.",
                )
                .into(),
                Fix::OpenLocation,
                &a.key,
            );
        } else if a.hung && closable {
            add(
                Severity::Warning,
                tr!("{} no responde" => "{} isn't responding", a.name),
                tr!("Está bloqueado y retiene {}. Espera un poco o fuerza su cierre." => "It's frozen and holding {}. Wait a bit or force it to close.", human(a.private)),
                Fix::ForceClose,
                &a.key,
            );
        } else if let Some(g) = a.leak {
            add(
                Severity::Warning,
                tr!("{} no para de crecer" => "{} keeps growing", a.name),
                tr!("Ha sumado {} en pocos minutos sin soltarlos: posible fuga de memoria." => "It added {} in a few minutes without releasing it: possible memory leak.", human(g)),
                if closable { Fix::Review } else { Fix::None },
                &a.key,
            );
        }
    }

    for a in apps.iter().filter(|a| a.quick_win() && a.private > 80 * MB).take(5) {
        let idle = match a.idle_secs {
            Some(s) if s >= 120 => tr!("Sin usar desde hace {} min." => "Unused for {} min.", s / 60),
            _ => t("Está en segundo plano.", "It's in the background.").into(),
        };
        add(
            Severity::Tip,
            tr!("Cierra {} y recupera {}" => "Close {} and get back {}", a.name, human(a.private)),
            format!("{idle} {}", a.what),
            Fix::CloseSafe,
            &a.key,
        );
    }
    let heavy = |a: &&App| {
        a.safety == Safety::Caution
            && !a.keep
            && a.leak.is_none()
            && !a.hung
            && !a.impostor
            // En plena llamada o con música no es momento de proponer nada, salvo pestañas.
            && (a.audio.is_none() || is_browser(&a.exe))
            && a.private > (m.total / 12).max(700 * MB)
    };
    for a in apps.iter().filter(heavy).take(3) {
        let n = a.members.len();
        add(
            Severity::Tip,
            tr!("{} usa {}" => "{} uses {}", a.name, human(a.private)),
            tr!(
                "Es el {:.0} % de tu RAM, en {n} {}. Revisa si necesitas todo lo que tiene abierto." => "That's {:.0} % of your RAM, in {n} {}. Check whether you need everything it has open.",
                ratio(a.private, m.total) * 100.0,
                if n == 1 { t("proceso", "process") } else { t("procesos", "processes") }
            ),
            Fix::Review,
            &a.key,
        );
    }
    out.sort_by_key(|i| i.severity);
    out
}

pub fn human(bytes: u64) -> String {
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else if bytes > 0 && bytes < MB {
        "<1 MB".into()
    } else {
        format!("{:.0} MB", bytes as f64 / MB as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(pid: u32, parent: u32, name: &str, created: i64) -> Process {
        Process { pid, parent, name: name.into(), created, path: format!(r"C:\Apps\{name}"), ..Default::default() }
    }

    #[test]
    fn webview_belongs_to_its_host() {
        let ps =
            [fake(1, 0, "host.exe", 10), fake(2, 1, "msedgewebview2.exe", 11), fake(3, 2, "msedgewebview2.exe", 12)];
        let map = ps.iter().map(|p| (p.pid, p)).collect();
        assert_eq!(owner(&ps[2], &map).pid, 1);
    }

    #[test]
    fn recycled_parent_pid_is_ignored() {
        let ps = [fake(1, 0, "otro.exe", 50), fake(2, 1, "msedgewebview2.exe", 11)];
        let map = ps.iter().map(|p| (p.pid, p)).collect();
        assert_eq!(owner(&ps[1], &map).pid, 2);
    }

    #[test]
    fn home_folder_names_the_program_not_its_subfolder() {
        let cases = [
            (r"C:\Program Files\Microsoft SQL Server\MSSQL16\Binn\sqlservr.exe", "Microsoft SQL Server"),
            (r"C:\Users\x\AppData\Local\Discord\app-1.0\Discord.exe", "Discord"),
            (r"C:\Users\x\AppData\Local\Programs\Thing\thing.exe", "Thing"),
            (r"D:\Tools\raro.exe", "Tools"),
        ];
        for (path, want) in cases {
            assert_eq!(home_folder(path).as_deref(), Some(want), "{path}");
        }
        assert_eq!(home_folder(r"C:\raro.exe"), None);
    }

    #[test]
    fn leak_needs_sustained_growth() {
        let series = |f: fn(u64) -> u64| (0..40).map(|i| f(i) * MB).collect::<VecDeque<u64>>();
        assert!(detect_leak(&series(|i| 300 + i * 15)).is_some());
        assert!(detect_leak(&series(|_| 900)).is_none());
        // Carga inicial fuerte y luego estable: no es una fuga.
        assert!(detect_leak(&series(|i| 200 + i.min(8) * 100)).is_none());
        // Dientes de sierra: el programa sí libera memoria.
        assert!(detect_leak(&series(|i| 300 + i * 10 + (i % 2) * 200)).is_none());
    }

    #[test]
    fn audio_survives_short_silences() {
        let (mut a, t) = (Analyzer::new(), Instant::now());
        let at = |s| t + Duration::from_secs(s);
        assert_eq!(a.hold_audio("x", None, t), None);
        assert_eq!(a.hold_audio("x", Some(Audio::Mic), t), Some(Audio::Mic));
        assert_eq!(a.hold_audio("x", Some(Audio::Open), at(10)), Some(Audio::Mic));
        assert_eq!(a.hold_audio("x", None, at(20)), Some(Audio::Mic));
        // Tras la espera manda lo que se ve ahora.
        assert_eq!(a.hold_audio("x", Some(Audio::Open), at(40)), Some(Audio::Open));
        assert_eq!(a.hold_audio("x", None, at(80)), None);
    }

    #[test]
    fn live_snapshot_is_consistent() {
        let s = Analyzer::new().snapshot();
        assert!(s.memory.total > GB && s.memory.used() < s.memory.total);
        assert!(s.apps.len() > 10);
        assert_eq!(s.app("win:svchost.exe").expect("svchost siempre existe").safety, Safety::Protected);
        assert!(s.programs_bytes + s.windows_bytes <= s.memory.total);
        assert!(s.quick_wins().all(|a| a.safety == Safety::Safe));
    }
}
