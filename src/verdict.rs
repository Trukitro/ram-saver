//! ¿Hace falta más RAM? Se responde con el uso real guardado, no con el de ahora mismo.

use crate::lang::{t, tr};
use crate::{clock, engine::modules::Board, history::Sample};

/// Con menos horas que estas cualquier respuesta sería una corazonada.
pub const ENOUGH: u32 = 10 * 60;
/// Tramos del gráfico, en porcentaje de RAM en uso.
pub const BANDS: [(f32, &str); 5] =
    [(50.0, "Menos del 50 %"), (70.0, "50 a 70 %"), (85.0, "70 a 85 %"), (95.0, "85 a 95 %"), (101.0, "Más del 95 %")];
/// Tamaños que se venden, en GB.
const SIZES: &[u64] = &[8, 12, 16, 24, 32, 48, 64, 96, 128, 192, 256];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    Unknown,
    No,
    Tight,
    Yes,
}

#[derive(Debug, PartialEq)]
pub struct Verdict {
    pub need: Need,
    pub title: String,
    pub why: String,
    /// Qué hacer con los módulos.
    pub how: String,
    /// Parte del tiempo en cada tramo, de 0 a 1.
    pub bands: [f32; 5],
}

pub fn judge(samples: &[Sample], total_mb: u64, board: &Board) -> Verdict {
    let minutes: u32 = samples.iter().map(|s| s.span).sum();
    let mut bands = [0.0; 5];
    for s in samples {
        let i = BANDS.iter().position(|b| s.avg < b.0).unwrap_or(4);
        bands[i] += s.span as f32 / minutes.max(1) as f32;
    }
    let share = |limit: f32| {
        samples.iter().filter(|s| s.avg >= limit).map(|s| s.span).sum::<u32>() as f32 / minutes.max(1) as f32
    };
    let (full, high) = (share(90.0), share(80.0));
    let busy = percentile(samples, minutes, 0.95);
    let gb = (total_mb as f32 / 1024.0).round() as u64;
    let facts = tr!(
        "En {} de uso, el 95 % del tiempo estuviste por debajo del {busy:.0} %. Pasaste del 90 % durante el {:.0} % del tiempo." => "In {} of use, you stayed below {busy:.0} % for 95 % of the time. You went over 90 % for {:.0} % of the time.",
        clock::span(minutes / 60 * 60),
        full * 100.0
    );
    let wanted = suggest(total_mb, busy, board.max_mb);

    let need = match () {
        _ if minutes < ENOUGH => Need::Unknown,
        _ if full >= 0.05 => Need::Yes,
        _ if high >= 0.10 => Need::Tight,
        _ => Need::No,
    };
    let (title, why) = match need {
        Need::Unknown => (
            t("Aún no lo sé", "I don't know yet").into(),
            tr!(
                "Llevo {} de datos y necesito {}. Deja RAM Saver en la bandeja unos días." => "I have {} of data and need {}. Leave RAM Saver in the tray for a few days.",
                clock::span(minutes),
                clock::span(ENOUGH)
            ),
        ),
        Need::No => (tr!("No: con {gb} GB te sobra" => "No: {gb} GB is plenty"), facts),
        Need::Tight => (
            tr!("Vas justo con {gb} GB" => "{gb} GB is a tight fit"),
            tr!("{facts} Te basta con cerrar lo que no uses, pero si te molesta a menudo, ampliar se notaría." => "{facts} Closing what you don't use is enough, but if it bothers you often, an upgrade would be noticeable."),
        ),
        Need::Yes => (
            match wanted {
                Some(w) => tr!("Sí: te irían bien {w} GB" => "Yes: {w} GB would suit you"),
                None => t("Sí, te falta RAM", "Yes, you're short on RAM").into(),
            },
            facts,
        ),
    };
    Verdict { need, title, why, how: how(board, gb, wanted, need), bands }
}

/// El valor por debajo del cual estuvo esa parte del tiempo.
fn percentile(samples: &[Sample], minutes: u32, part: f32) -> f32 {
    let mut all: Vec<(f32, u32)> = samples.iter().map(|s| (s.avg, s.span)).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut left = minutes as f32 * part;
    for (pct, span) in all {
        left -= span as f32;
        if left <= 0.0 {
            return pct;
        }
    }
    0.0
}

/// Primer tamaño con el que los ratos cargados se quedarían en torno al 70 %.
fn suggest(total_mb: u64, busy: f32, max_mb: u64) -> Option<u64> {
    let needed = total_mb as f32 * busy / 100.0 / 0.72 / 1024.0;
    let gb = (total_mb as f32 / 1024.0).round() as u64;
    SIZES.iter().copied().find(|&s| s > gb && s as f32 >= needed).filter(|&s| max_mb == 0 || s * 1024 <= max_mb)
}

fn how(board: &Board, gb: u64, wanted: Option<u64>, need: Need) -> String {
    let free = board.free();
    let Some(module) = board.slots.iter().find(|s| s.mb > 0) else { return String::new() };
    let like = match (module.kind, module.speed) {
        ("", 0) => t("iguales a los que ya tienes", "identical to the ones you have").into(),
        (kind, 0) => tr!("{kind} como los que ya tienes" => "{kind} like the ones you have"),
        (kind, speed) => {
            tr!("{kind} a {speed} MT/s, como los que ya tienes" => "{kind} at {speed} MT/s, like the ones you have")
        }
    };
    let intro = if matches!(need, Need::Yes | Need::Tight) {
        ""
    } else {
        t("Si algún día amplías: ", "If you ever upgrade: ")
    };
    let text = if board.soldered() && free == 0 {
        t(
            "la memoria va soldada a la placa y no se puede ampliar.",
            "the memory is soldered to the board and can't be upgraded.",
        )
        .to_owned()
    } else if board.max_mb > 0 && gb * 1024 >= board.max_mb {
        t("ya tienes el máximo que admite tu placa.", "you already have the maximum your board supports.").to_owned()
    } else if free > 0 {
        let slots = if free == 1 {
            t("una ranura libre", "one free slot").into()
        } else {
            tr!("{free} ranuras libres" => "{free} free slots")
        };
        tr!("tienes {slots}. Puedes añadir módulos {like}." => "you have {slots}. You can add modules: {like}.")
    } else {
        let target = wanted.map(|w| tr!(" para llegar a {w} GB" => " to reach {w} GB")).unwrap_or_default();
        tr!("las {} ranuras están ocupadas: hay que sustituir módulos{target}. Busca {like}." => "all {} slots are taken: you need to replace modules{target}. Look for {like}.", board.slots.len())
    };
    if intro.is_empty() {
        let mut c = text.chars();
        c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
    } else {
        intro.to_owned() + &text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::modules::Slot;

    fn hours(parts: &[(u32, f32)]) -> Vec<Sample> {
        let one = |pct| Sample { minute: 0, span: 10, avg: pct, peak: pct, apps: vec![] };
        parts.iter().flat_map(|&(h, pct)| (0..h * 6).map(move |_| one(pct))).collect()
    }

    fn board(sizes: &[u64]) -> Board {
        let slot = |&mb: &u64| Slot { mb, kind: "DDR4", speed: 3200, ..Default::default() };
        Board { slots: sizes.iter().map(slot).collect(), max_mb: 128 * 1024 }
    }

    #[test]
    fn answers_from_real_use() {
        let b = board(&[8192, 8192]);
        let j = |p: &[(u32, f32)]| judge(&hours(p), 16 * 1024, &b);
        assert_eq!(j(&[(5, 95.0)]).need, Need::Unknown);
        assert_eq!(j(&[(50, 45.0), (1, 92.0)]).need, Need::No);
        assert_eq!(j(&[(40, 50.0), (8, 83.0)]).need, Need::Tight);
        let yes = j(&[(40, 60.0), (10, 93.0)]);
        assert_eq!((yes.need, yes.title.as_str()), (Need::Yes, "Sí: te irían bien 24 GB"));
        assert!((yes.bands.iter().sum::<f32>() - 1.0).abs() < 0.001);
        assert!(yes.how.starts_with("Las 2 ranuras están ocupadas"), "{}", yes.how);
    }

    #[test]
    fn knows_what_can_be_upgraded() {
        let how = |b: &Board| how(b, 16, Some(32), Need::Yes);
        assert!(how(&board(&[16384, 0])).starts_with("Tienes una ranura libre"));
        let mut soldered = board(&[16384]);
        soldered.slots[0].soldered = true;
        assert!(how(&soldered).contains("soldada"));
        assert!(how(&Board { max_mb: 16384, ..board(&[16384, 0]) }).contains("máximo"));
        assert_eq!(how(&Board::default()), "");
        assert_eq!(suggest(128 * 1024, 95.0, 128 * 1024), None);
    }
}
