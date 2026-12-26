# PowerShell 7. The update of the alarm server and the way back (#480 L6), on
# temporary folders and the loopback only. Both are clean checkouts of
# banto-industrial: v0.3.0-alpha.11 and v0.3.0-alpha.12.
param([Parameter(Mandatory)][string]$Before, [Parameter(Mandatory)][string]$Next)
$ErrorActionPreference = "Stop"
function Build-Acceptance([string]$Industrial) {
    $out = & pwsh -NoProfile -File "$PSScriptRoot/run.ps1" -Industrial $Industrial -BuildOnly 2>&1 | ForEach-Object { "$_" }
    if ($LASTEXITCODE -ne 0) { $out | Write-Host; throw "The build of $Industrial failed" }
    $exe = [regex]::Match(($out -join "`n"), 'Executable unittests \S+ \((.+?\.exe)\)').Groups[1].Value
    if (!$exe) { throw "No test executable of $Industrial" }
    (Resolve-Path -LiteralPath $exe).Path
}
Push-Location "$PSScriptRoot/../.."
try {
    $old = Build-Acceptance $Before
    $env:I8_NEXT_EXE = Build-Acceptance $Next
    if ($old -notlike '*i8-acceptance-alpha11*' -or $env:I8_NEXT_EXE -like '*i8-acceptance-alpha11*') {
        throw "Expected v0.3.0-alpha.11 before and v0.3.0-alpha.12 next"
    }
    & $old --exact --ignored --nocapture i8_rollback_acceptance
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
