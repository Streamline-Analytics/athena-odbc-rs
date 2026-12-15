# athena-odbc-rs

A native, pure-Rust **ODBC 3.8 + Apache Arrow ADBC 1.1 driver for Amazon Athena** compiled for **Windows `x64` & `ARM64`**, **macOS Apple Silicon (`ARM64`)**, and **Linux (`x64`)**.

## Why?

AWS/Simba does not ship a native Windows ARM64 Amazon Athena ODBC driver, and the official `2.x` x64 driver suffers from:
- **`System Error Code 193`** when loaded from native Windows 11 ARM64 apps (`powershell.exe`, `odbcad32.exe`, ARM64 Python, Excel ARM64)
- **S3 CSV parser bugs** (`"too many columns expected"`) on wide tables or quoted strings containing commas/newlines
- **AWS SDK v2 S3 CRC checksum errors** requiring undocumented environment-variable workarounds
- **Port 444 Arrow Flight firewall timeouts** and 50+ MB C++ runtime dependencies

`athena-odbc-rs` ships a single self-contained pure-Rust binary per platform with **zero C/C++ runtime dependencies** — exposing both **ODBC 3.8** (for Power BI Desktop & Excel) and **Apache Arrow ADBC 1.1** (for Python, Polars, PyArrow, DuckDB, Rust, Go, and .NET).

## Features

- **Dual-arch native Windows builds (ODBC 3.8 + ADBC 1.1):**
  - `athena_odbc_x64.dll` (`0x8664`) — for x64 apps including Power BI Desktop & Excel (`x64` or Windows 11 ARM64 Prism emulation)
  - `athena_odbc_arm64.dll` (`0xAA64`) — for native Windows 11 ARM64 apps (`powershell.exe`, `pwsh`, `odbcad32.exe`, ARM64 Python, etc.)
- **Cross-platform Apache Arrow ADBC 1.1 (`AdbcDriverInit`):**
  - `libathena_odbc_macos_arm64.dylib` (macOS Apple Silicon) and `libathena_odbc_linux_x64.so` (Linux x64) alongside the Windows DLLs — streaming zero-copy `ArrowArrayStream` batches straight into `adbc-driver-manager` / PyArrow / Polars / DuckDB.
- **Pure-Rust AWS SigV4 + Native TLS (`native-tls` / Windows Schannel):** Zero OpenSSL or AWS C++ SDK dependencies.
- **Strict RFC-4180 streaming S3 CSV reader:** Streams row-by-row directly from S3 with 64 KB buffering, properly handling commas, escaped quotes (`""`), embedded newlines, UTF-8 BOM, and distinguishing SQL `NULL` (unquoted empty `,,`) from empty string `""` (quoted `,"",`).
- **Apache Arrow Parquet `UNLOAD` fast-path (`ResultFetcher=Parquet`):**
  - Wraps `SELECT` / `WITH` queries in `UNLOAD (...) WITH (format = 'PARQUET', compression = 'SNAPPY')`, streams compressed typed Parquet directly into native Arrow `RecordBatch`es (pure-Rust `parquet` + `snap`), and automatically cleans up temporary S3 part files on drop.
  - Default for ADBC; opt-in via `ResultFetcher=Parquet` for ODBC (ideal for large 500k–10M+ row fact tables).
- **Smart hybrid result fetching (`ResultFetcher=Auto | S3 | Parquet | Api`):**
  - `Auto` (ODBC default): single-RTT `GetQueryResults` fast path for small queries (`<= 999` rows) and streaming S3 CSV for larger result sets, with automatic fallback to `GetQueryResults` pagination if S3 access is unavailable.
- **Full ODBC 3.8 + Power BI Desktop compatibility:**
  - Unicode (`W`) and ANSI (`A`) entry points, AWS Glue Data Catalog discovery (`SQLTablesW`, `SQLColumnsW`), `SQLGetTypeInfoW`, `SQLGetInfoW`, `SQLGetFunctions`, chunked `SQLGetData` (`01004`), and `catch_unwind` FFI guards so a panic never crashes a host process.
- **Standard AWS credential resolution:**
  1. Explicit `UID` / `PWD` (+ optional `SessionToken`) in connection string
  2. Named profile (`AWSProfile=`) from `~/.aws/credentials` and `~/.aws/config` (including **AWS IAM Identity Center / SSO** cached tokens)
  3. Environment variables (`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`)

## Quick Install on Windows 11 (ARM64 or x64)

1. Download `athena_odbc_x64.dll`, `athena_odbc_arm64.dll`, `install.ps1`, and `uninstall.ps1` from [Releases](https://github.com/Streamline-Analytics/athena-odbc-rs/releases) into the same folder.
2. Run an **elevated PowerShell** prompt:

```powershell
# Register both x64 and ARM64 drivers and create System DSNs:
.\install.ps1 `
  -DsnName "my-athena" `
  -Arm64DsnName "my-athena-arm64" `
  -AwsProfile "default" `
  -AwsRegion "ap-southeast-2" `
  -Schema "my_database" `
  -Workgroup "primary" `
  -S3OutputLocation "s3://my-athena-results-bucket/athena-results/"
```

> **Note for Windows 11 ARM64 + Power BI Desktop:**
> Windows 11 ARM64 shares a single 64-bit `HKLM\SOFTWARE\ODBC` registry hive between native ARM64 processes and emulated x64 processes. Registering both `Athena ODBC Rust (x64)` and `Athena ODBC Rust (ARM64)` lets x64 Power BI Desktop / Excel use an x64 DSN (`my-athena`) while native ARM64 PowerShell/tools use an ARM64 DSN (`my-athena-arm64`) side-by-side without `Error 193`.

### Use in Power BI Desktop & Excel (ODBC 3.8)

```powerquery
let
    Source = Odbc.Query("dsn=my-athena", "SELECT * FROM my_database.my_table")
in
    Source
```

### Use in Python / Polars / PyArrow via ADBC 1.1 (Windows, macOS Apple Silicon, Linux)

```python
import adbc_driver_manager.dbapi as adbc

conn = adbc.connect(
    driver="/path/to/libathena_odbc_macos_arm64.dylib",  # or athena_odbc_arm64.dll / .so
    db_kwargs={
        "aws.profile": "default",
        "aws.region": "ap-southeast-2",
        "athena.schema": "my_database",
        "athena.workgroup": "primary",
        "athena.s3_output_location": "s3://my-athena-results-bucket/athena-results/",
        "athena.result_fetcher": "parquet",  # or "s3"
    },
)
with conn.cursor() as cur:
    cur.execute("SELECT * FROM my_database.my_table")
    table = cur.fetch_arrow_table()  # zero-copy PyArrow Table (or pl.from_arrow(table))
```

## Connection String / DSN Parameters

| Parameter | Default | Description |
|---|---|---|
| `DSN` | — | Windows System or User DSN name (`HKLM`/`HKCU\SOFTWARE\ODBC\ODBC.INI\<DSN>`) |
| `AwsRegion` / `Region` | `us-east-1` (or profile/env) | AWS region (e.g. `ap-southeast-2`, `us-east-1`) |
| `Catalog` | `AwsDataCatalog` | Athena data catalog |
| `Schema` / `Database` | `default` | Default Glue/Athena database |
| `Workgroup` | — | Athena workgroup name |
| `S3OutputLocation` | — | S3 query result output prefix (`s3://bucket/prefix/`) |
| `AWSProfile` / `Profile` | `default` | AWS CLI profile name in `~/.aws/credentials` & `~/.aws/config` |
| `UID` / `PWD` / `SessionToken` | — | Optional explicit AWS access key / secret / session token |
| `ResultFetcher` | `Auto` (ODBC) / `Parquet` (ADBC) | `Auto`, `S3`, `Parquet` (`UNLOAD`), or `Api` (`GetQueryResults`) |
| `QueryTimeout` | `300` | Query execution timeout in seconds |
| `RequestTimeout` | `300` | HTTP request timeout (seconds, or milliseconds if `> 3600`) |
| `VerifySSL` | `true` | TLS certificate verification (`false` / `0` to disable) |
| `LogLevel` / `LogPath` | `0` / `%TEMP%` | Set `LogLevel=2` to write ODBC trace logs to `<LogPath>\athena_odbc_rs.log` |

## Building from Source

### Full build (ODBC 3.8 + Arrow ADBC 1.1 + Parquet `UNLOAD`, ~8.6–10 MB)

```bash
# Cross-compile from macOS or Linux via cargo-xwin:
cargo xwin build --release --lib --target x86_64-pc-windows-msvc
cargo xwin build --release --lib --target aarch64-pc-windows-msvc

# Native build on macOS / Linux (for ADBC):
cargo build --release --lib
```

### Lite ODBC-only build (`--no-default-features`, ~2.3 MB)

```bash
cargo xwin build --release --lib --no-default-features --target x86_64-pc-windows-msvc
cargo xwin build --release --lib --no-default-features --target aarch64-pc-windows-msvc
```

## Uninstall (Windows)

```powershell
.\uninstall.ps1 -RemoveDsns @("my-athena", "my-athena-arm64")
```

## License

MIT — see [LICENSE](LICENSE).
