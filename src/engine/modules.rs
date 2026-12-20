//! Módulos de RAM instalados y ranuras libres, según la propia placa base (SMBIOS).

use std::ptr::null_mut;
use windows_sys::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slot {
    pub label: String,
    /// 0: ranura libre.
    pub mb: u64,
    pub kind: &'static str,
    /// MT/s a los que funciona.
    pub speed: u32,
    pub maker: String,
    pub part: String,
    pub soldered: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Board {
    pub slots: Vec<Slot>,
    /// Máximo que admite la placa según su fabricante, en MB (0: no lo dice).
    pub max_mb: u64,
}

impl Board {
    pub fn free(&self) -> usize {
        self.slots.iter().filter(|s| s.mb == 0).count()
    }

    pub fn soldered(&self) -> bool {
        self.slots.iter().any(|s| s.soldered)
    }
}

pub fn read() -> Board {
    unsafe {
        let size = GetSystemFirmwareTable(RSMB, 0, null_mut(), 0);
        let mut raw = vec![0u8; size as usize];
        let got = GetSystemFirmwareTable(RSMB, 0, raw.as_mut_ptr(), size);
        raw.truncate(got as usize);
        // Cabecera de Windows: 8 bytes antes de la tabla.
        parse(raw.get(8..).unwrap_or_default())
    }
}

fn parse(mut table: &[u8]) -> Board {
    let mut board = Board::default();
    while table.len() >= 4 {
        let (kind, len) = (table[0], table[1] as usize);
        if len < 4 || len > table.len() {
            break;
        }
        let (data, rest) = table.split_at(len);
        // Tras los datos van los textos, terminados por dos ceros.
        let end = rest.windows(2).position(|w| w == [0, 0]).map_or(rest.len(), |i| i + 2);
        let text = |at: usize| {
            let i = data.get(at).copied().unwrap_or(0) as usize;
            let found = rest[..end].split(|b| *b == 0).nth(i.wrapping_sub(1));
            let s = found.map(|s| String::from_utf8_lossy(s).trim().to_owned()).unwrap_or_default();
            // Muchas placas rellenan el hueco con textos de ejemplo.
            let junk = ["unknown", "not specified", "no dimm", "undefined", "to be filled"];
            if junk.iter().any(|j| s.to_lowercase().starts_with(j)) { String::new() } else { s }
        };
        match kind {
            16 if data.get(5) == Some(&3) => {
                board.max_mb += match dword(data, 0x07) {
                    0x8000_0000 => (dword(data, 0x0F) as u64 | (dword(data, 0x13) as u64) << 32) >> 20,
                    kb => kb as u64 / 1024,
                }
            }
            17 => {
                let form = data.get(0x0E).copied().unwrap_or(0);
                let mb = match word(data, 0x0C) {
                    0 | 0xFFFF => 0,
                    0x7FFF => dword(data, 0x1C) as u64 & 0x7FFF_FFFF,
                    kb if kb & 0x8000 != 0 => (kb as u64 & 0x7FFF) / 1024,
                    mb => mb as u64,
                };
                let speed = [word(data, 0x20), word(data, 0x15)].into_iter().find(|s| *s != 0 && *s != 0xFFFF);
                board.slots.push(Slot {
                    label: text(0x10),
                    mb,
                    kind: match data.get(0x12) {
                        Some(0x18) => "DDR3",
                        Some(0x1A) => "DDR4",
                        Some(0x1D) => "LPDDR3",
                        Some(0x1E) => "LPDDR4",
                        Some(0x22) => "DDR5",
                        Some(0x23) => "LPDDR5",
                        _ => "",
                    },
                    speed: if mb > 0 { speed.unwrap_or(0) as u32 } else { 0 },
                    maker: if mb > 0 { text(0x17) } else { String::new() },
                    part: if mb > 0 { text(0x1A) } else { String::new() },
                    // «Chip» o «fila de chips»: no es un módulo que se pueda cambiar.
                    soldered: mb > 0 && matches!(form, 0x05 | 0x0B),
                });
            }
            127 => break,
            _ => {}
        }
        table = &rest[end..];
    }
    board
}

fn word(d: &[u8], at: usize) -> u16 {
    d.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn dword(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(size: u16, extended: u32, texts: &[u8]) -> Vec<u8> {
        let mut d = vec![0u8; 0x22];
        (d[0], d[1], d[0x0E], d[0x10], d[0x12], d[0x17], d[0x1A]) = (17, 0x22, 9, 1, 0x1A, 2, 3);
        d[0x0C..0x0E].copy_from_slice(&size.to_le_bytes());
        d[0x15..0x17].copy_from_slice(&3600u16.to_le_bytes());
        d[0x1C..0x20].copy_from_slice(&extended.to_le_bytes());
        d.extend_from_slice(texts);
        d
    }

    #[test]
    fn reads_modules_and_free_slots() {
        let mut array = vec![0u8; 0x0F];
        (array[0], array[1], array[5]) = (16, 0x0F, 3);
        array[7..11].copy_from_slice(&(128u32 << 20).to_le_bytes());
        let mut t = array;
        t.extend([0, 0]);
        t.extend(device(16384, 0, b"DIMM A1\0Marca\0ABC-16 \0\0"));
        t.extend(device(0x7FFF, 32768, b"DIMM A2\0Marca\0ABC-32\0\0"));
        t.extend(device(0, 0, b"DIMM B1\0Unknown\0\0"));
        t.extend([127, 4, 0, 0, 0, 0]);
        let b = parse(&t);
        assert_eq!((b.max_mb, b.free(), b.soldered()), (128 * 1024, 1, false));
        let a1 = &b.slots[0];
        assert_eq!(
            (a1.label.as_str(), a1.mb, a1.kind, a1.speed, a1.part.as_str()),
            ("DIMM A1", 16384, "DDR4", 3600, "ABC-16")
        );
        assert_eq!(b.slots[1].mb, 32768);
        // Una tabla cortada no debe romper nada.
        for n in 0..t.len() {
            parse(&t[..n]);
        }
    }
}
