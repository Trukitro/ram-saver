//! Desglose de «Núcleo y compartida»: la RAM en uso que no es privada de ningún proceso.
//!
//! - Archivos y librerías: se recorren las páginas compartidas de cada proceso y cada
//!   página de cada archivo se cuenta una sola vez, aunque la usen veinte procesos.
//! - Drivers: Windows etiqueta cada reserva del núcleo con cuatro letras; para saber de
//!   quién es una etiqueta se busca en los archivos de los drivers cargados.
//! - Gráficos: RAM que la tarjeta gráfica toma prestada, según el propio Windows.
//!
//! Lo que Windows no detalla se muestra como tal, sin repartirlo a ojo.

use super::{
    analyze::{App, MB},
    memory,
    process::file_meta,
    win::{Handle, wide},
};
use crate::lang::{lookup, t, tr};
use std::{
    cmp::Reverse,
    collections::{BTreeSet, HashMap},
    ffi::c_void,
    fs::File,
    io::Read,
    mem::{size_of, zeroed},
    path::PathBuf,
    ptr::{null, null_mut},
    sync::Mutex,
};
use windows_sys::{
    Wdk::System::SystemInformation::NtQuerySystemInformation,
    Win32::{
        Foundation::{ERROR_BAD_LENGTH, GetLastError, HANDLE},
        System::{
            Memory::{MEMORY_BASIC_INFORMATION, VirtualQueryEx},
            Performance::*,
            ProcessStatus::{K32GetMappedFileNameW, K32QueryWorkingSet},
            Threading::PROCESS_QUERY_INFORMATION,
        },
    },
};

const PAGE: u64 = 4096;
/// Por debajo de esto, una fila solo añade ruido: se suma al resto.
const SMALL: u64 = 8 * MB;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub name: String,
    pub what: String,
    pub bytes: u64,
    /// Programa al que pertenece, si es alguno de la lista.
    pub app_key: String,
}

#[derive(Clone, Debug)]
pub struct Section {
    pub title: &'static str,
    /// Nombre corto para el filtro.
    pub tab: &'static str,
    /// Qué es esta parte de la RAM y si se puede liberar.
    pub tip: &'static str,
    pub items: Vec<Item>,
}

impl Section {
    pub fn total(&self) -> u64 {
        self.items.iter().map(|i| i.bytes).sum()
    }
}

/// Tarda un par de segundos: llamar fuera del hilo de la interfaz.
pub fn read(apps: &[App], shared_total: u64) -> Vec<Section> {
    let (programs, libraries) = shared_files(apps);
    let mut sections = vec![
        Section {
            title: t("Archivos y librerías de tus programas", "Your programs' files and libraries"),
            tab: t("Programas", "Programs"),
            tip: t(
                "Los archivos de cada programa (su .exe y sus librerías .dll) cargados en RAM. Si varios procesos usan el mismo archivo, se carga una vez y lo comparten. Se libera al cerrar el programa.",
                "Each program's files (its .exe and its .dll libraries) loaded into RAM. If several processes use the same file, it's loaded once and shared. It's freed when you close the program.",
            ),
            items: programs,
        },
        Section {
            title: t("Drivers y núcleo", "Drivers and kernel"),
            tab: "Drivers",
            tip: t(
                "Los drivers controlan el hardware (tarjeta gráfica, red, sonido, discos) y el núcleo es el corazón de Windows. Solo se libera desinstalando o actualizando el driver.",
                "Drivers control the hardware (graphics card, network, sound, disks) and the kernel is the heart of Windows. It's only freed by uninstalling or updating the driver.",
            ),
            items: drivers(),
        },
        Section {
            title: t("Gráficos", "Graphics"),
            tab: t("Gráficos", "Graphics"),
            tip: t(
                "Memoria que la tarjeta gráfica toma de la RAM para dibujar ventanas, vídeos y juegos. Baja al cerrar los programas con más gráficos.",
                "Memory the graphics card takes from RAM to draw windows, videos and games. It drops when you close the most graphics-heavy programs.",
            ),
            items: graphics(apps),
        },
        Section {
            title: t("Windows por dentro", "Inside Windows"),
            tab: "Windows",
            tip: t(
                "Archivos y estructuras del propio Windows que usan todos los procesos a la vez. Windows los gestiona solo.",
                "Windows' own files and structures used by all processes at once. Windows manages them by itself.",
            ),
            items: internals(libraries),
        },
    ];
    let known: u64 = sections.iter().map(Section::total).sum();
    let rest = item(
        t("Otros usos del núcleo", "Other kernel uses"),
        t(
            "Suele incluir tablas de memoria, pilas de hilos, seguridad por virtualización y procesos protegidos.",
            "Usually includes memory tables, thread stacks, virtualization-based security and protected processes.",
        ),
        shared_total.saturating_sub(known),
    );
    sections.push(Section {
        title: t("Sin detalle", "No detail"),
        tab: t("Sin detalle", "No detail"),
        tip: t(
            "Windows no dice a quién pertenece esta parte. Suele ser memoria interna del núcleo: tablas de memoria, pilas de hilos y seguridad por virtualización. Es normal que sea uno o dos GB.",
            "Windows doesn't say who this part belongs to. It's usually internal kernel memory: memory tables, thread stacks and virtualization-based security. One or two GB is normal.",
        ),
        items: vec![rest],
    });
    sections.iter_mut().for_each(|s| s.items.retain(|i| i.bytes >= MB));
    sections.retain(|s| !s.items.is_empty());
    sections
}

fn item(name: impl Into<String>, what: impl Into<String>, bytes: u64) -> Item {
    Item { name: name.into(), what: what.into(), bytes, app_key: String::new() }
}

/// Ordena y junta lo pequeño en una sola fila.
fn tidy(mut items: Vec<Item>, rest_name: &str, rest_what: &str) -> Vec<Item> {
    items.sort_by_key(|i| Reverse(i.bytes));
    let cut = items.iter().position(|i| i.bytes < SMALL).unwrap_or(items.len());
    let small = items.split_off(cut);
    if small.len() == 1 {
        items.extend(small);
    } else if !small.is_empty() {
        items.push(item(rest_name, rest_what, small.iter().map(|i| i.bytes).sum()));
    }
    items
}

// ── Archivos y librerías ────────────────────────────────────────────────

/// Páginas de un archivo presentes en RAM (un bit por página) y quién lo usa.
#[derive(Default)]
struct Mapped {
    pages: Vec<u64>,
    users: BTreeSet<usize>,
}

impl Mapped {
    fn mark(&mut self, page: usize) {
        if self.pages.len() <= page / 64 {
            self.pages.resize(page / 64 + 1, 0);
        }
        self.pages[page / 64] |= 1 << (page % 64);
    }
    fn bytes(&self) -> u64 {
        self.pages.iter().map(|b| b.count_ones() as u64).sum::<u64>() * PAGE
    }
}

/// Devuelve lo de cada programa y, aparte, los bytes de archivos de Windows.
fn shared_files(apps: &[App]) -> (Vec<Item>, u64) {
    let mut files: HashMap<String, Mapped> = HashMap::new();
    let mut unnamed = vec![0u64; apps.len()];
    for (i, app) in apps.iter().enumerate() {
        for m in &app.members {
            let pages = scan_process(m.target.pid, i, &mut files);
            // Memoria compartida sin archivo: los procesos de un programa suelen ver la
            // misma, así que se toma la mayor y no la suma, que la contaría varias veces.
            unnamed[i] = unnamed[i].max(pages * PAGE);
        }
    }

    let (mut libraries, mut common, mut common_top) = (0, 0, (0, String::new()));
    let mut own: Vec<(u64, Vec<(u64, String)>)> = unnamed.into_iter().map(|b| (b, Vec::new())).collect();
    for (path, file) in files {
        let bytes = file.bytes();
        let name = || path.rsplit('\\').next().unwrap_or(&path).to_owned();
        if path.to_lowercase().contains(r"\windows\") {
            libraries += bytes;
        } else if let (1, Some(&i)) = (file.users.len(), file.users.first()) {
            own[i].0 += bytes;
            own[i].1.push((bytes, name()));
        } else {
            common += bytes;
            if bytes > common_top.0 {
                common_top = (bytes, name());
            }
        }
    }

    let mut items = Vec::new();
    for (app, (bytes, mut names)) in apps.iter().zip(own) {
        names.sort_by_key(|n| Reverse(n.0));
        // Sin extensión suelen ser nombres internos que no dicen nada.
        let mut top: Vec<&str> =
            names.iter().filter(|n| n.0 >= MB && n.1.contains('.')).map(|n| n.1.as_str()).collect();
        top.dedup();
        top.truncate(2);
        let what = match top.is_empty() {
            true => t("Memoria que comparten sus procesos.", "Memory shared by its processes.").into(),
            false => {
                tr!("Sus archivos cargados en memoria, sobre todo {}." => "Its files loaded in memory, mostly {}.", top.join(t(" y ", " and ")))
            }
        };
        items.push(Item { app_key: app.key.clone(), ..item(&app.name, what, bytes) });
    }
    items.push(item(
        t("Usado por varios programas", "Used by several programs"),
        tr!("Archivos que usan varios programas a la vez, sobre todo {}." => "Files that several programs use at once, mostly {}.", common_top.1),
        common,
    ));
    (
        tidy(
            items,
            t("Otros programas", "Other programs"),
            t("Suma de los que ocupan poco.", "Sum of the small ones."),
        ),
        libraries,
    )
}

/// Anota las páginas de archivos del proceso y devuelve cuántas compartidas no tienen archivo.
fn scan_process(pid: u32, user: usize, files: &mut HashMap<String, Mapped>) -> u64 {
    let Some(h) = Handle::process(pid, PROCESS_QUERY_INFORMATION) else { return 0 };
    let pages = shared_pages(h.0);
    let mut unnamed = 0;
    let (mut base, mut path) = (0, String::new());
    let mut i = 0;
    while i < pages.len() {
        let mut region: MEMORY_BASIC_INFORMATION = unsafe { zeroed() };
        let size = size_of::<MEMORY_BASIC_INFORMATION>();
        if unsafe { VirtualQueryEx(h.0, pages[i] as *const c_void, &mut region, size) } == 0 {
            i += 1;
            continue;
        }
        let start = region.AllocationBase as usize;
        if start != base {
            base = start;
            path = mapped_file(h.0, start);
        }
        let end = region.BaseAddress as usize + region.RegionSize;
        let count = pages[i..].iter().take_while(|&&p| p < end).count().max(1);
        let chunk = &pages[i..i + count];
        i += count;
        if path.is_empty() {
            unnamed += count as u64;
            continue;
        }
        if !files.contains_key(&path) {
            files.insert(path.clone(), Mapped::default());
        }
        if let Some(file) = files.get_mut(&path) {
            file.users.insert(user);
            chunk.iter().for_each(|p| file.mark(p.saturating_sub(start) / PAGE as usize));
        }
    }
    unnamed
}

/// Direcciones de las páginas compartidas que el proceso tiene ahora en RAM, ordenadas.
fn shared_pages(h: HANDLE) -> Vec<usize> {
    const SHARED: usize = 1 << 8;
    let mut buf = vec![0usize; 1 << 14];
    for _ in 0..6 {
        let ok = unsafe { K32QueryWorkingSet(h, buf.as_mut_ptr() as *mut c_void, (buf.len() * 8) as u32) };
        let count = buf[0];
        if ok != 0 {
            let mut pages: Vec<usize> =
                buf.iter().skip(1).take(count).filter(|&&p| p & SHARED != 0).map(|p| p & !0xFFF).collect();
            pages.sort_unstable();
            return pages;
        }
        if unsafe { GetLastError() } != ERROR_BAD_LENGTH {
            break;
        }
        // El primer valor dice cuántas hay; se deja margen porque cambia mientras miramos.
        buf.resize(count + count / 8 + 1024, 0);
    }
    Vec::new()
}

fn mapped_file(h: HANDLE, address: usize) -> String {
    let mut name = [0u16; 1024];
    let n = unsafe { K32GetMappedFileNameW(h, address as *const c_void, name.as_mut_ptr(), name.len() as u32) };
    String::from_utf16_lossy(&name[..n as usize])
}

// ── Drivers ─────────────────────────────────────────────────────────────

const SYSTEM_MODULE_INFORMATION: i32 = 11;
const SYSTEM_POOL_TAG_INFORMATION: i32 = 22;

/// Etiquetas propias de Windows, documentadas en el pooltag.txt de Microsoft.
#[rustfmt::skip]
const WINDOWS_TAGS: &[(&str, &str, &str)] = &[
    ("Gpbm", "Ventanas e imágenes de Windows", "Gráficos de ventanas, iconos y fuentes."),
    ("HalD", "Memoria para dispositivos (DMA)", "Zonas que red, sonido y discos leen directamente."),
    ("Cont", "Memoria para dispositivos (DMA)", "Zonas que red, sonido y discos leen directamente."),
    ("Etw",  "Registro de eventos de Windows", "Diagnóstico que usan Windows y los drivers."),
    ("Ntf",  "Sistema de archivos", "Índices de los archivos y carpetas abiertos."),
    ("FM",   "Sistema de archivos", "Índices de los archivos y carpetas abiertos."),
    ("File", "Sistema de archivos", "Índices de los archivos y carpetas abiertos."),
    ("CM",   "Registro de Windows", "Ajustes del sistema y de los programas."),
    ("Mm",   "Gestor de memoria", "Cómo se reparte la RAM entre los procesos."),
    ("Thre", "Procesos e hilos", "Fichas de todo lo que está en marcha."),
    ("Proc", "Procesos e hilos", "Fichas de todo lo que está en marcha."),
    ("Toke", "Procesos e hilos", "Fichas de todo lo que está en marcha."),
];

struct Tag {
    name: [u8; 4],
    bytes: u64,
}

/// NtQuerySystemInformation para clases cuyo tamaño no se conoce de antemano.
fn query(class: i32) -> Option<Vec<u64>> {
    let mut len = 1usize << 18;
    for _ in 0..6 {
        let mut buf = vec![0u64; len / 8];
        let mut needed = 0;
        let status =
            unsafe { NtQuerySystemInformation(class, buf.as_mut_ptr() as *mut c_void, len as u32, &mut needed) };
        if status >= 0 {
            return Some(buf);
        }
        len = (len * 2).max(needed as usize + 4096) & !7;
    }
    None
}

fn pool_tags() -> Vec<Tag> {
    // u32 número; después, por etiqueta: nombre, altas, bajas, bytes paginados y lo mismo sin paginar.
    let Some(buf) = query(SYSTEM_POOL_TAG_INFORMATION) else { return Vec::new() };
    let count = buf[0] as u32 as usize;
    let rows = buf[1..].chunks_exact(5).take(count);
    rows.map(|r| Tag { name: (r[0] as u32).to_le_bytes(), bytes: r[2] + r[4] }).collect()
}

fn loaded_drivers() -> Vec<PathBuf> {
    const ENTRY: usize = 296;
    const PATH_AT: usize = 40;
    let Some(buf) = query(SYSTEM_MODULE_INFORMATION) else { return Vec::new() };
    let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, buf.len() * 8) };
    let count = buf[0] as u32 as usize;
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let paths = bytes[8..].chunks_exact(ENTRY).take(count).map(|e| {
        let name = &e[PATH_AT..];
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        let path = String::from_utf8_lossy(&name[..end]).into_owned();
        match path.to_lowercase() {
            p if p.starts_with(r"\systemroot\") => format!("{root}{}", &path[11..]),
            p if p.starts_with(r"\??\") => path[4..].to_owned(),
            _ => path,
        }
    });
    paths.map(PathBuf::from).collect()
}

/// Dueño de cada etiqueta ya investigada. Los drivers apenas cambian: se buscan una vez.
static OWNERS: Mutex<Option<HashMap<[u8; 4], Option<PathBuf>>>> = Mutex::new(None);

fn owners(tags: &[[u8; 4]]) -> HashMap<[u8; 4], Option<PathBuf>> {
    let mut guard = OWNERS.lock().unwrap();
    let known = guard.get_or_insert_default();
    let missing: Vec<[u8; 4]> = tags.iter().filter(|t| !known.contains_key(*t)).copied().collect();
    if !missing.is_empty() {
        let mut found: HashMap<[u8; 4], Vec<PathBuf>> = HashMap::new();
        for path in loaded_drivers() {
            for tag in tags_in(&path, &missing) {
                found.entry(tag).or_default().push(path.clone());
            }
        }
        for tag in missing {
            // Si aparece en varios no se puede saber cuál es: mejor no acusar a ninguno.
            let owner = found.remove(&tag).filter(|f| f.len() == 1).and_then(|mut f| f.pop());
            known.insert(tag, owner);
        }
    }
    known.clone()
}

/// Qué etiquetas aparecen en el archivo. Se lee a trozos: algún driver pasa de 100 MB.
fn tags_in(path: &PathBuf, tags: &[[u8; 4]]) -> Vec<[u8; 4]> {
    let Ok(mut file) = File::open(path) else { return Vec::new() };
    let mut first = [false; 256];
    tags.iter().for_each(|t| first[t[0] as usize] = true);
    let mut found = Vec::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut kept = 0;
    while let Ok(n) = file.read(&mut buf[kept..]) {
        if n == 0 || found.len() == tags.len() {
            break;
        }
        let len = kept + n;
        for w in buf[..len].windows(4) {
            if first[w[0] as usize]
                && let Some(t) = tags.iter().find(|t| *t == w)
                && !found.contains(t)
            {
                found.push(*t);
            }
        }
        kept = len.min(3);
        buf.copy_within(len - kept..len, 0);
    }
    found
}

fn drivers() -> Vec<Item> {
    let mut groups: HashMap<String, Item> = HashMap::new();
    let mut add = |i: Item| groups.entry(i.name.clone()).or_insert(Item { bytes: 0, ..i.clone() }).bytes += i.bytes;
    let (mut unknown, mut small) = (Vec::new(), 0);
    for tag in pool_tags() {
        let text = String::from_utf8_lossy(&tag.name).into_owned();
        if let Some((_, name, what)) = WINDOWS_TAGS.iter().find(|(t, ..)| text.starts_with(t)) {
            add(item(lookup(name), lookup(what), tag.bytes));
        } else if tag.bytes >= 4 * MB {
            unknown.push(tag);
        } else {
            small += tag.bytes;
        }
    }
    let owners = owners(&unknown.iter().map(|t| t.name).collect::<Vec<_>>());
    for tag in unknown {
        match owners.get(&tag.name).and_then(Option::as_ref) {
            Some(path) => {
                let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let meta = file_meta(&path.to_string_lossy());
                let name = match meta.description {
                    _ if file.eq_ignore_ascii_case("ntoskrnl.exe") => t("Núcleo de Windows", "Windows kernel").into(),
                    d if d.is_empty() => file.clone(),
                    d => d,
                };
                let maker = meta.company.trim_end_matches('.');
                let what = if maker.is_empty() {
                    format!("{file}.")
                } else {
                    tr!("{file}, de {maker}." => "{file}, by {maker}.")
                };
                add(item(name, what, tag.bytes));
            }
            None => {
                let text = String::from_utf8_lossy(&tag.name).trim().to_owned();
                add(item(
                    tr!("Driver sin identificar ({text})" => "Unidentified driver ({text})"),
                    t("Windows solo conoce su etiqueta interna.", "Windows only knows its internal tag."),
                    tag.bytes,
                ));
            }
        }
    }
    let (rest, what) = (
        t("Otros drivers y partes del núcleo", "Other drivers and kernel parts"),
        t("Suma de cientos de reservas pequeñas.", "Sum of hundreds of small allocations."),
    );
    let mut items = tidy(groups.into_values().collect(), rest, what);
    match items.iter_mut().find(|i| i.name == rest) {
        Some(i) => i.bytes += small,
        None => items.push(item(rest, what, small)),
    }
    items
}

// ── Gráficos ────────────────────────────────────────────────────────────

fn graphics(apps: &[App]) -> Vec<Item> {
    let total: u64 = counter(r"\GPU Adapter Memory(*)\Shared Usage").iter().map(|c| c.1).sum();
    let mut by_app: HashMap<usize, u64> = HashMap::new();
    for (instance, bytes) in counter(r"\GPU Process Memory(*)\Shared Usage") {
        // «pid_1234_luid_0x…»
        let pid = instance.split('_').nth(1).and_then(|p| p.parse::<u32>().ok());
        if let Some(i) = pid.and_then(|pid| apps.iter().position(|a| a.members.iter().any(|m| m.target.pid == pid))) {
            *by_app.entry(i).or_default() += bytes;
        }
    }
    let known: u64 = by_app.values().sum();
    let what = t(
        "RAM que la tarjeta gráfica toma prestada para este programa.",
        "RAM the graphics card borrows for this program.",
    );
    let mut items: Vec<Item> = by_app
        .into_iter()
        .map(|(i, b)| Item { app_key: apps[i].key.clone(), ..item(&apps[i].name, what, b) })
        .collect();
    items.push(item(
        t("Driver gráfico", "Graphics driver"),
        t("RAM que reserva para sí mismo.", "RAM it reserves for itself."),
        total.saturating_sub(known),
    ));
    tidy(items, t("Otros", "Others"), t("Suma de los que usan poco.", "Sum of the ones that use little."))
}

/// Contador de rendimiento de Windows, por su nombre en inglés (vale en cualquier idioma).
fn counter(path: &str) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    unsafe {
        let mut query = null_mut();
        if PdhOpenQueryW(null(), 0, &mut query) != 0 {
            return out;
        }
        let mut handle = null_mut();
        if PdhAddEnglishCounterW(query, wide(path).as_ptr(), 0, &mut handle) == 0 && PdhCollectQueryData(query) == 0 {
            let (mut size, mut count) = (0, 0);
            PdhGetFormattedCounterArrayW(handle, PDH_FMT_LARGE, &mut size, &mut count, null_mut());
            // Las cadenas van dentro del mismo buffer, detrás de las filas.
            let mut buf = vec![0u64; size as usize / 8 + 1];
            let rows = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if size > 0 && PdhGetFormattedCounterArrayW(handle, PDH_FMT_LARGE, &mut size, &mut count, rows) == 0 {
                for row in std::slice::from_raw_parts(rows, count as usize) {
                    let value = row.FmtValue.Anonymous.largeValue;
                    if row.FmtValue.CStatus <= PDH_CSTATUS_NEW_DATA && value > 0 {
                        out.push((super::win::from_pwstr(row.szName), value as u64));
                    }
                }
            }
        }
        PdhCloseQuery(query);
    }
    out
}

// ── Windows por dentro ──────────────────────────────────────────────────

fn internals(libraries: u64) -> Vec<Item> {
    const SYSTEM_PERFORMANCE_INFORMATION: i32 = 2;
    // Posiciones de los campos «Resident…Page», contadas en u32.
    const CODE: usize = 35;
    const CACHE: usize = 41;
    const DRIVERS: usize = 43;
    let mut perf = [0u32; 86];
    unsafe {
        let size = size_of_val(&perf) as u32;
        NtQuerySystemInformation(SYSTEM_PERFORMANCE_INFORMATION, perf.as_mut_ptr() as *mut c_void, size, null_mut())
    };
    let bytes = |i: usize| perf[i] as u64 * PAGE;
    let memory = memory::read();
    let mut items = vec![
        item(
            t("Librerías de Windows", "Windows libraries"),
            t(
                "Código común que usan casi todos los programas. Se carga una sola vez.",
                "Common code used by almost every program. Loaded only once.",
            ),
            libraries,
        ),
        item(
            t("Cambios pendientes de guardar", "Changes waiting to be saved"),
            t(
                "Datos que Windows escribirá en el disco. El nivel Completa de Optimizar los guarda ya.",
                "Data Windows will write to disk. The Full level in Optimize saves it now.",
            ),
            memory.modified,
        ),
        item(
            t("Archivos en uso por Windows", "Files in use by Windows"),
            t("La parte de la caché que está trabajando ahora.", "The part of the cache working right now."),
            bytes(CACHE),
        ),
        // Windows guarda una ficha de 48 bytes por cada página de 4 KB.
        item(
            t("Inventario de la RAM", "RAM inventory"),
            t(
                "Una ficha por cada trozo de memoria. Depende de la RAM instalada.",
                "A record for each chunk of memory. Depends on the installed RAM.",
            ),
            memory.total / PAGE * 48,
        ),
        item(
            t("Código del núcleo y los drivers", "Kernel and driver code"),
            t("Los programas del propio sistema.", "The system's own programs."),
            bytes(CODE) + bytes(DRIVERS),
        ),
    ];
    items.sort_by_key(|i| Reverse(i.bytes));
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::analyze::{Analyzer, human};

    #[test]
    fn same_page_counts_once() {
        let mut m = Mapped::default();
        [0, 1, 1, 64, 64, 200].iter().for_each(|&p| m.mark(p));
        assert_eq!(m.bytes(), 4 * PAGE);
    }

    #[test]
    fn small_items_are_joined_without_losing_bytes() {
        let items = vec![item("a", "", 3 * MB), item("b", "", 90 * MB), item("c", "", 2 * MB)];
        let out = tidy(items, "Otros", "");
        assert_eq!(out.iter().map(|i| (i.name.as_str(), i.bytes / MB)).collect::<Vec<_>>(), [("b", 90), ("Otros", 5)]);
    }

    #[test]
    fn live_breakdown_fits_the_total() {
        let s = Analyzer::new().snapshot();
        let t = std::time::Instant::now();
        let sections = read(&s.apps, s.shared_bytes);
        println!("total {} en {:?}", human(s.shared_bytes), t.elapsed());
        for s in &sections {
            println!("## {} {}", s.title, human(s.total()));
            s.items.iter().for_each(|i| println!("   {:>8}  {} — {}", human(i.bytes), i.name, i.what));
        }
        let sum: u64 = sections.iter().map(Section::total).sum();
        assert!(sections.len() >= 4);
        assert!(sum < s.shared_bytes * 11 / 10, "suma {} de {}", human(sum), human(s.shared_bytes));
    }
}
