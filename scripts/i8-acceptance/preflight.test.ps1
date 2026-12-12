# Synthetic inventory only. No Windows service, DB or credential access.
. "$PSScriptRoot/preflight.ps1"
$clean = @(
    [pscustomobject]@{ Item = 'BantoHub'; State = 'absent' }
    [pscustomobject]@{ Item = 'Service/BantoHub'; State = 'not-registered' }
    [pscustomobject]@{ Item = 'TCP/8722'; State = 'no-listener' }
    [pscustomobject]@{ Item = 'TCP/8723'; State = 'no-listener' }
    [pscustomobject]@{ Item = 'Service/BantoAlarmServer'; State = 'Running' }
)
Assert-I8EmptyHub $clean

function Assert-I8Refused([object[]]$Rows, [string]$Item, [switch]$Guest) {
    try { Assert-I8EmptyHub $Rows -Guest:$Guest }
    catch {
        if ($_.Exception.Message -eq "Fresh Hub prerequisite failed at $Item") { return }
        throw
    }
    throw "Unexpected acceptance at $Item"
}

foreach ($state in 'directory', 'file', 'reparse-point', 'unknown', 'access-denied') {
    $row = [pscustomobject]@{ Item = 'BantoHub'; State = $state }
    Assert-I8Refused (@($row) + $clean[1..4]) 'BantoHub'
}
foreach ($row in $clean[0..3]) {
    $others = @($clean | Where-Object { $_.Item -ne $row.Item })
    Assert-I8Refused $others $row.Item
    Assert-I8Refused ($clean + $row) $row.Item
    $changed = [pscustomobject]@{ Item = $row.Item; State = 'listening' }
    if ($row.Item -eq 'Service/BantoHub') { $changed.State = 'Stopped' }
    Assert-I8Refused ($others + $changed) $row.Item
}
if ((Get-I8PathState $PSScriptRoot 'preflight.ps1') -ne 'file' -or
    (Get-I8PathState $PSScriptRoot 'absent-i8-fixture/no-db') -ne 'absent') {
    throw 'Path metadata check failed'
}
$guest = $clean[0..3] + @(
    [pscustomobject]@{ Item = 'BantoAlarmServer'; State = 'absent' }
    [pscustomobject]@{ Item = 'Service/BantoAlarmServer'; State = 'not-registered' }
    [pscustomobject]@{ Item = 'temp-scada'; State = 'absent' }
    foreach ($port in 8725, 8726, 8731, 8740) {
        [pscustomobject]@{ Item = "TCP/$port"; State = 'no-listener' }
    }
)
Assert-I8EmptyHub $guest -Guest
foreach ($row in $guest) {
    $others = @($guest | Where-Object { $_.Item -ne $row.Item })
    Assert-I8Refused $others $row.Item -Guest
    $changed = [pscustomobject]@{ Item = $row.Item; State = 'unknown' }
    Assert-I8Refused ($others + $changed) $row.Item -Guest
}
'PASS fresh Hub and guest preflight, conflicting and incomplete inventory, path metadata'
