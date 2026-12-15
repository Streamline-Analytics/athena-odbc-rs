//! Strict RFC-4180 streaming S3 CSV parser, Athena column metadata mapping,
//! result set cursors, and ODBC C-type conversions (including chunked SQLGetData).

use crate::aws::{AthenaClient, AthenaColumnInfo};
use crate::odbc_types::*;
use std::io::{BufRead, BufReader};
use std::sync::Arc;

/// Column metadata normalized for ODBC 3.8 (`SQLDescribeColW` & `SQLColAttributeW`).
#[derive(Debug, Clone)]
pub struct ColumnMeta {
    pub catalog_name: String,
    pub schema_name: String,
    pub table_name: String,
    pub name: String,
    pub label: String,
    pub athena_type: String,
    pub sql_type: SQLSMALLINT,
    pub concise_type: SQLSMALLINT,
    pub datetime_subcode: SQLSMALLINT,
    pub column_size: SQLULEN,
    pub decimal_digits: SQLSMALLINT,
    pub nullable: SQLSMALLINT,
    pub unsigned: bool,
    pub case_sensitive: bool,
    pub display_size: SQLLEN,
    pub octet_length: SQLLEN,
    pub num_prec_radix: SQLLEN,
}

impl ColumnMeta {
    pub fn from_athena(c: &AthenaColumnInfo) -> Self {
        let col_name = if !c.label.is_empty() {
            c.label.clone()
        } else {
            c.name.clone()
        };
        let mut meta = Self::from_type_name(&col_name, &c.data_type, c.precision, c.scale);
        meta.catalog_name = c.catalog_name.clone();
        meta.schema_name = c.schema_name.clone();
        meta.table_name = c.table_name.clone();
        meta.name = if !c.name.is_empty() {
            c.name.clone()
        } else {
            col_name.clone()
        };
        meta.label = col_name;
        meta.nullable = match c.nullable.to_ascii_uppercase().as_str() {
            "NOT_NULL" => SQL_NO_NULLS,
            "NULLABLE" => SQL_NULLABLE,
            _ => SQL_NULLABLE_UNKNOWN,
        };
        meta.case_sensitive = c.case_sensitive;
        meta
    }

    pub fn from_type_name(name: &str, raw_type: &str, precision: i32, scale: i32) -> Self {
        let lower = raw_type.trim().to_ascii_lowercase();
        let base = lower
            .split('(')
            .next()
            .unwrap_or(&lower)
            .split('<')
            .next()
            .unwrap_or(&lower)
            .trim();

        // Parse decimal(p,s) or varchar(n) parameters when precision/scale aren't provided.
        let (parsed_p, parsed_s) = parse_type_params(&lower);
        let eff_p = if precision > 0 { precision } else { parsed_p };
        let eff_s = if scale > 0 { scale } else { parsed_s };

        let (
            sql_type,
            concise_type,
            datetime_subcode,
            column_size,
            decimal_digits,
            unsigned,
            display_size,
            octet_length,
            num_prec_radix,
        ) = match base {
            "bigint" | "int64" => (SQL_BIGINT, SQL_BIGINT, 0, 19, 0, false, 20, 8, 10),
            "integer" | "int" | "int32" => (
                SQL_INTEGER_TYPE,
                SQL_INTEGER_TYPE,
                0,
                10,
                0,
                false,
                11,
                4,
                10,
            ),
            "smallint" | "int16" => (
                SQL_SMALLINT_TYPE,
                SQL_SMALLINT_TYPE,
                0,
                5,
                0,
                false,
                6,
                2,
                10,
            ),
            "tinyint" | "int8" => (SQL_TINYINT, SQL_TINYINT, 0, 3, 0, false, 4, 1, 10),
            "boolean" | "bool" => (SQL_BIT, SQL_BIT, 0, 1, 0, true, 1, 1, 0),
            "double" | "double precision" => (SQL_DOUBLE, SQL_DOUBLE, 0, 15, 0, false, 24, 8, 2),
            "float" | "real" => (SQL_REAL, SQL_REAL, 0, 7, 0, false, 14, 4, 2),
            "decimal" | "numeric" => {
                let p = if eff_p > 0 { eff_p.min(38) as usize } else { 38 };
                let s = eff_s.clamp(0, 38) as SQLSMALLINT;
                let disp = (p + 2) as SQLLEN;
                (
                    SQL_DECIMAL,
                    SQL_DECIMAL,
                    0,
                    p,
                    s,
                    false,
                    disp,
                    (p + 2) as SQLLEN,
                    10,
                )
            }
            "date" => (SQL_DATETIME, SQL_TYPE_DATE, 1, 10, 0, true, 10, 6, 0),
            "time" | "time with time zone" => {
                (SQL_DATETIME, SQL_TYPE_TIME, 2, 12, 3, true, 12, 6, 0)
            }
            "timestamp" | "timestamp with time zone" => {
                (SQL_DATETIME, SQL_TYPE_TIMESTAMP, 3, 29, 9, true, 29, 16, 0)
            }
            "varbinary" | "binary" => {
                let len = if eff_p > 0 { eff_p as usize } else { 65535 };
                (
                    SQL_VARBINARY,
                    SQL_VARBINARY,
                    0,
                    len,
                    0,
                    true,
                    (len * 2) as SQLLEN,
                    len as SQLLEN,
                    0,
                )
            }
            "char" => {
                let len = if eff_p > 0 {
                    (eff_p as usize).min(65535)
                } else {
                    255
                };
                (
                    SQL_WCHAR,
                    SQL_WCHAR,
                    0,
                    len,
                    0,
                    true,
                    len as SQLLEN,
                    (len * 2) as SQLLEN,
                    0,
                )
            }
            // varchar, string, json, array, map, row, uuid, ipaddress, etc.
            _ => {
                // Keep column_size <= 65535 so Power BI / .NET allocate sensible buffers while still supporting unlimited SQLGetData streaming.
                let len = if eff_p > 0 && eff_p <= 65535 {
                    eff_p as usize
                } else {
                    16384
                };
                (
                    SQL_WVARCHAR,
                    SQL_WVARCHAR,
                    0,
                    len,
                    0,
                    true,
                    len as SQLLEN,
                    (len * 2) as SQLLEN,
                    0,
                )
            }
        };

        Self {
            catalog_name: String::new(),
            schema_name: String::new(),
            table_name: String::new(),
            name: name.to_string(),
            label: name.to_string(),
            athena_type: raw_type.to_string(),
            sql_type,
            concise_type,
            datetime_subcode,
            column_size,
            decimal_digits,
            nullable: SQL_NULLABLE,
            unsigned,
            case_sensitive: true,
            display_size,
            octet_length,
            num_prec_radix,
        }
    }

    pub fn static_varchar(name: &str, len: usize) -> Self {
        Self::from_type_name(name, &format!("varchar({})", len), len as i32, 0)
    }

    pub fn static_int(name: &str) -> Self {
        Self::from_type_name(name, "integer", 10, 0)
    }

    pub fn static_smallint(name: &str) -> Self {
        Self::from_type_name(name, "smallint", 5, 0)
    }
}

fn parse_type_params(lower: &str) -> (i32, i32) {
    let Some(open) = lower.find('(') else {
        return (0, 0);
    };
    let Some(close) = lower[open + 1..].find(')') else {
        return (0, 0);
    };
    let inner = &lower[open + 1..open + 1 + close];
    let mut parts = inner.split(',');
    let p = parts
        .next()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .unwrap_or(0);
    let s = parts
        .next()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .unwrap_or(0);
    (p, s)
}

/// Strict RFC-4180 streaming CSV parser specifically engineered for Amazon Athena S3 results:
/// - Handles quoted fields containing commas, `\r`, `\n`, and `""` escaped quotes.
/// - Distinguishes Athena SQL `NULL` (unquoted empty field `,,`) from empty string `""` (quoted `,"",`).
/// - Strips UTF-8 BOM on the very first byte if present.
/// - Streams row-by-row with zero full-file buffering.
pub struct CsvRowReader<R: BufRead> {
    reader: R,
    first_byte: bool,
    eof: bool,
}

impl<R: BufRead> CsvRowReader<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            first_byte: true,
            eof: false,
        }
    }

    fn read_byte(&mut self) -> Result<Option<u8>, String> {
        loop {
            let buf = self
                .reader
                .fill_buf()
                .map_err(|e| format!("S3 CSV read error: {}", e))?;
            if buf.is_empty() {
                self.eof = true;
                return Ok(None);
            }
            if self.first_byte {
                self.first_byte = false;
                // Skip UTF-8 BOM (EF BB BF) if present
                if buf.len() >= 3 && buf[0] == 0xEF && buf[1] == 0xBB && buf[2] == 0xBF {
                    self.reader.consume(3);
                    continue;
                }
            }
            let b = buf[0];
            self.reader.consume(1);
            return Ok(Some(b));
        }
    }

    fn peek_byte(&mut self) -> Result<Option<u8>, String> {
        let buf = self
            .reader
            .fill_buf()
            .map_err(|e| format!("S3 CSV peek error: {}", e))?;
        if buf.is_empty() {
            Ok(None)
        } else {
            Ok(Some(buf[0]))
        }
    }

    /// Read the next CSV record. Returns `Ok(None)` at EOF.
    pub fn next_record(&mut self) -> Result<Option<Vec<Option<String>>>, String> {
        if self.eof {
            return Ok(None);
        }

        let Some(first) = self.read_byte()? else {
            return Ok(None);
        };

        // Ignore stray trailing blank line at EOF (e.g. final \n or \r\n)
        if first == b'\n' {
            return self.next_record();
        }
        if first == b'\r' {
            if self.peek_byte()? == Some(b'\n') {
                let _ = self.read_byte()?;
            }
            return self.next_record();
        }

        let mut row: Vec<Option<String>> = Vec::with_capacity(16);
        let mut cur_byte = Some(first);

        loop {
            match cur_byte {
                Some(b'"') => {
                    // Quoted field — ALWAYS non-NULL (even if empty: `""` -> Some("")).
                    let mut field = Vec::new();
                    loop {
                        match self.read_byte()? {
                            Some(b'"') => {
                                if self.peek_byte()? == Some(b'"') {
                                    let _ = self.read_byte()?;
                                    field.push(b'"');
                                } else {
                                    // End of quoted field; consume until comma or newline
                                    let mut next = self.read_byte()?;
                                    while let Some(c) = next {
                                        if c == b',' || c == b'\n' || c == b'\r' {
                                            break;
                                        }
                                        next = self.read_byte()?;
                                    }
                                    row.push(Some(String::from_utf8_lossy(&field).into_owned()));
                                    match next {
                                        Some(b',') => {
                                            cur_byte = self.read_byte()?;
                                            if cur_byte.is_none() {
                                                // Trailing comma at EOF -> final NULL field
                                                row.push(None);
                                                return Ok(Some(row));
                                            }
                                            break;
                                        }
                                        Some(b'\r') => {
                                            if self.peek_byte()? == Some(b'\n') {
                                                let _ = self.read_byte()?;
                                            }
                                            return Ok(Some(row));
                                        }
                                        Some(b'\n') | None => {
                                            return Ok(Some(row));
                                        }
                                        _ => unreachable!(),
                                    }
                                }
                            }
                            Some(b) => field.push(b),
                            None => {
                                // Unterminated quote at EOF
                                row.push(Some(String::from_utf8_lossy(&field).into_owned()));
                                return Ok(Some(row));
                            }
                        }
                    }
                }
                Some(b',') => {
                    // Empty unquoted field -> SQL NULL
                    row.push(None);
                    cur_byte = self.read_byte()?;
                    if cur_byte.is_none() {
                        row.push(None);
                        return Ok(Some(row));
                    }
                }
                Some(b'\r') => {
                    if self.peek_byte()? == Some(b'\n') {
                        let _ = self.read_byte()?;
                    }
                    // Trailing empty unquoted field before EOL
                    row.push(None);
                    return Ok(Some(row));
                }
                Some(b'\n') => {
                    row.push(None);
                    return Ok(Some(row));
                }
                Some(b) => {
                    // Unquoted field
                    let mut field = vec![b];
                    loop {
                        match self.read_byte()? {
                            Some(b',') => {
                                row.push(Some(String::from_utf8_lossy(&field).into_owned()));
                                cur_byte = self.read_byte()?;
                                if cur_byte.is_none() {
                                    row.push(None);
                                    return Ok(Some(row));
                                }
                                break;
                            }
                            Some(b'\r') => {
                                if self.peek_byte()? == Some(b'\n') {
                                    let _ = self.read_byte()?;
                                }
                                row.push(Some(String::from_utf8_lossy(&field).into_owned()));
                                return Ok(Some(row));
                            }
                            Some(b'\n') | None => {
                                row.push(Some(String::from_utf8_lossy(&field).into_owned()));
                                return Ok(Some(row));
                            }
                            Some(other) => field.push(other),
                        }
                    }
                }
                None => return Ok(Some(row)),
            }
        }
    }
}

pub enum ResultSource {
    /// Streaming CSV directly from Amazon S3 (fast path for large Athena queries).
    S3Csv {
        reader: CsvRowReader<BufReader<reqwest::blocking::Response>>,
    },
    /// Paginated `AmazonAthena.GetQueryResults` JSON API.
    AthenaApi {
        client: Arc<AthenaClient>,
        query_execution_id: String,
        buffer: std::collections::VecDeque<Vec<Option<String>>>,
        next_token: Option<String>,
    },
    /// Streaming Apache Arrow RecordBatches (from Athena Parquet UNLOAD).
    #[cfg(feature = "arrow-adbc")]
    ArrowBatches {
        reader: Box<dyn arrow_array::RecordBatchReader + Send>,
        buffer: std::collections::VecDeque<Vec<Option<String>>>,
    },
    /// Static in-memory rows (catalog functions: `SQLTablesW`, `SQLColumnsW`, `SQLGetTypeInfoW`, etc.).
    Static {
        rows: std::collections::VecDeque<Vec<Option<String>>>,
    },
}

pub struct ResultSet {
    pub columns: Vec<ColumnMeta>,
    pub source: ResultSource,
    pub current_row: Option<Vec<Option<String>>>,
    pub rows_fetched: usize,
    /// Per-column byte/wchar read offset for chunked `SQLGetData` (`01004` truncation continuation).
    pub get_data_offsets: Vec<usize>,
}

impl ResultSet {
    pub fn new(columns: Vec<ColumnMeta>, source: ResultSource) -> Self {
        let n = columns.len();
        Self {
            columns,
            source,
            current_row: None,
            rows_fetched: 0,
            get_data_offsets: vec![0; n],
        }
    }

    pub fn from_static(columns: Vec<ColumnMeta>, rows: Vec<Vec<Option<String>>>) -> Self {
        Self::new(
            columns,
            ResultSource::Static {
                rows: rows.into(),
            },
        )
    }

    pub fn next_row(&mut self) -> Result<bool, String> {
        for off in &mut self.get_data_offsets {
            *off = 0;
        }
        let next = match &mut self.source {
            ResultSource::S3Csv { reader } => reader.next_record()?,
            ResultSource::AthenaApi {
                client,
                query_execution_id,
                buffer,
                next_token,
            } => {
                if buffer.is_empty() {
                    if let Some(tok) = next_token.take() {
                        let (_, page_rows, new_tok) =
                            client.get_query_results_page(query_execution_id, Some(&tok), 1000)?;
                        buffer.extend(page_rows);
                        *next_token = new_tok;
                    }
                }
                buffer.pop_front()
            }
            #[cfg(feature = "arrow-adbc")]
            ResultSource::ArrowBatches { reader, buffer } => {
                while buffer.is_empty() {
                    match reader.next() {
                        Some(Ok(batch)) => {
                            let converted = crate::arrow_engine::batch_to_odbc_rows(&batch)?;
                            buffer.extend(converted);
                        }
                        Some(Err(e)) => return Err(format!("Arrow batch read error: {}", e)),
                        None => break,
                    }
                }
                buffer.pop_front()
            }
            ResultSource::Static { rows } => rows.pop_front(),
        };

        match next {
            Some(mut r) => {
                // Normalize row width to column count (pad missing trailing NULLs if needed).
                if r.len() < self.columns.len() {
                    r.resize(self.columns.len(), None);
                }
                self.current_row = Some(r);
                self.rows_fetched += 1;
                Ok(true)
            }
            None => {
                self.current_row = None;
                Ok(false)
            }
        }
    }
}

/// Result of writing a field into an ODBC target buffer.
pub enum WriteFieldResult {
    Success,
    /// String/binary data was truncated; caller should emit SQLSTATE `01004` and return `SQL_SUCCESS_WITH_INFO`.
    Truncated,
    /// Caller already read all chunks of this column via `SQLGetData`.
    NoMoreData,
    /// Conversion error (SQLSTATE + message).
    Error(&'static str, String),
}

fn default_c_type(col: &ColumnMeta) -> SQLSMALLINT {
    match col.concise_type {
        SQL_BIGINT => SQL_C_SBIGINT,
        SQL_INTEGER_TYPE => SQL_C_SLONG,
        SQL_SMALLINT_TYPE => SQL_C_SSHORT,
        SQL_TINYINT => SQL_C_STINYINT,
        SQL_DOUBLE => SQL_C_DOUBLE,
        SQL_REAL | SQL_FLOAT => SQL_C_FLOAT,
        SQL_BIT => SQL_C_BIT,
        SQL_TYPE_DATE => SQL_C_TYPE_DATE,
        SQL_TYPE_TIME => SQL_C_TYPE_TIME,
        SQL_TYPE_TIMESTAMP => SQL_C_TYPE_TIMESTAMP,
        SQL_VARBINARY | SQL_BINARY | SQL_LONGVARBINARY => SQL_C_BINARY,
        SQL_DECIMAL | SQL_NUMERIC => SQL_C_WCHAR,
        _ => SQL_C_WCHAR,
    }
}

/// Convert a cell value (`Option<&str>`) to the requested ODBC C target type and write it to `target_ptr`.
/// Supports chunked `SQLGetData` via `offset` (for `SQL_C_WCHAR`, `SQL_C_CHAR`, `SQL_C_BINARY`).
pub unsafe fn write_field_to_c_buf(
    val: Option<&str>,
    col: &ColumnMeta,
    target_type: SQLSMALLINT,
    target_ptr: SQLPOINTER,
    buffer_len: SQLLEN,
    ind_ptr: *mut SQLLEN,
    offset: &mut usize,
) -> WriteFieldResult {
    let Some(raw) = val else {
        if !ind_ptr.is_null() {
            *ind_ptr = SQL_NULL_DATA;
        }
        return WriteFieldResult::Success;
    };

    let c_type = if target_type == SQL_C_DEFAULT {
        default_c_type(col)
    } else {
        target_type
    };

    match c_type {
        SQL_C_WCHAR => {
            let units: Vec<u16> = raw.encode_utf16().collect();
            let total_units = units.len();
            if *offset > 0 && *offset >= total_units {
                return WriteFieldResult::NoMoreData;
            }
            let remaining = &units[*offset..];
            let rem_bytes = remaining.len() * 2;
            if !ind_ptr.is_null() {
                *ind_ptr = rem_bytes as SQLLEN;
            }
            if target_ptr.is_null() || buffer_len < 2 {
                return if rem_bytes > 0 {
                    WriteFieldResult::Truncated
                } else {
                    WriteFieldResult::Success
                };
            }
            let max_units = ((buffer_len as usize) / 2).saturating_sub(1);
            let copy_units = remaining.len().min(max_units);
            let dst = target_ptr as *mut u16;
            if copy_units > 0 {
                std::ptr::copy_nonoverlapping(remaining.as_ptr(), dst, copy_units);
            }
            *dst.add(copy_units) = 0;
            *offset += copy_units;
            if copy_units < remaining.len() {
                WriteFieldResult::Truncated
            } else {
                // Mark complete so a subsequent SQLGetData on the same column returns SQL_NO_DATA
                *offset = total_units.max(1);
                WriteFieldResult::Success
            }
        }
        SQL_C_CHAR => {
            let bytes = raw.as_bytes();
            let total = bytes.len();
            if *offset > 0 && *offset >= total {
                return WriteFieldResult::NoMoreData;
            }
            let remaining = &bytes[*offset..];
            if !ind_ptr.is_null() {
                *ind_ptr = remaining.len() as SQLLEN;
            }
            if target_ptr.is_null() || buffer_len <= 0 {
                return if !remaining.is_empty() {
                    WriteFieldResult::Truncated
                } else {
                    WriteFieldResult::Success
                };
            }
            let max_bytes = (buffer_len as usize).saturating_sub(1);
            let copy_bytes = remaining.len().min(max_bytes);
            let dst = target_ptr as *mut u8;
            if copy_bytes > 0 {
                std::ptr::copy_nonoverlapping(remaining.as_ptr(), dst, copy_bytes);
            }
            *dst.add(copy_bytes) = 0;
            *offset += copy_bytes;
            if copy_bytes < remaining.len() {
                WriteFieldResult::Truncated
            } else {
                *offset = total.max(1);
                WriteFieldResult::Success
            }
        }
        SQL_C_BINARY => {
            // Athena represents varbinary as space-separated hex pairs (e.g. "48 65 6c 6c 6f") or raw bytes.
            let bytes = decode_athena_binary(raw);
            let total = bytes.len();
            if *offset > 0 && *offset >= total {
                return WriteFieldResult::NoMoreData;
            }
            let remaining = &bytes[*offset..];
            if !ind_ptr.is_null() {
                *ind_ptr = remaining.len() as SQLLEN;
            }
            if target_ptr.is_null() || buffer_len <= 0 {
                return if !remaining.is_empty() {
                    WriteFieldResult::Truncated
                } else {
                    WriteFieldResult::Success
                };
            }
            let copy_bytes = remaining.len().min(buffer_len as usize);
            if copy_bytes > 0 {
                std::ptr::copy_nonoverlapping(remaining.as_ptr(), target_ptr as *mut u8, copy_bytes);
            }
            *offset += copy_bytes;
            if copy_bytes < remaining.len() {
                WriteFieldResult::Truncated
            } else {
                *offset = total.max(1);
                WriteFieldResult::Success
            }
        }
        SQL_C_SBIGINT => {
            let v = match parse_i64_flexible(raw) {
                Ok(v) => v,
                Err(e) => return WriteFieldResult::Error("22018", e),
            };
            write_pod(v, target_ptr, ind_ptr)
        }
        SQL_C_UBIGINT => {
            let v = match raw.trim().parse::<u64>() {
                Ok(v) => v,
                Err(e) => {
                    return WriteFieldResult::Error(
                        "22018",
                        format!("Invalid UBIGINT '{}': {}", raw, e),
                    )
                }
            };
            write_pod(v, target_ptr, ind_ptr)
        }
        SQL_C_SLONG | SQL_C_LONG => {
            let v = match parse_i64_flexible(raw) {
                Ok(n) if n >= i32::MIN as i64 && n <= i32::MAX as i64 => n as i32,
                Ok(n) => {
                    return WriteFieldResult::Error(
                        "22003",
                        format!("Integer overflow converting '{}' ({}) to SQL_C_SLONG", raw, n),
                    )
                }
                Err(e) => return WriteFieldResult::Error("22018", e),
            };
            write_pod(v, target_ptr, ind_ptr)
        }
        SQL_C_ULONG => {
            let v = match raw.trim().parse::<u32>() {
                Ok(v) => v,
                Err(e) => {
                    return WriteFieldResult::Error(
                        "22018",
                        format!("Invalid ULONG '{}': {}", raw, e),
                    )
                }
            };
            write_pod(v, target_ptr, ind_ptr)
        }
        SQL_C_SSHORT | SQL_C_SHORT => {
            let v = match parse_i64_flexible(raw) {
                Ok(n) if n >= i16::MIN as i64 && n <= i16::MAX as i64 => n as i16,
                Ok(_) => {
                    return WriteFieldResult::Error(
                        "22003",
                        format!("Overflow converting '{}' to SQL_C_SSHORT", raw),
                    )
                }
                Err(e) => return WriteFieldResult::Error("22018", e),
            };
            write_pod(v, target_ptr, ind_ptr)
        }
        SQL_C_USHORT => {
            let v = match raw.trim().parse::<u16>() {
                Ok(v) => v,
                Err(e) => {
                    return WriteFieldResult::Error(
                        "22018",
                        format!("Invalid USHORT '{}': {}", raw, e),
                    )
                }
            };
            write_pod(v, target_ptr, ind_ptr)
        }
        SQL_C_STINYINT | SQL_C_TINYINT => {
            let v = match parse_i64_flexible(raw) {
                Ok(n) if n >= i8::MIN as i64 && n <= i8::MAX as i64 => n as i8,
                Ok(_) => {
                    return WriteFieldResult::Error(
                        "22003",
                        format!("Overflow converting '{}' to SQL_C_STINYINT", raw),
                    )
                }
                Err(e) => return WriteFieldResult::Error("22018", e),
            };
            write_pod(v, target_ptr, ind_ptr)
        }
        SQL_C_UTINYINT => {
            let v = match raw.trim().parse::<u8>() {
                Ok(v) => v,
                Err(e) => {
                    return WriteFieldResult::Error(
                        "22018",
                        format!("Invalid UTINYINT '{}': {}", raw, e),
                    )
                }
            };
            write_pod(v, target_ptr, ind_ptr)
        }
        SQL_C_DOUBLE => {
            let v = match parse_f64_athena(raw) {
                Ok(v) => v,
                Err(e) => return WriteFieldResult::Error("22018", e),
            };
            write_pod(v, target_ptr, ind_ptr)
        }
        SQL_C_FLOAT => {
            let v = match parse_f64_athena(raw) {
                Ok(v) => v as f32,
                Err(e) => return WriteFieldResult::Error("22018", e),
            };
            write_pod(v, target_ptr, ind_ptr)
        }
        SQL_C_BIT => {
            let b: u8 = match raw.trim().to_ascii_lowercase().as_str() {
                "true" | "t" | "1" | "yes" => 1,
                "false" | "f" | "0" | "no" => 0,
                _ => {
                    return WriteFieldResult::Error(
                        "22018",
                        format!("Invalid boolean '{}'", raw),
                    )
                }
            };
            write_pod(b, target_ptr, ind_ptr)
        }
        SQL_C_TYPE_DATE => {
            let d = match parse_sql_date(raw) {
                Ok(d) => d,
                Err(e) => return WriteFieldResult::Error("22007", e),
            };
            write_pod(d, target_ptr, ind_ptr)
        }
        SQL_C_TYPE_TIME => {
            let t = match parse_sql_time(raw) {
                Ok(t) => t,
                Err(e) => return WriteFieldResult::Error("22007", e),
            };
            write_pod(t, target_ptr, ind_ptr)
        }
        SQL_C_TYPE_TIMESTAMP => {
            let ts = match parse_sql_timestamp(raw) {
                Ok(ts) => ts,
                Err(e) => return WriteFieldResult::Error("22007", e),
            };
            write_pod(ts, target_ptr, ind_ptr)
        }
        SQL_C_NUMERIC => {
            let num = match parse_sql_numeric(raw, col.column_size as u8, col.decimal_digits as i8) {
                Ok(n) => n,
                Err(e) => return WriteFieldResult::Error("22003", e),
            };
            write_pod(num, target_ptr, ind_ptr)
        }
        other => WriteFieldResult::Error(
            "07006",
            format!("Unsupported ODBC C target type {}", other),
        ),
    }
}

unsafe fn write_pod<T: Copy>(
    value: T,
    target_ptr: SQLPOINTER,
    ind_ptr: *mut SQLLEN,
) -> WriteFieldResult {
    let size = std::mem::size_of::<T>() as SQLLEN;
    if !target_ptr.is_null() {
        std::ptr::write_unaligned(target_ptr as *mut T, value);
    }
    if !ind_ptr.is_null() {
        *ind_ptr = size;
    }
    WriteFieldResult::Success
}

fn parse_i64_flexible(raw: &str) -> Result<i64, String> {
    let s = raw.trim();
    if let Ok(v) = s.parse::<i64>() {
        return Ok(v);
    }
    if s.eq_ignore_ascii_case("true") {
        return Ok(1);
    }
    if s.eq_ignore_ascii_case("false") {
        return Ok(0);
    }
    if let Ok(f) = s.parse::<f64>() {
        return Ok(f as i64);
    }
    Err(format!("Invalid integer '{}'", raw))
}

fn parse_f64_athena(raw: &str) -> Result<f64, String> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("nan") {
        return Ok(f64::NAN);
    }
    if s.eq_ignore_ascii_case("infinity") || s.eq_ignore_ascii_case("+infinity") {
        return Ok(f64::INFINITY);
    }
    if s.eq_ignore_ascii_case("-infinity") {
        return Ok(f64::NEG_INFINITY);
    }
    s.parse::<f64>()
        .map_err(|e| format!("Invalid floating-point '{}': {}", raw, e))
}

pub fn parse_sql_date(raw: &str) -> Result<SQL_DATE_STRUCT, String> {
    let s = raw.trim();
    let date_part = s.split(|c| c == ' ' || c == 'T').next().unwrap_or(s);
    let parts: Vec<&str> = date_part.split('-').collect();
    if parts.len() != 3 {
        return Err(format!("Invalid date '{}'", raw));
    }
    let year = parts[0]
        .parse::<i16>()
        .map_err(|_| format!("Invalid year in date '{}'", raw))?;
    let month = parts[1]
        .parse::<u16>()
        .map_err(|_| format!("Invalid month in date '{}'", raw))?;
    let day = parts[2]
        .parse::<u16>()
        .map_err(|_| format!("Invalid day in date '{}'", raw))?;
    Ok(SQL_DATE_STRUCT { year, month, day })
}

pub fn parse_sql_time(raw: &str) -> Result<SQL_TIME_STRUCT, String> {
    let s = raw.trim();
    // Handle full timestamps passed to SQL_C_TYPE_TIME as well
    let time_part = if let Some(idx) = s.find(|c| c == ' ' || c == 'T') {
        &s[idx + 1..]
    } else {
        s
    };
    let core = time_part
        .split(|c| c == ' ' || c == 'Z' || c == '+' || c == '-')
        .next()
        .unwrap_or(time_part);
    let hms = core.split('.').next().unwrap_or(core);
    let parts: Vec<&str> = hms.split(':').collect();
    if parts.len() < 2 {
        return Err(format!("Invalid time '{}'", raw));
    }
    let hour = parts[0]
        .parse::<u16>()
        .map_err(|_| format!("Invalid hour in time '{}'", raw))?;
    let minute = parts[1]
        .parse::<u16>()
        .map_err(|_| format!("Invalid minute in time '{}'", raw))?;
    let second = parts
        .get(2)
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(0);
    Ok(SQL_TIME_STRUCT {
        hour,
        minute,
        second,
    })
}

pub fn parse_sql_timestamp(raw: &str) -> Result<SQL_TIMESTAMP_STRUCT, String> {
    let s = raw.trim();
    let (date_str, rest) = match s.find(|c| c == ' ' || c == 'T') {
        Some(idx) => (&s[..idx], Some(&s[idx + 1..])),
        None => (s, None),
    };
    let d = parse_sql_date(date_str)?;
    let (hour, minute, second, fraction) = if let Some(t_all) = rest {
        // Strip timezone suffix (e.g. " UTC", " Australia/Melbourne", "Z", "+11:00", "-05:00")
        let t_core = t_all
            .split(|c| c == ' ' || c == 'Z' || c == 'z' || c == '+' || c == '-')
            .next()
            .unwrap_or(t_all);
        let (hms, frac_str) = match t_core.find('.') {
            Some(dot) => (&t_core[..dot], Some(&t_core[dot + 1..])),
            None => (t_core, None),
        };
        let parts: Vec<&str> = hms.split(':').collect();
        if parts.len() < 2 {
            return Err(format!("Invalid timestamp '{}'", raw));
        }
        let h = parts[0]
            .parse::<u16>()
            .map_err(|_| format!("Invalid hour in timestamp '{}'", raw))?;
        let m = parts[1]
            .parse::<u16>()
            .map_err(|_| format!("Invalid minute in timestamp '{}'", raw))?;
        let sec = parts
            .get(2)
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(0);
        let frac = if let Some(fs) = frac_str {
            // ODBC fraction is nanoseconds (9 digits, right-padded with zeros).
            let digits: String = fs.chars().take_while(|c| c.is_ascii_digit()).take(9).collect();
            let mut padded = digits;
            while padded.len() < 9 {
                padded.push('0');
            }
            padded.parse::<u32>().unwrap_or(0)
        } else {
            0
        };
        (h, m, sec, frac)
    } else {
        (0, 0, 0, 0)
    };

    Ok(SQL_TIMESTAMP_STRUCT {
        year: d.year,
        month: d.month,
        day: d.day,
        hour,
        minute,
        second,
        fraction,
    })
}

pub fn parse_sql_numeric(
    raw: &str,
    default_prec: u8,
    default_scale: i8,
) -> Result<SQL_NUMERIC_STRUCT, String> {
    let mut s = raw.trim();
    let sign = if let Some(rest) = s.strip_prefix('-') {
        s = rest;
        0u8
    } else {
        if let Some(rest) = s.strip_prefix('+') {
            s = rest;
        }
        1u8
    };

    let (int_part, frac_part) = match s.find('.') {
        Some(dot) => (&s[..dot], &s[dot + 1..]),
        None => (s, ""),
    };

    let scale = if !frac_part.is_empty() {
        frac_part.len() as i8
    } else {
        default_scale.max(0)
    };
    let mut combined = String::with_capacity(int_part.len() + scale.max(0) as usize);
    combined.push_str(int_part);
    combined.push_str(frac_part);
    for _ in frac_part.len()..(scale.max(0) as usize) {
        combined.push('0');
    }

    let val_u128: u128 = if combined.is_empty() {
        0
    } else {
        combined
            .parse::<u128>()
            .map_err(|e| format!("Invalid DECIMAL '{}': {}", raw, e))?
    };

    let prec = default_prec.max(combined.len().min(38) as u8).max(1);
    Ok(SQL_NUMERIC_STRUCT {
        precision: prec,
        scale,
        sign,
        val: val_u128.to_le_bytes(),
    })
}

fn decode_athena_binary(raw: &str) -> Vec<u8> {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if !parts.is_empty()
        && parts
            .iter()
            .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        if let Ok(decoded) = hex::decode(parts.concat()) {
            return decoded;
        }
    }
    raw.as_bytes().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn test_csv_rfc4180_commas_quotes_newlines_nulls() {
        let csv = concat!(
            "\"id\",\"venue_name\",\"address\",\"notes\",\"amount\"\r\n",
            "\"1\",\"Acme Bistro, Sydney\",\"123 \"\"Main\"\" St, NSW 2000\",\"Line 1\nLine 2\",123.45\r\n",
            "\"2\",\"\",,\"\",\"\"\r\n",
            "3,Plain Venue,No Quotes,,0\n",
        );
        let mut r = CsvRowReader::new(Cursor::new(csv.as_bytes()));
        let header = r.next_record().unwrap().unwrap();
        assert_eq!(header.len(), 5);
        assert_eq!(header[1].as_deref(), Some("venue_name"));

        let r1 = r.next_record().unwrap().unwrap();
        assert_eq!(r1.len(), 5);
        assert_eq!(r1[0].as_deref(), Some("1"));
        assert_eq!(r1[1].as_deref(), Some("Acme Bistro, Sydney"));
        assert_eq!(r1[2].as_deref(), Some("123 \"Main\" St, NSW 2000"));
        assert_eq!(r1[3].as_deref(), Some("Line 1\nLine 2"));
        assert_eq!(r1[4].as_deref(), Some("123.45"));

        // Row 2: quoted "" is Some(""), unquoted ,, is None (SQL NULL)
        let r2 = r.next_record().unwrap().unwrap();
        assert_eq!(r2.len(), 5);
        assert_eq!(r2[0].as_deref(), Some("2"));
        assert_eq!(r2[1].as_deref(), Some(""));
        assert_eq!(r2[2], None);
        assert_eq!(r2[3].as_deref(), Some(""));
        assert_eq!(r2[4].as_deref(), Some(""));

        let r3 = r.next_record().unwrap().unwrap();
        assert_eq!(r3.len(), 5);
        assert_eq!(r3[3], None);
        assert_eq!(r3[4].as_deref(), Some("0"));

        assert!(r.next_record().unwrap().is_none());
    }

    #[test]
    fn test_csv_utf8_bom_and_28_cols() {
        let mut data = vec![0xEF, 0xBB, 0xBF];
        let cols: Vec<String> = (1..=28).map(|i| format!("\"col_{},x\"", i)).collect();
        data.extend_from_slice(cols.join(",").as_bytes());
        data.extend_from_slice(b"\n");
        let mut r = CsvRowReader::new(Cursor::new(data));
        let row = r.next_record().unwrap().unwrap();
        assert_eq!(row.len(), 28);
        assert_eq!(row[0].as_deref(), Some("col_1,x"));
        assert_eq!(row[27].as_deref(), Some("col_28,x"));
    }

    #[test]
    fn test_timestamp_and_numeric_parsing() {
        let ts = parse_sql_timestamp("2026-04-15 09:30:12.456 Australia/Melbourne").unwrap();
        assert_eq!(ts.year, 2026);
        assert_eq!(ts.month, 4);
        assert_eq!(ts.day, 15);
        assert_eq!(ts.hour, 9);
        assert_eq!(ts.minute, 30);
        assert_eq!(ts.second, 12);
        assert_eq!(ts.fraction, 456_000_000);

        let num = parse_sql_numeric("-1234.56", 18, 2).unwrap();
        assert_eq!(num.sign, 0);
        assert_eq!(num.scale, 2);
        assert_eq!(u128::from_le_bytes(num.val), 123456u128);
    }

    #[test]
    fn test_chunked_wchar_getdata() {
        let col = ColumnMeta::static_varchar("msg", 100);
        let mut offset = 0usize;
        let mut buf = [0u16; 4]; // 3 chars + NUL = 8 bytes
        let mut ind: SQLLEN = 0;

        unsafe {
            let r1 = write_field_to_c_buf(
                Some("ABCDEF"),
                &col,
                SQL_C_WCHAR,
                buf.as_mut_ptr() as SQLPOINTER,
                8,
                &mut ind,
                &mut offset,
            );
            assert!(matches!(r1, WriteFieldResult::Truncated));
            assert_eq!(ind, 12); // 6 wchars * 2 bytes remaining
            assert_eq!(String::from_utf16_lossy(&buf[..3]), "ABC");

            let r2 = write_field_to_c_buf(
                Some("ABCDEF"),
                &col,
                SQL_C_WCHAR,
                buf.as_mut_ptr() as SQLPOINTER,
                8,
                &mut ind,
                &mut offset,
            );
            assert!(matches!(r2, WriteFieldResult::Success));
            assert_eq!(ind, 6); // 3 wchars * 2 bytes remaining
            assert_eq!(String::from_utf16_lossy(&buf[..3]), "DEF");

            let r3 = write_field_to_c_buf(
                Some("ABCDEF"),
                &col,
                SQL_C_WCHAR,
                buf.as_mut_ptr() as SQLPOINTER,
                8,
                &mut ind,
                &mut offset,
            );
            assert!(matches!(r3, WriteFieldResult::NoMoreData));
        }
    }
}
