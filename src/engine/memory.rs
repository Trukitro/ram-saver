//! Estado global de la memoria física y virtual.

use std::{
    ffi::c_void,
    mem::{size_of, zeroed},
    ptr::null_mut,
};
use windows_sys::{
    Wdk::System::SystemInformation::NtQuerySystemInformation,
    Win32::System::{
        ProcessStatus::{K32GetPerformanceInfo, PERFORMANCE_INFORMATION},
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
    },
};

pub const SYSTEM_MEMORY_LIST_INFORMATION: i32 = 80;

#[derive(Clone, Copy, Debug, Default)]
pub struct MemoryStatus {
    pub total: u64,
    pub available: u64,
    /// Caché (standby + modificada): RAM "ocupada" que Windows devuelve al instante.
    pub cached: u64,
    pub commit: u64,
    pub commit_limit: u64,
    /// Memoria del kernel que no puede paginarse: si crece mucho suele ser un driver.
    pub nonpaged: u64,
    /// Datos que faltan por escribir en disco (0 si Windows no lo dice).
    pub modified: u64,
    /// Caché que Windows considera menos útil (la que vacía el nivel Profunda).
    /// Solo se sabe con permisos de administrador.
    pub low_priority: Option<u64>,
}

impl MemoryStatus {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }
    pub fn used_pct(&self) -> f32 {
        ratio(self.used(), self.total) * 100.0
    }
    pub fn commit_pct(&self) -> f32 {
        ratio(self.commit, self.commit_limit) * 100.0
    }
}

pub fn ratio(a: u64, b: u64) -> f32 {
    if b == 0 { 0.0 } else { (a as f64 / b as f64) as f32 }
}

#[repr(C)]
#[derive(Default)]
struct MemoryListInfo {
    zero: usize,
    free: usize,
    modified: usize,
    modified_no_write: usize,
    bad: usize,
    standby_by_priority: [usize; 8],
    repurposed_by_priority: [usize; 8],
    modified_pagefile: usize,
}

pub fn read() -> MemoryStatus {
    unsafe {
        let mut ms: MEMORYSTATUSEX = zeroed();
        ms.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        GlobalMemoryStatusEx(&mut ms);

        let mut pi: PERFORMANCE_INFORMATION = zeroed();
        K32GetPerformanceInfo(&mut pi, size_of::<PERFORMANCE_INFORMATION>() as u32);
        let page = pi.PageSize as u64;

        // Con privilegios la cifra es exacta; sin ellos usamos la aproximación pública.
        let mut list = MemoryListInfo::default();
        let status = NtQuerySystemInformation(
            SYSTEM_MEMORY_LIST_INFORMATION,
            &mut list as *mut _ as *mut c_void,
            size_of::<MemoryListInfo>() as u32,
            null_mut(),
        );
        let cached = if status >= 0 {
            list.standby_by_priority.iter().sum::<usize>() as u64 * page
        } else {
            pi.SystemCache as u64 * page
        };

        MemoryStatus {
            total: ms.ullTotalPhys,
            available: ms.ullAvailPhys,
            cached: cached.min(ms.ullAvailPhys),
            commit: pi.CommitTotal as u64 * page,
            commit_limit: pi.CommitLimit as u64 * page,
            modified: if status >= 0 { (list.modified + list.modified_no_write) as u64 * page } else { 0 },
            nonpaged: pi.KernelNonpaged as u64 * page,
            low_priority: (status >= 0).then(|| list.standby_by_priority[0] as u64 * page),
        }
    }
}
