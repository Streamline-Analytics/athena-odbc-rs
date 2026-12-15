#Requires -RunAsAdministrator
<#
.SYNOPSIS
    Installs the native dual-arch (x64 + ARM64) Rust Amazon Athena ODBC 3.8 driver on Windows.
.DESCRIPTION
    Copies athena_odbc_x64.dll and athena_odbc_arm64.dll into C:\Program Files\Athena ODBC Rust\,
    sets standard Program Files + ALL APPLICATION PACKAGES (MSIX/Power BI Desktop) ACLs,
    registers both architectures in HKLM\SOFTWARE\ODBC\ODBCINST.INI, and optionally creates System DSNs.
.EXAMPLE
    .\install.ps1
.EXAMPLE
    .\install.ps1 -DsnName "my-athena" -AwsProfile "analytics" -AwsRegion "ap-southeast-2" -Schema "silver" -Workgroup "primary" -S3OutputLocation "s3://my-bucket/athena-results/"
#>
param(
    [string]$SourceDir = $PSScriptRoot,
    [string]$InstallDir = "C:\Program Files\Athena ODBC Rust",
    [string]$DsnName = "",
    [string]$Arm64DsnName = "",
    [string]$AwsProfile = "default",
    [string]$AwsRegion = "us-east-1",
    [string]$Catalog = "AwsDataCatalog",
    [string]$Schema = "default",
    [string]$Workgroup = "primary",
    [string]$S3OutputLocation = "",
    [string]$ResultFetcher = "Auto",
    [int]$LogLevel = 0,
    [string]$LogPath = "C:\Temp"
)

$ErrorActionPreference = "Stop"

# Locate staged binaries (either in $SourceDir or ..\dist)
$binDir = $SourceDir
if (-not (Test-Path (Join-Path $binDir "athena_odbc_x64.dll")) -and -not (Test-Path (Join-Path $binDir "athena_odbc_arm64.dll"))) {
    $distCandidate = Join-Path (Split-Path $SourceDir -Parent) "dist"
    if (Test-Path $distCandidate) {
        $binDir = $distCandidate
    }
}

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

$files = @(
    "athena_odbc_x64.dll",
    "athena_odbc_arm64.dll"
)

foreach ($f in $files) {
    $src = Join-Path $binDir $f
    if (Test-Path $src) {
        Copy-Item -Force $src (Join-Path $InstallDir $f)
        Write-Host "Installed: $(Join-Path $InstallDir $f)"
    } else {
        Write-Warning "Not found (skipped): $src"
    }
}

# Reset NTFS ACLs to inherit standard Program Files permissions and grant ALL APPLICATION PACKAGES (RX)
# so MSIX-packaged apps like Microsoft Store Power BI Desktop can load the DLL cleanly.
& icacls.exe $InstallDir /reset /T /Q | Out-Null
& icacls.exe $InstallDir /grant "*S-1-15-2-1:(OI)(CI)(RX)" /Q | Out-Null

$x64Dll = Join-Path $InstallDir "athena_odbc_x64.dll"
$arm64Dll = Join-Path $InstallDir "athena_odbc_arm64.dll"

$x64DriverName = "Athena ODBC Rust (x64)"
$arm64DriverName = "Athena ODBC Rust (ARM64)"

function Register-OdbcDriver([string]$Name, [string]$DllPath) {
    if (-not (Test-Path $DllPath)) { return }
    $driversKey = "HKLM:\SOFTWARE\ODBC\ODBCINST.INI\ODBC Drivers"
    if (-not (Test-Path $driversKey)) { New-Item -Path $driversKey -Force | Out-Null }
    Set-ItemProperty -Path $driversKey -Name $Name -Value "Installed" -Type String

    $drvKey = "HKLM:\SOFTWARE\ODBC\ODBCINST.INI\$Name"
    New-Item -Path $drvKey -Force | Out-Null
    Set-ItemProperty -Path $drvKey -Name "Driver" -Value $DllPath -Type String
    Set-ItemProperty -Path $drvKey -Name "Setup" -Value $DllPath -Type String
    Set-ItemProperty -Path $drvKey -Name "DriverODBCVer" -Value "03.80" -Type String
    Set-ItemProperty -Path $drvKey -Name "APILevel" -Value "2" -Type String
    Set-ItemProperty -Path $drvKey -Name "ConnectFunctions" -Value "YYY" -Type String
    Set-ItemProperty -Path $drvKey -Name "SQLLevel" -Value "1" -Type String
    Set-ItemProperty -Path $drvKey -Name "UsageCount" -Value 1 -Type DWord
    Write-Host "Registered ODBC driver: $Name -> $DllPath"
}

function Set-AthenaDsn([string]$Name, [string]$DriverName, [string]$DllPath) {
    $dsKey = "HKLM:\SOFTWARE\ODBC\ODBC.INI\ODBC Data Sources"
    if (-not (Test-Path $dsKey)) { New-Item -Path $dsKey -Force | Out-Null }
    Set-ItemProperty -Path $dsKey -Name $Name -Value $DriverName -Type String

    $dsnKey = "HKLM:\SOFTWARE\ODBC\ODBC.INI\$Name"
    New-Item -Path $dsnKey -Force | Out-Null
    Set-ItemProperty -Path $dsnKey -Name "Driver" -Value $DllPath -Type String
    Set-ItemProperty -Path $dsnKey -Name "Description" -Value "Amazon Athena (Rust Native ODBC 3.8)" -Type String
    Set-ItemProperty -Path $dsnKey -Name "AWSProfile" -Value $AwsProfile -Type String
    Set-ItemProperty -Path $dsnKey -Name "AwsRegion" -Value $AwsRegion -Type String
    Set-ItemProperty -Path $dsnKey -Name "Catalog" -Value $Catalog -Type String
    Set-ItemProperty -Path $dsnKey -Name "Schema" -Value $Schema -Type String
    if ($Workgroup) {
        Set-ItemProperty -Path $dsnKey -Name "Workgroup" -Value $Workgroup -Type String
    }
    if ($S3OutputLocation) {
        Set-ItemProperty -Path $dsnKey -Name "S3OutputLocation" -Value $S3OutputLocation -Type String
    }
    Set-ItemProperty -Path $dsnKey -Name "ResultFetcher" -Value $ResultFetcher -Type String
    Set-ItemProperty -Path $dsnKey -Name "QueryTimeout" -Value "300" -Type String
    Set-ItemProperty -Path $dsnKey -Name "RequestTimeout" -Value "300000" -Type String
    if ($LogLevel -gt 0) {
        Set-ItemProperty -Path $dsnKey -Name "LogLevel" -Value "$LogLevel" -Type String
        Set-ItemProperty -Path $dsnKey -Name "LogPath" -Value $LogPath -Type String
    }
    Write-Host "Configured System DSN: $Name ($DriverName)"
}

Register-OdbcDriver $x64DriverName $x64Dll
Register-OdbcDriver $arm64DriverName $arm64Dll

if ($DsnName -and (Test-Path $x64Dll)) {
    Set-AthenaDsn $DsnName $x64DriverName $x64Dll
}
if ($Arm64DsnName -and (Test-Path $arm64Dll)) {
    Set-AthenaDsn $Arm64DsnName $arm64DriverName $arm64Dll
}

Write-Host "`nInstallation complete."
