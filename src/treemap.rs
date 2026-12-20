//! Reparte un rectángulo en bloques proporcionales, lo más cuadrados posible
//! (algoritmo «squarified» de Bruls, Huizing y van Wijk).

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// `values` de mayor a menor. Devuelve un rectángulo por valor, en el mismo orden.
pub fn layout(values: &[f32], area: Rect) -> Vec<Rect> {
    let total: f32 = values.iter().sum();
    let mut out = Vec::with_capacity(values.len());
    if total <= 0.0 || area.w <= 0.0 || area.h <= 0.0 {
        out.resize(values.len(), Rect { w: 0.0, h: 0.0, ..area });
        return out;
    }
    let scale = area.w * area.h / total;
    let sizes: Vec<f32> = values.iter().map(|v| v.max(0.0) * scale).collect();
    let mut free = area;
    let mut i = 0;
    while i < sizes.len() {
        let side = free.w.min(free.h);
        let mut end = i + 1;
        while end < sizes.len() && worst(&sizes[i..=end], side) <= worst(&sizes[i..end], side) {
            end += 1;
        }
        free = place(&sizes[i..end], free, &mut out);
        i = end;
    }
    out
}

/// La proporción más alargada de una fila.
fn worst(row: &[f32], side: f32) -> f32 {
    let sum: f32 = row.iter().sum();
    let thick = sum / side;
    row.iter().map(|s| s / thick).map(|len| (thick / len).max(len / thick)).fold(0.0, f32::max)
}

/// Coloca una fila junto al lado corto y devuelve lo que queda libre.
fn place(row: &[f32], free: Rect, out: &mut Vec<Rect>) -> Rect {
    let sum: f32 = row.iter().sum();
    let tall = free.w >= free.h;
    let thick = if tall { sum / free.h } else { sum / free.w };
    let mut at = 0.0;
    for s in row {
        let len = if thick > 0.0 { s / thick } else { 0.0 };
        out.push(if tall {
            Rect { x: free.x, y: free.y + at, w: thick, h: len }
        } else {
            Rect { x: free.x + at, y: free.y, w: len, h: thick }
        });
        at += len;
    }
    if tall {
        Rect { x: free.x + thick, w: (free.w - thick).max(0.0), ..free }
    } else {
        Rect { y: free.y + thick, h: (free.h - thick).max(0.0), ..free }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_proportional_and_fill_the_area() {
        let area = Rect { x: 10.0, y: 5.0, w: 600.0, h: 400.0 };
        let values = [6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0];
        let out = layout(&values, area);
        for (v, r) in values.iter().zip(&out) {
            assert!((r.w * r.h - v * 10_000.0).abs() < 5.0, "{v}: {r:?}");
            assert!(r.x >= 9.99 && r.y >= 4.99 && r.x + r.w <= 610.1 && r.y + r.h <= 405.1, "{r:?}");
            assert!((r.w / r.h).max(r.h / r.w) < 4.0, "{r:?}");
        }
        for (i, a) in out.iter().enumerate() {
            for b in &out[i + 1..] {
                let overlap = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x) > 0.01
                    && (a.y + a.h).min(b.y + b.h) - a.y.max(b.y) > 0.01;
                assert!(!overlap, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn empty_input_is_harmless() {
        let area = Rect { x: 0.0, y: 0.0, w: 100.0, h: 0.0 };
        assert!(layout(&[], area).is_empty());
        assert_eq!(layout(&[1.0, 2.0], area).len(), 2);
        assert_eq!(layout(&[0.0], Rect { h: 50.0, ..area }).len(), 1);
    }
}
