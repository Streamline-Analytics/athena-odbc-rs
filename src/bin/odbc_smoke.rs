//! Standalone ODBC 3.8 smoke-test harness that links directly against Windows `odbc32.dll`.
//! Built for both `x86_64-pc-windows-msvc` (`odbc-smoke-x64.exe`) and `aarch64-pc-windows-msvc` (`odbc-smoke-arm64.exe`)
//! so we can verify both architectures through the real Windows ODBC Driver Manager on Windows 11 ARM64.

#[cfg(not(windows))]
fn main() {
    eprintln!("odbc-smoke is a Windows executable (links odbc32.dll). Cross-compile with cargo-xwin.");
}

#[cfg(windows)]
fn main() {
    windows_main::run();
}

#[cfg(windows)]
mod windows_main {
    use std::ffi::c_void;
    use std::time::Instant;

    type SQLRETURN = i16;
    type SQLSMALLINT = i16;
    type SQLUSMALLINT = u16;
    type SQLINTEGER = i32;
    type SQLLEN = isize;
    type SQLULEN = usize;
    type SQLPOINTER = *mut c_void;
    type SQLHANDLE = *mut c_void;
    type SQLHENV = SQLHANDLE;
    type SQLHDBC = SQLHANDLE;
    type SQLHSTMT = SQLHANDLE;
    type SQLHWND = *mut c_void;
    type SQLWCHAR = u16;

    const SQL_SUCCESS: SQLRETURN = 0;
    const SQL_SUCCESS_WITH_INFO: SQLRETURN = 1;
    const SQL_NO_DATA: SQLRETURN = 100;
    const SQL_NTS: SQLSMALLINT = -3;
    const SQL_NTSL: SQLINTEGER = -3;
    const SQL_NULL_DATA: SQLLEN = -1;
    const SQL_HANDLE_ENV: SQLSMALLINT = 1;
    const SQL_HANDLE_DBC: SQLSMALLINT = 2;
    const SQL_HANDLE_STMT: SQLSMALLINT = 3;
    const SQL_ATTR_ODBC_VERSION: SQLINTEGER = 200;
    const SQL_OV_ODBC3: usize = 3;
    const SQL_DRIVER_NOPROMPT: SQLUSMALLINT = 0;
    const SQL_C_WCHAR: SQLSMALLINT = -8;

    #[link(name = "odbc32")]
    extern "system" {
        fn SQLAllocHandle(
            HandleType: SQLSMALLINT,
            InputHandle: SQLHANDLE,
            OutputHandlePtr: *mut SQLHANDLE,
        ) -> SQLRETURN;
        fn SQLFreeHandle(HandleType: SQLSMALLINT, Handle: SQLHANDLE) -> SQLRETURN;
        fn SQLSetEnvAttr(
            EnvironmentHandle: SQLHENV,
            Attribute: SQLINTEGER,
            ValuePtr: SQLPOINTER,
            StringLength: SQLINTEGER,
        ) -> SQLRETURN;
        fn SQLDriverConnectW(
            ConnectionHandle: SQLHDBC,
            WindowHandle: SQLHWND,
            InConnectionString: *const SQLWCHAR,
            StringLength1: SQLSMALLINT,
            OutConnectionString: *mut SQLWCHAR,
            BufferLength: SQLSMALLINT,
            StringLength2Ptr: *mut SQLSMALLINT,
            DriverCompletion: SQLUSMALLINT,
        ) -> SQLRETURN;
        fn SQLDisconnect(ConnectionHandle: SQLHDBC) -> SQLRETURN;
        fn SQLExecDirectW(
            StatementHandle: SQLHSTMT,
            StatementText: *const SQLWCHAR,
            TextLength: SQLINTEGER,
        ) -> SQLRETURN;
        fn SQLNumResultCols(
            StatementHandle: SQLHSTMT,
            ColumnCountPtr: *mut SQLSMALLINT,
        ) -> SQLRETURN;
        fn SQLDescribeColW(
            StatementHandle: SQLHSTMT,
            ColumnNumber: SQLUSMALLINT,
            ColumnName: *mut SQLWCHAR,
            BufferLength: SQLSMALLINT,
            NameLengthPtr: *mut SQLSMALLINT,
            DataTypePtr: *mut SQLSMALLINT,
            ColumnSizePtr: *mut SQLULEN,
            DecimalDigitsPtr: *mut SQLSMALLINT,
            NullablePtr: *mut SQLSMALLINT,
        ) -> SQLRETURN;
        fn SQLFetch(StatementHandle: SQLHSTMT) -> SQLRETURN;
        fn SQLGetData(
            StatementHandle: SQLHSTMT,
            ColumnNumber: SQLUSMALLINT,
            TargetType: SQLSMALLINT,
            TargetValuePtr: SQLPOINTER,
            BufferLength: SQLLEN,
            StrLen_or_IndPtr: *mut SQLLEN,
        ) -> SQLRETURN;
        fn SQLTablesW(
            StatementHandle: SQLHSTMT,
            CatalogName: *const SQLWCHAR,
            NameLength1: SQLSMALLINT,
            SchemaName: *const SQLWCHAR,
            NameLength2: SQLSMALLINT,
            TableName: *const SQLWCHAR,
            NameLength3: SQLSMALLINT,
            TableType: *const SQLWCHAR,
            NameLength4: SQLSMALLINT,
        ) -> SQLRETURN;
        fn SQLGetDiagRecW(
            HandleType: SQLSMALLINT,
            Handle: SQLHANDLE,
            RecNumber: SQLSMALLINT,
            Sqlstate: *mut SQLWCHAR,
            NativeErrorPtr: *mut SQLINTEGER,
            MessageText: *mut SQLWCHAR,
            BufferLength: SQLSMALLINT,
            TextLengthPtr: *mut SQLSMALLINT,
        ) -> SQLRETURN;
    }

    fn to_wstr(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn print_diag(handle_type: SQLSMALLINT, handle: SQLHANDLE) {
        let mut rec = 1;
        loop {
            let mut state = [0u16; 6];
            let mut native: SQLINTEGER = 0;
            let mut msg = [0u16; 1024];
            let mut msg_len: SQLSMALLINT = 0;
            let rc = SQLGetDiagRecW(
                handle_type,
                handle,
                rec,
                state.as_mut_ptr(),
                &mut native,
                msg.as_mut_ptr(),
                msg.len() as SQLSMALLINT,
                &mut msg_len,
            );
            if rc != SQL_SUCCESS && rc != SQL_SUCCESS_WITH_INFO {
                break;
            }
            let st = String::from_utf16_lossy(&state[..5]);
            let m = String::from_utf16_lossy(&msg[..(msg_len.max(0) as usize).min(msg.len())]);
            eprintln!("  ODBC DIAG [{}] (native={}): {}", st, native, m);
            rec += 1;
        }
    }

    unsafe fn read_cell_wstr(stmt: SQLHSTMT, col: SQLUSMALLINT) -> Result<Option<String>, ()> {
        let mut full = Vec::<u16>::new();
        let mut buf = [0u16; 512];
        loop {
            let mut ind: SQLLEN = 0;
            let rc = SQLGetData(
                stmt,
                col,
                SQL_C_WCHAR,
                buf.as_mut_ptr() as SQLPOINTER,
                (buf.len() * 2) as SQLLEN,
                &mut ind,
            );
            if rc == SQL_NO_DATA {
                break;
            }
            if rc != SQL_SUCCESS && rc != SQL_SUCCESS_WITH_INFO {
                print_diag(SQL_HANDLE_STMT, stmt);
                return Err(());
            }
            if ind == SQL_NULL_DATA {
                return Ok(None);
            }
            let nul_pos = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            full.extend_from_slice(&buf[..nul_pos]);
            if rc == SQL_SUCCESS {
                break;
            }
        }
        Ok(Some(String::from_utf16_lossy(&full)))
    }

    pub fn run() {
        let args: Vec<String> = std::env::args().collect();
        if args.len() < 2 {
            eprintln!("Usage: odbc-smoke <CONN_STR> [SQL | --tables <schema> | --sql-file <path>]");
            std::process::exit(2);
        }

        let conn_str = &args[1];
        let arch = std::env::consts::ARCH;
        println!("[odbc-smoke arch={}] Connecting: {}", arch, conn_str);

        unsafe {
            let mut env: SQLHENV = std::ptr::null_mut();
            assert_eq!(
                SQLAllocHandle(SQL_HANDLE_ENV, std::ptr::null_mut(), &mut env),
                SQL_SUCCESS
            );
            assert_eq!(
                SQLSetEnvAttr(env, SQL_ATTR_ODBC_VERSION, SQL_OV_ODBC3 as SQLPOINTER, 0),
                SQL_SUCCESS
            );

            let mut dbc: SQLHDBC = std::ptr::null_mut();
            assert_eq!(SQLAllocHandle(SQL_HANDLE_DBC, env, &mut dbc), SQL_SUCCESS);

            let t0 = Instant::now();
            let in_w = to_wstr(conn_str);
            let mut out_w = [0u16; 1024];
            let mut out_len: SQLSMALLINT = 0;
            let rc = SQLDriverConnectW(
                dbc,
                std::ptr::null_mut(),
                in_w.as_ptr(),
                SQL_NTS,
                out_w.as_mut_ptr(),
                out_w.len() as SQLSMALLINT,
                &mut out_len,
                SQL_DRIVER_NOPROMPT,
            );
            if rc != SQL_SUCCESS && rc != SQL_SUCCESS_WITH_INFO {
                eprintln!("CONNECT FAILED rc={}", rc);
                print_diag(SQL_HANDLE_DBC, dbc);
                std::process::exit(1);
            }
            let out_s = String::from_utf16_lossy(&out_w[..(out_len.max(0) as usize).min(out_w.len())]);
            println!("CONNECTED in {:?} -> {}", t0.elapsed(), out_s);

            let mut stmt: SQLHSTMT = std::ptr::null_mut();
            assert_eq!(SQLAllocHandle(SQL_HANDLE_STMT, dbc, &mut stmt), SQL_SUCCESS);

            let tq = Instant::now();
            let exec_rc = if args.get(2).map(String::as_str) == Some("--tables") {
                let sch = to_wstr(args.get(3).map(String::as_str).unwrap_or("default"));
                let pct = to_wstr("%");
                SQLTablesW(
                    stmt,
                    std::ptr::null(),
                    0,
                    sch.as_ptr(),
                    SQL_NTS,
                    pct.as_ptr(),
                    SQL_NTS,
                    std::ptr::null(),
                    0,
                )
            } else {
                let sql = if args.get(2).map(String::as_str) == Some("--sql-file") {
                    let path = args.get(3).expect("missing file path after --sql-file");
                    std::fs::read_to_string(path).expect("failed reading sql file")
                } else {
                    args.get(2)
                        .cloned()
                        .unwrap_or_else(|| "SELECT 1 AS ok, 'hello, world' AS msg".to_string())
                };
                let sql_w = to_wstr(&sql);
                SQLExecDirectW(stmt, sql_w.as_ptr(), SQL_NTSL)
            };

            if exec_rc != SQL_SUCCESS && exec_rc != SQL_SUCCESS_WITH_INFO {
                eprintln!("EXEC FAILED rc={}", exec_rc);
                print_diag(SQL_HANDLE_STMT, stmt);
                std::process::exit(1);
            }

            let mut ncols: SQLSMALLINT = 0;
            assert_eq!(SQLNumResultCols(stmt, &mut ncols), SQL_SUCCESS);
            println!("Columns ({}):", ncols);
            let mut col_names = Vec::new();
            for c in 1..=ncols {
                let mut name = [0u16; 256];
                let mut name_len: SQLSMALLINT = 0;
                let mut dtype: SQLSMALLINT = 0;
                let mut csize: SQLULEN = 0;
                let mut ddigits: SQLSMALLINT = 0;
                let mut nullable: SQLSMALLINT = 0;
                SQLDescribeColW(
                    stmt,
                    c as SQLUSMALLINT,
                    name.as_mut_ptr(),
                    name.len() as SQLSMALLINT,
                    &mut name_len,
                    &mut dtype,
                    &mut csize,
                    &mut ddigits,
                    &mut nullable,
                );
                let cname = String::from_utf16_lossy(&name[..(name_len.max(0) as usize).min(name.len())]);
                if c <= 10 || c == ncols {
                    println!("  [{:>2}] {} (sql_type={}, size={}, scale={})", c, cname, dtype, csize, ddigits);
                } else if c == 11 {
                    println!("  ... ({} more columns) ...", ncols - 11);
                }
                col_names.push(cname);
            }

            let mut total_rows: usize = 0;
            let mut sample_rows: Vec<Vec<String>> = Vec::new();
            loop {
                let frc = SQLFetch(stmt);
                if frc == SQL_NO_DATA {
                    break;
                }
                if frc != SQL_SUCCESS && frc != SQL_SUCCESS_WITH_INFO {
                    eprintln!("FETCH FAILED at row {} rc={}", total_rows + 1, frc);
                    print_diag(SQL_HANDLE_STMT, stmt);
                    std::process::exit(1);
                }
                let mut row_vals = Vec::with_capacity(ncols as usize);
                for c in 1..=ncols {
                    match read_cell_wstr(stmt, c as SQLUSMALLINT) {
                        Ok(Some(v)) => row_vals.push(v),
                        Ok(None) => row_vals.push("<NULL>".to_string()),
                        Err(()) => std::process::exit(1),
                    }
                }
                if sample_rows.len() < 3 {
                    sample_rows.push(row_vals);
                }
                total_rows += 1;
            }

            println!("OK: fetched {} rows x {} cols in {:?}", total_rows, ncols, tq.elapsed());
            for (i, r) in sample_rows.iter().enumerate() {
                let preview: Vec<String> = r
                    .iter()
                    .take(8)
                    .map(|v| {
                        if v.len() > 40 {
                            format!("{}...", &v[..40])
                        } else {
                            v.clone()
                        }
                    })
                    .collect();
                println!("  row[{}]: {:?}", i, preview);
            }

            SQLFreeHandle(SQL_HANDLE_STMT, stmt);
            SQLDisconnect(dbc);
            SQLFreeHandle(SQL_HANDLE_DBC, dbc);
            SQLFreeHandle(SQL_HANDLE_ENV, env);
        }
    }
}
