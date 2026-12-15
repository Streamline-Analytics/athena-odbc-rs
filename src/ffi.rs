//! ODBC 3.8 C ABI exported functions (64-bit Windows x64 & ARM64).
//! Every exported function is wrapped in `catch_unwind` so a Rust panic can never crash a host process (e.g. Power BI Desktop).

#![allow(non_snake_case, clippy::missing_safety_doc)]

use crate::diag::DiagList;
use crate::handle::{ColBinding, DbcHandle, EnvHandle, StmtHandle};
use crate::info::{
    build_type_info_result_set, lookup_info, InfoValue, SQL_API_ALL_FUNCTIONS,
    SQL_API_ODBC3_ALL_FUNCTIONS, SUPPORTED_FUNCTIONS,
};
use crate::odbc_types::*;
use crate::result::{write_field_to_c_buf, WriteFieldResult};
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::Ordering;

fn guard(f: impl FnOnce() -> SQLRETURN) -> SQLRETURN {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(rc) => rc,
        Err(_) => {
            crate::trace_log("PANIC caught at ODBC FFI boundary");
            SQL_ERROR
        }
    }
}

// ============================================================================
// Handle Lifecycle
// ============================================================================

#[no_mangle]
pub unsafe extern "system" fn SQLAllocHandle(
    HandleType: SQLSMALLINT,
    InputHandle: SQLHANDLE,
    OutputHandlePtr: *mut SQLHANDLE,
) -> SQLRETURN {
    guard(|| {
        if OutputHandlePtr.is_null() {
            return SQL_ERROR;
        }
        *OutputHandlePtr = std::ptr::null_mut();

        match HandleType {
            SQL_HANDLE_ENV => {
                let env = Box::new(EnvHandle::new());
                *OutputHandlePtr = Box::into_raw(env) as SQLHANDLE;
                SQL_SUCCESS
            }
            SQL_HANDLE_DBC => {
                if InputHandle.is_null() {
                    return SQL_INVALID_HANDLE;
                }
                let dbc = Box::new(DbcHandle::new());
                *OutputHandlePtr = Box::into_raw(dbc) as SQLHANDLE;
                SQL_SUCCESS
            }
            SQL_HANDLE_STMT => {
                if InputHandle.is_null() {
                    return SQL_INVALID_HANDLE;
                }
                let dbc = &*(InputHandle as *const DbcHandle);
                let stmt = Box::new(StmtHandle::new(dbc));
                *OutputHandlePtr = Box::into_raw(stmt) as SQLHANDLE;
                SQL_SUCCESS
            }
            _ => SQL_ERROR,
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLFreeHandle(
    HandleType: SQLSMALLINT,
    Handle: SQLHANDLE,
) -> SQLRETURN {
    guard(|| {
        if Handle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        match HandleType {
            SQL_HANDLE_ENV => {
                drop(Box::from_raw(Handle as *mut EnvHandle));
                SQL_SUCCESS
            }
            SQL_HANDLE_DBC => {
                drop(Box::from_raw(Handle as *mut DbcHandle));
                SQL_SUCCESS
            }
            SQL_HANDLE_STMT => {
                drop(Box::from_raw(Handle as *mut StmtHandle));
                SQL_SUCCESS
            }
            _ => SQL_INVALID_HANDLE,
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLAllocStmt(
    ConnectionHandle: SQLHDBC,
    StatementHandle: *mut SQLHSTMT,
) -> SQLRETURN {
    SQLAllocHandle(SQL_HANDLE_STMT, ConnectionHandle, StatementHandle)
}

#[no_mangle]
pub unsafe extern "system" fn SQLFreeStmt(
    StatementHandle: SQLHSTMT,
    Option: SQLUSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        match Option {
            SQL_DROP => {
                drop(Box::from_raw(StatementHandle as *mut StmtHandle));
                SQL_SUCCESS
            }
            SQL_CLOSE => {
                let stmt = &mut *(StatementHandle as *mut StmtHandle);
                stmt.close_cursor();
                SQL_SUCCESS
            }
            SQL_UNBIND => {
                let stmt = &mut *(StatementHandle as *mut StmtHandle);
                stmt.bindings.clear();
                SQL_SUCCESS
            }
            SQL_RESET_PARAMS => SQL_SUCCESS,
            _ => SQL_ERROR,
        }
    })
}

// ============================================================================
// Environment Attributes
// ============================================================================

#[no_mangle]
pub unsafe extern "system" fn SQLSetEnvAttr(
    EnvironmentHandle: SQLHENV,
    Attribute: SQLINTEGER,
    ValuePtr: SQLPOINTER,
    _StringLength: SQLINTEGER,
) -> SQLRETURN {
    guard(|| {
        if EnvironmentHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let env = &mut *(EnvironmentHandle as *mut EnvHandle);
        env.diag.clear();
        match Attribute {
            SQL_ATTR_ODBC_VERSION => {
                env.odbc_version = ValuePtr as usize;
                SQL_SUCCESS
            }
            SQL_ATTR_CONNECTION_POOLING | SQL_ATTR_CP_MATCH => SQL_SUCCESS,
            _ => SQL_SUCCESS,
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetEnvAttr(
    EnvironmentHandle: SQLHENV,
    Attribute: SQLINTEGER,
    ValuePtr: SQLPOINTER,
    _BufferLength: SQLINTEGER,
    StringLengthPtr: *mut SQLINTEGER,
) -> SQLRETURN {
    guard(|| {
        if EnvironmentHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let env = &mut *(EnvironmentHandle as *mut EnvHandle);
        env.diag.clear();
        match Attribute {
            SQL_ATTR_ODBC_VERSION => {
                if !ValuePtr.is_null() {
                    *(ValuePtr as *mut u32) = env.odbc_version as u32;
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = 4;
                }
                SQL_SUCCESS
            }
            _ => SQL_SUCCESS,
        }
    })
}

// ============================================================================
// Connection & Connection Attributes
// ============================================================================

#[no_mangle]
pub unsafe extern "system" fn SQLDriverConnectW(
    ConnectionHandle: SQLHDBC,
    _WindowHandle: SQLHWND,
    InConnectionString: *const SQLWCHAR,
    StringLength1: SQLSMALLINT,
    OutConnectionString: *mut SQLWCHAR,
    BufferLength: SQLSMALLINT,
    StringLength2Ptr: *mut SQLSMALLINT,
    _DriverCompletion: SQLUSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if ConnectionHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let dbc = &mut *(ConnectionHandle as *mut DbcHandle);
        dbc.diag.clear();

        let conn_str = read_sqlwstr(InConnectionString, StringLength1 as SQLINTEGER)
            .unwrap_or_default();
        match dbc.connect_with_str(&conn_str) {
            Ok(out_str) => {
                let truncated =
                    write_wstr_chars(&out_str, OutConnectionString, BufferLength, StringLength2Ptr);
                if truncated && !OutConnectionString.is_null() && BufferLength > 0 {
                    dbc.diag.push("01004", "Connection string truncated");
                    SQL_SUCCESS_WITH_INFO
                } else {
                    SQL_SUCCESS
                }
            }
            Err(e) => {
                crate::trace_log(&format!("SQLDriverConnectW error: {}", e));
                dbc.diag.push("08001", e);
                SQL_ERROR
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLDriverConnect(
    ConnectionHandle: SQLHDBC,
    _WindowHandle: SQLHWND,
    InConnectionString: *const SQLCHAR,
    StringLength1: SQLSMALLINT,
    OutConnectionString: *mut SQLCHAR,
    BufferLength: SQLSMALLINT,
    StringLength2Ptr: *mut SQLSMALLINT,
    _DriverCompletion: SQLUSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if ConnectionHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let dbc = &mut *(ConnectionHandle as *mut DbcHandle);
        dbc.diag.clear();

        let conn_str =
            read_sqlstr(InConnectionString, StringLength1 as SQLINTEGER).unwrap_or_default();
        match dbc.connect_with_str(&conn_str) {
            Ok(out_str) => {
                let _ = write_astr_bytes(
                    &out_str,
                    OutConnectionString,
                    BufferLength,
                    StringLength2Ptr,
                );
                SQL_SUCCESS
            }
            Err(e) => {
                dbc.diag.push("08001", e);
                SQL_ERROR
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLConnectW(
    ConnectionHandle: SQLHDBC,
    ServerName: *const SQLWCHAR,
    NameLength1: SQLSMALLINT,
    UserName: *const SQLWCHAR,
    NameLength2: SQLSMALLINT,
    Authentication: *const SQLWCHAR,
    NameLength3: SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if ConnectionHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let dbc = &mut *(ConnectionHandle as *mut DbcHandle);
        dbc.diag.clear();

        let dsn = read_sqlwstr(ServerName, NameLength1 as SQLINTEGER).unwrap_or_default();
        let uid = read_sqlwstr(UserName, NameLength2 as SQLINTEGER).unwrap_or_default();
        let pwd = read_sqlwstr(Authentication, NameLength3 as SQLINTEGER).unwrap_or_default();

        let mut parts = Vec::new();
        if !dsn.is_empty() {
            parts.push(format!("DSN={}", dsn));
        }
        if !uid.is_empty() {
            parts.push(format!("UID={}", uid));
        }
        if !pwd.is_empty() {
            parts.push(format!("PWD={{{}}}", pwd));
        }

        match dbc.connect_with_str(&parts.join(";")) {
            Ok(_) => SQL_SUCCESS,
            Err(e) => {
                dbc.diag.push("08001", e);
                SQL_ERROR
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLConnect(
    ConnectionHandle: SQLHDBC,
    ServerName: *const SQLCHAR,
    NameLength1: SQLSMALLINT,
    UserName: *const SQLCHAR,
    NameLength2: SQLSMALLINT,
    Authentication: *const SQLCHAR,
    NameLength3: SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if ConnectionHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let dbc = &mut *(ConnectionHandle as *mut DbcHandle);
        dbc.diag.clear();

        let dsn = read_sqlstr(ServerName, NameLength1 as SQLINTEGER).unwrap_or_default();
        let uid = read_sqlstr(UserName, NameLength2 as SQLINTEGER).unwrap_or_default();
        let pwd = read_sqlstr(Authentication, NameLength3 as SQLINTEGER).unwrap_or_default();

        let mut parts = Vec::new();
        if !dsn.is_empty() {
            parts.push(format!("DSN={}", dsn));
        }
        if !uid.is_empty() {
            parts.push(format!("UID={}", uid));
        }
        if !pwd.is_empty() {
            parts.push(format!("PWD={{{}}}", pwd));
        }

        match dbc.connect_with_str(&parts.join(";")) {
            Ok(_) => SQL_SUCCESS,
            Err(e) => {
                dbc.diag.push("08001", e);
                SQL_ERROR
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLBrowseConnectW(
    ConnectionHandle: SQLHDBC,
    InConnectionString: *const SQLWCHAR,
    StringLength1: SQLSMALLINT,
    OutConnectionString: *mut SQLWCHAR,
    BufferLength: SQLSMALLINT,
    StringLength2Ptr: *mut SQLSMALLINT,
) -> SQLRETURN {
    SQLDriverConnectW(
        ConnectionHandle,
        std::ptr::null_mut(),
        InConnectionString,
        StringLength1,
        OutConnectionString,
        BufferLength,
        StringLength2Ptr,
        SQL_DRIVER_NOPROMPT,
    )
}

#[no_mangle]
pub unsafe extern "system" fn SQLDisconnect(ConnectionHandle: SQLHDBC) -> SQLRETURN {
    guard(|| {
        if ConnectionHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let dbc = &mut *(ConnectionHandle as *mut DbcHandle);
        dbc.disconnect();
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLSetConnectAttrW(
    ConnectionHandle: SQLHDBC,
    Attribute: SQLINTEGER,
    ValuePtr: SQLPOINTER,
    StringLength: SQLINTEGER,
) -> SQLRETURN {
    guard(|| {
        if ConnectionHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let dbc = &mut *(ConnectionHandle as *mut DbcHandle);
        dbc.diag.clear();
        match Attribute {
            SQL_ATTR_LOGIN_TIMEOUT => {
                dbc.login_timeout = ValuePtr as usize;
                SQL_SUCCESS
            }
            SQL_ATTR_CONNECTION_TIMEOUT => {
                dbc.connection_timeout = ValuePtr as usize;
                SQL_SUCCESS
            }
            SQL_ATTR_AUTOCOMMIT => {
                dbc.autocommit = ValuePtr as usize;
                SQL_SUCCESS
            }
            SQL_ATTR_CURRENT_CATALOG => {
                let char_len = if StringLength > 0 {
                    StringLength / 2
                } else {
                    StringLength
                };
                if let Some(cat) = read_sqlwstr(ValuePtr as *const SQLWCHAR, char_len) {
                    if !cat.is_empty() {
                        dbc.config.catalog = cat;
                    }
                }
                SQL_SUCCESS
            }
            _ => SQL_SUCCESS,
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLSetConnectAttr(
    ConnectionHandle: SQLHDBC,
    Attribute: SQLINTEGER,
    ValuePtr: SQLPOINTER,
    StringLength: SQLINTEGER,
) -> SQLRETURN {
    if Attribute == SQL_ATTR_CURRENT_CATALOG && !ConnectionHandle.is_null() {
        return guard(|| {
            let dbc = &mut *(ConnectionHandle as *mut DbcHandle);
            if let Some(cat) = read_sqlstr(ValuePtr as *const SQLCHAR, StringLength) {
                if !cat.is_empty() {
                    dbc.config.catalog = cat;
                }
            }
            SQL_SUCCESS
        });
    }
    SQLSetConnectAttrW(ConnectionHandle, Attribute, ValuePtr, StringLength)
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetConnectAttrW(
    ConnectionHandle: SQLHDBC,
    Attribute: SQLINTEGER,
    ValuePtr: SQLPOINTER,
    BufferLength: SQLINTEGER,
    StringLengthPtr: *mut SQLINTEGER,
) -> SQLRETURN {
    guard(|| {
        if ConnectionHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let dbc = &mut *(ConnectionHandle as *mut DbcHandle);
        dbc.diag.clear();
        match Attribute {
            SQL_ATTR_AUTOCOMMIT => {
                if !ValuePtr.is_null() {
                    *(ValuePtr as *mut u32) = dbc.autocommit as u32;
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = 4;
                }
                SQL_SUCCESS
            }
            SQL_ATTR_LOGIN_TIMEOUT => {
                if !ValuePtr.is_null() {
                    *(ValuePtr as *mut u32) = dbc.login_timeout as u32;
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = 4;
                }
                SQL_SUCCESS
            }
            SQL_ATTR_CONNECTION_TIMEOUT => {
                if !ValuePtr.is_null() {
                    *(ValuePtr as *mut u32) = dbc.connection_timeout as u32;
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = 4;
                }
                SQL_SUCCESS
            }
            SQL_ATTR_CONNECTION_DEAD => {
                if !ValuePtr.is_null() {
                    *(ValuePtr as *mut u32) = if dbc.connected {
                        SQL_CD_FALSE
                    } else {
                        SQL_CD_TRUE
                    };
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = 4;
                }
                SQL_SUCCESS
            }
            SQL_ATTR_CURRENT_CATALOG => {
                let mut out_len: SQLSMALLINT = 0;
                let _ = write_wstr_bytes(
                    &dbc.config.catalog,
                    ValuePtr,
                    BufferLength.min(i16::MAX as i32) as SQLSMALLINT,
                    &mut out_len,
                );
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = out_len as SQLINTEGER;
                }
                SQL_SUCCESS
            }
            _ => {
                if !ValuePtr.is_null() && BufferLength >= 4 {
                    *(ValuePtr as *mut u32) = 0;
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = 4;
                }
                SQL_SUCCESS
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetConnectAttr(
    ConnectionHandle: SQLHDBC,
    Attribute: SQLINTEGER,
    ValuePtr: SQLPOINTER,
    BufferLength: SQLINTEGER,
    StringLengthPtr: *mut SQLINTEGER,
) -> SQLRETURN {
    if Attribute == SQL_ATTR_CURRENT_CATALOG && !ConnectionHandle.is_null() {
        return guard(|| {
            let dbc = &mut *(ConnectionHandle as *mut DbcHandle);
            let mut out_len: SQLSMALLINT = 0;
            let _ = write_astr_bytes(
                &dbc.config.catalog,
                ValuePtr as *mut SQLCHAR,
                BufferLength.min(i16::MAX as i32) as SQLSMALLINT,
                &mut out_len,
            );
            if !StringLengthPtr.is_null() {
                *StringLengthPtr = out_len as SQLINTEGER;
            }
            SQL_SUCCESS
        });
    }
    SQLGetConnectAttrW(
        ConnectionHandle,
        Attribute,
        ValuePtr,
        BufferLength,
        StringLengthPtr,
    )
}

// ============================================================================
// Statement Attributes & Execution
// ============================================================================

#[no_mangle]
pub unsafe extern "system" fn SQLSetStmtAttrW(
    StatementHandle: SQLHSTMT,
    Attribute: SQLINTEGER,
    ValuePtr: SQLPOINTER,
    _StringLength: SQLINTEGER,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();
        crate::trace_log(&format!(
            "SQLSetStmtAttrW attr={} val={:p} len={}",
            Attribute, ValuePtr, _StringLength
        ));
        match Attribute {
            SQL_ATTR_QUERY_TIMEOUT => {
                stmt.query_timeout_secs = ValuePtr as u64;
                SQL_SUCCESS
            }
            SQL_ATTR_MAX_ROWS => {
                stmt.max_rows = ValuePtr as usize;
                SQL_SUCCESS
            }
            SQL_ATTR_ROW_ARRAY_SIZE => {
                stmt.row_array_size = (ValuePtr as usize).max(1);
                SQL_SUCCESS
            }
            SQL_ATTR_ROW_BIND_TYPE => {
                stmt.row_bind_type = ValuePtr as usize;
                SQL_SUCCESS
            }
            SQL_ATTR_ROW_STATUS_PTR => {
                stmt.row_status_ptr = ValuePtr as *mut SQLUSMALLINT;
                SQL_SUCCESS
            }
            SQL_ATTR_ROWS_FETCHED_PTR => {
                stmt.rows_fetched_ptr = ValuePtr as *mut SQLULEN;
                SQL_SUCCESS
            }
            SQL_ATTR_ROW_BIND_OFFSET_PTR => {
                stmt.row_bind_offset_ptr = ValuePtr as *mut SQLLEN;
                SQL_SUCCESS
            }
            _ => SQL_SUCCESS,
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLSetStmtAttr(
    StatementHandle: SQLHSTMT,
    Attribute: SQLINTEGER,
    ValuePtr: SQLPOINTER,
    StringLength: SQLINTEGER,
) -> SQLRETURN {
    SQLSetStmtAttrW(StatementHandle, Attribute, ValuePtr, StringLength)
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetStmtAttrW(
    StatementHandle: SQLHSTMT,
    Attribute: SQLINTEGER,
    ValuePtr: SQLPOINTER,
    _BufferLength: SQLINTEGER,
    StringLengthPtr: *mut SQLINTEGER,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();
        crate::trace_log(&format!(
            "SQLGetStmtAttrW attr={} val={:p} len={}",
            Attribute, ValuePtr, _BufferLength
        ));
        match Attribute {
            SQL_ATTR_QUERY_TIMEOUT => {
                if !ValuePtr.is_null() {
                    *(ValuePtr as *mut SQLULEN) = stmt.query_timeout_secs as SQLULEN;
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = std::mem::size_of::<SQLULEN>() as SQLINTEGER;
                }
                SQL_SUCCESS
            }
            SQL_ATTR_MAX_ROWS => {
                if !ValuePtr.is_null() {
                    *(ValuePtr as *mut SQLULEN) = stmt.max_rows;
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = std::mem::size_of::<SQLULEN>() as SQLINTEGER;
                }
                SQL_SUCCESS
            }
            SQL_ATTR_ROW_ARRAY_SIZE => {
                if !ValuePtr.is_null() {
                    *(ValuePtr as *mut SQLULEN) = stmt.row_array_size;
                }
                SQL_SUCCESS
            }
            SQL_ATTR_ROW_BIND_TYPE => {
                if !ValuePtr.is_null() {
                    *(ValuePtr as *mut SQLULEN) = stmt.row_bind_type;
                }
                SQL_SUCCESS
            }
            SQL_ATTR_ROW_STATUS_PTR => {
                if !ValuePtr.is_null() {
                    *(ValuePtr as *mut *mut SQLUSMALLINT) = stmt.row_status_ptr;
                }
                SQL_SUCCESS
            }
            SQL_ATTR_ROWS_FETCHED_PTR => {
                if !ValuePtr.is_null() {
                    *(ValuePtr as *mut *mut SQLULEN) = stmt.rows_fetched_ptr;
                }
                SQL_SUCCESS
            }
            SQL_ATTR_APP_ROW_DESC => {
                if !ValuePtr.is_null() {
                    *(ValuePtr as *mut SQLHANDLE) =
                        (&mut stmt.implicit_descs[0] as *mut u64) as SQLHANDLE;
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = std::mem::size_of::<SQLHANDLE>() as SQLINTEGER;
                }
                SQL_SUCCESS
            }
            SQL_ATTR_APP_PARAM_DESC => {
                if !ValuePtr.is_null() {
                    *(ValuePtr as *mut SQLHANDLE) =
                        (&mut stmt.implicit_descs[1] as *mut u64) as SQLHANDLE;
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = std::mem::size_of::<SQLHANDLE>() as SQLINTEGER;
                }
                SQL_SUCCESS
            }
            SQL_ATTR_IMP_ROW_DESC => {
                if !ValuePtr.is_null() {
                    *(ValuePtr as *mut SQLHANDLE) =
                        (&mut stmt.implicit_descs[2] as *mut u64) as SQLHANDLE;
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = std::mem::size_of::<SQLHANDLE>() as SQLINTEGER;
                }
                SQL_SUCCESS
            }
            SQL_ATTR_IMP_PARAM_DESC => {
                if !ValuePtr.is_null() {
                    *(ValuePtr as *mut SQLHANDLE) =
                        (&mut stmt.implicit_descs[3] as *mut u64) as SQLHANDLE;
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = std::mem::size_of::<SQLHANDLE>() as SQLINTEGER;
                }
                SQL_SUCCESS
            }
            _ => {
                if !ValuePtr.is_null() {
                    if _BufferLength >= 8 {
                        *(ValuePtr as *mut u64) = 0;
                    } else if _BufferLength >= 4 || _BufferLength == 0 {
                        *(ValuePtr as *mut u32) = 0;
                    }
                }
                SQL_SUCCESS
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetStmtAttr(
    StatementHandle: SQLHSTMT,
    Attribute: SQLINTEGER,
    ValuePtr: SQLPOINTER,
    BufferLength: SQLINTEGER,
    StringLengthPtr: *mut SQLINTEGER,
) -> SQLRETURN {
    SQLGetStmtAttrW(
        StatementHandle,
        Attribute,
        ValuePtr,
        BufferLength,
        StringLengthPtr,
    )
}

#[no_mangle]
pub unsafe extern "system" fn SQLPrepareW(
    StatementHandle: SQLHSTMT,
    StatementText: *const SQLWCHAR,
    TextLength: SQLINTEGER,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();
        let Some(sql) = read_sqlwstr(StatementText, TextLength) else {
            stmt.diag.push("HY009", "NULL SQL statement");
            return SQL_ERROR;
        };
        stmt.prepared_sql = Some(sql);
        stmt.prepared_executed = false;
        stmt.result_set = None;
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLPrepare(
    StatementHandle: SQLHSTMT,
    StatementText: *const SQLCHAR,
    TextLength: SQLINTEGER,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();
        let Some(sql) = read_sqlstr(StatementText, TextLength) else {
            stmt.diag.push("HY009", "NULL SQL statement");
            return SQL_ERROR;
        };
        stmt.prepared_sql = Some(sql);
        stmt.prepared_executed = false;
        stmt.result_set = None;
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLExecute(StatementHandle: SQLHSTMT) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();
        if stmt.prepared_executed && stmt.result_set.is_some() {
            // Re-use result set already populated during pre-execute metadata probe
            stmt.prepared_executed = false;
            return SQL_SUCCESS;
        }
        let Some(sql) = stmt.prepared_sql.clone() else {
            stmt.diag.push("HY010", "No prepared statement to execute");
            return SQL_ERROR;
        };
        match stmt.execute_sql(&sql) {
            Ok(()) => SQL_SUCCESS,
            Err(e) => {
                stmt.diag.push("HY000", e);
                SQL_ERROR
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLExecDirectW(
    StatementHandle: SQLHSTMT,
    StatementText: *const SQLWCHAR,
    TextLength: SQLINTEGER,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();
        let Some(sql) = read_sqlwstr(StatementText, TextLength) else {
            stmt.diag.push("HY009", "NULL SQL statement");
            return SQL_ERROR;
        };
        stmt.prepared_sql = None;
        stmt.prepared_executed = false;
        match stmt.execute_sql(&sql) {
            Ok(()) => SQL_SUCCESS,
            Err(e) => {
                crate::trace_log(&format!("SQLExecDirectW error: {}", e));
                stmt.diag.push("HY000", e);
                SQL_ERROR
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLExecDirect(
    StatementHandle: SQLHSTMT,
    StatementText: *const SQLCHAR,
    TextLength: SQLINTEGER,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();
        let Some(sql) = read_sqlstr(StatementText, TextLength) else {
            stmt.diag.push("HY009", "NULL SQL statement");
            return SQL_ERROR;
        };
        stmt.prepared_sql = None;
        stmt.prepared_executed = false;
        match stmt.execute_sql(&sql) {
            Ok(()) => SQL_SUCCESS,
            Err(e) => {
                stmt.diag.push("HY000", e);
                SQL_ERROR
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLCancel(StatementHandle: SQLHSTMT) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &*(StatementHandle as *const StmtHandle);
        stmt.cancel_flag.store(true, Ordering::Relaxed);
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLCloseCursor(StatementHandle: SQLHSTMT) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.close_cursor();
        SQL_SUCCESS
    })
}

// ============================================================================
// Result Metadata
// ============================================================================

#[no_mangle]
pub unsafe extern "system" fn SQLNumResultCols(
    StatementHandle: SQLHSTMT,
    ColumnCountPtr: *mut SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();
        if let Err(e) = stmt.ensure_prepared_metadata() {
            stmt.diag.push("HY000", e);
            return SQL_ERROR;
        }
        let n = stmt
            .result_set
            .as_ref()
            .map(|rs| rs.columns.len() as SQLSMALLINT)
            .unwrap_or(0);
        if !ColumnCountPtr.is_null() {
            *ColumnCountPtr = n;
        }
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLRowCount(
    StatementHandle: SQLHSTMT,
    RowCountPtr: *mut SQLLEN,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        if !RowCountPtr.is_null() {
            // -1 = unknown row count for streaming SELECT cursors (standard ODBC 3.8 behavior)
            *RowCountPtr = -1;
        }
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLDescribeColW(
    StatementHandle: SQLHSTMT,
    ColumnNumber: SQLUSMALLINT,
    ColumnName: *mut SQLWCHAR,
    BufferLength: SQLSMALLINT,
    NameLengthPtr: *mut SQLSMALLINT,
    DataTypePtr: *mut SQLSMALLINT,
    ColumnSizePtr: *mut SQLULEN,
    DecimalDigitsPtr: *mut SQLSMALLINT,
    NullablePtr: *mut SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();
        if let Err(e) = stmt.ensure_prepared_metadata() {
            stmt.diag.push("HY000", e);
            return SQL_ERROR;
        }
        let Some(ref rs) = stmt.result_set else {
            stmt.diag.push("07005", "No result set");
            return SQL_ERROR;
        };
        if ColumnNumber == 0 || (ColumnNumber as usize) > rs.columns.len() {
            stmt.diag
                .push("07009", format!("Invalid column index {}", ColumnNumber));
            return SQL_ERROR;
        }
        let col = &rs.columns[(ColumnNumber - 1) as usize];
        let truncated = write_wstr_chars(&col.label, ColumnName, BufferLength, NameLengthPtr);
        if !DataTypePtr.is_null() {
            *DataTypePtr = col.concise_type;
        }
        if !ColumnSizePtr.is_null() {
            *ColumnSizePtr = col.column_size;
        }
        if !DecimalDigitsPtr.is_null() {
            *DecimalDigitsPtr = col.decimal_digits;
        }
        if !NullablePtr.is_null() {
            *NullablePtr = col.nullable;
        }
        if truncated && !ColumnName.is_null() && BufferLength > 0 {
            stmt.diag.push("01004", "Column name truncated");
            SQL_SUCCESS_WITH_INFO
        } else {
            SQL_SUCCESS
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLDescribeCol(
    StatementHandle: SQLHSTMT,
    ColumnNumber: SQLUSMALLINT,
    ColumnName: *mut SQLCHAR,
    BufferLength: SQLSMALLINT,
    NameLengthPtr: *mut SQLSMALLINT,
    DataTypePtr: *mut SQLSMALLINT,
    ColumnSizePtr: *mut SQLULEN,
    DecimalDigitsPtr: *mut SQLSMALLINT,
    NullablePtr: *mut SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();
        if let Err(e) = stmt.ensure_prepared_metadata() {
            stmt.diag.push("HY000", e);
            return SQL_ERROR;
        }
        let Some(ref rs) = stmt.result_set else {
            stmt.diag.push("07005", "No result set");
            return SQL_ERROR;
        };
        if ColumnNumber == 0 || (ColumnNumber as usize) > rs.columns.len() {
            stmt.diag
                .push("07009", format!("Invalid column index {}", ColumnNumber));
            return SQL_ERROR;
        }
        let col = &rs.columns[(ColumnNumber - 1) as usize];
        let _ = write_astr_bytes(&col.label, ColumnName, BufferLength, NameLengthPtr);
        if !DataTypePtr.is_null() {
            *DataTypePtr = col.concise_type;
        }
        if !ColumnSizePtr.is_null() {
            *ColumnSizePtr = col.column_size;
        }
        if !DecimalDigitsPtr.is_null() {
            *DecimalDigitsPtr = col.decimal_digits;
        }
        if !NullablePtr.is_null() {
            *NullablePtr = col.nullable;
        }
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLColAttributeW(
    StatementHandle: SQLHSTMT,
    ColumnNumber: SQLUSMALLINT,
    FieldIdentifier: SQLUSMALLINT,
    CharacterAttributePtr: SQLPOINTER,
    BufferLength: SQLSMALLINT,
    StringLengthPtr: *mut SQLSMALLINT,
    NumericAttributePtr: *mut SQLLEN,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();
        if let Err(e) = stmt.ensure_prepared_metadata() {
            stmt.diag.push("HY000", e);
            return SQL_ERROR;
        }
        let Some(ref rs) = stmt.result_set else {
            stmt.diag.push("07005", "No result set");
            return SQL_ERROR;
        };
        if FieldIdentifier == SQL_DESC_COUNT {
            if !NumericAttributePtr.is_null() {
                *NumericAttributePtr = rs.columns.len() as SQLLEN;
            }
            return SQL_SUCCESS;
        }
        if ColumnNumber == 0 || (ColumnNumber as usize) > rs.columns.len() {
            stmt.diag
                .push("07009", format!("Invalid column index {}", ColumnNumber));
            return SQL_ERROR;
        }
        let col = &rs.columns[(ColumnNumber - 1) as usize];

        // Helper for numeric attribute
        let set_num = |v: SQLLEN| {
            if !NumericAttributePtr.is_null() {
                *NumericAttributePtr = v;
            }
        };

        // Helper for string attribute (bytes)
        let set_str = |s: &str| -> SQLRETURN {
            let truncated = write_wstr_bytes(s, CharacterAttributePtr, BufferLength, StringLengthPtr);
            if truncated && !CharacterAttributePtr.is_null() && BufferLength >= 2 {
                SQL_SUCCESS_WITH_INFO
            } else {
                SQL_SUCCESS
            }
        };

        match FieldIdentifier {
            SQL_DESC_NAME | SQL_DESC_BASE_COLUMN_NAME => set_str(&col.name),
            SQL_DESC_LABEL => set_str(&col.label),
            SQL_DESC_TYPE_NAME | SQL_DESC_LOCAL_TYPE_NAME => set_str(&col.athena_type),
            SQL_DESC_TABLE_NAME | SQL_DESC_BASE_TABLE_NAME => set_str(&col.table_name),
            SQL_DESC_SCHEMA_NAME => set_str(&col.schema_name),
            SQL_DESC_CATALOG_NAME => set_str(&col.catalog_name),
            SQL_DESC_LITERAL_PREFIX => {
                if matches!(col.concise_type, SQL_WVARCHAR | SQL_VARCHAR | SQL_WCHAR | SQL_CHAR) {
                    set_str("'")
                } else {
                    set_str("")
                }
            }
            SQL_DESC_LITERAL_SUFFIX => {
                if matches!(col.concise_type, SQL_WVARCHAR | SQL_VARCHAR | SQL_WCHAR | SQL_CHAR) {
                    set_str("'")
                } else {
                    set_str("")
                }
            }
            SQL_DESC_TYPE => {
                set_num(col.sql_type as SQLLEN);
                SQL_SUCCESS
            }
            SQL_DESC_CONCISE_TYPE => {
                set_num(col.concise_type as SQLLEN);
                SQL_SUCCESS
            }
            1007 => {
                // SQL_DESC_DATETIME_INTERVAL_CODE
                set_num(col.datetime_subcode as SQLLEN);
                SQL_SUCCESS
            }
            SQL_DESC_LENGTH => {
                set_num(col.column_size as SQLLEN);
                SQL_SUCCESS
            }
            SQL_DESC_OCTET_LENGTH => {
                set_num(col.octet_length);
                SQL_SUCCESS
            }
            SQL_DESC_DISPLAY_SIZE => {
                set_num(col.display_size);
                SQL_SUCCESS
            }
            SQL_DESC_PRECISION => {
                set_num(col.column_size as SQLLEN);
                SQL_SUCCESS
            }
            SQL_DESC_SCALE => {
                set_num(col.decimal_digits as SQLLEN);
                SQL_SUCCESS
            }
            SQL_DESC_NULLABLE => {
                set_num(col.nullable as SQLLEN);
                SQL_SUCCESS
            }
            SQL_DESC_UNSIGNED => {
                set_num(if col.unsigned { SQL_TRUE } else { SQL_FALSE });
                SQL_SUCCESS
            }
            SQL_DESC_CASE_SENSITIVE => {
                set_num(if col.case_sensitive { SQL_TRUE } else { SQL_FALSE });
                SQL_SUCCESS
            }
            SQL_DESC_SEARCHABLE => {
                set_num(SQL_SEARCHABLE);
                SQL_SUCCESS
            }
            SQL_DESC_UPDATABLE => {
                set_num(SQL_ATTR_READONLY);
                SQL_SUCCESS
            }
            SQL_DESC_AUTO_UNIQUE_VALUE => {
                set_num(SQL_FALSE);
                SQL_SUCCESS
            }
            SQL_DESC_FIXED_PREC_SCALE => {
                set_num(if col.concise_type == SQL_DECIMAL {
                    SQL_TRUE
                } else {
                    SQL_FALSE
                });
                SQL_SUCCESS
            }
            SQL_DESC_UNNAMED => {
                set_num(SQL_NAMED);
                SQL_SUCCESS
            }
            SQL_DESC_NUM_PREC_RADIX => {
                set_num(col.num_prec_radix);
                SQL_SUCCESS
            }
            _ => {
                set_num(0);
                SQL_SUCCESS
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLColAttribute(
    StatementHandle: SQLHSTMT,
    ColumnNumber: SQLUSMALLINT,
    FieldIdentifier: SQLUSMALLINT,
    CharacterAttributePtr: SQLPOINTER,
    BufferLength: SQLSMALLINT,
    StringLengthPtr: *mut SQLSMALLINT,
    NumericAttributePtr: *mut SQLLEN,
) -> SQLRETURN {
    // Handle string attributes as ANSI; numeric attributes delegate directly.
    if matches!(
        FieldIdentifier,
        SQL_DESC_NAME
            | SQL_DESC_LABEL
            | SQL_DESC_TYPE_NAME
            | SQL_DESC_LOCAL_TYPE_NAME
            | SQL_DESC_TABLE_NAME
            | SQL_DESC_BASE_TABLE_NAME
            | SQL_DESC_BASE_COLUMN_NAME
            | SQL_DESC_SCHEMA_NAME
            | SQL_DESC_CATALOG_NAME
            | SQL_DESC_LITERAL_PREFIX
            | SQL_DESC_LITERAL_SUFFIX
    ) {
        return guard(|| {
            if StatementHandle.is_null() {
                return SQL_INVALID_HANDLE;
            }
            let stmt = &mut *(StatementHandle as *mut StmtHandle);
            let Some(ref rs) = stmt.result_set else {
                return SQL_ERROR;
            };
            if ColumnNumber == 0 || (ColumnNumber as usize) > rs.columns.len() {
                return SQL_ERROR;
            }
            let col = &rs.columns[(ColumnNumber - 1) as usize];
            let s = match FieldIdentifier {
                SQL_DESC_NAME | SQL_DESC_BASE_COLUMN_NAME => col.name.as_str(),
                SQL_DESC_LABEL => col.label.as_str(),
                SQL_DESC_TYPE_NAME | SQL_DESC_LOCAL_TYPE_NAME => col.athena_type.as_str(),
                SQL_DESC_TABLE_NAME | SQL_DESC_BASE_TABLE_NAME => col.table_name.as_str(),
                SQL_DESC_SCHEMA_NAME => col.schema_name.as_str(),
                SQL_DESC_CATALOG_NAME => col.catalog_name.as_str(),
                _ => "",
            };
            let _ = write_astr_bytes(
                s,
                CharacterAttributePtr as *mut SQLCHAR,
                BufferLength,
                StringLengthPtr,
            );
            SQL_SUCCESS
        });
    }
    SQLColAttributeW(
        StatementHandle,
        ColumnNumber,
        FieldIdentifier,
        CharacterAttributePtr,
        BufferLength,
        StringLengthPtr,
        NumericAttributePtr,
    )
}

#[no_mangle]
pub unsafe extern "system" fn SQLColAttributesW(
    StatementHandle: SQLHSTMT,
    ColumnNumber: SQLUSMALLINT,
    FieldIdentifier: SQLUSMALLINT,
    CharacterAttributePtr: SQLPOINTER,
    BufferLength: SQLSMALLINT,
    StringLengthPtr: *mut SQLSMALLINT,
    NumericAttributePtr: *mut SQLLEN,
) -> SQLRETURN {
    // Map legacy ODBC 2.x column attribute IDs to ODBC 3.x IDs
    let mapped = match FieldIdentifier {
        0 => SQL_DESC_COUNT,
        1 => SQL_DESC_NAME,
        2 => SQL_DESC_CONCISE_TYPE,
        3 => SQL_DESC_LENGTH,
        4 => SQL_DESC_PRECISION,
        5 => SQL_DESC_SCALE,
        7 => SQL_DESC_NULLABLE,
        other => other,
    };
    SQLColAttributeW(
        StatementHandle,
        ColumnNumber,
        mapped,
        CharacterAttributePtr,
        BufferLength,
        StringLengthPtr,
        NumericAttributePtr,
    )
}

// ============================================================================
// Binding & Fetching
// ============================================================================

#[no_mangle]
pub unsafe extern "system" fn SQLBindCol(
    StatementHandle: SQLHSTMT,
    ColumnNumber: SQLUSMALLINT,
    TargetType: SQLSMALLINT,
    TargetValuePtr: SQLPOINTER,
    BufferLength: SQLLEN,
    StrLen_or_Ind: *mut SQLLEN,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();
        if TargetValuePtr.is_null() && StrLen_or_Ind.is_null() {
            stmt.bindings.remove(&ColumnNumber);
        } else {
            stmt.bindings.insert(
                ColumnNumber,
                ColBinding {
                    target_type: TargetType,
                    target_ptr: TargetValuePtr,
                    buffer_len: BufferLength,
                    ind_ptr: StrLen_or_Ind,
                },
            );
        }
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLFetch(StatementHandle: SQLHSTMT) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.fetch_next()
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLFetchScroll(
    StatementHandle: SQLHSTMT,
    FetchOrientation: SQLSMALLINT,
    _FetchOffset: SQLLEN,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        if FetchOrientation != SQL_FETCH_NEXT {
            stmt.diag
                .push("HY106", "Forward-only cursor only supports SQL_FETCH_NEXT");
            return SQL_ERROR;
        }
        stmt.fetch_next()
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLExtendedFetch(
    StatementHandle: SQLHSTMT,
    FetchOrientation: SQLUSMALLINT,
    _FetchOffset: SQLLEN,
    RowCountPtr: *mut SQLULEN,
    RowStatusArray: *mut SQLUSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        if FetchOrientation != SQL_FETCH_NEXT as SQLUSMALLINT {
            stmt.diag
                .push("HY106", "Forward-only cursor only supports SQL_FETCH_NEXT");
            return SQL_ERROR;
        }
        let old_rc = stmt.rows_fetched_ptr;
        let old_st = stmt.row_status_ptr;
        if !RowCountPtr.is_null() {
            stmt.rows_fetched_ptr = RowCountPtr;
        }
        if !RowStatusArray.is_null() {
            stmt.row_status_ptr = RowStatusArray;
        }
        let rc = stmt.fetch_next();
        stmt.rows_fetched_ptr = old_rc;
        stmt.row_status_ptr = old_st;
        rc
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetData(
    StatementHandle: SQLHSTMT,
    ColumnNumber: SQLUSMALLINT,
    TargetType: SQLSMALLINT,
    TargetValuePtr: SQLPOINTER,
    BufferLength: SQLLEN,
    StrLen_or_IndPtr: *mut SQLLEN,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();

        let Some(ref mut rs) = stmt.result_set else {
            stmt.diag.push("24000", "No active result set");
            return SQL_ERROR;
        };
        if ColumnNumber == 0 || (ColumnNumber as usize) > rs.columns.len() {
            stmt.diag
                .push("07009", format!("Invalid column index {}", ColumnNumber));
            return SQL_ERROR;
        }
        let idx = (ColumnNumber - 1) as usize;
        let Some(ref cur_row) = rs.current_row else {
            stmt.diag.push("24000", "Cursor not positioned on a row");
            return SQL_ERROR;
        };
        let cell = cur_row.get(idx).and_then(|o| o.as_deref());
        let col_meta = &rs.columns[idx];
        let offset = &mut rs.get_data_offsets[idx];

        match write_field_to_c_buf(
            cell,
            col_meta,
            TargetType,
            TargetValuePtr,
            BufferLength,
            StrLen_or_IndPtr,
            offset,
        ) {
            WriteFieldResult::Success => SQL_SUCCESS,
            WriteFieldResult::Truncated => {
                stmt.diag.push("01004", "String data, right truncated");
                SQL_SUCCESS_WITH_INFO
            }
            WriteFieldResult::NoMoreData => SQL_NO_DATA,
            WriteFieldResult::Error(state, msg) => {
                stmt.diag.push(state, msg);
                SQL_ERROR
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLMoreResults(StatementHandle: SQLHSTMT) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.close_cursor();
        SQL_NO_DATA
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLNumParams(
    StatementHandle: SQLHSTMT,
    ParameterCountPtr: *mut SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        if !ParameterCountPtr.is_null() {
            *ParameterCountPtr = 0;
        }
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLBindParameter(
    StatementHandle: SQLHSTMT,
    _ParameterNumber: SQLUSMALLINT,
    _InputOutputType: SQLSMALLINT,
    _ValueType: SQLSMALLINT,
    _ParameterType: SQLSMALLINT,
    _ColumnSize: SQLULEN,
    _DecimalDigits: SQLSMALLINT,
    _ParameterValuePtr: SQLPOINTER,
    _BufferLength: SQLLEN,
    _StrLen_or_IndPtr: *mut SQLLEN,
) -> SQLRETURN {
    if StatementHandle.is_null() {
        return SQL_INVALID_HANDLE;
    }
    SQL_SUCCESS
}

// ============================================================================
// Catalog Functions (AWS Glue Data Catalog)
// ============================================================================

#[no_mangle]
pub unsafe extern "system" fn SQLTablesW(
    StatementHandle: SQLHSTMT,
    CatalogName: *const SQLWCHAR,
    NameLength1: SQLSMALLINT,
    SchemaName: *const SQLWCHAR,
    NameLength2: SQLSMALLINT,
    TableName: *const SQLWCHAR,
    NameLength3: SQLSMALLINT,
    TableType: *const SQLWCHAR,
    NameLength4: SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();

        let cat = read_sqlwstr(CatalogName, NameLength1 as SQLINTEGER);
        let sch = read_sqlwstr(SchemaName, NameLength2 as SQLINTEGER);
        let tbl = read_sqlwstr(TableName, NameLength3 as SQLINTEGER);
        let typ = read_sqlwstr(TableType, NameLength4 as SQLINTEGER);

        match stmt.build_tables_result(
            cat.as_deref(),
            sch.as_deref(),
            tbl.as_deref(),
            typ.as_deref(),
        ) {
            Ok(()) => SQL_SUCCESS,
            Err(e) => {
                stmt.diag.push("HY000", e);
                SQL_ERROR
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLTables(
    StatementHandle: SQLHSTMT,
    CatalogName: *const SQLCHAR,
    NameLength1: SQLSMALLINT,
    SchemaName: *const SQLCHAR,
    NameLength2: SQLSMALLINT,
    TableName: *const SQLCHAR,
    NameLength3: SQLSMALLINT,
    TableType: *const SQLCHAR,
    NameLength4: SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();

        let cat = read_sqlstr(CatalogName, NameLength1 as SQLINTEGER);
        let sch = read_sqlstr(SchemaName, NameLength2 as SQLINTEGER);
        let tbl = read_sqlstr(TableName, NameLength3 as SQLINTEGER);
        let typ = read_sqlstr(TableType, NameLength4 as SQLINTEGER);

        match stmt.build_tables_result(
            cat.as_deref(),
            sch.as_deref(),
            tbl.as_deref(),
            typ.as_deref(),
        ) {
            Ok(()) => SQL_SUCCESS,
            Err(e) => {
                stmt.diag.push("HY000", e);
                SQL_ERROR
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLColumnsW(
    StatementHandle: SQLHSTMT,
    CatalogName: *const SQLWCHAR,
    NameLength1: SQLSMALLINT,
    SchemaName: *const SQLWCHAR,
    NameLength2: SQLSMALLINT,
    TableName: *const SQLWCHAR,
    NameLength3: SQLSMALLINT,
    ColumnName: *const SQLWCHAR,
    NameLength4: SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();

        let cat = read_sqlwstr(CatalogName, NameLength1 as SQLINTEGER);
        let sch = read_sqlwstr(SchemaName, NameLength2 as SQLINTEGER);
        let tbl = read_sqlwstr(TableName, NameLength3 as SQLINTEGER);
        let col = read_sqlwstr(ColumnName, NameLength4 as SQLINTEGER);

        match stmt.build_columns_result(
            cat.as_deref(),
            sch.as_deref(),
            tbl.as_deref(),
            col.as_deref(),
        ) {
            Ok(()) => SQL_SUCCESS,
            Err(e) => {
                stmt.diag.push("HY000", e);
                SQL_ERROR
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLColumns(
    StatementHandle: SQLHSTMT,
    CatalogName: *const SQLCHAR,
    NameLength1: SQLSMALLINT,
    SchemaName: *const SQLCHAR,
    NameLength2: SQLSMALLINT,
    TableName: *const SQLCHAR,
    NameLength3: SQLSMALLINT,
    ColumnName: *const SQLCHAR,
    NameLength4: SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();

        let cat = read_sqlstr(CatalogName, NameLength1 as SQLINTEGER);
        let sch = read_sqlstr(SchemaName, NameLength2 as SQLINTEGER);
        let tbl = read_sqlstr(TableName, NameLength3 as SQLINTEGER);
        let col = read_sqlstr(ColumnName, NameLength4 as SQLINTEGER);

        match stmt.build_columns_result(
            cat.as_deref(),
            sch.as_deref(),
            tbl.as_deref(),
            col.as_deref(),
        ) {
            Ok(()) => SQL_SUCCESS,
            Err(e) => {
                stmt.diag.push("HY000", e);
                SQL_ERROR
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLPrimaryKeysW(
    StatementHandle: SQLHSTMT,
    _CatalogName: *const SQLWCHAR,
    _NameLength1: SQLSMALLINT,
    _SchemaName: *const SQLWCHAR,
    _NameLength2: SQLSMALLINT,
    _TableName: *const SQLWCHAR,
    _NameLength3: SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.build_empty_catalog_result(&[
            "TABLE_CAT",
            "TABLE_SCHEM",
            "TABLE_NAME",
            "COLUMN_NAME",
            "KEY_SEQ",
            "PK_NAME",
        ]);
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLPrimaryKeys(
    StatementHandle: SQLHSTMT,
    _CatalogName: *const SQLCHAR,
    _NameLength1: SQLSMALLINT,
    _SchemaName: *const SQLCHAR,
    _NameLength2: SQLSMALLINT,
    _TableName: *const SQLCHAR,
    _NameLength3: SQLSMALLINT,
) -> SQLRETURN {
    SQLPrimaryKeysW(
        StatementHandle,
        std::ptr::null(),
        0,
        std::ptr::null(),
        0,
        std::ptr::null(),
        0,
    )
}

#[no_mangle]
pub unsafe extern "system" fn SQLForeignKeysW(
    StatementHandle: SQLHSTMT,
    _PKCatalogName: *const SQLWCHAR,
    _NameLength1: SQLSMALLINT,
    _PKSchemaName: *const SQLWCHAR,
    _NameLength2: SQLSMALLINT,
    _PKTableName: *const SQLWCHAR,
    _NameLength3: SQLSMALLINT,
    _FKCatalogName: *const SQLWCHAR,
    _NameLength4: SQLSMALLINT,
    _FKSchemaName: *const SQLWCHAR,
    _NameLength5: SQLSMALLINT,
    _FKTableName: *const SQLWCHAR,
    _NameLength6: SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.build_empty_catalog_result(&[
            "PKTABLE_CAT",
            "PKTABLE_SCHEM",
            "PKTABLE_NAME",
            "PKCOLUMN_NAME",
            "FKTABLE_CAT",
            "FKTABLE_SCHEM",
            "FKTABLE_NAME",
            "FKCOLUMN_NAME",
            "KEY_SEQ",
            "UPDATE_RULE",
            "DELETE_RULE",
            "FK_NAME",
            "PK_NAME",
            "DEFERRABILITY",
        ]);
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLStatisticsW(
    StatementHandle: SQLHSTMT,
    _CatalogName: *const SQLWCHAR,
    _NameLength1: SQLSMALLINT,
    _SchemaName: *const SQLWCHAR,
    _NameLength2: SQLSMALLINT,
    _TableName: *const SQLWCHAR,
    _NameLength3: SQLSMALLINT,
    _Unique: SQLUSMALLINT,
    _Reserved: SQLUSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.build_empty_catalog_result(&[
            "TABLE_CAT",
            "TABLE_SCHEM",
            "TABLE_NAME",
            "NON_UNIQUE",
            "INDEX_QUALIFIER",
            "INDEX_NAME",
            "TYPE",
            "ORDINAL_POSITION",
            "COLUMN_NAME",
            "ASC_OR_DESC",
            "CARDINALITY",
            "PAGES",
            "FILTER_CONDITION",
        ]);
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLSpecialColumnsW(
    StatementHandle: SQLHSTMT,
    _IdentifierType: SQLUSMALLINT,
    _CatalogName: *const SQLWCHAR,
    _NameLength1: SQLSMALLINT,
    _SchemaName: *const SQLWCHAR,
    _NameLength2: SQLSMALLINT,
    _TableName: *const SQLWCHAR,
    _NameLength3: SQLSMALLINT,
    _Scope: SQLUSMALLINT,
    _Nullable: SQLUSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.build_empty_catalog_result(&[
            "SCOPE",
            "COLUMN_NAME",
            "DATA_TYPE",
            "TYPE_NAME",
            "COLUMN_SIZE",
            "BUFFER_LENGTH",
            "DECIMAL_DIGITS",
            "PSEUDO_COLUMN",
        ]);
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetTypeInfoW(
    StatementHandle: SQLHSTMT,
    DataType: SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        stmt.diag.clear();
        stmt.result_set = Some(build_type_info_result_set(DataType));
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetTypeInfo(
    StatementHandle: SQLHSTMT,
    DataType: SQLSMALLINT,
) -> SQLRETURN {
    SQLGetTypeInfoW(StatementHandle, DataType)
}

// ============================================================================
// Driver Info & Functions
// ============================================================================

#[no_mangle]
pub unsafe extern "system" fn SQLGetInfoW(
    ConnectionHandle: SQLHDBC,
    InfoType: SQLUSMALLINT,
    InfoValuePtr: SQLPOINTER,
    BufferLength: SQLSMALLINT,
    StringLengthPtr: *mut SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if ConnectionHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let dbc = &*(ConnectionHandle as *const DbcHandle);
        let dsn = dbc.config.dsn.as_deref().unwrap_or("");
        match lookup_info(
            InfoType,
            dsn,
            &dbc.config.catalog,
            &dbc.config.schema,
            &dbc.config.region,
        ) {
            InfoValue::Str(s) => {
                let truncated = write_wstr_bytes(&s, InfoValuePtr, BufferLength, StringLengthPtr);
                if truncated && !InfoValuePtr.is_null() && BufferLength >= 2 {
                    SQL_SUCCESS_WITH_INFO
                } else {
                    SQL_SUCCESS
                }
            }
            InfoValue::U16(v) => {
                if !InfoValuePtr.is_null() {
                    *(InfoValuePtr as *mut u16) = v;
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = 2;
                }
                SQL_SUCCESS
            }
            InfoValue::U32(v) => {
                if !InfoValuePtr.is_null() {
                    *(InfoValuePtr as *mut u32) = v;
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = 4;
                }
                SQL_SUCCESS
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetInfo(
    ConnectionHandle: SQLHDBC,
    InfoType: SQLUSMALLINT,
    InfoValuePtr: SQLPOINTER,
    BufferLength: SQLSMALLINT,
    StringLengthPtr: *mut SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if ConnectionHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let dbc = &*(ConnectionHandle as *const DbcHandle);
        let dsn = dbc.config.dsn.as_deref().unwrap_or("");
        match lookup_info(
            InfoType,
            dsn,
            &dbc.config.catalog,
            &dbc.config.schema,
            &dbc.config.region,
        ) {
            InfoValue::Str(s) => {
                let _ = write_astr_bytes(
                    &s,
                    InfoValuePtr as *mut SQLCHAR,
                    BufferLength,
                    StringLengthPtr,
                );
                SQL_SUCCESS
            }
            InfoValue::U16(v) => {
                if !InfoValuePtr.is_null() {
                    *(InfoValuePtr as *mut u16) = v;
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = 2;
                }
                SQL_SUCCESS
            }
            InfoValue::U32(v) => {
                if !InfoValuePtr.is_null() {
                    *(InfoValuePtr as *mut u32) = v;
                }
                if !StringLengthPtr.is_null() {
                    *StringLengthPtr = 4;
                }
                SQL_SUCCESS
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetFunctions(
    ConnectionHandle: SQLHDBC,
    FunctionId: SQLUSMALLINT,
    SupportedPtr: *mut SQLUSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if ConnectionHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        if SupportedPtr.is_null() {
            return SQL_ERROR;
        }
        match FunctionId {
            SQL_API_ODBC3_ALL_FUNCTIONS => {
                let bitmap = std::slice::from_raw_parts_mut(SupportedPtr, 250);
                bitmap.fill(0);
                for &fid in SUPPORTED_FUNCTIONS {
                    let word = (fid >> 4) as usize;
                    let bit = fid & 0x0F;
                    if word < bitmap.len() {
                        bitmap[word] |= 1u16 << bit;
                    }
                }
                SQL_SUCCESS
            }
            SQL_API_ALL_FUNCTIONS => {
                let arr = std::slice::from_raw_parts_mut(SupportedPtr, 100);
                arr.fill(0);
                for &fid in SUPPORTED_FUNCTIONS {
                    if (fid as usize) < arr.len() {
                        arr[fid as usize] = 1;
                    }
                }
                SQL_SUCCESS
            }
            fid => {
                *SupportedPtr = if SUPPORTED_FUNCTIONS.contains(&fid) {
                    1
                } else {
                    0
                };
                SQL_SUCCESS
            }
        }
    })
}

// ============================================================================
// Diagnostics
// ============================================================================

unsafe fn handle_diag(handle_type: SQLSMALLINT, handle: SQLHANDLE) -> Option<&'static DiagList> {
    if handle.is_null() {
        return None;
    }
    match handle_type {
        SQL_HANDLE_ENV => Some(&(*(handle as *const EnvHandle)).diag),
        SQL_HANDLE_DBC => Some(&(*(handle as *const DbcHandle)).diag),
        SQL_HANDLE_STMT => Some(&(*(handle as *const StmtHandle)).diag),
        _ => None,
    }
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetDiagRecW(
    HandleType: SQLSMALLINT,
    Handle: SQLHANDLE,
    RecNumber: SQLSMALLINT,
    Sqlstate: *mut SQLWCHAR,
    NativeErrorPtr: *mut SQLINTEGER,
    MessageText: *mut SQLWCHAR,
    BufferLength: SQLSMALLINT,
    TextLengthPtr: *mut SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        let Some(diag) = handle_diag(HandleType, Handle) else {
            return SQL_INVALID_HANDLE;
        };
        let Some(rec) = diag.get(RecNumber) else {
            return SQL_NO_DATA;
        };
        if !Sqlstate.is_null() {
            for (i, &b) in rec.sqlstate.iter().enumerate() {
                *Sqlstate.add(i) = b as u16;
            }
            *Sqlstate.add(5) = 0;
        }
        if !NativeErrorPtr.is_null() {
            *NativeErrorPtr = rec.native_error;
        }
        let truncated = write_wstr_chars(&rec.message, MessageText, BufferLength, TextLengthPtr);
        if truncated && !MessageText.is_null() && BufferLength > 0 {
            SQL_SUCCESS_WITH_INFO
        } else {
            SQL_SUCCESS
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetDiagRec(
    HandleType: SQLSMALLINT,
    Handle: SQLHANDLE,
    RecNumber: SQLSMALLINT,
    Sqlstate: *mut SQLCHAR,
    NativeErrorPtr: *mut SQLINTEGER,
    MessageText: *mut SQLCHAR,
    BufferLength: SQLSMALLINT,
    TextLengthPtr: *mut SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        let Some(diag) = handle_diag(HandleType, Handle) else {
            return SQL_INVALID_HANDLE;
        };
        let Some(rec) = diag.get(RecNumber) else {
            return SQL_NO_DATA;
        };
        if !Sqlstate.is_null() {
            std::ptr::copy_nonoverlapping(rec.sqlstate.as_ptr(), Sqlstate, 5);
            *Sqlstate.add(5) = 0;
        }
        if !NativeErrorPtr.is_null() {
            *NativeErrorPtr = rec.native_error;
        }
        let _ = write_astr_bytes(&rec.message, MessageText, BufferLength, TextLengthPtr);
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetDiagFieldW(
    HandleType: SQLSMALLINT,
    Handle: SQLHANDLE,
    RecNumber: SQLSMALLINT,
    DiagIdentifier: SQLSMALLINT,
    DiagInfoPtr: SQLPOINTER,
    BufferLength: SQLSMALLINT,
    StringLengthPtr: *mut SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        let Some(diag) = handle_diag(HandleType, Handle) else {
            return SQL_INVALID_HANDLE;
        };
        match DiagIdentifier {
            SQL_DIAG_NUMBER => {
                if !DiagInfoPtr.is_null() {
                    *(DiagInfoPtr as *mut SQLINTEGER) = diag.len() as SQLINTEGER;
                }
                SQL_SUCCESS
            }
            SQL_DIAG_RETURNCODE => {
                if !DiagInfoPtr.is_null() {
                    *(DiagInfoPtr as *mut SQLRETURN) = SQL_SUCCESS;
                }
                SQL_SUCCESS
            }
            SQL_DIAG_ROW_COUNT => {
                if !DiagInfoPtr.is_null() {
                    *(DiagInfoPtr as *mut SQLLEN) = 0;
                }
                SQL_SUCCESS
            }
            SQL_DIAG_SQLSTATE => {
                let Some(rec) = diag.get(RecNumber) else {
                    return SQL_NO_DATA;
                };
                let _ = write_wstr_bytes(
                    rec.sqlstate_str(),
                    DiagInfoPtr,
                    BufferLength,
                    StringLengthPtr,
                );
                SQL_SUCCESS
            }
            SQL_DIAG_NATIVE => {
                let Some(rec) = diag.get(RecNumber) else {
                    return SQL_NO_DATA;
                };
                if !DiagInfoPtr.is_null() {
                    *(DiagInfoPtr as *mut SQLINTEGER) = rec.native_error;
                }
                SQL_SUCCESS
            }
            SQL_DIAG_MESSAGE_TEXT => {
                let Some(rec) = diag.get(RecNumber) else {
                    return SQL_NO_DATA;
                };
                let _ =
                    write_wstr_bytes(&rec.message, DiagInfoPtr, BufferLength, StringLengthPtr);
                SQL_SUCCESS
            }
            _ => SQL_NO_DATA,
        }
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetDiagField(
    HandleType: SQLSMALLINT,
    Handle: SQLHANDLE,
    RecNumber: SQLSMALLINT,
    DiagIdentifier: SQLSMALLINT,
    DiagInfoPtr: SQLPOINTER,
    BufferLength: SQLSMALLINT,
    StringLengthPtr: *mut SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        let Some(diag) = handle_diag(HandleType, Handle) else {
            return SQL_INVALID_HANDLE;
        };
        match DiagIdentifier {
            SQL_DIAG_SQLSTATE => {
                let Some(rec) = diag.get(RecNumber) else {
                    return SQL_NO_DATA;
                };
                let _ = write_astr_bytes(
                    rec.sqlstate_str(),
                    DiagInfoPtr as *mut SQLCHAR,
                    BufferLength,
                    StringLengthPtr,
                );
                SQL_SUCCESS
            }
            SQL_DIAG_MESSAGE_TEXT => {
                let Some(rec) = diag.get(RecNumber) else {
                    return SQL_NO_DATA;
                };
                let _ = write_astr_bytes(
                    &rec.message,
                    DiagInfoPtr as *mut SQLCHAR,
                    BufferLength,
                    StringLengthPtr,
                );
                SQL_SUCCESS
            }
            _ => SQLGetDiagFieldW(
                HandleType,
                Handle,
                RecNumber,
                DiagIdentifier,
                DiagInfoPtr,
                BufferLength,
                StringLengthPtr,
            ),
        }
    })
}

// ============================================================================
// Misc ODBC 3.8 & Setup DLL Stubs
// ============================================================================

#[no_mangle]
pub unsafe extern "system" fn SQLNativeSqlW(
    ConnectionHandle: SQLHDBC,
    InStatementText: *const SQLWCHAR,
    TextLength1: SQLINTEGER,
    OutStatementText: *mut SQLWCHAR,
    BufferLength: SQLINTEGER,
    TextLength2Ptr: *mut SQLINTEGER,
) -> SQLRETURN {
    guard(|| {
        if ConnectionHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let sql = read_sqlwstr(InStatementText, TextLength1).unwrap_or_default();
        let mut out_len: SQLSMALLINT = 0;
        let _ = write_wstr_chars(
            &sql,
            OutStatementText,
            BufferLength.min(i16::MAX as i32) as SQLSMALLINT,
            &mut out_len,
        );
        if !TextLength2Ptr.is_null() {
            *TextLength2Ptr = out_len as SQLINTEGER;
        }
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLEndTran(
    _HandleType: SQLSMALLINT,
    Handle: SQLHANDLE,
    _CompletionType: SQLSMALLINT,
) -> SQLRETURN {
    if Handle.is_null() {
        return SQL_INVALID_HANDLE;
    }
    SQL_SUCCESS
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetCursorNameW(
    StatementHandle: SQLHSTMT,
    CursorName: *mut SQLWCHAR,
    BufferLength: SQLSMALLINT,
    NameLengthPtr: *mut SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &*(StatementHandle as *const StmtHandle);
        let _ = write_wstr_chars(&stmt.cursor_name, CursorName, BufferLength, NameLengthPtr);
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLSetCursorNameW(
    StatementHandle: SQLHSTMT,
    CursorName: *const SQLWCHAR,
    NameLength: SQLSMALLINT,
) -> SQLRETURN {
    guard(|| {
        if StatementHandle.is_null() {
            return SQL_INVALID_HANDLE;
        }
        let stmt = &mut *(StatementHandle as *mut StmtHandle);
        if let Some(name) = read_sqlwstr(CursorName, NameLength as SQLINTEGER) {
            stmt.cursor_name = name;
        }
        SQL_SUCCESS
    })
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetDescFieldW(
    DescriptorHandle: SQLHANDLE,
    _RecNumber: SQLSMALLINT,
    _FieldIdentifier: SQLSMALLINT,
    ValuePtr: SQLPOINTER,
    BufferLength: SQLINTEGER,
    StringLengthPtr: *mut SQLINTEGER,
) -> SQLRETURN {
    if DescriptorHandle.is_null() {
        return SQL_INVALID_HANDLE;
    }
    if !ValuePtr.is_null() && BufferLength >= 4 {
        *(ValuePtr as *mut i32) = 0;
    }
    if !StringLengthPtr.is_null() {
        *StringLengthPtr = 0;
    }
    SQL_SUCCESS
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetDescField(
    DescriptorHandle: SQLHANDLE,
    RecNumber: SQLSMALLINT,
    FieldIdentifier: SQLSMALLINT,
    ValuePtr: SQLPOINTER,
    BufferLength: SQLINTEGER,
    StringLengthPtr: *mut SQLINTEGER,
) -> SQLRETURN {
    SQLGetDescFieldW(
        DescriptorHandle,
        RecNumber,
        FieldIdentifier,
        ValuePtr,
        BufferLength,
        StringLengthPtr,
    )
}

#[no_mangle]
pub unsafe extern "system" fn SQLSetDescFieldW(
    DescriptorHandle: SQLHANDLE,
    _RecNumber: SQLSMALLINT,
    _FieldIdentifier: SQLSMALLINT,
    _ValuePtr: SQLPOINTER,
    _BufferLength: SQLINTEGER,
) -> SQLRETURN {
    if DescriptorHandle.is_null() {
        return SQL_INVALID_HANDLE;
    }
    SQL_SUCCESS
}

#[no_mangle]
pub unsafe extern "system" fn SQLSetDescField(
    DescriptorHandle: SQLHANDLE,
    RecNumber: SQLSMALLINT,
    FieldIdentifier: SQLSMALLINT,
    ValuePtr: SQLPOINTER,
    BufferLength: SQLINTEGER,
) -> SQLRETURN {
    SQLSetDescFieldW(
        DescriptorHandle,
        RecNumber,
        FieldIdentifier,
        ValuePtr,
        BufferLength,
    )
}

#[no_mangle]
pub unsafe extern "system" fn SQLGetDescRecW(
    DescriptorHandle: SQLHANDLE,
    _RecNumber: SQLSMALLINT,
    _Name: *mut SQLWCHAR,
    _BufferLength: SQLSMALLINT,
    _StringLengthPtr: *mut SQLSMALLINT,
    _TypePtr: *mut SQLSMALLINT,
    _SubTypePtr: *mut SQLSMALLINT,
    _LengthPtr: *mut SQLLEN,
    _PrecisionPtr: *mut SQLSMALLINT,
    _ScalePtr: *mut SQLSMALLINT,
    _NullablePtr: *mut SQLSMALLINT,
) -> SQLRETURN {
    if DescriptorHandle.is_null() {
        return SQL_INVALID_HANDLE;
    }
    SQL_NO_DATA
}

#[no_mangle]
pub unsafe extern "system" fn SQLSetDescRec(
    DescriptorHandle: SQLHANDLE,
    _RecNumber: SQLSMALLINT,
    _Type: SQLSMALLINT,
    _SubType: SQLSMALLINT,
    _Length: SQLLEN,
    _Precision: SQLSMALLINT,
    _Scale: SQLSMALLINT,
    _DataPtr: SQLPOINTER,
    _StringLengthPtr: *mut SQLLEN,
    _IndicatorPtr: *mut SQLLEN,
) -> SQLRETURN {
    if DescriptorHandle.is_null() {
        return SQL_INVALID_HANDLE;
    }
    SQL_SUCCESS
}

#[no_mangle]
pub unsafe extern "system" fn ConfigDSNW(
    _hwndParent: *mut c_void,
    _fRequest: u16,
    _lpszDriver: *const SQLWCHAR,
    _lpszAttributes: *const SQLWCHAR,
) -> BOOL {
    1
}

#[no_mangle]
pub unsafe extern "system" fn ConfigDSN(
    _hwndParent: *mut c_void,
    _fRequest: u16,
    _lpszDriver: *const SQLCHAR,
    _lpszAttributes: *const SQLCHAR,
) -> BOOL {
    1
}
