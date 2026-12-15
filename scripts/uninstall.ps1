#Requires -RunAsAdministrator
<#
.SYNOPSIS
    Uninstalls the Rust Amazon Athena ODBC 3.8 driver (x64 & ARM64) from Windows.
.EXAMPLE
    .\uninstall.ps1
.EXAMPLE
    .\uninstall.ps1 -RemoveDsns @("my-athena", "my-athena-arm64")
#>
param(
    [string]$InstallDir = "C:\Program Files\Athena ODBC Rust",
    [string[]]$RemoveDsns = @()
)

$ErrorActionPreference = "Stop"

foreach ($dsn in $RemoveDsns) {
    $dsnKey = "HKLM:\SOFTWARE\ODBC\ODBC.INI\$dsn"
    if (Test-Path $dsnKey) { Remove-Item -Recurse -Force $dsnKey }
    Remove-ItemProperty -Path "HKLM:\SOFTWARE\ODBC\ODBC.INI\ODBC Data Sources" -Name $dsn -ErrorAction SilentlyContinue
    Write-Host "Removed System DSN: $dsn"
}

foreach ($drv in @("Athena ODBC Rust (x64)", "Athena ODBC Rust (ARM64)")) {
    $drvKey = "HKLM:\SOFTWARE\ODBC\ODBCINST.INI\$drv"
    if (Test-Path $drvKey) { Remove-Item -Recurse -Force $drvKey }
    Remove-ItemProperty -Path "HKLM:\SOFTWARE\ODBC\ODBCINST.INI\ODBC Drivers" -Name $drv -ErrorAction SilentlyContinue
    Write-Host "Unregistered ODBC driver: $drv"
}

if (Test-Path $InstallDir) {
    Remove-Item -Recurse -Force $InstallDir
    Write-Host "Removed directory: $InstallDir"
}

Write-Host "Uninstalled Athena ODBC Rust cleanly."
