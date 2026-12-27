<#
.SYNOPSIS
Verifies that a Windows PE binary does not dynamically import MSVC runtime DLLs
(such as VCRUNTIME140.dll or MSVCP140.dll) that are missing on clean Windows 10/11
systems and Windows Sandbox.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Path
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$resolvedPath = (Resolve-Path -LiteralPath $Path).Path
$bytes = [System.IO.File]::ReadAllBytes($resolvedPath)

if ($bytes.Length -lt 0x40 -or [BitConverter]::ToUInt16($bytes, 0) -ne 0x5A4D) {
    Write-Error "Invalid MZ header in '$resolvedPath'."
    exit 1
}

$peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
if ($peOffset -lt 0 -or ($peOffset + 24) -gt $bytes.Length) {
    Write-Error "Invalid PE offset in '$resolvedPath'."
    exit 1
}

if ([BitConverter]::ToUInt32($bytes, $peOffset) -ne 0x00004550) {
    Write-Error "Invalid PE signature in '$resolvedPath'."
    exit 1
}

$numSections = [BitConverter]::ToUInt16($bytes, $peOffset + 6)
$optSize = [BitConverter]::ToUInt16($bytes, $peOffset + 20)
$optOffset = $peOffset + 24

if (($optOffset + $optSize) -gt $bytes.Length -or $optSize -lt 96) {
    Write-Error "Invalid Optional Header size in '$resolvedPath'."
    exit 1
}

$magic = [BitConverter]::ToUInt16($bytes, $optOffset)
if ($magic -eq 0x020B) {
    if ($optSize -lt 112) { Write-Error "Truncated PE32+ Optional Header."; exit 1 }
    $numRvaAndSizes = [BitConverter]::ToUInt32($bytes, $optOffset + 108)
    $dataDirBase = $optOffset + 112
    $imageBase32 = 0
} elseif ($magic -eq 0x010B) {
    if ($optSize -lt 96) { Write-Error "Truncated PE32 Optional Header."; exit 1 }
    $numRvaAndSizes = [BitConverter]::ToUInt32($bytes, $optOffset + 92)
    $dataDirBase = $optOffset + 96
    $imageBase32 = [BitConverter]::ToUInt32($bytes, $optOffset + 28)
} else {
    Write-Error ("Unsupported PE Optional Header magic 0x{0:X4}." -f $magic)
    exit 1
}

$secTableOffset = $optOffset + $optSize
$sections = for ($i = 0; $i -lt $numSections; $i++) {
    $o = $secTableOffset + ($i * 40)
    [PSCustomObject]@{
        VirtualSize    = [BitConverter]::ToUInt32($bytes, $o + 8)
        VirtualAddress = [BitConverter]::ToUInt32($bytes, $o + 12)
        SizeOfRawData  = [BitConverter]::ToUInt32($bytes, $o + 16)
        PointerToRaw   = [BitConverter]::ToUInt32($bytes, $o + 20)
    }
}

function Convert-RvaToOffset {
    param([uint32]$Rva)
    if ($Rva -eq 0) { return -1 }
    foreach ($sec in $sections) {
        $span = [Math]::Max($sec.VirtualSize, $sec.SizeOfRawData)
        if ($span -eq 0) { continue }
        $start = [uint64]$sec.VirtualAddress
        $end = $start + [uint64]$span
        if ([uint64]$Rva -ge $start -and [uint64]$Rva -lt $end) {
            $rel = [uint64]$Rva - $start
            $rawOffset = [uint64]$sec.PointerToRaw + $rel
            if ($rel -lt [uint64]$sec.SizeOfRawData -and $rawOffset -lt [uint64]$bytes.Length) {
                return [int]$rawOffset
            }
            return -1
        }
    }
    return -1
}

function Read-AsciiCString {
    param([int]$Offset)
    if ($Offset -lt 0 -or $Offset -ge $bytes.Length) { return $null }
    $end = $Offset
    while ($end -lt $bytes.Length -and $bytes[$end] -ne 0) { $end++ }
    if ($end -eq $Offset) { return $null }
    return [System.Text.Encoding]::ASCII.GetString($bytes, $Offset, $end - $Offset)
}

$imports = New-Object System.Collections.Generic.List[string]

if ($numRvaAndSizes -gt 1 -and ($dataDirBase + 16) -le ($optOffset + $optSize)) {
    $impRva = [BitConverter]::ToUInt32($bytes, $dataDirBase + 8)
    $impSize = [BitConverter]::ToUInt32($bytes, $dataDirBase + 12)
    if ($impRva -ne 0 -and $impSize -gt 0) {
        $off = Convert-RvaToOffset -Rva $impRva
        while ($off -ge 0 -and ($off + 20) -le $bytes.Length) {
            $oft = [BitConverter]::ToUInt32($bytes, $off)
            $tds = [BitConverter]::ToUInt32($bytes, $off + 4)
            $fc  = [BitConverter]::ToUInt32($bytes, $off + 8)
            $nr  = [BitConverter]::ToUInt32($bytes, $off + 12)
            $ft  = [BitConverter]::ToUInt32($bytes, $off + 16)
            if ($oft -eq 0 -and $tds -eq 0 -and $fc -eq 0 -and $nr -eq 0 -and $ft -eq 0) { break }
            $dllName = Read-AsciiCString -Offset (Convert-RvaToOffset -Rva $nr)
            if ($dllName) { $imports.Add($dllName) }
            $off += 20
        }
    }
}

if ($numRvaAndSizes -gt 13 -and ($dataDirBase + (13 * 8) + 8) -le ($optOffset + $optSize)) {
    $delayRva = [BitConverter]::ToUInt32($bytes, $dataDirBase + (13 * 8))
    $delaySize = [BitConverter]::ToUInt32($bytes, $dataDirBase + (13 * 8) + 4)
    if ($delayRva -ne 0 -and $delaySize -gt 0) {
        $off = Convert-RvaToOffset -Rva $delayRva
        while ($off -ge 0 -and ($off + 32) -le $bytes.Length) {
            $attrs   = [BitConverter]::ToUInt32($bytes, $off)
            $nameVal = [BitConverter]::ToUInt32($bytes, $off + 4)
            $modH    = [BitConverter]::ToUInt32($bytes, $off + 8)
            $iat     = [BitConverter]::ToUInt32($bytes, $off + 12)
            if ($attrs -eq 0 -and $nameVal -eq 0 -and $modH -eq 0 -and $iat -eq 0) { break }
            $nameRva = $nameVal
            if (($attrs -band 1) -eq 0 -and $magic -eq 0x010B -and $nameVal -ge $imageBase32) {
                $nameRva = [uint32]($nameVal - $imageBase32)
            }
            $dllName = Read-AsciiCString -Offset (Convert-RvaToOffset -Rva $nameRva)
            if ($dllName) { $imports.Add($dllName) }
            $off += 32
        }
    }
}

$deduped = @{}
foreach ($dll in $imports) {
    $key = $dll.ToLowerInvariant()
    if (-not $deduped.ContainsKey($key)) { $deduped[$key] = $dll }
}

$sortedDlls = @($deduped.Values | Sort-Object { $_.ToLowerInvariant() })
Write-Host "PE imports for ${resolvedPath} ($($sortedDlls.Count) DLLs):"
foreach ($dll in $sortedDlls) { Write-Host "  - $dll" }

$hasWinBaseline = @($sortedDlls | Where-Object { $_ -match '^(?i)(kernel32\.dll|ntdll\.dll|user32\.dll|advapi32\.dll|api-ms-win-core-)' }).Count -gt 0
if ($sortedDlls.Count -eq 0 -or -not $hasWinBaseline) {
    Write-Error "PE import sanity check failed."
    exit 1
}

$forbidden = @($sortedDlls | Where-Object { $_ -match '^(?i)(vcruntime|msvcp|msvcr|concrt|vcomp|ucrtbased)' })
if ($forbidden.Count -gt 0) {
    Write-Error ("Forbidden non-inbox MSVC runtime DLL imports detected: {0}. Ensure +crt-static is active." -f ($forbidden -join ", "))
    exit 1
}

Write-Host "OK: No forbidden MSVC redistributable DLL imports found."
exit 0
