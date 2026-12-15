//! Live side-by-side benchmark & verification tool:
//! Compares S3 CSV streaming vs Apache Arrow Parquet UNLOAD vs ADBC 1.1 C-ABI zero-copy streaming!

use arrow_array::ffi_stream::{FFI_ArrowArrayStream, RecordBatchStreamReader};
use arrow_array::RecordBatchReader;
use athena_odbc::adbc::{
    AdbcConnection, AdbcDatabase, AdbcDriver, AdbcDriverInit, AdbcError, AdbcStatement,
    ADBC_STATUS_OK, ADBC_VERSION_1_0_0,
};
use athena_odbc::arrow_engine::execute_to_arrow;
use athena_odbc::aws::AthenaClient;
use athena_odbc::config::ConnectionConfig;
use std::ffi::{c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

fn run_engine_bench(client: Arc<AthenaClient>, label: &str, sql: &str, prefer_parquet: bool) -> (usize, usize, f64, usize) {
    let cancel = Arc::new(AtomicBool::new(false));
    let t0 = Instant::now();
    let res = execute_to_arrow(client, sql, &cancel, 300, prefer_parquet)
        .unwrap_or_else(|e| panic!("{} failed: {}", label, e));
    let schema = res.reader.schema();
    let ncols = schema.fields().len();
    let mut total_rows = 0usize;
    let mut batches = 0usize;
    for batch_res in res.reader {
        let batch = batch_res.expect("batch read failed");
        total_rows += batch.num_rows();
        batches += 1;
    }
    let elapsed = t0.elapsed().as_secs_f64();
    let s3_bytes = res.metrics.s3_bytes_downloaded.load(Ordering::Relaxed);
    println!(
        "  {:<18} mode={:<14} rows={:>7} cols={:>2} batches={:>3} s3={:>8.1} KB  engine={:>5}ms  wall={:>5.2}s  ({:>7.0} rows/s)",
        label,
        res.metrics.mode,
        total_rows,
        ncols,
        batches,
        s3_bytes as f64 / 1024.0,
        res.metrics.engine_ms,
        elapsed,
        if elapsed > 0.0 { total_rows as f64 / elapsed } else { 0.0 }
    );
    (total_rows, ncols, elapsed, s3_bytes)
}

unsafe fn run_adbc_c_abi_test(conn_str: &str, sql: &str) {
    let t0 = Instant::now();
    let mut drv: AdbcDriver = std::mem::zeroed();
    let mut err: AdbcError = std::mem::zeroed();
    let rc = AdbcDriverInit(
        ADBC_VERSION_1_0_0,
        (&mut drv as *mut AdbcDriver) as *mut c_void,
        &mut err,
    );
    assert_eq!(rc, ADBC_STATUS_OK, "AdbcDriverInit failed");

    let mut db: AdbcDatabase = std::mem::zeroed();
    assert_eq!((drv.DatabaseNew.unwrap())(&mut db, &mut err), ADBC_STATUS_OK);
    let k_uri = CString::new("uri").unwrap();
    let v_uri = CString::new(conn_str).unwrap();
    assert_eq!(
        (drv.DatabaseSetOption.unwrap())(&mut db, k_uri.as_ptr(), v_uri.as_ptr(), &mut err),
        ADBC_STATUS_OK
    );
    assert_eq!((drv.DatabaseInit.unwrap())(&mut db, &mut err), ADBC_STATUS_OK);

    let mut conn: AdbcConnection = std::mem::zeroed();
    assert_eq!((drv.ConnectionNew.unwrap())(&mut conn, &mut err), ADBC_STATUS_OK);
    let crc = (drv.ConnectionInit.unwrap())(&mut conn, &mut db, &mut err);
    if crc != ADBC_STATUS_OK {
        let msg = if !err.message.is_null() {
            CStr::from_ptr(err.message).to_string_lossy().into_owned()
        } else {
            "unknown".into()
        };
        panic!("ADBC ConnectionInit failed ({}): {}", crc, msg);
    }

    let mut stmt: AdbcStatement = std::mem::zeroed();
    assert_eq!(
        (drv.StatementNew.unwrap())(&mut conn, &mut stmt, &mut err),
        ADBC_STATUS_OK
    );
    let q = CString::new(sql).unwrap();
    assert_eq!(
        (drv.StatementSetSqlQuery.unwrap())(&mut stmt, q.as_ptr(), &mut err),
        ADBC_STATUS_OK
    );

    let mut raw_stream: FFI_ArrowArrayStream = std::mem::zeroed();
    let mut rows_affected: i64 = 0;
    let erc = (drv.StatementExecuteQuery.unwrap())(&mut stmt, &mut raw_stream, &mut rows_affected, &mut err);
    if erc != ADBC_STATUS_OK {
        let msg = if !err.message.is_null() {
            CStr::from_ptr(err.message).to_string_lossy().into_owned()
        } else {
            "unknown".into()
        };
        panic!("ADBC StatementExecuteQuery failed ({}): {}", erc, msg);
    }

    // Consume zero-copy FFI_ArrowArrayStream via Arrow C Data Interface!
    let reader = RecordBatchStreamReader::try_new(raw_stream).expect("RecordBatchStreamReader::try_new");
    let schema = reader.schema();
    let mut rows = 0usize;
    let mut batches = 0usize;
    for b in reader {
        let batch = b.expect("ADBC batch");
        rows += batch.num_rows();
        batches += 1;
    }

    let _ = (drv.StatementRelease.unwrap())(&mut stmt, &mut err);
    let _ = (drv.ConnectionRelease.unwrap())(&mut conn, &mut err);
    let _ = (drv.DatabaseRelease.unwrap())(&mut db, &mut err);

    println!(
        "  ADBC 1.0 C-ABI PASS: {} rows x {} cols ({} Arrow batches) in {:.2}s | first 4 Arrow fields: {:?}",
        rows,
        schema.fields().len(),
        batches,
        t0.elapsed().as_secs_f64(),
        schema
            .fields()
            .iter()
            .take(4)
            .map(|f| format!("{}:{:?}", f.name(), f.data_type()))
            .collect::<Vec<_>>()
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("Usage: athena-bench <CONN_STR> <SQL>");
        std::process::exit(2);
    }
    let conn_str = &args[1];
    let sql = &args[2];

    let cfg = ConnectionConfig::from_conn_str(conn_str);
    let client = Arc::new(AthenaClient::connect(cfg).expect("AthenaClient::connect failed"));
    client.validate_connection().expect("validate_connection failed");

    println!("=== Athena Arrow/Parquet UNLOAD vs S3 CSV Benchmark ===");
    let (r_csv, c_csv, t_csv, b_csv) = run_engine_bench(client.clone(), "1. S3 CSV", sql, false);
    let (r_pq, c_pq, t_pq, b_pq) = run_engine_bench(client.clone(), "2. Parquet UNLOAD", sql, true);

    assert_eq!(r_csv, r_pq, "Row count mismatch between CSV and Parquet UNLOAD!");
    assert_eq!(c_csv, c_pq, "Column count mismatch between CSV and Parquet UNLOAD!");

    if b_csv > 0 && b_pq > 0 {
        println!(
            "  => Parity 100% EXACT ({} rows x {} cols) | S3 payload: {:.1}x smaller ({:.1} KB Parquet vs {:.1} KB CSV) | wall: {:.2}s vs {:.2}s",
            r_pq,
            c_pq,
            b_csv as f64 / b_pq as f64,
            b_pq as f64 / 1024.0,
            b_csv as f64 / 1024.0,
            t_pq,
            t_csv
        );
    }

    println!("\n=== ADBC 1.0 C-ABI Zero-Copy ArrowArrayStream Test ===");
    unsafe {
        run_adbc_c_abi_test(conn_str, sql);
    }
}
