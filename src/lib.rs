//! Native dual-arch (x64 + ARM64) Windows ODBC 3.8 driver for Amazon Athena in pure Rust.

#[cfg(feature = "arrow-adbc")]
pub mod adbc;
#[cfg(feature = "arrow-adbc")]
pub mod arrow_engine;
pub mod aws;
pub mod config;
pub mod diag;
pub mod ffi;
pub mod handle;
pub mod info;
pub mod odbc_types;
pub mod result;
pub mod sigv4;

/// Stub so `exports.def` links cleanly even when built with `--no-default-features` (ODBC-only lite DLL).
#[cfg(not(feature = "arrow-adbc"))]
#[no_mangle]
pub unsafe extern "C" fn AdbcDriverInit(
    _version: std::ffi::c_int,
    _raw_driver: *mut std::ffi::c_void,
    _error: *mut std::ffi::c_void,
) -> u8 {
    2 // ADBC_STATUS_NOT_IMPLEMENTED
}

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

static LOG_STATE: Mutex<Option<(PathBuf, u8)>> = Mutex::new(None);

pub fn init_logger(log_path: Option<&str>, level: u8) {
    if level == 0 {
        return;
    }
    let path = match log_path {
        Some(p) if !p.is_empty() => {
            let pb = PathBuf::from(p);
            if pb.extension().is_some() {
                pb
            } else {
                pb.join("athena_odbc_rs.log")
            }
        }
        _ => std::env::temp_dir().join("athena_odbc_rs.log"),
    };
    if let Ok(mut guard) = LOG_STATE.lock() {
        *guard = Some((path, level));
    }
}

pub fn trace_log(msg: &str) {
    let Ok(guard) = LOG_STATE.lock() else {
        return;
    };
    let Some((ref path, level)) = *guard else {
        return;
    };
    if level == 0 {
        return;
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let ts = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ");
        let _ = writeln!(f, "[{}] {}", ts, msg);
    }
}
