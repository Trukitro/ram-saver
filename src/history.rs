//! Historial de uso de RAM: un punto por minuto del último día y uno cada diez
//! minutos del último mes.
//!
//! Se guarda en un archivo de texto al que solo se añaden líneas; al abrir la app se
//! resume lo antiguo. Ocupa menos de 1 MB y nunca sale del PC.

use crate::{
    engine::analyze::{App, MB},
    store,
};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap},
    fs,
    io::Write,
    sync::Mutex,
};

const FILE: &str = "historial.tsv";
pub const DAY: u32 = 24 * 60;
const KEEP: u32 = 30 * DAY;
/// Resolución de lo que tiene más de un día.
const COARSE: u32 = 10;
const APPS_PER_SAMPLE: usize = 16;
const MIN_APP: u64 = 50 * MB;

#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub minute: u32,
    /// Minutos que resume.
    pub span: u32,
    /// Porcentaje medio y máximo.
    pub avg: f32,
    pub peak: f32,
    /// Programas que más usaban: índice de nombre y MB.
    pub apps: Vec<(u16, u32)>,
}

#[derive(Default)]
pub struct History {
    samples: Vec<Sample>,
    /// Clave y nombre de cada programa visto.
    names: Vec<(String, String)>,
    index: HashMap<String, u16>,
    saving: bool,
}

static HISTORY: Mutex<Option<History>> = Mutex::new(None);

pub fn with<T>(f: impl FnOnce(&History) -> T) -> Option<T> {
    HISTORY.lock().unwrap().as_ref().map(f)
}

/// Lee lo guardado, resume lo antiguo y deja el archivo compacto.
pub fn open(saving: bool) {
    let text = fs::read_to_string(store::dir().join(FILE)).unwrap_or_default();
    let mut h = History::parse(&text, crate::clock::now());
    h.saving = saving;
    if saving && !text.is_empty() {
        let _ = store::write_atomic(FILE, h.serialize().as_bytes());
    }
    *HISTORY.lock().unwrap() = Some(h);
}

pub fn set_saving(on: bool) {
    if let Some(h) = HISTORY.lock().unwrap().as_mut() {
        h.saving = on;
        if on {
            let _ = store::write_atomic(FILE, h.serialize().as_bytes());
        }
    }
}

pub fn clear() {
    if let Some(h) = HISTORY.lock().unwrap().as_mut() {
        *h = History { saving: h.saving, ..Default::default() };
    }
    let _ = fs::remove_file(store::dir().join(FILE));
}

/// Junta las lecturas de cada minuto; al cambiar de minuto las guarda.
#[derive(Default)]
pub struct Recorder {
    minute: u32,
    readings: Vec<f32>,
}

impl Recorder {
    pub fn add(&mut self, minute: u32, pct: f32, apps: &[App]) {
        if minute != self.minute && !self.readings.is_empty() {
            let avg = self.readings.iter().sum::<f32>() / self.readings.len() as f32;
            let peak = self.readings.iter().copied().fold(0.0, f32::max);
            if let Some(h) = HISTORY.lock().unwrap().as_mut() {
                h.push(self.minute, avg, peak, apps);
            }
            self.readings.clear();
        }
        self.minute = minute;
        self.readings.push(pct);
    }
}

impl History {
    fn name(&mut self, key: &str, name: &str) -> u16 {
        if let Some(&i) = self.index.get(key) {
            return i;
        }
        let i = self.names.len().min(u16::MAX as usize) as u16;
        self.names.push((key.to_owned(), name.to_owned()));
        self.index.insert(key.to_owned(), i);
        i
    }

    fn push(&mut self, minute: u32, avg: f32, peak: f32, apps: &[App]) {
        let known = self.names.len();
        let mut top: Vec<&App> = apps.iter().filter(|a| a.private >= MIN_APP).collect();
        top.sort_by_key(|a| Reverse(a.private));
        top.truncate(APPS_PER_SAMPLE);
        let apps = top.iter().map(|a| (self.name(&a.key, &a.name), (a.private / MB) as u32)).collect();
        let sample = Sample { minute, span: 1, avg, peak, apps };
        if self.saving {
            let mut text = String::new();
            self.names[known..].iter().for_each(|n| name_line(&mut text, n));
            sample_line(&mut text, &sample);
            let file = fs::OpenOptions::new().create(true).append(true).open(store::dir().join(FILE));
            if let Ok(mut file) = file {
                let _ = file.write_all(text.as_bytes());
            }
        }
        self.samples.push(sample);
        // La app puede estar semanas abierta: se resume también en marcha, una vez por hora.
        if minute.is_multiple_of(60) {
            self.samples = compact(std::mem::take(&mut self.samples), minute);
        }
    }

    fn parse(text: &str, now: u32) -> Self {
        let mut h = History::default();
        for line in text.lines() {
            let mut f = line.split('\t');
            match f.next() {
                Some("@") => {
                    if let (Some(key), Some(name)) = (f.next(), f.next()) {
                        h.index.insert(key.to_owned(), h.names.len() as u16);
                        h.names.push((key.to_owned(), name.to_owned()));
                    }
                }
                Some(minute) => h.samples.extend(parse_sample(minute, f, h.names.len())),
                None => {}
            }
        }
        h.samples.retain(|s| s.minute <= now);
        h.samples.sort_by_key(|s| s.minute);
        h.samples = compact(std::mem::take(&mut h.samples), now);
        h
    }

    fn serialize(&self) -> String {
        let mut out = String::with_capacity(self.samples.len() * 96);
        self.names.iter().for_each(|n| name_line(&mut out, n));
        self.samples.iter().for_each(|s| sample_line(&mut out, s));
        out
    }

    pub fn since(&self, minute: u32) -> &[Sample] {
        &self.samples[self.samples.partition_point(|s| s.minute < minute)..]
    }

    pub fn app_id(&self, key: &str) -> Option<u16> {
        self.index.get(key).copied()
    }

    pub fn app_name(&self, i: u16) -> &str {
        self.names.get(i as usize).map_or("", |n| &n.1)
    }

    pub fn app_key(&self, i: u16) -> &str {
        self.names.get(i as usize).map_or("", |n| &n.0)
    }
}

/// Los nombres se numeran por orden de aparición en el archivo.
fn name_line(out: &mut String, (key, name): &(String, String)) {
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    *out += &format!("@\t{}\t{}\n", clean(key), clean(name));
}

fn sample_line(out: &mut String, s: &Sample) {
    let apps: Vec<String> = s.apps.iter().map(|(i, mb)| format!("{i}:{mb}")).collect();
    *out += &format!("{}\t{}\t{:.1}\t{:.1}\t{}\n", s.minute, s.span, s.avg, s.peak, apps.join(" "));
}

/// Una línea a medias (corte de luz) se ignora.
fn parse_sample<'a>(minute: &str, mut f: impl Iterator<Item = &'a str>, names: usize) -> Option<Sample> {
    let minute = minute.parse().ok()?;
    let span = f.next()?.parse().ok().filter(|s| (1..=COARSE).contains(s))?;
    let pct = |s: &str| s.parse::<f32>().ok().filter(|p| (0.0..=100.0).contains(p));
    let (avg, peak) = (pct(f.next()?)?, pct(f.next()?)?);
    let pair = |p: &str| {
        let (i, mb) = p.split_once(':')?;
        Some((i.parse::<u16>().ok().filter(|&i| (i as usize) < names)?, mb.parse().ok()?))
    };
    Some(Sample { minute, span, avg, peak, apps: f.next()?.split_whitespace().filter_map(pair).collect() })
}

/// Olvida lo de hace más de un mes y resume lo de hace más de un día.
fn compact(samples: Vec<Sample>, now: u32) -> Vec<Sample> {
    let (old, recent) = (now.saturating_sub(KEEP), now.saturating_sub(DAY));
    let mut groups: BTreeMap<u32, Vec<Sample>> = BTreeMap::new();
    let mut fine = Vec::new();
    for s in samples.into_iter().filter(|s| s.minute >= old) {
        if s.minute >= recent {
            fine.push(s);
        } else {
            groups.entry(s.minute / COARSE).or_default().push(s);
        }
    }
    let mut out: Vec<Sample> = groups.into_values().filter_map(|g| merge(&g)).collect();
    out.append(&mut fine);
    out
}

/// Resume varios puntos: medias ponderadas por duración y el máximo real.
pub fn merge(group: &[Sample]) -> Option<Sample> {
    let first = group.first()?;
    if group.len() == 1 {
        return Some(first.clone());
    }
    let minutes: u32 = group.iter().map(|s| s.span).sum();
    let mut apps: HashMap<u16, u64> = HashMap::new();
    for s in group {
        s.apps.iter().for_each(|&(i, mb)| *apps.entry(i).or_default() += mb as u64 * s.span as u64);
    }
    let mut apps: Vec<(u16, u32)> = apps.into_iter().map(|(i, t)| (i, (t / minutes as u64) as u32)).collect();
    apps.sort_by_key(|a| (Reverse(a.1), a.0));
    apps.truncate(APPS_PER_SAMPLE);
    Some(Sample {
        minute: first.minute,
        span: minutes.min(COARSE),
        avg: group.iter().map(|s| s.avg * s.span as f32).sum::<f32>() / minutes as f32,
        peak: group.iter().map(|s| s.peak).fold(0.0, f32::max),
        apps,
    })
}

/// Fuga lenta: horas creciendo sin soltar nada. Devuelve los MB que creció y en cuántos minutos.
///
/// Se mira el mínimo de cada media hora, que es lo que el programa ya no devuelve.
pub fn slow_leak(uses: &[(u32, u32)]) -> Option<(u32, u32)> {
    const STEP: u32 = 30;
    let last = uses.last()?.0;
    // Solo el último tramo seguido: si el programa se cerró, la cuenta empieza de nuevo.
    let gap = uses.windows(2).rposition(|w| w[1].0 > w[0].0 + STEP).map_or(0, |i| i + 1);
    let lows: Vec<u32> = uses[gap..]
        .chunk_by(|a, b| (last - a.0) / STEP == (last - b.0) / STEP)
        .filter_map(|c| c.iter().map(|u| u.1).min())
        .collect();
    let (first, end) = (*lows.first()?, *lows.last()?);
    let growth = end.checked_sub(first)?;
    let rising = lows.windows(2).filter(|w| w[1] > w[0]).count();
    let late = end.saturating_sub(lows[lows.len() / 2]);
    let steady = lows.len() >= 6 && rising * 100 >= (lows.len() - 1) * 85 && late * 3 > growth;
    (steady && growth > 300 && growth * 2 > first).then(|| (growth, last - uses[gap].0))
}

/// Rato seguido por encima del límite.
#[derive(Clone, Debug, PartialEq)]
pub struct Episode {
    pub start: u32,
    pub minutes: u32,
    pub peak: f32,
    pub peak_at: u32,
    /// El programa que más usaba en el peor momento.
    pub top: Option<(u16, u32)>,
}

pub fn episodes(samples: &[Sample], limit: f32) -> Vec<Episode> {
    /// Bajadas más cortas que esto no separan un episodio en dos.
    const JOIN: u32 = 15;
    let mut out: Vec<Episode> = Vec::new();
    for s in samples.iter().filter(|s| s.peak >= limit) {
        let end = s.minute + s.span;
        match out.last_mut().filter(|e| s.minute <= e.start + e.minutes + JOIN) {
            Some(e) => {
                e.minutes = end - e.start;
                if s.peak > e.peak {
                    e.peak = s.peak;
                    e.peak_at = s.minute;
                    e.top = s.apps.first().copied();
                }
            }
            None => out.push(Episode {
                start: s.minute,
                minutes: s.span,
                peak: s.peak,
                peak_at: s.minute,
                top: s.apps.first().copied(),
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(minute: u32, pct: f32) -> Sample {
        Sample { minute, span: 1, avg: pct, peak: pct + 1.0, apps: vec![(0, 1000)] }
    }

    #[test]
    fn survives_a_round_trip_and_a_broken_line() {
        let mut h = History::default();
        h.name("app:chrome.exe", "Google\tChrome");
        h.samples = vec![sample(100, 40.0), sample(101, 41.5)];
        let text = h.serialize() + "102\t1\t50";
        let back = History::parse(&text, 200);
        assert_eq!(back.samples, h.samples);
        assert_eq!(back.app_name(0), "Google Chrome");
        assert_eq!(back.app_key(0), "app:chrome.exe");
    }

    #[test]
    fn old_samples_are_summarised_and_very_old_ones_forgotten() {
        let now = 100 * DAY;
        let mut all = vec![sample(now - KEEP - 5, 90.0)];
        all.extend((0..20).map(|i| sample(now - 3 * DAY + i, if i == 4 { 80.0 } else { 30.0 })));
        all.extend((0..5).map(|i| sample(now - 10 + i, 50.0)));
        let out = compact(all, now);
        assert_eq!(out.len(), 2 + 5);
        assert_eq!((out[0].span, out[0].peak), (10, 81.0));
        assert!((out[0].avg - 35.0).abs() < 0.01);
        assert_eq!(out[0].apps, [(0, 1000)]);
        // Resumir otra vez no cambia nada.
        assert_eq!(compact(out.clone(), now), out);
    }

    #[test]
    fn slow_leaks_need_hours_of_steady_growth() {
        let run = |f: &dyn Fn(u32) -> u32| (0..300).map(|m| (m, f(m))).collect::<Vec<_>>();
        assert!(slow_leak(&run(&|m| 400 + m * 3)).is_some_and(|(mb, min)| mb > 700 && min == 299));
        // Carga al abrir y luego se queda igual; sube y baja; crece muy poco.
        assert_eq!(slow_leak(&run(&|m| 400 + m.min(60) * 20)), None);
        assert_eq!(slow_leak(&run(&|m| 900 + (m % 90) * 10)), None);
        assert_eq!(slow_leak(&run(&|m| 400 + m / 3)), None);
        // Un cierre por medio reinicia la cuenta.
        let mut cut = run(&|m| 400 + m * 3);
        cut.retain(|u| !(150..200).contains(&u.0));
        assert_eq!(slow_leak(&cut), None);
        assert_eq!(slow_leak(&[]), None);
    }

    #[test]
    fn nearby_peaks_are_one_episode() {
        let mut s: Vec<Sample> = (0..10).map(|i| sample(i, 90.0)).collect();
        s.extend((20..25).map(|i| sample(i, 95.0)));
        s.extend((200..203).map(|i| sample(i, 88.0)));
        let e = episodes(&s, 85.0);
        assert_eq!(e.iter().map(|e| (e.start, e.minutes, e.peak)).collect::<Vec<_>>(), [(0, 25, 96.0), (200, 3, 89.0)]);
    }
}
