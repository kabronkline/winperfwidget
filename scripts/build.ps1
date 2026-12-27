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

$cargoArgs = if ($Check) {
    "check"
} elseif ($Test) {
    "test"
} elseif ($Release) {
    "build --release"
} else {
    "build"
}

if (Test-Path $vcvars) {
    $cmdLine = "`"$vcvars`" >nul && cargo $cargoArgs"
    cmd.exe /c $cmdLine
} else {
    cmd.exe /c "cargo $cargoArgs"
}
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
