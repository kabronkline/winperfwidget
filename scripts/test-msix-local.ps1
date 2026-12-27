<#
.SYNOPSIS
  LOCAL DEV SIDELOAD TESTING ONLY - NEVER upload a self-signed .msix to Microsoft Partner Center
  or distribute it to end users (other PCs will reject self-signed MSIX packages).
#>
[CmdletBinding()]
param()

$ErrorActionPreference = "Stop"

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$rootDir = Split-Path -Parent $scriptDir
$releaseDir = Join-Path $rootDir "release"
New-Item -ItemType Directory -Force -Path $releaseDir | Out-Null

$subject = "CN=WinPerfWidget Local Dev Test"
$cerPath = Join-Path $releaseDir "winperfwidget-dev-test.cer"

$cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
  Where-Object { $_.Subject -eq $subject -and $_.NotAfter -gt (Get-Date).AddDays(7) } |
  Sort-Object NotAfter -Descending |
  Select-Object -First 1

if (-not $cert) {
  Write-Host "Creating self-signed dev certificate ($subject) in Cert:\CurrentUser\My..."
  $cert = New-SelfSignedCertificate `
    -Type Custom `
    -Subject $subject `
    -KeyUsage DigitalSignature `
    -FriendlyName "WinPerfWidget Local Dev MSIX Test" `
    -CertStoreLocation "Cert:\CurrentUser\My" `
    -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")
}

Export-Certificate -Cert $cert -FilePath $cerPath -Force | Out-Null
Write-Host "Using dev cert Thumbprint=$($cert.Thumbprint) exported to $cerPath"

node (Join-Path $scriptDir "build-msix.mjs") "--publisher=$subject" --skip-upload-bundle
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$cargoToml = Get-Content (Join-Path $rootDir "Cargo.toml") -Raw
if ($cargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
  throw "Unable to parse version from Cargo.toml"
}
$version = ($Matches[1] -split '[-+]')[0]
$builtMsixPath = Join-Path $releaseDir "WinPerfWidget-$version-win-x64.msix"
$msixPath = Join-Path $releaseDir "WinPerfWidget-$version-win-x64-dev-selfsigned.msix"
if (-not (Test-Path $builtMsixPath)) {
  throw "Expected MSIX file not found: $builtMsixPath"
}
Move-Item -Path $builtMsixPath -Destination $msixPath -Force

$signtool = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
  Sort-Object FullName -Descending |
  Select-Object -First 1

if (-not $signtool) {
  throw "signtool.exe not found under C:\Program Files (x86)\Windows Kits\10\bin\*\x64\"
}

Write-Host "Signing local dev MSIX with $($signtool.FullName)..."
& $signtool.FullName sign /sha1 $cert.Thumbprint /fd SHA256 $msixPath
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host ""
Write-Host "=== LOCAL DEV SIDELOAD TEST READY (DO NOT UPLOAD THIS FILE TO PARTNER CENTER) ===" -ForegroundColor Yellow
Write-Host "1) Trust the dev cert once (run in an elevated Administrator PowerShell):"
Write-Host "   Import-Certificate -FilePath `"$cerPath`" -CertStoreLocation Cert:\LocalMachine\TrustedPeople"
Write-Host ""
Write-Host "2) Install & test:"
Write-Host "   Add-AppxPackage -ForceUpdateFromAnyVersion -Path `"$msixPath`""
Write-Host "   Start-Process `"winperfwidget://tab/sensors`""
Write-Host ""
Write-Host "3) Uninstall when done:"
Write-Host "   Get-AppxPackage *KabronKline.WinPerfWidget* | Remove-AppxPackage"
