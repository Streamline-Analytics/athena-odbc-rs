//! Apache Arrow ADBC 1.0 / 1.1 C ABI Driver (`AdbcDriverInit`).
//! Enables zero-copy Arrow streaming from Amazon Athena directly into Python (`adbc-driver-manager`,
//! PyArrow, Polars, DuckDB), Rust, Go, C#, and R on macOS ARM64, Windows ARM64, and Windows x64!

#![allow(non_camel_case_types, non_snake_case, dead_code, clippy::missing_safety_doc)]

use crate::arrow_engine::execute_to_arrow;
use crate::aws::AthenaClient;
use crate::config::{ConnectionConfig, ResultFetcherMode};
use arrow_array::ffi_stream::FFI_ArrowArrayStream;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub type AdbcStatusCode = u8;

pub const ADBC_STATUS_OK: AdbcStatusCode = 0;
pub const ADBC_STATUS_UNKNOWN: AdbcStatusCode = 1;
pub const ADBC_STATUS_NOT_IMPLEMENTED: AdbcStatusCode = 2;
pub const ADBC_STATUS_NOT_FOUND: AdbcStatusCode = 3;
pub const ADBC_STATUS_INVALID_ARGUMENT: AdbcStatusCode = 6;
pub const ADBC_STATUS_INVALID_STATE: AdbcStatusCode = 7;
pub const ADBC_STATUS_IO: AdbcStatusCode = 10;

pub const ADBC_VERSION_1_0_0: c_int = 1_000_000;
pub const ADBC_VERSION_1_1_0: c_int = 1_001_000;

#[repr(C)]
pub struct AdbcError {
    pub message: *mut c_char,
    pub vendor_code: i32,
    pub sqlstate: [c_char; 5],
    pub release: Option<unsafe extern "C" fn(*mut AdbcError)>,
    pub private_data: *mut c_void,
    pub private_driver: *const AdbcDriver,
}

#[repr(C)]
pub struct AdbcDatabase {
    pub private_data: *mut c_void,
    pub private_driver: *mut AdbcDriver,
}

#[repr(C)]
pub struct AdbcConnection {
    pub private_data: *mut c_void,
    pub private_driver: *mut AdbcDriver,
}

#[repr(C)]
pub struct AdbcStatement {
    pub private_data: *mut c_void,
    pub private_driver: *mut AdbcDriver,
}

/// Official ADBC 1.0.0 C Driver Function Table layout (exact field order per `adbc.h`).
#[repr(C)]
pub struct AdbcDriver {
    pub private_data: *mut c_void,
    pub private_manager: *mut c_void,
    pub release: Option<unsafe extern "C" fn(*mut AdbcDriver, *mut AdbcError) -> AdbcStatusCode>,

    pub DatabaseInit: Option<unsafe extern "C" fn(*mut AdbcDatabase, *mut AdbcError) -> AdbcStatusCode>,
    pub DatabaseNew: Option<unsafe extern "C" fn(*mut AdbcDatabase, *mut AdbcError) -> AdbcStatusCode>,
    pub DatabaseSetOption: Option<
        unsafe extern "C" fn(*mut AdbcDatabase, *const c_char, *const c_char, *mut AdbcError) -> AdbcStatusCode,
    >,
    pub DatabaseRelease: Option<unsafe extern "C" fn(*mut AdbcDatabase, *mut AdbcError) -> AdbcStatusCode>,

    pub ConnectionCommit: Option<unsafe extern "C" fn(*mut AdbcConnection, *mut AdbcError) -> AdbcStatusCode>,
    pub ConnectionGetInfo: Option<
        unsafe extern "C" fn(
            *mut AdbcConnection,
            *const u32,
            usize,
            *mut FFI_ArrowArrayStream,
            *mut AdbcError,
        ) -> AdbcStatusCode,
    >,
    pub ConnectionGetObjects: Option<
        unsafe extern "C" fn(
            *mut AdbcConnection,
            c_int,
            *const c_char,
            *const c_char,
            *const c_char,
            *mut *const c_char,
            *const c_char,
            *mut FFI_ArrowArrayStream,
            *mut AdbcError,
        ) -> AdbcStatusCode,
    >,
    pub ConnectionGetTableSchema: Option<
        unsafe extern "C" fn(
            *mut AdbcConnection,
            *const c_char,
            *const c_char,
            *const c_char,
            *mut c_void,
            *mut AdbcError,
        ) -> AdbcStatusCode,
    >,
    pub ConnectionGetTableTypes: Option<
        unsafe extern "C" fn(*mut AdbcConnection, *mut FFI_ArrowArrayStream, *mut AdbcError) -> AdbcStatusCode,
    >,
    pub ConnectionInit: Option<
        unsafe extern "C" fn(*mut AdbcConnection, *mut AdbcDatabase, *mut AdbcError) -> AdbcStatusCode,
    >,
    pub ConnectionNew: Option<unsafe extern "C" fn(*mut AdbcConnection, *mut AdbcError) -> AdbcStatusCode>,
    pub ConnectionSetOption: Option<
        unsafe extern "C" fn(*mut AdbcConnection, *const c_char, *const c_char, *mut AdbcError) -> AdbcStatusCode,
    >,
    pub ConnectionReadPartition: Option<
        unsafe extern "C" fn(
            *mut AdbcConnection,
            *const u8,
            usize,
            *mut FFI_ArrowArrayStream,
            *mut AdbcError,
        ) -> AdbcStatusCode,
    >,
    pub ConnectionRelease: Option<unsafe extern "C" fn(*mut AdbcConnection, *mut AdbcError) -> AdbcStatusCode>,
    pub ConnectionRollback: Option<unsafe extern "C" fn(*mut AdbcConnection, *mut AdbcError) -> AdbcStatusCode>,

    pub StatementBind: Option<
        unsafe extern "C" fn(*mut AdbcStatement, *mut c_void, *mut c_void, *mut AdbcError) -> AdbcStatusCode,
    >,
    pub StatementBindStream: Option<
        unsafe extern "C" fn(*mut AdbcStatement, *mut FFI_ArrowArrayStream, *mut AdbcError) -> AdbcStatusCode,
    >,
    pub StatementExecuteQuery: Option<
        unsafe extern "C" fn(
            *mut AdbcStatement,
            *mut FFI_ArrowArrayStream,
            *mut i64,
            *mut AdbcError,
        ) -> AdbcStatusCode,
    >,
    pub StatementExecutePartitions: Option<
        unsafe extern "C" fn(
            *mut AdbcStatement,
            *mut c_void,
            *mut c_void,
            *mut i64,
            *mut AdbcError,
        ) -> AdbcStatusCode,
    >,
    pub StatementGetParameterSchema: Option<
        unsafe extern "C" fn(*mut AdbcStatement, *mut c_void, *mut AdbcError) -> AdbcStatusCode,
    >,
    pub StatementNew: Option<
        unsafe extern "C" fn(*mut AdbcConnection, *mut AdbcStatement, *mut AdbcError) -> AdbcStatusCode,
    >,
    pub StatementPrepare: Option<unsafe extern "C" fn(*mut AdbcStatement, *mut AdbcError) -> AdbcStatusCode>,
    pub StatementRelease: Option<unsafe extern "C" fn(*mut AdbcStatement, *mut AdbcError) -> AdbcStatusCode>,
    pub StatementSetOption: Option<
        unsafe extern "C" fn(*mut AdbcStatement, *const c_char, *const c_char, *mut AdbcError) -> AdbcStatusCode,
    >,
    pub StatementSetSqlQuery: Option<
        unsafe extern "C" fn(*mut AdbcStatement, *const c_char, *mut AdbcError) -> AdbcStatusCode,
    >,
    pub StatementSetSubstraitPlan: Option<
        unsafe extern "C" fn(*mut AdbcStatement, *const u8, usize, *mut AdbcError) -> AdbcStatusCode,
    >,
}

struct DatabaseState {
    options: HashMap<String, String>,
    config: Option<ConnectionConfig>,
}

struct ConnectionState {
    client: Option<Arc<AthenaClient>>,
    prefer_parquet: bool,
}

struct StatementState {
    client: Arc<AthenaClient>,
    sql: Option<String>,
    prefer_parquet: bool,
    timeout_secs: u64,
    cancel_flag: Arc<AtomicBool>,
}

unsafe extern "C" fn release_error(error: *mut AdbcError) {
    if !error.is_null() && !(*error).message.is_null() {
        let _ = CString::from_raw((*error).message);
        (*error).message = std::ptr::null_mut();
        (*error).release = None;
    }
}

unsafe fn set_error(error: *mut AdbcError, msg: impl Into<String>) {
    if error.is_null() {
        return;
    }
    if let Some(rel) = (*error).release {
        rel(error);
    }
    let clean = msg.into().replace('\0', " ");
    if let Ok(cs) = CString::new(clean) {
        (*error).message = cs.into_raw();
        (*error).release = Some(release_error);
    }
}

unsafe fn cstr_to_string(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    Some(CStr::from_ptr(ptr).to_string_lossy().into_owned())
}

// ============================================================================
// Database Methods
// ============================================================================

unsafe extern "C" fn db_new(db: *mut AdbcDatabase, _err: *mut AdbcError) -> AdbcStatusCode {
    if db.is_null() {
        return ADBC_STATUS_INVALID_ARGUMENT;
    }
    let state = Box::new(DatabaseState {
        options: HashMap::new(),
        config: None,
    });
    (*db).private_data = Box::into_raw(state) as *mut c_void;
    ADBC_STATUS_OK
}

unsafe extern "C" fn db_set_option(
    db: *mut AdbcDatabase,
    key: *const c_char,
    val: *const c_char,
    err: *mut AdbcError,
) -> AdbcStatusCode {
    if db.is_null() || (*db).private_data.is_null() {
        set_error(err, "Invalid AdbcDatabase handle");
        return ADBC_STATUS_INVALID_ARGUMENT;
    }
    let state = &mut *((*db).private_data as *mut DatabaseState);
    let Some(k) = cstr_to_string(key) else {
        set_error(err, "NULL option key");
        return ADBC_STATUS_INVALID_ARGUMENT;
    };
    let v = cstr_to_string(val).unwrap_or_default();
    state.options.insert(k.to_ascii_lowercase(), v);
    ADBC_STATUS_OK
}

unsafe extern "C" fn db_init(db: *mut AdbcDatabase, err: *mut AdbcError) -> AdbcStatusCode {
    if db.is_null() || (*db).private_data.is_null() {
        set_error(err, "Invalid AdbcDatabase handle");
        return ADBC_STATUS_INVALID_ARGUMENT;
    }
    let state = &mut *((*db).private_data as *mut DatabaseState);
    // Support either a `uri` / `connection_string` option or individual key/value options
    let mut parts: Vec<String> = Vec::new();
    if let Some(cs) = state
        .options
        .get("uri")
        .or_else(|| state.options.get("connection_string"))
    {
        parts.push(cs.clone());
    }
    for (k, v) in &state.options {
        let mapped = match k.as_str() {
            "aws.region" | "region" | "awsregion" => "AwsRegion",
            "aws.profile" | "profile" | "awsprofile" => "AWSProfile",
            "athena.catalog" | "catalog" => "Catalog",
            "athena.schema" | "athena.database" | "schema" | "database" => "Schema",
            "athena.workgroup" | "workgroup" => "Workgroup",
            "athena.s3_output_location" | "s3_output_location" | "s3outputlocation" => {
                "S3OutputLocation"
            }
            "athena.result_fetcher" | "result_fetcher" | "resultfetcher" => "ResultFetcher",
            "dsn" => "DSN",
            _ => continue,
        };
        parts.push(format!("{}={}", mapped, v));
    }
    let mut cfg = ConnectionConfig::from_conn_str(&parts.join(";"));
    // Default ADBC to Parquet UNLOAD when not explicitly overridden
    if !state.options.contains_key("resultfetcher")
        && !state.options.contains_key("result_fetcher")
        && !state.options.contains_key("athena.result_fetcher")
    {
        cfg.result_fetcher = ResultFetcherMode::Parquet;
    }
    state.config = Some(cfg);
    ADBC_STATUS_OK
}

unsafe extern "C" fn db_release(db: *mut AdbcDatabase, _err: *mut AdbcError) -> AdbcStatusCode {
    if !db.is_null() && !(*db).private_data.is_null() {
        drop(Box::from_raw((*db).private_data as *mut DatabaseState));
        (*db).private_data = std::ptr::null_mut();
    }
    ADBC_STATUS_OK
}

// ============================================================================
// Connection Methods
// ============================================================================

unsafe extern "C" fn conn_new(conn: *mut AdbcConnection, _err: *mut AdbcError) -> AdbcStatusCode {
    if conn.is_null() {
        return ADBC_STATUS_INVALID_ARGUMENT;
    }
    let state = Box::new(ConnectionState {
        client: None,
        prefer_parquet: true,
    });
    (*conn).private_data = Box::into_raw(state) as *mut c_void;
    ADBC_STATUS_OK
}

unsafe extern "C" fn conn_set_option(
    conn: *mut AdbcConnection,
    key: *const c_char,
    val: *const c_char,
    _err: *mut AdbcError,
) -> AdbcStatusCode {
    if !conn.is_null() && !(*conn).private_data.is_null() {
        let state = &mut *((*conn).private_data as *mut ConnectionState);
        if let (Some(k), Some(v)) = (cstr_to_string(key), cstr_to_string(val)) {
            if k.eq_ignore_ascii_case("athena.result_fetcher")
                || k.eq_ignore_ascii_case("result_fetcher")
            {
                state.prefer_parquet = matches!(
                    v.to_ascii_lowercase().as_str(),
                    "parquet" | "arrow" | "unload"
                );
            }
        }
    }
    ADBC_STATUS_OK
}

unsafe extern "C" fn conn_init(
    conn: *mut AdbcConnection,
    db: *mut AdbcDatabase,
    err: *mut AdbcError,
) -> AdbcStatusCode {
    if conn.is_null() || (*conn).private_data.is_null() || db.is_null() || (*db).private_data.is_null()
    {
        set_error(err, "Invalid AdbcConnection or AdbcDatabase handle");
        return ADBC_STATUS_INVALID_ARGUMENT;
    }
    let db_state = &*((*db).private_data as *const DatabaseState);
    let Some(ref cfg) = db_state.config else {
        set_error(err, "AdbcDatabase not initialized");
        return ADBC_STATUS_INVALID_STATE;
    };

    match AthenaClient::connect(cfg.clone()) {
        Ok(client) => {
            if let Err(e) = client.validate_connection() {
                set_error(err, e);
                return ADBC_STATUS_IO;
            }
            let cstate = &mut *((*conn).private_data as *mut ConnectionState);
            cstate.prefer_parquet = matches!(
                client.config.result_fetcher,
                ResultFetcherMode::Parquet | ResultFetcherMode::Auto
            );
            cstate.client = Some(Arc::new(client));
            ADBC_STATUS_OK
        }
        Err(e) => {
            set_error(err, e);
            ADBC_STATUS_IO
        }
    }
}

unsafe extern "C" fn conn_release(
    conn: *mut AdbcConnection,
    _err: *mut AdbcError,
) -> AdbcStatusCode {
    if !conn.is_null() && !(*conn).private_data.is_null() {
        drop(Box::from_raw((*conn).private_data as *mut ConnectionState));
        (*conn).private_data = std::ptr::null_mut();
    }
    ADBC_STATUS_OK
}

// ============================================================================
// Statement Methods (Zero-Copy ArrowArrayStream Export)
// ============================================================================

unsafe extern "C" fn stmt_new(
    conn: *mut AdbcConnection,
    stmt: *mut AdbcStatement,
    err: *mut AdbcError,
) -> AdbcStatusCode {
    if conn.is_null() || (*conn).private_data.is_null() || stmt.is_null() {
        set_error(err, "Invalid AdbcConnection or AdbcStatement handle");
        return ADBC_STATUS_INVALID_ARGUMENT;
    }
    let cstate = &*((*conn).private_data as *const ConnectionState);
    let Some(ref client) = cstate.client else {
        set_error(err, "AdbcConnection not initialized");
        return ADBC_STATUS_INVALID_STATE;
    };
    let sstate = Box::new(StatementState {
        client: client.clone(),
        sql: None,
        prefer_parquet: cstate.prefer_parquet,
        timeout_secs: client.config.query_timeout_secs,
        cancel_flag: Arc::new(AtomicBool::new(false)),
    });
    (*stmt).private_data = Box::into_raw(sstate) as *mut c_void;
    ADBC_STATUS_OK
}

unsafe extern "C" fn stmt_set_option(
    stmt: *mut AdbcStatement,
    key: *const c_char,
    val: *const c_char,
    _err: *mut AdbcError,
) -> AdbcStatusCode {
    if !stmt.is_null() && !(*stmt).private_data.is_null() {
        let sstate = &mut *((*stmt).private_data as *mut StatementState);
        if let (Some(k), Some(v)) = (cstr_to_string(key), cstr_to_string(val)) {
            if k.eq_ignore_ascii_case("athena.result_fetcher")
                || k.eq_ignore_ascii_case("result_fetcher")
            {
                sstate.prefer_parquet = matches!(
                    v.to_ascii_lowercase().as_str(),
                    "parquet" | "arrow" | "unload"
                );
            }
        }
    }
    ADBC_STATUS_OK
}

unsafe extern "C" fn stmt_set_sql_query(
    stmt: *mut AdbcStatement,
    query: *const c_char,
    err: *mut AdbcError,
) -> AdbcStatusCode {
    if stmt.is_null() || (*stmt).private_data.is_null() {
        set_error(err, "Invalid AdbcStatement handle");
        return ADBC_STATUS_INVALID_ARGUMENT;
    }
    let sstate = &mut *((*stmt).private_data as *mut StatementState);
    let Some(sql) = cstr_to_string(query) else {
        set_error(err, "NULL SQL query");
        return ADBC_STATUS_INVALID_ARGUMENT;
    };
    sstate.sql = Some(sql);
    ADBC_STATUS_OK
}

unsafe extern "C" fn stmt_prepare(
    stmt: *mut AdbcStatement,
    err: *mut AdbcError,
) -> AdbcStatusCode {
    if stmt.is_null() || (*stmt).private_data.is_null() {
        set_error(err, "Invalid AdbcStatement handle");
        return ADBC_STATUS_INVALID_ARGUMENT;
    }
    ADBC_STATUS_OK
}

unsafe extern "C" fn stmt_execute_query(
    stmt: *mut AdbcStatement,
    out_stream: *mut FFI_ArrowArrayStream,
    rows_affected: *mut i64,
    err: *mut AdbcError,
) -> AdbcStatusCode {
    if stmt.is_null() || (*stmt).private_data.is_null() {
        set_error(err, "Invalid AdbcStatement handle");
        return ADBC_STATUS_INVALID_ARGUMENT;
    }
    let sstate = &*((*stmt).private_data as *const StatementState);
    let Some(ref sql) = sstate.sql else {
        set_error(err, "No SQL query set on AdbcStatement");
        return ADBC_STATUS_INVALID_STATE;
    };

    if !rows_affected.is_null() {
        *rows_affected = -1;
    }

    match execute_to_arrow(
        sstate.client.clone(),
        sql,
        &sstate.cancel_flag,
        sstate.timeout_secs,
        sstate.prefer_parquet,
    ) {
        Ok(res) => {
            if !out_stream.is_null() {
                let ffi_stream = FFI_ArrowArrayStream::new(res.reader);
                std::ptr::write(out_stream, ffi_stream);
            }
            ADBC_STATUS_OK
        }
        Err(e) => {
            set_error(err, e);
            ADBC_STATUS_IO
        }
    }
}

unsafe extern "C" fn stmt_release(
    stmt: *mut AdbcStatement,
    _err: *mut AdbcError,
) -> AdbcStatusCode {
    if !stmt.is_null() && !(*stmt).private_data.is_null() {
        drop(Box::from_raw((*stmt).private_data as *mut StatementState));
        (*stmt).private_data = std::ptr::null_mut();
    }
    ADBC_STATUS_OK
}

unsafe extern "C" fn driver_release(
    _driver: *mut AdbcDriver,
    _err: *mut AdbcError,
) -> AdbcStatusCode {
    ADBC_STATUS_OK
}

/// Standard ADBC 1.0 / 1.1 Entrypoint exported by the shared library (`athena_odbc.dll` / `libathena_odbc.dylib`).
#[no_mangle]
pub unsafe extern "C" fn AdbcDriverInit(
    version: c_int,
    raw_driver: *mut c_void,
    error: *mut AdbcError,
) -> AdbcStatusCode {
    if raw_driver.is_null() {
        set_error(error, "raw_driver is NULL");
        return ADBC_STATUS_INVALID_ARGUMENT;
    }
    if version != ADBC_VERSION_1_0_0 && version != ADBC_VERSION_1_1_0 {
        set_error(error, format!("Unsupported ADBC version: {}", version));
        return ADBC_STATUS_NOT_IMPLEMENTED;
    }

    let drv = &mut *(raw_driver as *mut AdbcDriver);
    std::ptr::write_bytes(drv, 0, 1);
    drv.release = Some(driver_release);
    drv.DatabaseNew = Some(db_new);
    drv.DatabaseSetOption = Some(db_set_option);
    drv.DatabaseInit = Some(db_init);
    drv.DatabaseRelease = Some(db_release);
    drv.ConnectionNew = Some(conn_new);
    drv.ConnectionSetOption = Some(conn_set_option);
    drv.ConnectionInit = Some(conn_init);
    drv.ConnectionRelease = Some(conn_release);
    drv.StatementNew = Some(stmt_new);
    drv.StatementSetOption = Some(stmt_set_option);
    drv.StatementSetSqlQuery = Some(stmt_set_sql_query);
    drv.StatementPrepare = Some(stmt_prepare);
    drv.StatementExecuteQuery = Some(stmt_execute_query);
    drv.StatementRelease = Some(stmt_release);

    ADBC_STATUS_OK
}
