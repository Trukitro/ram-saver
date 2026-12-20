//! Actualizaciones desde las *releases* de GitHub.
//!
//! Es la única conexión a Internet de la app: pregunta qué versión es la última y no
//! envía ningún dato del PC. Nunca instala nada sin que el usuario lo pida.

use crate::lang::{t, tr};
use crate::{engine::win::wide, store};
use std::{
    ffi::c_void,
    fs,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Networking::WinHttp::*,
    Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash},
};

const REPO: &str = "Trukitro/ram-saver";
const INSTALLER: &str = "RAM-Saver-Setup.exe";
const MAX_JSON: usize = 2 << 20;
const MAX_INSTALLER: usize = 100 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    url: String,
    sha256: String,
}

/// La última versión publicada, si es más nueva que esta.
pub fn check() -> Result<Option<Release>, String> {
    let json = get(&format!("https://api.github.com/repos/{REPO}/releases/latest"), MAX_JSON)?;
    Ok(parse(&json).filter(|r| newer(&r.version, env!("CARGO_PKG_VERSION"))))
}

fn parse(json: &[u8]) -> Option<Release> {
    let v: serde_json::Value = serde_json::from_slice(json).ok()?;
    let asset = v["assets"].as_array()?.iter().find(|a| a["name"] == INSTALLER)?;
    let url = asset["browser_download_url"].as_str()?;
    // Solo se acepta un archivo de este mismo repositorio y con huella conocida.
    let official = format!("https://github.com/{REPO}/releases/download/");
    Some(Release {
        version: v["tag_name"].as_str()?.trim_start_matches('v').to_owned(),
        url: url.starts_with(&official).then(|| url.to_owned())?,
        sha256: asset["digest"].as_str()?.strip_prefix("sha256:")?.to_lowercase(),
    })
}

fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|p| p.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    parts(a) > parts(b)
}

/// Descarga el instalador y comprueba su huella.
pub fn download(release: &Release) -> Result<PathBuf, String> {
    let data = get(&release.url, MAX_INSTALLER)?;
    if sha256(&data) != release.sha256 {
        return Err(t(
            "La descarga no coincide con la publicada. No se instaló nada.",
            "The download doesn't match the published one. Nothing was installed.",
        )
        .into());
    }
    let path = store::dir().join(INSTALLER);
    fs::write(&path, data)
        .map_err(|e| tr!("No se pudo guardar la descarga: {e}" => "Couldn't save the download: {e}"))?;
    Ok(path)
}

/// Lanza el instalador, que cierra esta copia y abre la nueva.
pub fn install(setup: &PathBuf) -> Result<(), String> {
    std::process::Command::new(setup)
        .args(["/SILENT", "/NORESTART"])
        .spawn()
        .map(|_| ())
        .map_err(|e| tr!("No se pudo abrir el instalador: {e}" => "Couldn't open the installer: {e}"))
}

fn sha256(data: &[u8]) -> String {
    let mut out = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, null(), 0, data.as_ptr(), data.len() as u32, out.as_mut_ptr(), 32) };
    out.iter().map(|b| format!("{b:02x}")).collect()
}

struct Net(*mut c_void);
impl Drop for Net {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn get(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let offline = || t("No se pudo conectar con GitHub.", "Couldn't connect to GitHub.").to_owned();
    let rest = url.strip_prefix("https://").ok_or_else(offline)?;
    let (host, path) = rest.split_once('/').ok_or_else(offline)?;
    unsafe {
        let agent = wide("RAM-Saver");
        let session = Net(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0));
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000);
        let connection = Net(WinHttpConnect(session.0, wide(host).as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0));
        let (verb, path) = (wide("GET"), wide(&format!("/{path}")));
        let request = Net(WinHttpOpenRequest(
            connection.0,
            verb.as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null()
            || WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return Err(offline());
        }
        let (mut status, mut size) = (0u32, 4u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        WinHttpQueryHeaders(request.0, what, null(), &mut status as *mut u32 as *mut c_void, &mut size, null_mut());
        if status != 200 {
            return Err(tr!("GitHub respondió con el código {status}." => "GitHub replied with code {status}."));
        }
        let mut out = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0;
            if WinHttpReadData(request.0, chunk.as_mut_ptr() as *mut c_void, chunk.len() as u32, &mut read) == 0 {
                return Err(t("Se cortó la descarga.", "The download was interrupted.").into());
            }
            if read == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&chunk[..read as usize]);
            if out.len() > limit {
                return Err(
                    t("La respuesta es más grande de lo esperado.", "The response is larger than expected.").into()
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert!(newer("0.10.0", "0.9.5"));
        assert!(newer("1.0.0", "0.99.0"));
        assert!(!newer("0.6.0", "0.6.0"));
        assert!(!newer("0.5.9", "0.6.0"));
    }

    #[test]
    fn hashes_match_the_standard() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn only_official_files_are_accepted() {
        let json = |url: &str| {
            format!(
                r#"{{"tag_name":"v9.1.0","assets":[{{"name":"{INSTALLER}","browser_download_url":"{url}","digest":"sha256:AB"}}]}}"#
            )
        };
        let good =
            parse(json("https://github.com/Trukitro/ram-saver/releases/download/v9.1.0/x.exe").as_bytes()).unwrap();
        assert_eq!((good.version.as_str(), good.sha256.as_str()), ("9.1.0", "ab"));
        assert!(parse(json("https://example.com/x.exe").as_bytes()).is_none());
        assert!(parse(b"{}").is_none());
    }
}
