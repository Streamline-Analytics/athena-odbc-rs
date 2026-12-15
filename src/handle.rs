//! ODBC 3.8 Handle types (`EnvHandle`, `DbcHandle`, `StmtHandle`),
//! query execution orchestration (S3 CSV fast-path + GetQueryResults fallback),
//! Glue catalog builders (`SQLTablesW`, `SQLColumnsW`), and bound-column fetch logic.

use crate::aws::AthenaClient;
use crate::config::{ConnectionConfig, ResultFetcherMode};
use crate::diag::DiagList;
use crate::odbc_types::*;
use crate::result::{
    write_field_to_c_buf, ColumnMeta, CsvRowReader, ResultSet, ResultSource, WriteFieldResult,
};
use std::collections::{HashMap, VecDeque};
use std::io::BufReader;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub struct EnvHandle {
    pub odbc_version: usize,
    pub diag: DiagList,
}

impl EnvHandle {
    pub fn new() -> Self {
        Self {
            odbc_version: SQL_OV_ODBC3,
            diag: DiagList::default(),
        }
    }
}

pub struct DbcHandle {
    pub config: ConnectionConfig,
    pub client: Option<Arc<AthenaClient>>,
    pub connected: bool,
    pub login_timeout: usize,
    pub connection_timeout: usize,
    pub autocommit: usize,
    pub diag: DiagList,
}

impl DbcHandle {
    pub fn new() -> Self {
        Self {
            config: ConnectionConfig::default(),
            client: None,
            connected: false,
            login_timeout: 30,
            connection_timeout: 300,
            autocommit: SQL_AUTOCOMMIT_ON,
            diag: DiagList::default(),
        }
    }

    pub fn connect_with_str(&mut self, conn_str: &str) -> Result<String, String> {
        let cfg = ConnectionConfig::from_conn_str(conn_str);
        if cfg.log_level > 0 {
            crate::init_logger(cfg.log_path.as_deref(), cfg.log_level);
        }
        crate::trace_log(&format!(
            "Connect: dsn={:?} region={} catalog={} schema={} wg={:?} fetcher={:?}",
            cfg.dsn, cfg.region, cfg.catalog, cfg.schema, cfg.workgroup, cfg.result_fetcher
        ));

        let client = AthenaClient::connect(cfg.clone())?;
        // Validate credentials + region reachability immediately so connection errors surface on SQLDriverConnectW
        client.validate_connection()?;

        let out_str = client.config.to_out_conn_str();
        self.config = client.config.clone();
        self.client = Some(Arc::new(client));
        self.connected = true;
        Ok(out_str)
    }

    pub fn disconnect(&mut self) {
        self.client = None;
        self.connected = false;
    }
}

#[derive(Debug, Clone)]
pub struct ColBinding {
    pub target_type: SQLSMALLINT,
    pub target_ptr: SQLPOINTER,
    pub buffer_len: SQLLEN,
    pub ind_ptr: *mut SQLLEN,
}

pub struct StmtHandle {
    pub client: Option<Arc<AthenaClient>>,
    pub config: ConnectionConfig,
    pub prepared_sql: Option<String>,
    /// True if `execute_sql` was already triggered lazily during `SQLDescribeCol`/`SQLNumResultCols` after `SQLPrepare`.
    pub prepared_executed: bool,
    pub result_set: Option<ResultSet>,
    pub bindings: HashMap<SQLUSMALLINT, ColBinding>,
    pub cursor_name: String,
    pub query_timeout_secs: u64,
    pub max_rows: usize,
    pub row_array_size: usize,
    pub row_bind_type: usize,
    pub row_status_ptr: *mut SQLUSMALLINT,
    pub rows_fetched_ptr: *mut SQLULEN,
    pub row_bind_offset_ptr: *mut SQLLEN,
    pub cancel_flag: Arc<AtomicBool>,
    /// Four distinct addresses for implicit descriptors (ARD, APD, IRD, IPD).
    pub implicit_descs: [u64; 4],
    pub diag: DiagList,
}

impl StmtHandle {
    pub fn new(dbc: &DbcHandle) -> Self {
        Self {
            client: dbc.client.clone(),
            config: dbc.config.clone(),
            prepared_sql: None,
            prepared_executed: false,
            result_set: None,
            bindings: HashMap::new(),
            cursor_name: "SQL_CUR_1".to_string(),
            query_timeout_secs: dbc.config.query_timeout_secs,
            max_rows: 0,
            row_array_size: 1,
            row_bind_type: 0, // SQL_BIND_BY_COLUMN
            row_status_ptr: std::ptr::null_mut(),
            rows_fetched_ptr: std::ptr::null_mut(),
            row_bind_offset_ptr: std::ptr::null_mut(),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            implicit_descs: [1, 2, 3, 4],
            diag: DiagList::default(),
        }
    }

    pub fn close_cursor(&mut self) {
        self.result_set = None;
        self.prepared_executed = false;
    }

    pub fn execute_sql(&mut self, sql: &str) -> Result<(), String> {
        let client = self
            .client
            .clone()
            .ok_or_else(|| "Connection is not open".to_string())?;

        self.result_set = None;
        self.cancel_flag.store(false, Ordering::Relaxed);

        let trimmed = sql.trim();
        crate::trace_log(&format!(
            "ExecuteSQL: {}",
            &trimmed[..trimmed.len().min(300)]
        ));

        // Optional Arrow/Parquet UNLOAD fast-path for ODBC when ResultFetcher=Parquet
        #[cfg(feature = "arrow-adbc")]
        if self.config.result_fetcher == ResultFetcherMode::Parquet
            && crate::arrow_engine::is_unloadable_select(trimmed)
        {
            if let Ok(res) = crate::arrow_engine::execute_to_arrow(
                client.clone(),
                trimmed,
                &self.cancel_flag,
                self.query_timeout_secs,
                true,
            ) {
                let cols = crate::arrow_engine::arrow_schema_to_odbc_columns(&res.reader.schema());
                self.result_set = Some(ResultSet::new(
                    cols,
                    ResultSource::ArrowBatches {
                        reader: res.reader,
                        buffer: VecDeque::new(),
                    },
                ));
                return Ok(());
            }
        }

        let qid = client.start_query_execution(trimmed)?;
        let info = client.wait_for_query(&qid, &self.cancel_flag, self.query_timeout_secs)?;
        crate::trace_log(&format!(
            "Query {} SUCCEEDED type={} scanned={}B engine={}ms out={:?}",
            info.query_execution_id,
            info.statement_type,
            info.data_scanned_bytes,
            info.engine_execution_time_ms,
            info.output_location
        ));

        let is_dml = info.statement_type.eq_ignore_ascii_case("DML");
        let csv_uri = info
            .output_location
            .as_deref()
            .filter(|u| u.ends_with(".csv"));

        // Strategy:
        // - If ResultFetcher == S3 and DML with a .csv S3 object: fetch 1 row via GetQueryResults for authoritative ColumnInfo,
        //   then stream the full CSV directly from S3 with our strict RFC-4180 streaming parser.
        // - If ResultFetcher == Auto: fetch first page (up to 1000 rows) via GetQueryResults; if all rows fit in 1 page,
        //   serve immediately in 1 RTT; if NextToken is Some and .csv is present, switch to streaming S3 CSV!
        // - If ResultFetcher == Api or non-CSV/DDL: paginate GetQueryResults.
        match (self.config.result_fetcher, is_dml, csv_uri) {
            (ResultFetcherMode::S3, true, Some(s3_uri)) => {
                let (raw_cols, _, _) = client.get_query_results_page(&qid, None, 1)?;
                let cols: Vec<ColumnMeta> = raw_cols.iter().map(ColumnMeta::from_athena).collect();
                match self.open_s3_result_set(&client, s3_uri, cols.clone()) {
                    Ok(rs) => {
                        self.result_set = Some(rs);
                        return Ok(());
                    }
                    Err(e) => {
                        crate::trace_log(&format!(
                            "S3 CSV stream failed ({}), falling back to GetQueryResults API",
                            e
                        ));
                    }
                }
            }
            (ResultFetcherMode::Auto, true, Some(s3_uri)) => {
                let (raw_cols, mut rows, next_token) =
                    client.get_query_results_page(&qid, None, 1000)?;
                let cols: Vec<ColumnMeta> = raw_cols.iter().map(ColumnMeta::from_athena).collect();
                if next_token.is_none() {
                    // Single-page fast path: strip Athena DML header row (row 0)
                    if !rows.is_empty() {
                        rows.remove(0);
                    }
                    self.result_set = Some(ResultSet::new(
                        cols,
                        ResultSource::Static {
                            rows: VecDeque::from(rows),
                        },
                    ));
                    return Ok(());
                }
                // Multi-page result: stream full CSV from S3 for maximum throughput
                match self.open_s3_result_set(&client, s3_uri, cols.clone()) {
                    Ok(rs) => {
                        self.result_set = Some(rs);
                        return Ok(());
                    }
                    Err(e) => {
                        crate::trace_log(&format!(
                            "S3 CSV stream failed ({}), continuing with GetQueryResults pagination",
                            e
                        ));
                        if !rows.is_empty() {
                            rows.remove(0);
                        }
                        self.result_set = Some(ResultSet::new(
                            cols,
                            ResultSource::AthenaApi {
                                client,
                                query_execution_id: qid,
                                buffer: VecDeque::from(rows),
                                next_token,
                            },
                        ));
                        return Ok(());
                    }
                }
            }
            _ => {}
        }

        // Default / API fallback / DDL / SHOW / DESCRIBE
        let (raw_cols, mut rows, next_token) = client.get_query_results_page(&qid, None, 1000)?;
        let cols: Vec<ColumnMeta> = raw_cols.iter().map(ColumnMeta::from_athena).collect();
        if is_dml && !rows.is_empty() {
            rows.remove(0); // Athena DML always includes column header as row 0
        }
        self.result_set = Some(ResultSet::new(
            cols,
            ResultSource::AthenaApi {
                client,
                query_execution_id: qid,
                buffer: VecDeque::from(rows),
                next_token,
            },
        ));
        Ok(())
    }

    fn open_s3_result_set(
        &self,
        client: &Arc<AthenaClient>,
        s3_uri: &str,
        cols: Vec<ColumnMeta>,
    ) -> Result<ResultSet, String> {
        let resp = client.open_s3_csv_stream(s3_uri)?;
        let mut reader = CsvRowReader::new(BufReader::with_capacity(64 * 1024, resp));
        // Skip Athena's 1-line CSV header row
        let _header = reader.next_record()?;
        Ok(ResultSet::new(cols, ResultSource::S3Csv { reader }))
    }

    /// Ensure metadata is available after `SQLPrepareW` if caller calls `SQLNumResultCols` / `SQLDescribeColW`
    /// before `SQLExecute`. Executes the prepared query once and caches the cursor so `SQLExecute` reuses it.
    pub fn ensure_prepared_metadata(&mut self) -> Result<(), String> {
        if self.result_set.is_some() {
            return Ok(());
        }
        if let Some(sql) = self.prepared_sql.clone() {
            self.execute_sql(&sql)?;
            self.prepared_executed = true;
        }
        Ok(())
    }

    /// Fetch the next row (or `row_array_size` rows) and populate any `SQLBindCol` buffers.
    pub unsafe fn fetch_next(&mut self) -> SQLRETURN {
        self.diag.clear();
        let Some(ref mut rs) = self.result_set else {
            self.diag.push("24000", "Invalid cursor state (no active result set)");
            return SQL_ERROR;
        };

        let array_size = self.row_array_size.max(1);
        let mut fetched_count: usize = 0;
        let mut had_warning = false;
        let bind_offset: isize = if !self.row_bind_offset_ptr.is_null() {
            *self.row_bind_offset_ptr
        } else {
            0
        };

        for row_idx in 0..array_size {
            if self.max_rows > 0 && rs.rows_fetched >= self.max_rows {
                break;
            }
            match rs.next_row() {
                Ok(true) => {
                    fetched_count += 1;
                    let mut row_warn = false;
                    if let Some(ref cur_row) = rs.current_row {
                        for (&col_num, binding) in &self.bindings {
                            if col_num == 0 || (col_num as usize) > rs.columns.len() {
                                continue;
                            }
                            let idx = (col_num - 1) as usize;
                            let col_meta = &rs.columns[idx];
                            let cell = cur_row.get(idx).and_then(|o| o.as_deref());

                            let (target_ptr, ind_ptr) = compute_bound_ptrs(
                                binding,
                                row_idx,
                                self.row_bind_type,
                                bind_offset,
                            );

                            let mut zero_off = 0usize;
                            match write_field_to_c_buf(
                                cell,
                                col_meta,
                                binding.target_type,
                                target_ptr,
                                binding.buffer_len,
                                ind_ptr,
                                &mut zero_off,
                            ) {
                                WriteFieldResult::Success => {}
                                WriteFieldResult::Truncated => {
                                    row_warn = true;
                                    had_warning = true;
                                    self.diag.push("01004", "String data, right truncated");
                                }
                                WriteFieldResult::NoMoreData => {}
                                WriteFieldResult::Error(state, msg) => {
                                    self.diag.push(state, msg);
                                    return SQL_ERROR;
                                }
                            }
                        }
                    }
                    if !self.row_status_ptr.is_null() {
                        *self.row_status_ptr.add(row_idx) = if row_warn {
                            SQL_ROW_SUCCESS_WITH_INFO
                        } else {
                            SQL_ROW_SUCCESS
                        };
                    }
                }
                Ok(false) => {
                    if !self.row_status_ptr.is_null() {
                        for r in row_idx..array_size {
                            *self.row_status_ptr.add(r) = SQL_ROW_NOROW;
                        }
                    }
                    break;
                }
                Err(e) => {
                    self.diag.push("HY000", e);
                    return SQL_ERROR;
                }
            }
        }

        if !self.rows_fetched_ptr.is_null() {
            *self.rows_fetched_ptr = fetched_count;
        }

        if fetched_count == 0 {
            SQL_NO_DATA
        } else if had_warning {
            SQL_SUCCESS_WITH_INFO
        } else {
            SQL_SUCCESS
        }
    }

    pub fn build_tables_result(
        &mut self,
        catalog_pat: Option<&str>,
        schema_pat: Option<&str>,
        table_pat: Option<&str>,
        table_type_pat: Option<&str>,
    ) -> Result<(), String> {
        let client = self
            .client
            .clone()
            .ok_or_else(|| "Connection is not open".to_string())?;

        let cols = vec![
            ColumnMeta::static_varchar("TABLE_CAT", 255),
            ColumnMeta::static_varchar("TABLE_SCHEM", 255),
            ColumnMeta::static_varchar("TABLE_NAME", 255),
            ColumnMeta::static_varchar("TABLE_TYPE", 64),
            ColumnMeta::static_varchar("REMARKS", 1024),
        ];

        let cat = self.config.catalog.clone();

        // ODBC special discovery queries:
        // 1. Catalog list: catalog="%" & schema="" & table=""
        if catalog_pat == Some("%") && schema_pat == Some("") && table_pat == Some("") {
            self.result_set = Some(ResultSet::from_static(
                cols,
                vec![vec![Some(cat), None, None, None, None]],
            ));
            return Ok(());
        }
        // 2. Schema list: catalog="" & schema="%" & table=""
        if catalog_pat == Some("") && schema_pat == Some("%") && table_pat == Some("") {
            let dbs = client.glue_get_databases()?;
            let rows = dbs
                .into_iter()
                .map(|db| vec![None, Some(db), None, None, None])
                .collect();
            self.result_set = Some(ResultSet::from_static(cols, rows));
            return Ok(());
        }
        // 3. Table types list: catalog="" & schema="" & table="" & table_type="%"
        if catalog_pat == Some("")
            && schema_pat == Some("")
            && table_pat == Some("")
            && table_type_pat == Some("%")
        {
            self.result_set = Some(ResultSet::from_static(
                cols,
                vec![
                    vec![None, None, None, Some("TABLE".to_string()), None],
                    vec![None, None, None, Some("VIEW".to_string()), None],
                ],
            ));
            return Ok(());
        }

        // Standard table listing
        let allowed_types: Option<Vec<String>> = table_type_pat.filter(|s| !s.is_empty()).map(|s| {
            s.split(',')
                .map(|p| p.trim().trim_matches('\'').to_ascii_uppercase())
                .collect()
        });

        let target_dbs: Vec<String> = match schema_pat.filter(|s| !s.is_empty()) {
            Some(pat) if !pat.contains('%') && !pat.contains('_') => vec![pat.to_string()],
            Some(pat) => client
                .glue_get_databases()?
                .into_iter()
                .filter(|db| sql_like_match(pat, db))
                .collect(),
            None => vec![self.config.schema.clone()],
        };

        let mut rows = Vec::new();
        for db in target_dbs {
            let Ok(tables) = client.glue_get_tables(&db) else {
                continue;
            };
            for t in tables {
                if let Some(tp) = table_pat.filter(|s| !s.is_empty()) {
                    if !sql_like_match(tp, &t.name) {
                        continue;
                    }
                }
                if let Some(ref allowed) = allowed_types {
                    if !allowed.iter().any(|a| a == &t.table_type || a == "%") {
                        continue;
                    }
                }
                rows.push(vec![
                    Some(cat.clone()),
                    Some(t.database),
                    Some(t.name),
                    Some(t.table_type),
                    if t.description.is_empty() {
                        None
                    } else {
                        Some(t.description)
                    },
                ]);
            }
        }

        self.result_set = Some(ResultSet::from_static(cols, rows));
        Ok(())
    }

    pub fn build_columns_result(
        &mut self,
        _catalog_pat: Option<&str>,
        schema_pat: Option<&str>,
        table_pat: Option<&str>,
        column_pat: Option<&str>,
    ) -> Result<(), String> {
        let client = self
            .client
            .clone()
            .ok_or_else(|| "Connection is not open".to_string())?;

        let cols = vec![
            ColumnMeta::static_varchar("TABLE_CAT", 255),
            ColumnMeta::static_varchar("TABLE_SCHEM", 255),
            ColumnMeta::static_varchar("TABLE_NAME", 255),
            ColumnMeta::static_varchar("COLUMN_NAME", 255),
            ColumnMeta::static_smallint("DATA_TYPE"),
            ColumnMeta::static_varchar("TYPE_NAME", 128),
            ColumnMeta::static_int("COLUMN_SIZE"),
            ColumnMeta::static_int("BUFFER_LENGTH"),
            ColumnMeta::static_smallint("DECIMAL_DIGITS"),
            ColumnMeta::static_smallint("NUM_PREC_RADIX"),
            ColumnMeta::static_smallint("NULLABLE"),
            ColumnMeta::static_varchar("REMARKS", 1024),
            ColumnMeta::static_varchar("COLUMN_DEF", 255),
            ColumnMeta::static_smallint("SQL_DATA_TYPE"),
            ColumnMeta::static_smallint("SQL_DATETIME_SUB"),
            ColumnMeta::static_int("CHAR_OCTET_LENGTH"),
            ColumnMeta::static_int("ORDINAL_POSITION"),
            ColumnMeta::static_varchar("IS_NULLABLE", 16),
        ];

        let cat = self.config.catalog.clone();
        let target_dbs: Vec<String> = match schema_pat.filter(|s| !s.is_empty()) {
            Some(pat) if !pat.contains('%') && !pat.contains('_') => vec![pat.to_string()],
            Some(pat) => client
                .glue_get_databases()?
                .into_iter()
                .filter(|db| sql_like_match(pat, db))
                .collect(),
            None => vec![self.config.schema.clone()],
        };

        let mut rows = Vec::new();
        for db in target_dbs {
            let Ok(tables) = client.glue_get_tables(&db) else {
                continue;
            };
            for t in tables {
                if let Some(tp) = table_pat.filter(|s| !s.is_empty()) {
                    if !sql_like_match(tp, &t.name) {
                        continue;
                    }
                }
                for (i, (cname, ctype, ccomment)) in t.columns.iter().enumerate() {
                    if let Some(cp) = column_pat.filter(|s| !s.is_empty()) {
                        if !sql_like_match(cp, cname) {
                            continue;
                        }
                    }
                    let meta = ColumnMeta::from_type_name(cname, ctype, 0, 0);
                    rows.push(vec![
                        Some(cat.clone()),
                        Some(t.database.clone()),
                        Some(t.name.clone()),
                        Some(cname.clone()),
                        Some(meta.concise_type.to_string()),
                        Some(ctype.clone()),
                        Some(meta.column_size.to_string()),
                        Some(meta.octet_length.to_string()),
                        Some(meta.decimal_digits.to_string()),
                        if meta.num_prec_radix > 0 {
                            Some(meta.num_prec_radix.to_string())
                        } else {
                            None
                        },
                        Some("1".to_string()), // SQL_NULLABLE
                        if ccomment.is_empty() {
                            None
                        } else {
                            Some(ccomment.clone())
                        },
                        None,
                        Some(meta.sql_type.to_string()),
                        if meta.datetime_subcode > 0 {
                            Some(meta.datetime_subcode.to_string())
                        } else {
                            None
                        },
                        Some(meta.octet_length.to_string()),
                        Some((i + 1).to_string()),
                        Some("YES".to_string()),
                    ]);
                }
            }
        }

        self.result_set = Some(ResultSet::from_static(cols, rows));
        Ok(())
    }

    pub fn build_empty_catalog_result(&mut self, col_names: &[&str]) {
        let cols = col_names
            .iter()
            .map(|n| ColumnMeta::static_varchar(n, 255))
            .collect();
        self.result_set = Some(ResultSet::from_static(cols, Vec::new()));
    }
}

unsafe fn compute_bound_ptrs(
    binding: &ColBinding,
    row_idx: usize,
    row_bind_type: usize,
    bind_offset: isize,
) -> (SQLPOINTER, *mut SQLLEN) {
    if row_idx == 0 && bind_offset == 0 {
        return (binding.target_ptr, binding.ind_ptr);
    }
    let elem_stride = if row_bind_type == 0 {
        // Column-wise binding: advance by element byte width
        match binding.target_type {
            SQL_C_SBIGINT | SQL_C_UBIGINT | SQL_C_DOUBLE => 8,
            SQL_C_SLONG | SQL_C_LONG | SQL_C_ULONG | SQL_C_FLOAT => 4,
            SQL_C_SSHORT | SQL_C_SHORT | SQL_C_USHORT => 2,
            SQL_C_STINYINT | SQL_C_TINYINT | SQL_C_UTINYINT | SQL_C_BIT => 1,
            SQL_C_TYPE_DATE => std::mem::size_of::<SQL_DATE_STRUCT>(),
            SQL_C_TYPE_TIME => std::mem::size_of::<SQL_TIME_STRUCT>(),
            SQL_C_TYPE_TIMESTAMP => std::mem::size_of::<SQL_TIMESTAMP_STRUCT>(),
            SQL_C_NUMERIC => std::mem::size_of::<SQL_NUMERIC_STRUCT>(),
            _ => binding.buffer_len.max(0) as usize,
        }
    } else {
        row_bind_type
    };

    let val_shift = (row_idx * elem_stride) as isize + bind_offset;
    let ind_shift = if row_bind_type == 0 {
        (row_idx * std::mem::size_of::<SQLLEN>()) as isize + bind_offset
    } else {
        (row_idx * row_bind_type) as isize + bind_offset
    };

    let tptr = if binding.target_ptr.is_null() {
        std::ptr::null_mut()
    } else {
        (binding.target_ptr as *mut u8).offset(val_shift) as SQLPOINTER
    };
    let iptr = if binding.ind_ptr.is_null() {
        std::ptr::null_mut()
    } else {
        (binding.ind_ptr as *mut u8).offset(ind_shift) as *mut SQLLEN
    };
    (tptr, iptr)
}

/// Simple case-insensitive SQL LIKE pattern matcher (`%` and `_`, with `\` escape).
pub fn sql_like_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    like_rec(&p, &t)
}

fn like_rec(p: &[char], t: &[char]) -> bool {
    match p.first() {
        None => t.is_empty(),
        Some(&'\\') => {
            if p.len() >= 2 && !t.is_empty() && p[1] == t[0] {
                like_rec(&p[2..], &t[1..])
            } else {
                false
            }
        }
        Some(&'%') => {
            if like_rec(&p[1..], t) {
                return true;
            }
            !t.is_empty() && like_rec(p, &t[1..])
        }
        Some(&'_') => !t.is_empty() && like_rec(&p[1..], &t[1..]),
        Some(&c) => !t.is_empty() && t[0] == c && like_rec(&p[1..], &t[1..]),
    }
}
