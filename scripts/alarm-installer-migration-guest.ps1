# Sourced after the clean-guest checks and old installer start in
# test-alarm-installer-guest.ps1. Kit name: verify-migration.ps1.
. (Join-Path $PSScriptRoot 'verify-db.ps1')

$migrationTableQuery = "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='update_test_fixture'"
$backups = Join-Path $dataRoot 'backups/alarm-server.db'

if ($Phase -eq 'MigrationResume') {
    $sentinel = Read-Db $db $sentinelQuery
    if (@($sentinel).Count -ne 1 -or $sentinel -notmatch '^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$' -or
        @(Get-ChildItem -LiteralPath $backups -File -ErrorAction SilentlyContinue).Count -ne 0 -or
        (Test-Path -LiteralPath "$alarm.previous") -or
        (Test-Path -LiteralPath (Join-Path $alarmRoot 'update-in-progress'))) {
        throw 'Resume requires the original seeded DB and no previous backup or unfinished update.'
    }
} else {
    $sentinel = Add-DbMarker
}
$originalMigrations = Read-Db $db $migrationQuery
$originalHistory = Read-Db $db $historyQuery
if (!$originalMigrations -or $originalMigrations -match '(^|,)9000001(,|$)' -or !$originalHistory -or
    (Read-Db $db $migrationTableQuery) -ne '0') { throw 'Unexpected baseline schema.' }
Assert-Db $db $originalMigrations $originalHistory
$originalPid = Assert-Ready $manifest.alarm.old
$previousBackups = @(Get-ChildItem -LiteralPath $backups -File -ErrorAction SilentlyContinue |
    Select-Object -ExpandProperty Name)
Write-Output 'PASS Migration old DB contains the marker and has no fixture migration'

if ((Install-Setup 'migration-fault') -eq 0) { throw 'The intentionally mismatched migration setup unexpectedly succeeded.' }
$pidAfterRestore = Assert-Ready $manifest.alarm.old
if ($pidAfterRestore -eq $originalPid) { throw 'The alarm service never restarted.' }
Assert-Hash $cert $tlsHash
Assert-Hash $config $configHash
if ((Test-Path -LiteralPath "$alarm.previous") -or (Test-Path -LiteralPath (Join-Path $alarmRoot 'update-in-progress'))) {
    throw 'Rollback left an incomplete update marker.'
}

$newFiles = @(Get-ChildItem -LiteralPath $backups -File |
    Where-Object { $_.Name -notin $previousBackups })
$preRestore = @($newFiles | Where-Object Name -Like 'pre-restore-*')
$preUpdate = @($newFiles | Where-Object Name -NotLike 'pre-restore-*')
if ($preRestore.Count -ne 1 -or $preUpdate.Count -ne 1) {
    throw 'Expected one pre-update backup and one migrated pre-restore copy.'
}
Assert-Db $preUpdate[0].FullName $originalMigrations $originalHistory
Assert-Db $preRestore[0].FullName "$originalMigrations,9000001" $originalHistory
if ((Read-Db $preRestore[0].FullName $migrationTableQuery) -ne '1') { throw 'The candidate schema was not applied.' }
Write-Output 'PASS Migration backup preserved the old schema and pre-restore copy preserved applied migration 9000001'

$restoredHistory = Read-Db $db $historyQuery
if (!$restoredHistory -or $restoredHistory -eq $originalHistory -or (Read-Db $db $migrationTableQuery) -ne '0') {
    throw 'The restored DB has the wrong history ID or schema.'
}
Assert-Db $db $originalMigrations $restoredHistory
Write-Output 'PASS Migration rollback restored the old executable and database, retained the marker, and restarted the service'
