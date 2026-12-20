//! Servicios de Windows en ejecución y control básico.

use super::win::{from_pwstr, wide};
use crate::lang::{t, tr};
use std::{
    mem::{size_of, zeroed},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::{ERROR_ACCESS_DENIED, GetLastError},
    System::Services::*,
};

#[derive(Clone, Debug)]
pub struct Service {
    pub name: String,
    pub display: String,
    pub pid: u32,
}

struct Sc(SC_HANDLE);
impl Drop for Sc {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

pub fn running() -> Vec<Service> {
    unsafe {
        let scm = OpenSCManagerW(null(), null(), SC_MANAGER_ENUMERATE_SERVICE);
        if scm.is_null() {
            return Vec::new();
        }
        let scm = Sc(scm);
        let mut buf: Vec<u64> = vec![0; 32 * 1024];
        let mut out = Vec::new();
        let mut resume = 0u32;
        loop {
            let (mut needed, mut count) = (0u32, 0u32);
            let ok = EnumServicesStatusExW(
                scm.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_ACTIVE,
                buf.as_mut_ptr() as *mut u8,
                (buf.len() * 8) as u32,
                &mut needed,
                &mut count,
                &mut resume,
                null(),
            );
            let list = buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW;
            for i in 0..count as usize {
                let s = &*list.add(i);
                out.push(Service {
                    name: from_pwstr(s.lpServiceName),
                    display: from_pwstr(s.lpDisplayName),
                    pid: s.ServiceStatusProcess.dwProcessId,
                });
            }
            if ok != 0 || resume == 0 || count == 0 {
                return out;
            }
        }
    }
}

/// Detiene un servicio. No cambia su tipo de inicio: al reiniciar vuelve solo.
pub fn stop(name: &str) -> Result<(), String> {
    let denied = || match unsafe { GetLastError() } {
        ERROR_ACCESS_DENIED => {
            t("Hace falta abrir RAM Saver como administrador.", "RAM Saver must be opened as administrator.")
                .to_string()
        }
        code => tr!("Windows rechazó la operación (código {code})." => "Windows rejected the operation (code {code})."),
    };
    unsafe {
        let scm = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
        if scm.is_null() {
            return Err(denied());
        }
        let scm = Sc(scm);
        let svc = OpenServiceW(scm.0, wide(name).as_ptr(), SERVICE_STOP | SERVICE_QUERY_STATUS);
        if svc.is_null() {
            return Err(denied());
        }
        let svc = Sc(svc);
        let mut st: SERVICE_STATUS = zeroed();
        if ControlService(svc.0, SERVICE_CONTROL_STOP, &mut st) == 0 {
            return Err(denied());
        }
        for _ in 0..40 {
            let mut needed = 0u32;
            let mut sp: SERVICE_STATUS_PROCESS = zeroed();
            QueryServiceStatusEx(
                svc.0,
                SC_STATUS_PROCESS_INFO,
                &mut sp as *mut _ as *mut u8,
                size_of::<SERVICE_STATUS_PROCESS>() as u32,
                &mut needed,
            );
            if sp.dwCurrentState == SERVICE_STOPPED {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        Err(t(
            "El servicio está tardando en detenerse; revisa de nuevo en un momento.",
            "The service is taking a while to stop; check again in a moment.",
        )
        .into())
    }
}
