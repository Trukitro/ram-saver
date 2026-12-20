//! Registro de lo que hace la app: qué cerró, cuándo, quién lo pidió y cuánto recuperó.
//! Guarda también cómo volver a abrir cada programa. No sale del PC.

use crate::{
    clock,
    engine::{
        actions::Outcome,
        analyze::{App, MB},
    },
    store,
};
use std::{fs, io::Write, sync::Mutex};

const FILE: &str = "acciones.tsv";
const KEEP: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    User,
    Rule,
    Game,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Cerró un programa entero.
    Close,
    /// Todo lo demás: pestañas, procesos sueltos, modo eficiente, optimizar…
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub minute: u32,
    pub kind: Kind,
    pub origin: Origin,
    pub ok: bool,
    pub mb: u32,
    pub key: String,
    pub name: String,
    /// Ejecutable: para el icono.
    pub path: String,
    /// Con qué se vuelve a abrir; vacío si no se puede.
    pub launch: String,
    pub message: String,
}

/// Del más antiguo al más reciente.
static ENTRIES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

pub fn open() {
    let text = fs::read_to_string(store::dir().join(FILE)).unwrap_or_default();
    let mut all: Vec<Entry> = text.lines().filter_map(parse).collect();
    if all.len() > KEEP {
        all.drain(..all.len() - KEEP);
        let _ = store::write_atomic(FILE, all.iter().map(line).collect::<String>().as_bytes());
    }
    *ENTRIES.lock().unwrap() = all;
}

pub fn clear() {
    ENTRIES.lock().unwrap().clear();
    let _ = fs::remove_file(store::dir().join(FILE));
}

/// Copia del registro, de lo más reciente a lo más antiguo.
pub fn entries() -> Vec<Entry> {
    ENTRIES.lock().unwrap().iter().rev().cloned().collect()
}

pub fn closed(app: &App, launch: String, origin: Origin, freed: u64, outcome: &Outcome) {
    add(Entry {
        minute: clock::now(),
        kind: Kind::Close,
        origin,
        ok: outcome.ok,
        mb: (freed / MB) as u32,
        key: app.key.clone(),
        name: app.name.clone(),
        path: app.path.clone(),
        launch,
        message: outcome.message.clone(),
    });
}

pub fn note(name: &str, app: Option<&App>, origin: Origin, outcome: Outcome) -> Outcome {
    add(Entry {
        minute: clock::now(),
        kind: Kind::Other,
        origin,
        ok: outcome.ok,
        mb: 0,
        key: app.map(|a| a.key.clone()).unwrap_or_default(),
        name: name.into(),
        path: app.map(|a| a.path.clone()).unwrap_or_default(),
        launch: String::new(),
        message: outcome.message.clone(),
    });
    outcome
}

fn add(entry: Entry) {
    // Las pruebas cierran procesos de verdad: no deben aparecer en el registro del usuario.
    if cfg!(test) {
        return;
    }
    let file = fs::OpenOptions::new().create(true).append(true).open(store::dir().join(FILE));
    if let Ok(mut file) = file {
        let _ = file.write_all(line(&entry).as_bytes());
    }
    let mut all = ENTRIES.lock().unwrap();
    all.push(entry);
    if all.len() > KEEP {
        all.remove(0);
    }
}

fn line(e: &Entry) -> String {
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    let kind = if e.kind == Kind::Close { "cerrar" } else { "otro" };
    let origin = match e.origin {
        Origin::User => "usuario",
        Origin::Rule => "regla",
        Origin::Game => "juego",
    };
    let text = [&e.key, &e.name, &e.path, &e.launch, &e.message].map(|s| clean(s)).join("\t");
    format!("{}\t{kind}\t{origin}\t{}\t{}\t{text}\n", e.minute, e.ok as u8, e.mb)
}

fn parse(line: &str) -> Option<Entry> {
    let f: Vec<&str> = line.split('\t').collect();
    let &[minute, kind, origin, ok, mb, key, name, path, launch, message] = f.as_slice() else { return None };
    Some(Entry {
        minute: minute.parse().ok()?,
        kind: if kind == "cerrar" { Kind::Close } else { Kind::Other },
        origin: match origin {
            "regla" => Origin::Rule,
            "juego" => Origin::Game,
            _ => Origin::User,
        },
        ok: ok == "1",
        mb: mb.parse().ok()?,
        key: key.into(),
        name: name.into(),
        path: path.into(),
        launch: launch.into(),
        message: message.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_survive_a_round_trip() {
        let e = Entry {
            minute: 5,
            kind: Kind::Close,
            origin: Origin::Rule,
            ok: true,
            mb: 300,
            key: "app:x.exe".into(),
            name: "X".into(),
            path: r"C:\x\x.exe".into(),
            launch: String::new(),
            message: "X\tcerrado".into(),
        };
        let back = parse(line(&e).trim_end_matches('\n')).unwrap();
        assert_eq!(back.message, "X cerrado");
        assert_eq!(Entry { message: e.message.clone(), ..back }, e);
        assert_eq!(parse("5\tcerrar\tusuario"), None);
    }
}
