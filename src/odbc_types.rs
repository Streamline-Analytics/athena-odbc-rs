//! ODBC 3.8 C ABI types, constants, and UTF-16 / ANSI string buffer helpers.
#![allow(non_camel_case_types, dead_code)]

use std::ffi::{c_char, c_void};

pub type SQLRETURN = i16;
pub type SQLSMALLINT = i16;
pub type SQLUSMALLINT = u16;
pub type SQLINTEGER = i32;
pub type SQLUINTEGER = u32;
pub type SQLLEN = isize;
pub type SQLULEN = usize;
pub type SQLPOINTER = *mut c_void;
pub type SQLHANDLE = *mut c_void;
pub type SQLHENV = SQLHANDLE;
pub type SQLHDBC = SQLHANDLE;
pub type SQLHSTMT = SQLHANDLE;
pub type SQLHWND = *mut c_void;
pub type SQLCHAR = u8;
pub type SQLWCHAR = u16;
pub type BOOL = i32;

// Return codes
pub const SQL_SUCCESS: SQLRETURN = 0;
pub const SQL_SUCCESS_WITH_INFO: SQLRETURN = 1;
pub const SQL_NO_DATA: SQLRETURN = 100;
pub const SQL_NEED_DATA: SQLRETURN = 99;
pub const SQL_STILL_EXECUTING: SQLRETURN = 2;
pub const SQL_ERROR: SQLRETURN = -1;
pub const SQL_INVALID_HANDLE: SQLRETURN = -2;

// Special length / indicator values
pub const SQL_NTS: SQLSMALLINT = -3;
pub const SQL_NTSL: SQLINTEGER = -3;
pub const SQL_NULL_DATA: SQLLEN = -1;
pub const SQL_DATA_AT_EXEC: SQLLEN = -2;
pub const SQL_NO_TOTAL: SQLLEN = -4;

// Handle types
pub const SQL_HANDLE_ENV: SQLSMALLINT = 1;
pub const SQL_HANDLE_DBC: SQLSMALLINT = 2;
pub const SQL_HANDLE_STMT: SQLSMALLINT = 3;
pub const SQL_HANDLE_DESC: SQLSMALLINT = 4;

// Environment attributes
pub const SQL_ATTR_ODBC_VERSION: SQLINTEGER = 200;
pub const SQL_ATTR_CONNECTION_POOLING: SQLINTEGER = 201;
pub const SQL_ATTR_CP_MATCH: SQLINTEGER = 202;
pub const SQL_OV_ODBC2: usize = 2;
pub const SQL_OV_ODBC3: usize = 3;
pub const SQL_OV_ODBC3_80: usize = 380;

// Connection attributes
pub const SQL_ATTR_ACCESS_MODE: SQLINTEGER = 101;
pub const SQL_ATTR_AUTOCOMMIT: SQLINTEGER = 102;
pub const SQL_ATTR_LOGIN_TIMEOUT: SQLINTEGER = 103;
pub const SQL_ATTR_CURRENT_CATALOG: SQLINTEGER = 109;
pub const SQL_ATTR_ODBC_CURSORS: SQLINTEGER = 110;
pub const SQL_ATTR_CONNECTION_TIMEOUT: SQLINTEGER = 113;
pub const SQL_ATTR_TXN_ISOLATION: SQLINTEGER = 108;
pub const SQL_ATTR_CONNECTION_DEAD: SQLINTEGER = 1209;
pub const SQL_AUTOCOMMIT_ON: usize = 1;
pub const SQL_CD_FALSE: u32 = 0;
pub const SQL_CD_TRUE: u32 = 1;

// Statement attributes
pub const SQL_ATTR_QUERY_TIMEOUT: SQLINTEGER = 0;
pub const SQL_ATTR_MAX_ROWS: SQLINTEGER = 1;
pub const SQL_ATTR_NOSCAN: SQLINTEGER = 2;
pub const SQL_ATTR_MAX_LENGTH: SQLINTEGER = 3;
pub const SQL_ATTR_CURSOR_TYPE: SQLINTEGER = 6;
pub const SQL_ATTR_CONCURRENCY: SQLINTEGER = 7;
pub const SQL_ATTR_RETRIEVE_DATA: SQLINTEGER = 11;
pub const SQL_ATTR_ROW_BIND_TYPE: SQLINTEGER = 5;
pub const SQL_ATTR_METADATA_ID: SQLINTEGER = 10014;
pub const SQL_ATTR_ROW_ARRAY_SIZE: SQLINTEGER = 27;
pub const SQL_ATTR_ROW_STATUS_PTR: SQLINTEGER = 25;
pub const SQL_ATTR_ROWS_FETCHED_PTR: SQLINTEGER = 26;
pub const SQL_ATTR_ROW_BIND_OFFSET_PTR: SQLINTEGER = 23;
pub const SQL_ATTR_APP_ROW_DESC: SQLINTEGER = 10010;
pub const SQL_ATTR_APP_PARAM_DESC: SQLINTEGER = 10011;
pub const SQL_ATTR_IMP_ROW_DESC: SQLINTEGER = 10012;
pub const SQL_ATTR_IMP_PARAM_DESC: SQLINTEGER = 10013;

// SQLFreeStmt options
pub const SQL_CLOSE: SQLUSMALLINT = 0;
pub const SQL_DROP: SQLUSMALLINT = 1;
pub const SQL_UNBIND: SQLUSMALLINT = 2;
pub const SQL_RESET_PARAMS: SQLUSMALLINT = 3;

// Fetch orientation
pub const SQL_FETCH_NEXT: SQLSMALLINT = 1;
pub const SQL_FETCH_FIRST: SQLSMALLINT = 2;
pub const SQL_FETCH_LAST: SQLSMALLINT = 3;
pub const SQL_FETCH_PRIOR: SQLSMALLINT = 4;
pub const SQL_FETCH_ABSOLUTE: SQLSMALLINT = 5;
pub const SQL_FETCH_RELATIVE: SQLSMALLINT = 6;

// Row status values
pub const SQL_ROW_SUCCESS: SQLUSMALLINT = 0;
pub const SQL_ROW_SUCCESS_WITH_INFO: SQLUSMALLINT = 6;
pub const SQL_ROW_NOROW: SQLUSMALLINT = 3;

// SQL data types
pub const SQL_UNKNOWN_TYPE: SQLSMALLINT = 0;
pub const SQL_CHAR: SQLSMALLINT = 1;
pub const SQL_NUMERIC: SQLSMALLINT = 2;
pub const SQL_DECIMAL: SQLSMALLINT = 3;
pub const SQL_INTEGER_TYPE: SQLSMALLINT = 4;
pub const SQL_SMALLINT_TYPE: SQLSMALLINT = 5;
pub const SQL_FLOAT: SQLSMALLINT = 6;
pub const SQL_REAL: SQLSMALLINT = 7;
pub const SQL_DOUBLE: SQLSMALLINT = 8;
pub const SQL_DATETIME: SQLSMALLINT = 9;
pub const SQL_VARCHAR: SQLSMALLINT = 12;
pub const SQL_TYPE_DATE: SQLSMALLINT = 91;
pub const SQL_TYPE_TIME: SQLSMALLINT = 92;
pub const SQL_TYPE_TIMESTAMP: SQLSMALLINT = 93;
pub const SQL_LONGVARCHAR: SQLSMALLINT = -1;
pub const SQL_BINARY: SQLSMALLINT = -2;
pub const SQL_VARBINARY: SQLSMALLINT = -3;
pub const SQL_LONGVARBINARY: SQLSMALLINT = -4;
pub const SQL_BIGINT: SQLSMALLINT = -5;
pub const SQL_TINYINT: SQLSMALLINT = -6;
pub const SQL_BIT: SQLSMALLINT = -7;
pub const SQL_WCHAR: SQLSMALLINT = -8;
pub const SQL_WVARCHAR: SQLSMALLINT = -9;
pub const SQL_WLONGVARCHAR: SQLSMALLINT = -10;
pub const SQL_GUID: SQLSMALLINT = -11;

// SQL C target types
pub const SQL_C_CHAR: SQLSMALLINT = SQL_CHAR;
pub const SQL_C_WCHAR: SQLSMALLINT = SQL_WCHAR;
pub const SQL_C_SSHORT: SQLSMALLINT = -15;
pub const SQL_C_USHORT: SQLSMALLINT = -17;
pub const SQL_C_SHORT: SQLSMALLINT = SQL_SMALLINT_TYPE;
pub const SQL_C_SLONG: SQLSMALLINT = -16;
pub const SQL_C_ULONG: SQLSMALLINT = -18;
pub const SQL_C_LONG: SQLSMALLINT = SQL_INTEGER_TYPE;
pub const SQL_C_FLOAT: SQLSMALLINT = SQL_REAL;
pub const SQL_C_DOUBLE: SQLSMALLINT = SQL_DOUBLE;
pub const SQL_C_BIT: SQLSMALLINT = SQL_BIT;
pub const SQL_C_STINYINT: SQLSMALLINT = -26;
pub const SQL_C_UTINYINT: SQLSMALLINT = -28;
pub const SQL_C_TINYINT: SQLSMALLINT = SQL_TINYINT;
pub const SQL_C_SBIGINT: SQLSMALLINT = -25;
pub const SQL_C_UBIGINT: SQLSMALLINT = -27;
pub const SQL_C_BINARY: SQLSMALLINT = SQL_BINARY;
pub const SQL_C_TYPE_DATE: SQLSMALLINT = SQL_TYPE_DATE;
pub const SQL_C_TYPE_TIME: SQLSMALLINT = SQL_TYPE_TIME;
pub const SQL_C_TYPE_TIMESTAMP: SQLSMALLINT = SQL_TYPE_TIMESTAMP;
pub const SQL_C_NUMERIC: SQLSMALLINT = SQL_NUMERIC;
pub const SQL_C_DEFAULT: SQLSMALLINT = 99;
pub const SQL_C_GUID: SQLSMALLINT = SQL_GUID;

// Nullability
pub const SQL_NO_NULLS: SQLSMALLINT = 0;
pub const SQL_NULLABLE: SQLSMALLINT = 1;
pub const SQL_NULLABLE_UNKNOWN: SQLSMALLINT = 2;

// SQLColAttribute field identifiers
pub const SQL_DESC_COUNT: SQLUSMALLINT = 1001;
pub const SQL_DESC_TYPE: SQLUSMALLINT = 1002;
pub const SQL_DESC_LENGTH: SQLUSMALLINT = 1003;
pub const SQL_DESC_OCTET_LENGTH_PTR: SQLUSMALLINT = 1004;
pub const SQL_DESC_PRECISION: SQLUSMALLINT = 1005;
pub const SQL_DESC_SCALE: SQLUSMALLINT = 1006;
pub const SQL_DESC_NULLABLE: SQLUSMALLINT = 1008;
pub const SQL_DESC_NAME: SQLUSMALLINT = 1011;
pub const SQL_DESC_UNNAMED: SQLUSMALLINT = 1012;
pub const SQL_DESC_OCTET_LENGTH: SQLUSMALLINT = 1013;
pub const SQL_DESC_CONCISE_TYPE: SQLUSMALLINT = 2;
pub const SQL_DESC_DISPLAY_SIZE: SQLUSMALLINT = 6;
pub const SQL_DESC_FIXED_PREC_SCALE: SQLUSMALLINT = 9;
pub const SQL_DESC_UPDATABLE: SQLUSMALLINT = 10;
pub const SQL_DESC_AUTO_UNIQUE_VALUE: SQLUSMALLINT = 11;
pub const SQL_DESC_CASE_SENSITIVE: SQLUSMALLINT = 12;
pub const SQL_DESC_SEARCHABLE: SQLUSMALLINT = 13;
pub const SQL_DESC_TYPE_NAME: SQLUSMALLINT = 14;
pub const SQL_DESC_TABLE_NAME: SQLUSMALLINT = 15;
pub const SQL_DESC_SCHEMA_NAME: SQLUSMALLINT = 16;
pub const SQL_DESC_CATALOG_NAME: SQLUSMALLINT = 17;
pub const SQL_DESC_LABEL: SQLUSMALLINT = 18;
pub const SQL_DESC_UNSIGNED: SQLUSMALLINT = 8;
pub const SQL_DESC_BASE_COLUMN_NAME: SQLUSMALLINT = 22;
pub const SQL_DESC_BASE_TABLE_NAME: SQLUSMALLINT = 23;
pub const SQL_DESC_LITERAL_PREFIX: SQLUSMALLINT = 27;
pub const SQL_DESC_LITERAL_SUFFIX: SQLUSMALLINT = 28;
pub const SQL_DESC_LOCAL_TYPE_NAME: SQLUSMALLINT = 29;
pub const SQL_DESC_NUM_PREC_RADIX: SQLUSMALLINT = 32;

pub const SQL_NAMED: SQLLEN = 0;
pub const SQL_ATTR_READONLY: SQLLEN = 0;
pub const SQL_SEARCHABLE: SQLLEN = 3;
pub const SQL_PRED_BASIC: SQLLEN = 2;
pub const SQL_UNSEARCHABLE: SQLLEN = 0;
pub const SQL_FALSE: SQLLEN = 0;
pub const SQL_TRUE: SQLLEN = 1;

// Diagnostic field identifiers
pub const SQL_DIAG_RETURNCODE: SQLSMALLINT = 1;
pub const SQL_DIAG_NUMBER: SQLSMALLINT = 2;
pub const SQL_DIAG_ROW_COUNT: SQLSMALLINT = 3;
pub const SQL_DIAG_SQLSTATE: SQLSMALLINT = 4;
pub const SQL_DIAG_NATIVE: SQLSMALLINT = 5;
pub const SQL_DIAG_MESSAGE_TEXT: SQLSMALLINT = 6;

// DriverConnect completion
pub const SQL_DRIVER_NOPROMPT: SQLUSMALLINT = 0;

// C structs matching ODBC 3.8 layout exactly
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct SQL_DATE_STRUCT {
    pub year: i16,
    pub month: u16,
    pub day: u16,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct SQL_TIME_STRUCT {
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct SQL_TIMESTAMP_STRUCT {
    pub year: i16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub fraction: u32, // nanoseconds (0..=999_999_999)
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct SQL_NUMERIC_STRUCT {
    pub precision: u8,
    pub scale: i8,
    pub sign: u8, // 1 = positive, 0 = negative
    pub val: [u8; 16], // little-endian unsigned 128-bit integer
}

/// Read an ODBC UTF-16LE string parameter (handles SQL_NTS and explicit character length).
pub unsafe fn read_sqlwstr(ptr: *const SQLWCHAR, len: SQLINTEGER) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    if len == SQL_NTSL || len == SQL_NTS as SQLINTEGER {
        let mut n = 0usize;
        while *ptr.add(n) != 0 {
            n += 1;
            if n > 16_777_216 {
                break;
            }
        }
        let slice = std::slice::from_raw_parts(ptr, n);
        Some(String::from_utf16_lossy(slice))
    } else if len < 0 {
        None
    } else {
        let slice = std::slice::from_raw_parts(ptr, len as usize);
        // Strip trailing NUL if caller included it in length
        let trimmed = match slice.iter().position(|&c| c == 0) {
            Some(pos) => &slice[..pos],
            None => slice,
        };
        Some(String::from_utf16_lossy(trimmed))
    }
}

/// Read an ODBC ANSI/UTF-8 string parameter.
pub unsafe fn read_sqlstr(ptr: *const SQLCHAR, len: SQLINTEGER) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    if len == SQL_NTSL || len == SQL_NTS as SQLINTEGER {
        let cstr = std::ffi::CStr::from_ptr(ptr as *const c_char);
        Some(cstr.to_string_lossy().into_owned())
    } else if len < 0 {
        None
    } else {
        let slice = std::slice::from_raw_parts(ptr, len as usize);
        let trimmed = match slice.iter().position(|&c| c == 0) {
            Some(pos) => &slice[..pos],
            None => slice,
        };
        Some(String::from_utf8_lossy(trimmed).into_owned())
    }
}

/// Write a UTF-16LE string into an ODBC buffer whose capacity is in **characters** (`SQLWCHAR` units).
/// Returns `(truncated, total_chars_without_nul)`.
pub unsafe fn write_wstr_chars(
    src: &str,
    dst: *mut SQLWCHAR,
    cap_chars: SQLSMALLINT,
    out_chars: *mut SQLSMALLINT,
) -> bool {
    let units: Vec<u16> = src.encode_utf16().collect();
    let total = units.len();
    if !out_chars.is_null() {
        *out_chars = total.min(i16::MAX as usize) as SQLSMALLINT;
    }
    if dst.is_null() || cap_chars <= 0 {
        return total > 0;
    }
    let max_copy = (cap_chars as usize).saturating_sub(1);
    let copy_len = total.min(max_copy);
    if copy_len > 0 {
        std::ptr::copy_nonoverlapping(units.as_ptr(), dst, copy_len);
    }
    *dst.add(copy_len) = 0;
    total > max_copy
}

/// Write a UTF-16LE string into an ODBC buffer whose capacity is in **bytes** (e.g. `SQLGetInfoW`, `SQLColAttributeW`).
/// Sets `*out_bytes` to total byte length excluding NUL terminator.
pub unsafe fn write_wstr_bytes(
    src: &str,
    dst: *mut c_void,
    cap_bytes: SQLSMALLINT,
    out_bytes: *mut SQLSMALLINT,
) -> bool {
    let units: Vec<u16> = src.encode_utf16().collect();
    let total_bytes = units.len() * 2;
    if !out_bytes.is_null() {
        *out_bytes = total_bytes.min(i16::MAX as usize) as SQLSMALLINT;
    }
    if dst.is_null() || cap_bytes < 2 {
        return total_bytes > 0;
    }
    let max_units = ((cap_bytes as usize) / 2).saturating_sub(1);
    let copy_units = units.len().min(max_units);
    let wdst = dst as *mut u16;
    if copy_units > 0 {
        std::ptr::copy_nonoverlapping(units.as_ptr(), wdst, copy_units);
    }
    *wdst.add(copy_units) = 0;
    units.len() > max_units
}

/// Write an ANSI/UTF-8 string into a byte buffer. Sets `*out_bytes` to total length excluding NUL.
pub unsafe fn write_astr_bytes(
    src: &str,
    dst: *mut SQLCHAR,
    cap_bytes: SQLSMALLINT,
    out_bytes: *mut SQLSMALLINT,
) -> bool {
    let bytes = src.as_bytes();
    let total = bytes.len();
    if !out_bytes.is_null() {
        *out_bytes = total.min(i16::MAX as usize) as SQLSMALLINT;
    }
    if dst.is_null() || cap_bytes <= 0 {
        return total > 0;
    }
    let max_copy = (cap_bytes as usize).saturating_sub(1);
    let copy_len = total.min(max_copy);
    if copy_len > 0 {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, copy_len);
    }
    *dst.add(copy_len) = 0;
    total > max_copy
}
