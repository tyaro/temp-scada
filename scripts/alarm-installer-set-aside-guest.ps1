# Kit name: verify-set-aside.ps1. Sourced twice: with $kitPreflight before any setup runs, to check
# the kit, and again after the fixture configuration and old service start.
$worker = Join-Path $PSScriptRoot 'alarm-service.ps1'
$fixture = Join-Path $PSScriptRoot 'banto-alarm-server.exe'
$example = Join-Path $PSScriptRoot 'banto-alarm-server.toml.example'
foreach ($file in $worker, $fixture, $example) {
    if (!(Test-Path -LiteralPath $file -PathType Leaf)) { throw "The acceptance kit is missing $(Split-Path -Leaf $file)." }
}
Assert-Hash $worker $manifest.worker
Assert-Hash $fixture $manifest.alarm.fixture
Assert-Hash $example $manifest.example

$source = (Get-Content -LiteralPath $worker -Raw).Replace("`r`n", "`n")
$offline = "        Stop-Alarm`n        " + '$step = ''offline-check'''
$beforePlan = @'
        Stop-Alarm
        # Preserve the disposable baseline DB for inspection and leave the
        # stopped worker with no DB, without changing production setup code.
        $fixtureDb = Join-Path $dataRoot 'alarm-server.db'
        $retained = Join-Path $dataRoot 'acceptance-534-before-new-db'
        if (!(Test-Path -LiteralPath $fixtureDb -PathType Leaf) -or (Test-Path -LiteralPath $retained)) {
            throw 'Expected the original test database and an unused retention directory.'
        }
        $null = New-Item -ItemType Directory -Path $retained
        foreach ($suffix in '', '-wal', '-shm', '-journal') {
            if (Test-Path -LiteralPath "$fixtureDb$suffix") {
                Move-Item -LiteralPath "$fixtureDb$suffix" -Destination $retained
            }
        }
        $step = 'offline-check'
'@ -replace '\r?\n', "`n"
$rollback = "                    'set-aside' { " + '$null = Invoke-Checked $Candidate @(''set-aside-db'') }'
$probe = @'
                    'set-aside' {
                        if ($state -ne 'new-db') { throw 'Expected a real new-db decision from the offline check.' }
                        $currentDb = Join-Path $dataRoot 'alarm-server.db'
                        $digest = (Get-FileHash -LiteralPath $currentDb).Hash
                        Write-Output "SET_ASIDE candidate DB SHA-256 $digest"
                        $held = $null
                        try {
                            if (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'block-set-aside')) {
                                # Allow reads and writes but deny rename/deletion on Windows.
                                $held = [IO.File]::Open($currentDb, 'Open', 'Read', 'ReadWrite')
                            }
                            $null = Invoke-Checked $Candidate @('set-aside-db')
                        } finally {
                            if ($held) { $held.Dispose() }
                        }
                    }
'@ -replace '\r?\n', "`n"
if (!$source.Contains($offline) -or !$source.Contains($rollback)) {
    throw 'The production worker changed. Review both fixture injection points.'
}
if ($kitPreflight) { return }
$source = $source.Replace($offline, $beforePlan).Replace($rollback, $probe)

$fixtureRoot = Join-Path $alarmRoot 'acceptance-534-worker'
$null = New-Item -ItemType Directory -Path $fixtureRoot
Copy-Item -LiteralPath $fixture, $example -Destination $fixtureRoot
$fixtureWorker = Join-Path $fixtureRoot 'alarm-service.ps1'
$source | Set-Content -LiteralPath $fixtureWorker -Encoding ascii
@{
    version = '0.0.0-isolated-set-aside-fault'
    exeSha256 = $manifest.alarm.fixture
    exampleSha256 = $manifest.example
} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $fixtureRoot 'alarm-package.json') -Encoding ascii
if ($Phase -eq 'SetAsideBlocked') {
    $null = New-Item -ItemType File -Path (Join-Path $fixtureRoot 'block-set-aside')
}

$start = [Diagnostics.ProcessStartInfo]::new("$PSHOME\powershell.exe",
    "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File `"$fixtureWorker`" -Action Install")
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.RedirectStandardOutput = $true
$start.RedirectStandardError = $true
$process = [Diagnostics.Process]::Start($start)
try {
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    if (!$process.WaitForExit(180000)) { throw 'The isolated update worker is still running.' }
    $digest = [regex]::Match($stdout.GetAwaiter().GetResult(), 'SET_ASIDE candidate DB SHA-256 ([0-9A-F]{64})')
    $errorText = $stderr.GetAwaiter().GetResult()
    if ($process.ExitCode -eq 0 -or !$digest.Success) { throw "Expected a failed update at the set-aside branch. $errorText" }
} finally { $process.Dispose() }

$newDbHash = $digest.Groups[1].Value
$recoveryMarker = Join-Path $alarmRoot 'update-in-progress'
$retainedDb = Join-Path $dataRoot 'acceptance-534-before-new-db/alarm-server.db'
if (!(Test-Path -LiteralPath $retainedDb -PathType Leaf)) { throw 'The test baseline DB was not retained.' }
Assert-Hash $alarm $manifest.alarm.old
Assert-Hash $config $configHash
Assert-Hash $cert $tlsHash
if ($Phase -eq 'SetAsideBlocked') {
    if ($errorText -notmatch 'Rollback failed \(set-aside, determined=yes\)' -or
        $errorText -notmatch 'set-aside-db failed' -or !(Test-Path -LiteralPath $recoveryMarker)) {
        throw "Expected a failed set-aside and the recovery marker. $errorText"
    }
    Assert-Hash $db $newDbHash
    foreach ($attempt in 1..3) {
        $service = Get-CimInstance Win32_Service -Filter "Name='$serviceName'"
        if ($service.State -ne 'Stopped' -or $service.ProcessId) { throw 'Alarm service did not stay stopped.' }
        Start-Sleep -Seconds 2
    }
    Write-Output 'PASS SetAsideBlocked candidate DB preserved, rollback failed and old service stayed stopped'
} else {
    if ($errorText -notmatch 'Rollback: set-aside \(determined=yes\)' -or
        (Test-Path -LiteralPath $recoveryMarker)) { throw "Expected a completed set-aside rollback. $errorText" }
    $archives = @(Get-ChildItem -LiteralPath (Join-Path $dataRoot 'backups') -Directory -Filter 'set-aside-*')
    if ($archives.Count -ne 1) { throw 'Expected exactly one archive of the candidate DB.' }
    Assert-Hash (Join-Path $archives[0].FullName 'alarm-server.db') $newDbHash
    $restoredPid = Assert-Ready $manifest.alarm.old
    if ($restoredPid -eq $initialPid -or !(Test-Path -LiteralPath $db -PathType Leaf)) {
        throw 'The old service did not restart with a database of its own.'
    }
    Write-Output 'PASS SetAside candidate DB archived byte-for-byte and old service restarted with a new DB'
}
