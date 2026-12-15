//! Pure-Rust Apache Arrow + Parquet UNLOAD execution engine for Amazon Athena.
//! Supports:
//!   1. `UNLOAD (...) TO 's3://...' WITH (format = 'PARQUET', compression = 'SNAPPY')`
//!      -> zero-CSV-parsing native Arrow `RecordBatch` streaming via `parquet` crate + auto S3 cleanup.
//!   2. Streaming RFC-4180 S3 CSV / `GetQueryResults` -> typed Arrow `RecordBatch`es (fallback / DDL / non-UNLOAD).

use crate::aws::AthenaClient;
use crate::odbc_types::*;
use crate::result::{parse_sql_date, parse_sql_timestamp, ColumnMeta, CsvRowReader};
use arrow_array::builder::{
    BooleanBuilder, Date32Builder, Decimal128Builder, Float32Builder, Float64Builder, Int16Builder,
    Int32Builder, Int64Builder, Int8Builder, StringBuilder, TimestampMicrosecondBuilder,
};
use arrow_array::{Array, ArrayRef, RecordBatch, RecordBatchReader};
use arrow_cast::display::{ArrayFormatter, FormatOptions};
use arrow_schema::{ArrowError, DataType, Field, Schema, SchemaRef, TimeUnit};
use chrono::NaiveDate;
use parquet::arrow::arrow_reader::{ParquetRecordBatchReader, ParquetRecordBatchReaderBuilder};
use std::collections::VecDeque;
use std::io::{BufReader, Read};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

pub struct ArrowExecutionMetrics {
    pub mode: &'static str,
    pub query_execution_id: String,
    pub engine_ms: i64,
    pub data_scanned_bytes: i64,
    pub s3_bytes_downloaded: Arc<AtomicUsize>,
    pub part_files: usize,
}

pub struct ArrowQueryResult {
    pub reader: Box<dyn RecordBatchReader + Send>,
    pub metrics: ArrowExecutionMetrics,
}

/// Counting `Read` wrapper so we can report exact S3 CSV transfer bytes in benchmarks.
struct CountingReader<R: Read> {
    inner: R,
    counter: Arc<AtomicUsize>,
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.counter.fetch_add(n, Ordering::Relaxed);
        Ok(n)
    }
}

/// Check if a SQL query is eligible for `UNLOAD ( ... ) TO 's3://...' WITH (format = 'PARQUET')`.
pub fn is_unloadable_select(sql: &str) -> bool {
    let mut s = sql.trim();
    loop {
        if let Some(rest) = s.strip_prefix("--") {
            match rest.find('\n') {
                Some(i) => s = rest[i + 1..].trim_start(),
                None => return false,
            }
        } else if let Some(rest) = s.strip_prefix("/*") {
            match rest.find("*/") {
                Some(i) => s = rest[i + 2..].trim_start(),
                None => return false,
            }
        } else {
            break;
        }
    }
    let upper = s.get(..6).unwrap_or(s).to_ascii_uppercase();
    upper.starts_with("SELECT") || upper.starts_with("WITH ") || upper.starts_with("WITH\n") || upper.starts_with("WITH\t")
}

/// Execute an Athena query and return a streaming Apache Arrow `RecordBatchReader`.
/// When `prefer_parquet` is true and the query is a `SELECT`/`WITH` with `S3OutputLocation` set,
/// uses Athena `UNLOAD ... WITH (format = 'PARQUET', compression = 'SNAPPY')` for columnar speed,
/// automatically cleaning up temporary S3 Parquet files when the reader is dropped.
pub fn execute_to_arrow(
    client: Arc<AthenaClient>,
    sql: &str,
    cancel_flag: &Arc<AtomicBool>,
    timeout_secs: u64,
    prefer_parquet: bool,
) -> Result<ArrowQueryResult, String> {
    let trimmed = sql.trim().trim_end_matches(';').trim();

    if prefer_parquet && is_unloadable_select(trimmed) {
        if let Some(ref s3_base) = client.config.s3_output_location {
            if s3_base.starts_with("s3://") {
                match execute_parquet_unload(
                    client.clone(),
                    trimmed,
                    s3_base,
                    cancel_flag,
                    timeout_secs,
                ) {
                    Ok(res) => return Ok(res),
                    Err(e) => {
                        crate::trace_log(&format!(
                            "Parquet UNLOAD failed ({}), falling back to S3 CSV -> Arrow",
                            e
                        ));
                    }
                }
            }
        }
    }

    execute_csv_or_api_to_arrow(client, trimmed, cancel_flag, timeout_secs)
}

fn execute_parquet_unload(
    client: Arc<AthenaClient>,
    sql: &str,
    s3_base: &str,
    cancel_flag: &Arc<AtomicBool>,
    timeout_secs: u64,
) -> Result<ArrowQueryResult, String> {
    static UNLOAD_SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = UNLOAD_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let base = s3_base.trim_end_matches('/');
    let prefix_uri = format!("{}/_athena_rs_unload/{:032x}_{}_{}/", base, nanos, pid, seq);

    let unload_sql = format!(
        "UNLOAD ({}) TO '{}' WITH (format = 'PARQUET', compression = 'SNAPPY')",
        sql, prefix_uri
    );

    let qid = client.start_query_execution(&unload_sql)?;
    let info = client.wait_for_query(&qid, cancel_flag, timeout_secs)?;

    let (bucket, keys) = client.list_s3_objects(&prefix_uri)?;
    let s3_bytes = Arc::new(AtomicUsize::new(0));
    let part_files = keys.len();

    if keys.is_empty() {
        // 0-row UNLOAD produces no files; probe schema via LIMIT 0
        let empty_sql = format!("SELECT * FROM ({}) AS _athena_rs_empty LIMIT 0", sql);
        let eqid = client.start_query_execution(&empty_sql)?;
        let _ = client.wait_for_query(&eqid, cancel_flag, timeout_secs)?;
        let (raw_cols, _, _) = client.get_query_results_page(&eqid, None, 1)?;
        let cols: Vec<ColumnMeta> = raw_cols.iter().map(ColumnMeta::from_athena).collect();
        let schema = odbc_columns_to_arrow_schema(&cols);
        return Ok(ArrowQueryResult {
            reader: Box::new(EmptyBatchReader { schema }),
            metrics: ArrowExecutionMetrics {
                mode: "parquet-unload",
                query_execution_id: info.query_execution_id,
                engine_ms: info.engine_execution_time_ms,
                data_scanned_bytes: info.data_scanned_bytes,
                s3_bytes_downloaded: s3_bytes,
                part_files: 0,
            },
        });
    }

    let reader = ParquetUnloadBatchReader::new(client, bucket, keys, s3_bytes.clone())?;
    Ok(ArrowQueryResult {
        reader: Box::new(reader),
        metrics: ArrowExecutionMetrics {
            mode: "parquet-unload",
            query_execution_id: info.query_execution_id,
            engine_ms: info.engine_execution_time_ms,
            data_scanned_bytes: info.data_scanned_bytes,
            s3_bytes_downloaded: s3_bytes,
            part_files,
        },
    })
}

fn execute_csv_or_api_to_arrow(
    client: Arc<AthenaClient>,
    sql: &str,
    cancel_flag: &Arc<AtomicBool>,
    timeout_secs: u64,
) -> Result<ArrowQueryResult, String> {
    let qid = client.start_query_execution(sql)?;
    let info = client.wait_for_query(&qid, cancel_flag, timeout_secs)?;
    let is_dml = info.statement_type.eq_ignore_ascii_case("DML");
    let s3_bytes = Arc::new(AtomicUsize::new(0));

    let csv_uri = info
        .output_location
        .as_deref()
        .filter(|u| u.ends_with(".csv"));

    if is_dml {
        if let Some(uri) = csv_uri {
            let (raw_cols, _, _) = client.get_query_results_page(&qid, None, 1)?;
            let cols: Vec<ColumnMeta> = raw_cols.iter().map(ColumnMeta::from_athena).collect();
            let schema = odbc_columns_to_arrow_schema(&cols);
            if let Ok(resp) = client.open_s3_csv_stream(uri) {
                let counting = CountingReader {
                    inner: resp,
                    counter: s3_bytes.clone(),
                };
                let mut csv = CsvRowReader::new(BufReader::with_capacity(64 * 1024, counting));
                let _header = csv.next_record()?;
                return Ok(ArrowQueryResult {
                    reader: Box::new(CsvToArrowReader {
                        schema,
                        cols,
                        source: RowStream::S3Csv(csv),
                        batch_size: 4096,
                    }),
                    metrics: ArrowExecutionMetrics {
                        mode: "s3-csv",
                        query_execution_id: info.query_execution_id,
                        engine_ms: info.engine_execution_time_ms,
                        data_scanned_bytes: info.data_scanned_bytes,
                        s3_bytes_downloaded: s3_bytes,
                        part_files: 1,
                    },
                });
            }
        }
    }

    let (raw_cols, mut rows, next_token) = client.get_query_results_page(&qid, None, 1000)?;
    let cols: Vec<ColumnMeta> = raw_cols.iter().map(ColumnMeta::from_athena).collect();
    let schema = odbc_columns_to_arrow_schema(&cols);
    if is_dml && !rows.is_empty() {
        rows.remove(0);
    }
    Ok(ArrowQueryResult {
        reader: Box::new(CsvToArrowReader {
            schema,
            cols,
            source: RowStream::AthenaApi {
                client,
                qid: info.query_execution_id.clone(),
                buffer: VecDeque::from(rows),
                next_token,
            },
            batch_size: 4096,
        }),
        metrics: ArrowExecutionMetrics {
            mode: "athena-api",
            query_execution_id: info.query_execution_id,
            engine_ms: info.engine_execution_time_ms,
            data_scanned_bytes: info.data_scanned_bytes,
            s3_bytes_downloaded: s3_bytes,
            part_files: 0,
        },
    })
}

// ============================================================================
// Parquet UNLOAD Multi-File Streaming Reader (with Auto S3 Cleanup on Drop)
// ============================================================================

pub struct ParquetUnloadBatchReader {
    client: Arc<AthenaClient>,
    bucket: String,
    all_keys: Vec<String>,
    remaining_keys: VecDeque<String>,
    schema: SchemaRef,
    current_reader: Option<ParquetRecordBatchReader>,
    s3_bytes: Arc<AtomicUsize>,
}

impl ParquetUnloadBatchReader {
    fn new(
        client: Arc<AthenaClient>,
        bucket: String,
        keys: Vec<String>,
        s3_bytes: Arc<AtomicUsize>,
    ) -> Result<Self, String> {
        let mut remaining = VecDeque::from(keys.clone());
        let first_key = remaining
            .pop_front()
            .ok_or_else(|| "No Parquet part files found".to_string())?;

        let raw = client.get_s3_object_bytes(&bucket, &first_key)?;
        s3_bytes.fetch_add(raw.len(), Ordering::Relaxed);
        let builder = ParquetRecordBatchReaderBuilder::try_new(raw)
            .map_err(|e| format!("Failed opening Parquet part {}: {}", first_key, e))?;
        let schema = builder.schema().clone();
        let reader = builder
            .with_batch_size(8192)
            .build()
            .map_err(|e| format!("Failed building Parquet reader: {}", e))?;

        Ok(Self {
            client,
            bucket,
            all_keys: keys,
            remaining_keys: remaining,
            schema,
            current_reader: Some(reader),
            s3_bytes,
        })
    }

    fn open_next_part(&mut self) -> Result<bool, ArrowError> {
        let Some(next_key) = self.remaining_keys.pop_front() else {
            self.current_reader = None;
            return Ok(false);
        };
        let raw = self
            .client
            .get_s3_object_bytes(&self.bucket, &next_key)
            .map_err(|e| ArrowError::ExternalError(e.into()))?;
        self.s3_bytes.fetch_add(raw.len(), Ordering::Relaxed);
        let builder = ParquetRecordBatchReaderBuilder::try_new(raw)
            .map_err(|e| ArrowError::ExternalError(Box::new(e)))?;
        let reader = builder
            .with_batch_size(8192)
            .build()
            .map_err(|e| ArrowError::ExternalError(Box::new(e)))?;
        self.current_reader = Some(reader);
        Ok(true)
    }
}

impl Drop for ParquetUnloadBatchReader {
    fn drop(&mut self) {
        // Best-effort cleanup of temporary UNLOAD part files in S3
        for key in &self.all_keys {
            let _ = self.client.delete_s3_object(&self.bucket, key);
        }
    }
}

impl Iterator for ParquetUnloadBatchReader {
    type Item = Result<RecordBatch, ArrowError>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(ref mut rdr) = self.current_reader {
                if let Some(batch) = rdr.next() {
                    return Some(batch);
                }
            }
            match self.open_next_part() {
                Ok(true) => continue,
                Ok(false) => return None,
                Err(e) => return Some(Err(e)),
            }
        }
    }
}

impl RecordBatchReader for ParquetUnloadBatchReader {
    fn schema(&self) -> SchemaRef {
        self.schema.clone()
    }
}

struct EmptyBatchReader {
    schema: SchemaRef,
}

impl Iterator for EmptyBatchReader {
    type Item = Result<RecordBatch, ArrowError>;
    fn next(&mut self) -> Option<Self::Item> {
        None
    }
}

impl RecordBatchReader for EmptyBatchReader {
    fn schema(&self) -> SchemaRef {
        self.schema.clone()
    }
}

// ============================================================================
// S3 CSV / GetQueryResults -> Typed Arrow RecordBatchReader
// ============================================================================

enum RowStream {
    S3Csv(CsvRowReader<BufReader<CountingReader<reqwest::blocking::Response>>>),
    AthenaApi {
        client: Arc<AthenaClient>,
        qid: String,
        buffer: VecDeque<Vec<Option<String>>>,
        next_token: Option<String>,
    },
}

impl RowStream {
    fn next_row(&mut self) -> Result<Option<Vec<Option<String>>>, String> {
        match self {
            RowStream::S3Csv(r) => r.next_record(),
            RowStream::AthenaApi {
                client,
                qid,
                buffer,
                next_token,
            } => {
                if buffer.is_empty() {
                    if let Some(tok) = next_token.take() {
                        let (_, page, new_tok) =
                            client.get_query_results_page(qid, Some(&tok), 1000)?;
                        buffer.extend(page);
                        *next_token = new_tok;
                    }
                }
                Ok(buffer.pop_front())
            }
        }
    }
}

struct CsvToArrowReader {
    schema: SchemaRef,
    cols: Vec<ColumnMeta>,
    source: RowStream,
    batch_size: usize,
}

impl Iterator for CsvToArrowReader {
    type Item = Result<RecordBatch, ArrowError>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut rows: Vec<Vec<Option<String>>> = Vec::with_capacity(self.batch_size);
        for _ in 0..self.batch_size {
            match self.source.next_row() {
                Ok(Some(r)) => rows.push(r),
                Ok(None) => break,
                Err(e) => return Some(Err(ArrowError::ExternalError(e.into()))),
            }
        }
        if rows.is_empty() {
            return None;
        }
        Some(build_batch_from_rows(&self.schema, &self.cols, &rows))
    }
}

impl RecordBatchReader for CsvToArrowReader {
    fn schema(&self) -> SchemaRef {
        self.schema.clone()
    }
}

pub fn odbc_columns_to_arrow_schema(cols: &[ColumnMeta]) -> SchemaRef {
    let fields: Vec<Field> = cols
        .iter()
        .map(|c| {
            let dt = match c.concise_type {
                SQL_BIGINT => DataType::Int64,
                SQL_INTEGER_TYPE => DataType::Int32,
                SQL_SMALLINT_TYPE => DataType::Int16,
                SQL_TINYINT => DataType::Int8,
                SQL_DOUBLE => DataType::Float64,
                SQL_REAL | SQL_FLOAT => DataType::Float32,
                SQL_BIT => DataType::Boolean,
                SQL_TYPE_DATE => DataType::Date32,
                SQL_TYPE_TIMESTAMP => DataType::Timestamp(TimeUnit::Microsecond, None),
                SQL_DECIMAL | SQL_NUMERIC => {
                    let p = (c.column_size as u8).clamp(1, 38);
                    let s = (c.decimal_digits as i8).clamp(0, p as i8);
                    DataType::Decimal128(p, s)
                }
                _ => DataType::Utf8,
            };
            Field::new(&c.label, dt, c.nullable != SQL_NO_NULLS)
        })
        .collect();
    Arc::new(Schema::new(fields))
}

fn build_batch_from_rows(
    schema: &SchemaRef,
    cols: &[ColumnMeta],
    rows: &[Vec<Option<String>>],
) -> Result<RecordBatch, ArrowError> {
    let n = rows.len();
    let mut arrays: Vec<ArrayRef> = Vec::with_capacity(cols.len());

    for (ci, field) in schema.fields().iter().enumerate() {
        let arr: ArrayRef = match field.data_type() {
            DataType::Int64 => {
                let mut b = Int64Builder::with_capacity(n);
                for r in rows {
                    match r.get(ci).and_then(|o| o.as_deref()) {
                        Some(s) => b.append_option(s.trim().parse::<i64>().ok()),
                        None => b.append_null(),
                    }
                }
                Arc::new(b.finish())
            }
            DataType::Int32 => {
                let mut b = Int32Builder::with_capacity(n);
                for r in rows {
                    match r.get(ci).and_then(|o| o.as_deref()) {
                        Some(s) => b.append_option(s.trim().parse::<i32>().ok()),
                        None => b.append_null(),
                    }
                }
                Arc::new(b.finish())
            }
            DataType::Int16 => {
                let mut b = Int16Builder::with_capacity(n);
                for r in rows {
                    match r.get(ci).and_then(|o| o.as_deref()) {
                        Some(s) => b.append_option(s.trim().parse::<i16>().ok()),
                        None => b.append_null(),
                    }
                }
                Arc::new(b.finish())
            }
            DataType::Int8 => {
                let mut b = Int8Builder::with_capacity(n);
                for r in rows {
                    match r.get(ci).and_then(|o| o.as_deref()) {
                        Some(s) => b.append_option(s.trim().parse::<i8>().ok()),
                        None => b.append_null(),
                    }
                }
                Arc::new(b.finish())
            }
            DataType::Float64 => {
                let mut b = Float64Builder::with_capacity(n);
                for r in rows {
                    match r.get(ci).and_then(|o| o.as_deref()) {
                        Some(s) => b.append_option(s.trim().parse::<f64>().ok()),
                        None => b.append_null(),
                    }
                }
                Arc::new(b.finish())
            }
            DataType::Float32 => {
                let mut b = Float32Builder::with_capacity(n);
                for r in rows {
                    match r.get(ci).and_then(|o| o.as_deref()) {
                        Some(s) => b.append_option(s.trim().parse::<f32>().ok()),
                        None => b.append_null(),
                    }
                }
                Arc::new(b.finish())
            }
            DataType::Boolean => {
                let mut b = BooleanBuilder::with_capacity(n);
                for r in rows {
                    match r.get(ci).and_then(|o| o.as_deref()) {
                        Some(s) => {
                            let v = matches!(
                                s.trim().to_ascii_lowercase().as_str(),
                                "true" | "t" | "1"
                            );
                            b.append_value(v);
                        }
                        None => b.append_null(),
                    }
                }
                Arc::new(b.finish())
            }
            DataType::Date32 => {
                let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap();
                let mut b = Date32Builder::with_capacity(n);
                for r in rows {
                    match r.get(ci).and_then(|o| o.as_deref()) {
                        Some(s) => {
                            let days = parse_sql_date(s).ok().and_then(|d| {
                                NaiveDate::from_ymd_opt(d.year as i32, d.month as u32, d.day as u32)
                                    .map(|nd| nd.signed_duration_since(epoch).num_days() as i32)
                            });
                            b.append_option(days);
                        }
                        None => b.append_null(),
                    }
                }
                Arc::new(b.finish())
            }
            DataType::Timestamp(TimeUnit::Microsecond, _) => {
                let mut b = TimestampMicrosecondBuilder::with_capacity(n);
                for r in rows {
                    match r.get(ci).and_then(|o| o.as_deref()) {
                        Some(s) => {
                            let micros = parse_sql_timestamp(s).ok().and_then(|ts| {
                                NaiveDate::from_ymd_opt(
                                    ts.year as i32,
                                    ts.month as u32,
                                    ts.day as u32,
                                )?
                                .and_hms_nano_opt(
                                    ts.hour as u32,
                                    ts.minute as u32,
                                    ts.second as u32,
                                    ts.fraction,
                                )
                                .map(|ndt| ndt.and_utc().timestamp_micros())
                            });
                            b.append_option(micros);
                        }
                        None => b.append_null(),
                    }
                }
                Arc::new(b.finish())
            }
            DataType::Decimal128(p, s) => {
                let mut b = Decimal128Builder::with_capacity(n)
                    .with_precision_and_scale(*p, *s)?;
                for r in rows {
                    match r.get(ci).and_then(|o| o.as_deref()) {
                        Some(raw) => b.append_option(parse_decimal_i128(raw, *s)),
                        None => b.append_null(),
                    }
                }
                Arc::new(b.finish())
            }
            _ => {
                let mut b = StringBuilder::with_capacity(n, n * 16);
                for r in rows {
                    match r.get(ci).and_then(|o| o.as_deref()) {
                        Some(s) => b.append_value(s),
                        None => b.append_null(),
                    }
                }
                Arc::new(b.finish())
            }
        };
        arrays.push(arr);
    }

    RecordBatch::try_new(schema.clone(), arrays)
}

fn parse_decimal_i128(raw: &str, scale: i8) -> Option<i128> {
    let mut s = raw.trim();
    let neg = if let Some(rest) = s.strip_prefix('-') {
        s = rest;
        true
    } else {
        if let Some(rest) = s.strip_prefix('+') {
            s = rest;
        }
        false
    };
    let (int_p, frac_p) = match s.find('.') {
        Some(dot) => (&s[..dot], &s[dot + 1..]),
        None => (s, ""),
    };
    let target_scale = scale.max(0) as usize;
    let mut digits = String::with_capacity(int_p.len() + target_scale);
    digits.push_str(int_p);
    let take_frac = frac_p.len().min(target_scale);
    digits.push_str(&frac_p[..take_frac]);
    for _ in take_frac..target_scale {
        digits.push('0');
    }
    let v = digits.parse::<i128>().ok()?;
    Some(if neg { -v } else { v })
}

// ============================================================================
// Bridge Arrow Schema & RecordBatches -> ODBC ColumnMeta & Rows
// ============================================================================

pub fn arrow_schema_to_odbc_columns(schema: &Schema) -> Vec<ColumnMeta> {
    schema
        .fields()
        .iter()
        .map(|f| {
            let (type_name, prec, scale) = match f.data_type() {
                DataType::Int64 | DataType::UInt64 => ("bigint", 19, 0),
                DataType::Int32 | DataType::UInt32 => ("integer", 10, 0),
                DataType::Int16 | DataType::UInt16 => ("smallint", 5, 0),
                DataType::Int8 | DataType::UInt8 => ("tinyint", 3, 0),
                DataType::Float64 => ("double", 15, 0),
                DataType::Float32 => ("real", 7, 0),
                DataType::Boolean => ("boolean", 1, 0),
                DataType::Date32 | DataType::Date64 => ("date", 10, 0),
                DataType::Timestamp(_, _) => ("timestamp", 29, 6),
                DataType::Decimal128(p, s) => ("decimal", *p as i32, *s as i32),
                DataType::Binary | DataType::LargeBinary | DataType::FixedSizeBinary(_) => {
                    ("varbinary", 65535, 0)
                }
                _ => ("varchar", 16384, 0),
            };
            let mut m = ColumnMeta::from_type_name(f.name(), type_name, prec, scale);
            m.nullable = if f.is_nullable() {
                SQL_NULLABLE
            } else {
                SQL_NO_NULLS
            };
            m
        })
        .collect()
}

/// Convert a single `RecordBatch` into string rows for ODBC compatibility.
pub fn batch_to_odbc_rows(batch: &RecordBatch) -> Result<Vec<Vec<Option<String>>>, String> {
    let opts = FormatOptions::default();
    let formatters: Vec<ArrayFormatter> = batch
        .columns()
        .iter()
        .map(|c| {
            ArrayFormatter::try_new(c.as_ref(), &opts)
                .map_err(|e| format!("Arrow format error: {}", e))
        })
        .collect::<Result<Vec<_>, _>>()?;

    let num_rows = batch.num_rows();
    let num_cols = batch.num_columns();
    let mut out = Vec::with_capacity(num_rows);
    for r in 0..num_rows {
        let mut row = Vec::with_capacity(num_cols);
        for c in 0..num_cols {
            if batch.column(c).is_null(r) {
                row.push(None);
            } else {
                row.push(Some(formatters[c].value(r).to_string()));
            }
        }
        out.push(row);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_unloadable_select() {
        assert!(is_unloadable_select("SELECT * FROM foo"));
        assert!(is_unloadable_select("  -- comment\nWITH cte AS (SELECT 1) SELECT * FROM cte"));
        assert!(!is_unloadable_select("SHOW TABLES IN db"));
        assert!(!is_unloadable_select("DESCRIBE foo"));
    }

    #[test]
    fn test_parse_decimal_i128() {
        assert_eq!(parse_decimal_i128("1234.56", 2), Some(123456));
        assert_eq!(parse_decimal_i128("-0.05", 2), Some(-5));
        assert_eq!(parse_decimal_i128("42", 2), Some(4200));
    }
}
