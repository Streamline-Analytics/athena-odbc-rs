# athena-odbc-rs

A native, pure-Rust **ODBC 3.8 Windows driver for Amazon Athena** compiled for **both `x64` (`x86_64-pc-windows-msvc`) and `ARM64` (`aarch64-pc-windows-msvc`)**.

## Why?

AWS/Simba does not ship a native Windows ARM64 Amazon Athena ODBC driver, and the official `2.x` x64 driver suffers from:
- **`System Error Code 193`** when loaded from native Windows 11 ARM64 apps (`powershell.exe`, `odbcad32.exe`, ARM64 Python, Excel ARM64)
- **S3 CSV parser bugs** (`"too many columns expected"`) on wide tables or quoted strings containing commas/newlines
- **AWS SDK v2 S3 CRC checksum errors** requiring undocumented environment-variable workarounds
- **Port 444 Arrow Flight firewall timeouts** and 50+ MB C++ runtime dependencies

`athena-odbc-rs` solves all of these with a **~2.3 MB single-file DLL** per architecture and zero third-party C/C++ runtime bloat.

## Features

- **Dual-arch native Windows builds:**
  - `athena_odbc_x64.dll` (`0x8664`) — for x64 apps including Power BI Desktop (`PBIDesktop.exe` / `Microsoft.Mashup.Container.NetFX45.exe` under x64 or Windows 11 ARM64 Prism emulation)
  - `athena_odbc_arm64.dll` (`0xAA64`) — for native Windows 11 ARM64 apps (`powershell.exe`, `pwsh`, `odbcad32.exe`, ARM64 Python, etc.)
- **Pure-Rust AWS SigV4 + Windows Schannel TLS (`native-tls`):** No OpenSSL or AWS C++ SDK dependencies.
- **Strict RFC-4180 streaming S3 CSV reader:** Streams row-by-row directly from S3 with 64 KB buffering, properly handling commas, escaped quotes (`""`), embedded newlines, UTF-8 BOM, and distinguishing SQL `NULL` (unquoted empty `,,`) from empty string `""` (quoted `,"",`).
- **Smart hybrid result fetching (`ResultFetcher=Auto | S3 | Api`):**
  - `Auto`: single-RTT `GetQueryResults` fast path for small queries (`<= 999` rows) and streaming S3 CSV for large result sets, with automatic fallback to `GetQueryResults` pagination if S3 access is unavailable.
  - `S3`: always streams DML `.csv` outputs from S3 (using `GetQueryResults(MaxResults=1)` for authoritative column metadata).
  - `Api`: paginates `GetQueryResults` exclusively.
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
> Windows 11 ARM64 shares a single 64-bit `HKLM\SOFTWARE\ODBC` registry hive between native ARM64 processes and emulated x64 processes. Registering both `Athena ODBC Rust (x64)` and `Athena ODBC Rust (ARM64)` lets x64 Power BI Desktop use an x64 DSN (`my-athena`) while native ARM64 PowerShell/tools use an ARM64 DSN (`my-athena-arm64`) side-by-side without `Error 193`.

### Test from PowerShell (ARM64 or x64)

```powershell
$conn = New-Object System.Data.Odbc.OdbcConnection("DSN=my-athena-arm64")
$conn.Open()
$cmd = $conn.CreateCommand()
$cmd.CommandText = "SELECT 42 AS answer, 'hello, ""world""' AS msg, CURRENT_DATE AS today"
$rdr = $cmd.ExecuteReader()
while ($rdr.Read()) {
    Write-Output "$($rdr.GetValue(0)) | $($rdr.GetValue(1)) | $($rdr.GetValue(2))"
}
$conn.Close()
```

### Use in Power BI Desktop (M / Power Query)

```powerquery
let
    Source = Odbc.Query("dsn=my-athena", "SELECT * FROM my_database.my_table")
in
    Source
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
| `ResultFetcher` | `Auto` | `Auto`, `S3`, or `Api` (`GetQueryResults`) |
| `QueryTimeout` | `300` | Query execution timeout in seconds |
| `RequestTimeout` | `300` | HTTP request timeout (seconds, or milliseconds if `> 3600`) |
| `VerifySSL` | `true` | TLS certificate verification (`false` / `0` to disable) |
| `LogLevel` / `LogPath` | `0` / `%TEMP%` | Set `LogLevel=2` to write ODBC trace logs to `<LogPath>\athena_odbc_rs.log` |

## Building from Source

### Cross-compiling from macOS or Linux (via `cargo-xwin`)

```bash
rustup target add x86_64-pc-windows-msvc aarch64-pc-windows-msvc
rustup component add llvm-tools
cargo install --locked cargo-xwin

cargo xwin build --release --lib --target x86_64-pc-windows-msvc
cargo xwin build --release --lib --target aarch64-pc-windows-msvc
```

### Native build on Windows (MSVC)

```powershell
rustup target add x86_64-pc-windows-msvc aarch64-pc-windows-msvc
cargo build --release --lib --target x86_64-pc-windows-msvc
cargo build --release --lib --target aarch64-pc-windows-msvc
```

## Uninstall

```powershell
.\uninstall.ps1 -RemoveDsns @("my-athena", "my-athena-arm64")
```

## License

MIT — see [LICENSE](LICENSE).
