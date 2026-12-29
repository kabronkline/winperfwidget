param(
    [switch]$Release,
    [switch]$Test,
    [switch]$Check
)

$ErrorActionPreference = "Stop"
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"

$vcvars = "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat"
if (-not (Test-Path $vcvars)) {
    $vswhere = "C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe"
    if (Test-Path $vswhere) {
        $vsPath = & $vswhere -latest -products * -property installationPath
        if ($vsPath) {
            $candidate = Join-Path $vsPath "VC\Auxiliary\Build\vcvars64.bat"
            if (Test-Path $candidate) { $vcvars = $candidate }
        }
    }
}

$cmd = if ($Check) {
    "cargo check --no-default-features --bin winperfwidget --bin winperfwidget-widget && cargo check --features ui --bin winperfwidget-ui"
} elseif ($Test) {
    "cargo test"
} elseif ($Release) {
    "cargo build --release --target x86_64-pc-windows-msvc --no-default-features --bin winperfwidget --bin winperfwidget-widget && cargo build --release --target x86_64-pc-windows-msvc --features ui --bin winperfwidget-ui"
} else {
    "cargo build --no-default-features --bin winperfwidget --bin winperfwidget-widget && cargo build --features ui --bin winperfwidget-ui"
}

if (Test-Path $vcvars) {
    cmd.exe /c "`"$vcvars`" >nul && $cmd"
} else {
    cmd.exe /c $cmd
}
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
