//! Modo juego: al abrir un juego cierra o frena lo que el usuario eligió y al salir lo
//! deja todo como estaba.
//!
//! Lo que hay que restaurar se guarda en disco según se va cerrando: si la app o el PC
//! se apagan a mitad de partida, se restaura la próxima vez.

use crate::lang::{t, tr};
use crate::{
    engine::{
        actions::{self, Outcome},
        analyze::App,
        classify::Safety,
        kb, startup,
    },
    journal::{self, Origin},
    store,
};
use std::{
    collections::HashSet,
    fs,
    sync::Mutex,
    time::{Duration, Instant},
};

const FILE: &str = "juego.tsv";
const SESSION: &str = "juego-en-curso.tsv";
/// Muchos juegos se reinician al arrancar (lanzador, antitrampas): se espera antes de darlo por cerrado.
const GRACE: Duration = Duration::from_secs(20);
const LIBRARIES: &[&str] = &[
    r"\steamapps\common\",
    r"\epic games\",
    r"\gog games\",
    r"\gog galaxy\games\",
    r"\xboxgames\",
    r"\riot games\",
    r"\ubisoft game launcher\games\",
    r"\ea games\",
    r"\origin games\",
];
const LAUNCHERS: &[&str] = &[r"\epic games\launcher\", r"\riot games\riot client\"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    /// Cerrar al jugar.
    Close,
    /// Poner en modo eficiente al jugar.
    Slow,
    /// Juegos añadidos a mano.
    Games,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub list: List,
    pub key: String,
    pub name: String,
    pub path: String,
}

static PICKS: Mutex<Vec<Pick>> = Mutex::new(Vec::new());
/// Lo que hay que deshacer. El cerrojo hace además que no se crucen una entrada y una salida.
static UNDO: Mutex<Vec<Undo>> = Mutex::new(Vec::new());

#[derive(Clone, Debug, PartialEq)]
struct Undo {
    key: String,
    name: String,
    /// Con qué se reabre; vacío si solo se frenó.
    launch: String,
}

fn clean(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

pub fn open() {
    let read = |file| fs::read_to_string(store::dir().join(file)).unwrap_or_default();
    *PICKS.lock().unwrap() = read(FILE).lines().filter_map(parse_pick).collect();
    *UNDO.lock().unwrap() = read(SESSION)
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t').map(str::to_owned);
            Some(Undo { key: f.next()?, name: f.next()?, launch: f.next()? })
        })
        .collect();
}

pub fn picks(list: List) -> Vec<Pick> {
    PICKS.lock().unwrap().iter().filter(|p| p.list == list).cloned().collect()
}

pub fn set_picks(list: List, chosen: Vec<Pick>) -> std::io::Result<()> {
    let mut all = PICKS.lock().unwrap();
    all.retain(|p| p.list != list);
    // Un programa no puede cerrarse y frenarse a la vez: manda lo último elegido.
    if list != List::Games {
        all.retain(|p| p.list == List::Games || !chosen.iter().any(|c| c.key == p.key));
    }
    all.extend(chosen);
    store::write_atomic(FILE, all.iter().map(pick_line).collect::<String>().as_bytes())
}

fn pick_line(p: &Pick) -> String {
    let list = match p.list {
        List::Close => "cerrar",
        List::Slow => "frenar",
        List::Games => "juego",
    };
    format!("{list}\t{}\t{}\t{}\n", clean(&p.key), clean(&p.name), clean(&p.path))
}

fn parse_pick(line: &str) -> Option<Pick> {
    let mut f = line.split('\t');
    let list = match f.next()? {
        "cerrar" => List::Close,
        "frenar" => List::Slow,
        "juego" => List::Games,
        _ => return None,
    };
    Some(Pick { list, key: f.next()?.into(), name: f.next()?.into(), path: f.next()?.into() })
}

fn is_game(app: &App, mine: &HashSet<String>, known: &HashSet<String>) -> bool {
    if mine.contains(&app.key) {
        return true;
    }
    let path = app.path.to_lowercase();
    // Steam también instala programas que no son juegos: los conocidos se descartan.
    !app.windows
        && kb::find(&app.exe).is_none()
        && !LAUNCHERS.iter().any(|l| path.contains(l))
        && (known.contains(&path) || LIBRARIES.iter().any(|l| path.contains(l)))
}

#[derive(Debug, PartialEq)]
pub enum Change {
    Started(String),
    Ended,
}

/// Sigue si hay un juego abierto.
#[derive(Default)]
pub struct Watch {
    playing: Option<(String, Instant)>,
    known: HashSet<String>,
    known_read: Option<Instant>,
    checked_leftovers: bool,
}

impl Watch {
    pub fn check(&mut self, apps: &[App], now: Instant) -> Option<Change> {
        if self.known_read.is_none_or(|t| now.duration_since(t) > Duration::from_secs(60)) {
            self.known = startup::known_games().into_iter().map(|p| p.to_lowercase()).collect();
            self.known_read = Some(now);
        }
        let mine = picks(List::Games).into_iter().map(|p| p.key).collect();
        let leftovers = !std::mem::replace(&mut self.checked_leftovers, true) && !UNDO.lock().unwrap().is_empty();
        self.step(apps, now, &mine, leftovers)
    }

    fn step(&mut self, apps: &[App], now: Instant, mine: &HashSet<String>, leftovers: bool) -> Option<Change> {
        if let Some((key, seen)) = &mut self.playing {
            if apps.iter().any(|a| a.key == *key) {
                *seen = now;
            } else if now.duration_since(*seen) > GRACE {
                self.playing = None;
                return Some(Change::Ended);
            }
            return None;
        }
        // Quedó algo sin restaurar: si el juego sigue abierto se retoma la partida; si no, se restaura.
        if leftovers {
            let game = apps.iter().find(|a| !a.hwnds.is_empty() && is_game(a, mine, &self.known));
            self.playing = game.map(|g| (g.key.clone(), now));
            return game.is_none().then_some(Change::Ended);
        }
        let game = apps.iter().find(|a| a.foreground && !a.hwnds.is_empty() && is_game(a, mine, &self.known))?;
        self.playing = Some((game.key.clone(), now));
        Some(Change::Started(game.key.clone()))
    }
}

fn save(undo: &[Undo]) {
    if undo.is_empty() {
        let _ = fs::remove_file(store::dir().join(SESSION));
        return;
    }
    let line = |u: &Undo| format!("{}\t{}\t{}\n", clean(&u.key), clean(&u.name), clean(&u.launch));
    let _ = store::write_atomic(SESSION, undo.iter().map(line).collect::<String>().as_bytes());
}

/// Se respeta lo que suena, está en llamada, lanzó el juego o no se debe cerrar nunca.
fn can_touch(app: &App, game: &str) -> bool {
    app.key != game
        && app.safety != Safety::Protected
        && app.audio.is_none()
        && !app.foreground
        && !app.has_guest
        && !app.keep
}

/// Cierra y frena lo elegido. `slowed` son los que ya estaban en modo eficiente.
pub fn enter(game: &str, apps: &[App], slowed: &HashSet<String>) -> Vec<String> {
    let mut undo = UNDO.lock().unwrap();
    let (close, slow) = (picks(List::Close), picks(List::Slow));
    let mut now_slow = Vec::new();
    for app in apps.iter().filter(|a| can_touch(a, game)) {
        let mut item = Undo { key: app.key.clone(), name: app.name.clone(), launch: String::new() };
        if close.iter().any(|p| p.key == app.key) {
            item.launch = actions::launcher(app);
            if actions::close(app, false, Origin::Game).ok && !item.launch.is_empty() {
                undo.push(item);
                save(&undo);
            }
        } else if slow.iter().any(|p| p.key == app.key)
            && !slowed.contains(&app.key)
            && journal::note(&app.name, Some(app), Origin::Game, actions::set_efficiency(app, true)).ok
        {
            now_slow.push(app.key.clone());
            undo.push(item);
            save(&undo);
        }
    }
    now_slow
}

/// Deja todo como estaba. Devuelve lo que hizo y las claves que dejan de estar frenadas.
pub fn leave(apps: &[App]) -> (Option<Outcome>, Vec<String>) {
    let mut undo = UNDO.lock().unwrap();
    let (mut opened, mut failed, mut freed) = (Vec::new(), Vec::new(), Vec::new());
    for item in undo.drain(..) {
        let running = apps.iter().find(|a| a.key == item.key);
        match (item.launch.is_empty(), running) {
            (true, Some(app)) => {
                journal::note(&app.name, Some(app), Origin::Game, actions::set_efficiency(app, false));
                freed.push(item.key);
            }
            (false, None) if actions::launch(&item.name, &item.launch).ok => opened.push(item.name),
            (false, None) => failed.push(item.name),
            _ => {}
        }
    }
    save(&undo);
    let outcome = match (opened.is_empty(), failed.is_empty()) {
        (true, true) => (!freed.is_empty())
            .then(|| actions::done(t("Todo vuelve a su velocidad normal.", "Everything is back to normal speed."))),
        (false, true) => Some(actions::done(tr!("Se reabrió: {}." => "Reopened: {}.", opened.join(", ")))),
        _ => Some(actions::failed(tr!("No se pudo reabrir: {}." => "Couldn't reopen: {}.", failed.join(", ")))),
    };
    (outcome, freed)
}

/// Cuántos programas están cerrados o frenados por la partida. Sin esperar si hay trabajo en curso.
pub fn held() -> Option<usize> {
    UNDO.try_lock().ok().map(|u| u.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(key: &str, path: &str) -> App {
        App {
            key: key.into(),
            exe: key.into(),
            path: path.into(),
            hwnds: vec![1],
            foreground: true,
            safety: Safety::Caution,
            ..Default::default()
        }
    }

    #[test]
    fn recognises_games_but_not_tools() {
        let none = HashSet::new();
        let is = |key: &str, path: &str| is_game(&app(key, path), &none, &none);
        assert!(is("hades.exe", r"D:\SteamLibrary\steamapps\common\Hades\hades.exe"));
        assert!(!is("wallpaper64.exe", r"D:\SteamLibrary\steamapps\common\wallpaper_engine\wallpaper64.exe"));
        assert!(!is("epicgameslauncher.exe", r"C:\Program Files\Epic Games\Launcher\Portal\EpicGamesLauncher.exe"));
        assert!(!is("editor.exe", r"C:\Tools\editor.exe"));
        let known = HashSet::from([r"c:\tools\editor.exe".to_owned()]);
        assert!(is_game(&app("editor.exe", r"C:\Tools\Editor.exe"), &none, &known));
    }

    #[test]
    fn a_game_starts_once_and_ends_after_a_pause() {
        let game = app("hades.exe", r"D:\steamapps\common\Hades\hades.exe");
        let hidden = App { foreground: false, ..game.clone() };
        let (mut w, none, t) = (Watch::default(), HashSet::new(), Instant::now());
        let at = |s| t + Duration::from_secs(s);
        assert_eq!(w.step(std::slice::from_ref(&hidden), at(0), &none, false), None);
        assert_eq!(w.step(std::slice::from_ref(&game), at(2), &none, false), Some(Change::Started("hades.exe".into())));
        assert_eq!(w.step(&[hidden], at(4), &none, false), None);
        assert_eq!(w.step(&[], at(10), &none, false), None);
        assert_eq!(w.step(&[game], at(12), &none, false), None);
        assert_eq!(w.step(&[], at(40), &none, false), Some(Change::Ended));
        assert_eq!(w.step(&[], at(60), &none, false), None);
        // Tras un corte con cosas pendientes y sin juego: se restaura.
        assert_eq!(Watch::default().step(&[], at(0), &none, true), Some(Change::Ended));
    }

    #[test]
    fn leaves_alone_what_matters() {
        let a = App { foreground: false, ..app("x.exe", "") };
        assert!(can_touch(&a, "juego.exe"));
        assert!(!can_touch(&a, "x.exe"));
        assert!(!can_touch(&App { keep: true, ..a.clone() }, "juego.exe"));
        assert!(!can_touch(&App { has_guest: true, ..a.clone() }, "juego.exe"));
        assert!(!can_touch(&App { safety: Safety::Protected, ..a }, "juego.exe"));
    }
}
