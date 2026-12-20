//! Reglas por programa: avisar, poner en modo eficiente o cerrar cuando usa demasiada
//! RAM o lleva rato sin usarse; y la lista de los que nunca se deben cerrar.

use crate::lang::{t, tr};
use crate::{
    clock,
    engine::{
        analyze::{App, MB, human},
        classify::Safety,
    },
    store,
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    sync::Mutex,
    time::{Duration, Instant},
};

const FILE: &str = "reglas.tsv";
/// La condición tiene que durar esto: un pico de un instante no cuenta.
const SUSTAIN: Duration = Duration::from_secs(30);
/// Descanso antes de volver a actuar sobre el mismo programa.
const PAUSE: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Action {
    #[default]
    None,
    Warn,
    Efficient,
    Close,
}

impl Action {
    pub fn from_code(i: i32) -> Self {
        [Action::None, Action::Warn, Action::Efficient, Action::Close][i.clamp(0, 3) as usize]
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Rule {
    pub key: String,
    pub name: String,
    pub path: String,
    /// Nunca cerrarlo ni sugerirlo.
    pub keep: bool,
    pub action: Action,
    /// Más de estos MB (0: da igual).
    pub mem_mb: u32,
    /// Sin usarse más de estos minutos (0: da igual).
    pub idle_min: u32,
}

impl Rule {
    /// Una regla sin condiciones actuaría siempre: no vale.
    fn acts(&self) -> bool {
        self.action != Action::None
            && (self.mem_mb > 0 || self.idle_min > 0)
            && !(self.keep && self.action == Action::Close)
    }

    /// «Cerrar si supera 1.0 GB y lleva 30 min sin usarse».
    pub fn describe(&self) -> String {
        let verb = match self.action {
            Action::Warn => t("Avisar", "Notify"),
            Action::Efficient => t("Modo eficiente", "Efficiency mode"),
            Action::Close => t("Cerrar", "Close"),
            Action::None => "",
        };
        let mut when = Vec::new();
        if self.mem_mb > 0 {
            when.push(tr!("supera {}" => "it uses over {}", human(self.mem_mb as u64 * MB)));
        }
        if self.idle_min > 0 {
            when.push(tr!("lleva {} sin usarse" => "it's unused for {}", clock::span(self.idle_min)));
        }
        let mut out = Vec::new();
        if self.keep {
            out.push(t("Nunca cerrar", "Never close").to_owned());
        }
        if self.acts() {
            out.push(tr!("{verb} si {}" => "{verb} if {}", when.join(t(" y ", " and "))));
        }
        out.join(" · ")
    }

    pub fn is_useful(&self) -> bool {
        self.keep || self.acts()
    }
}

static RULES: Mutex<Vec<Rule>> = Mutex::new(Vec::new());

pub fn open() {
    let text = fs::read_to_string(store::dir().join(FILE)).unwrap_or_default();
    *RULES.lock().unwrap() = text.lines().filter_map(parse).collect();
}

pub fn all() -> Vec<Rule> {
    RULES.lock().unwrap().clone()
}

pub fn get(key: &str) -> Option<Rule> {
    RULES.lock().unwrap().iter().find(|r| r.key == key).cloned()
}

pub fn kept() -> HashSet<String> {
    RULES.lock().unwrap().iter().filter(|r| r.keep).map(|r| r.key.clone()).collect()
}

/// Guarda la regla de un programa; si no hace nada, la quita.
pub fn set(rule: Rule) -> std::io::Result<()> {
    let mut rules = RULES.lock().unwrap();
    rules.retain(|r| r.key != rule.key);
    if rule.is_useful() {
        rules.push(rule);
    }
    rules.sort_by_key(|r| r.name.to_lowercase());
    store::write_atomic(FILE, rules.iter().map(line).collect::<String>().as_bytes())
}

fn line(r: &Rule) -> String {
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    let action = match r.action {
        Action::None => "nada",
        Action::Warn => "avisar",
        Action::Efficient => "eficiente",
        Action::Close => "cerrar",
    };
    let (key, name, path) = (clean(&r.key), clean(&r.name), clean(&r.path));
    format!("{key}\t{}\t{action}\t{}\t{}\t{name}\t{path}\n", r.keep as u8, r.mem_mb, r.idle_min)
}

fn parse(line: &str) -> Option<Rule> {
    let f: Vec<&str> = line.split('\t').collect();
    let &[key, keep, action, mem_mb, idle_min, name, path] = f.as_slice() else { return None };
    let rule = Rule {
        key: key.into(),
        name: name.into(),
        path: path.into(),
        keep: keep == "1",
        action: match action {
            "avisar" => Action::Warn,
            "eficiente" => Action::Efficient,
            "cerrar" => Action::Close,
            _ => Action::None,
        },
        mem_mb: mem_mb.parse().ok()?,
        idle_min: idle_min.parse().ok()?,
    };
    rule.is_useful().then_some(rule)
}

/// Decide qué reglas tocan en cada momento.
#[derive(Default)]
pub struct Watch {
    first_seen: HashMap<String, Instant>,
    since: HashMap<String, Instant>,
    acted: HashMap<String, Instant>,
}

impl Watch {
    pub fn check(&mut self, rules: &[Rule], apps: &[App], now: Instant) -> Vec<(Rule, App)> {
        let open: HashSet<&str> = apps.iter().map(|a| a.key.as_str()).collect();
        self.first_seen.retain(|k, _| open.contains(k.as_str()));
        let mut out = Vec::new();
        for rule in rules.iter().filter(|r| r.acts()) {
            let app = apps.iter().find(|a| a.key == rule.key);
            let seen = app.map(|_| *self.first_seen.entry(rule.key.clone()).or_insert(now));
            let Some(app) = app.filter(|a| applies(rule, a, seen.map_or(0, |s| now.duration_since(s).as_secs())))
            else {
                self.since.remove(&rule.key);
                continue;
            };
            let since = *self.since.entry(rule.key.clone()).or_insert(now);
            let resting = self.acted.get(&rule.key).is_some_and(|t| {
                // El modo eficiente dura hasta que el programa se cierra: basta con ponerlo una vez.
                let once = rule.action == Action::Efficient && seen.is_some_and(|s| s <= *t);
                once || now.duration_since(*t) < PAUSE
            });
            if now.duration_since(since) >= SUSTAIN && !resting {
                self.acted.insert(rule.key.clone(), now);
                out.push((rule.clone(), app.clone()));
            }
        }
        out
    }
}

fn applies(rule: &Rule, app: &App, seen_secs: u64) -> bool {
    // Nunca se toca lo protegido, lo que se está usando ni lo que suena o está en llamada.
    let untouchable = app.safety == Safety::Protected || app.foreground || app.audio.is_some();
    if untouchable && rule.action != Action::Warn {
        return false;
    }
    let heavy = rule.mem_mb == 0 || app.private > rule.mem_mb as u64 * MB;
    let idle = app.idle_secs.unwrap_or(seen_secs);
    let idle = rule.idle_min == 0 || !app.foreground && !app.busy && idle >= rule.idle_min as u64 * 60;
    heavy && idle
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(mb: u64) -> App {
        App {
            key: "app:x.exe".into(),
            private: mb * MB,
            safety: Safety::Caution,
            idle_secs: Some(0),
            ..Default::default()
        }
    }

    fn rule(action: Action, mem_mb: u32, idle_min: u32) -> Rule {
        Rule { key: "app:x.exe".into(), name: "X".into(), action, mem_mb, idle_min, ..Default::default() }
    }

    #[test]
    fn rules_wait_and_then_rest() {
        let (mut w, t) = (Watch::default(), Instant::now());
        let at = |s| t + Duration::from_secs(s);
        let rules = [rule(Action::Close, 1000, 0)];
        assert!(w.check(&rules, &[app(1500)], at(0)).is_empty());
        // Baja un momento: la cuenta vuelve a empezar.
        assert!(w.check(&rules, &[app(900)], at(20)).is_empty());
        assert!(w.check(&rules, &[app(1500)], at(40)).is_empty());
        assert!(w.check(&rules, &[app(1500)], at(60)).is_empty());
        assert_eq!(w.check(&rules, &[app(1500)], at(71)).len(), 1);
        assert!(w.check(&rules, &[app(1500)], at(200)).is_empty());
        assert_eq!(w.check(&rules, &[app(1500)], at(71 + 1801)).len(), 1);
    }

    #[test]
    fn never_touches_what_is_in_use() {
        let close = rule(Action::Close, 0, 10);
        let idle = App { idle_secs: Some(700), ..app(50) };
        assert!(applies(&close, &idle, 0));
        assert!(!applies(&close, &App { foreground: true, ..idle.clone() }, 0));
        assert!(!applies(&close, &App { busy: true, ..idle.clone() }, 0));
        assert!(!applies(&close, &App { safety: Safety::Protected, ..idle.clone() }, 0));
        // Sin ventana, cuenta desde que lo vimos por primera vez.
        assert!(!applies(&close, &App { idle_secs: None, ..app(50) }, 60));
        assert!(applies(&close, &App { idle_secs: None, ..app(50) }, 900));
    }

    #[test]
    fn useless_rules_are_not_kept() {
        assert!(!rule(Action::Close, 0, 0).is_useful());
        assert!(!Rule { keep: true, ..rule(Action::Close, 500, 0) }.acts());
        let r = Rule { path: r"C:\x.exe".into(), ..rule(Action::Warn, 500, 30) };
        assert_eq!(parse(line(&r).trim_end_matches('\n')), Some(r));
        assert_eq!(rule(Action::Close, 1024, 90).describe(), "Cerrar si supera 1.0 GB y lleva 1 h 30 min sin usarse");
        assert_eq!(parse("app:x.exe\t0\tcerrar\t0\t0\tX\t"), None);
    }
}
