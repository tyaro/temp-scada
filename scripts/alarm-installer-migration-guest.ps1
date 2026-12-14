# Sourced after the clean-guest checks and old installer start in
# test-alarm-installer-guest.ps1. WinSQLite3 is supplied by Windows.
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class AlarmAcceptanceSqlite {
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate int RowCallback(IntPtr context, int columns, IntPtr values, IntPtr names);
    [DllImport("winsqlite3.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern int sqlite3_open_v2(byte[] path, out IntPtr db, int flags, IntPtr vfs);
    [DllImport("winsqlite3.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern int sqlite3_exec(IntPtr db, byte[] sql, RowCallback callback, IntPtr context, IntPtr error);
    [DllImport("winsqlite3.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern int sqlite3_close(IntPtr db);
    [DllImport("winsqlite3.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern int sqlite3_busy_timeout(IntPtr db, int milliseconds);

    public static string[] Query(string path, string sql, bool write) {
        IntPtr db;
        int rc = sqlite3_open_v2(Encoding.UTF8.GetBytes(path + "\0"), out db, write ? 2 : 1, IntPtr.Zero);
        try {
            if (rc != 0) throw new InvalidOperationException("SQLite open failed: " + rc);
            rc = sqlite3_busy_timeout(db, 3000);
            if (rc != 0) throw new InvalidOperationException("SQLite timeout setup failed: " + rc);
            var rows = new List<string>();
            RowCallback add = (context, columns, values, names) => {
                var cells = new string[columns];
                for (int i = 0; i < columns; i++)
                    cells[i] = Marshal.PtrToStringAnsi(Marshal.ReadIntPtr(values, i * IntPtr.Size));
                rows.Add(String.Join("|", cells));
                return 0;
            };
            // The queries return only ASCII identifiers, UUIDs, counts and status.
            rc = sqlite3_exec(db, Encoding.UTF8.GetBytes(sql + "\0"),
                add, IntPtr.Zero, IntPtr.Zero);
            if (rc != 0) throw new InvalidOperationException("SQLite query failed: " + rc);
            return rows.ToArray();
        } finally {
            if (db != IntPtr.Zero) sqlite3_close(db);
        }
    }
}
'@

function Read-Db([string]$Path, [string]$Sql) {
    [AlarmAcceptanceSqlite]::Query($Path, $Sql, $false)
}

function Assert-Db([string]$Path, [string]$Migrations, [string]$ExpectedHistory) {
    if ((Read-Db $Path 'PRAGMA integrity_check') -ne 'ok' -or
        @(Read-Db $Path 'PRAGMA foreign_key_check').Count -ne 0 -or
        (Read-Db $Path $migrationQuery) -ne $Migrations -or
        (Read-Db $Path $sentinelQuery) -cne $sentinel -or
        (Read-Db $Path $historyQuery) -ne $ExpectedHistory) {
        throw "Database contents or integrity did not match: $Path"
    }
}

$sentinelQuery = 'SELECT value FROM acceptance_534_sentinel'
$migrationQuery = "SELECT group_concat(version, ',') FROM (SELECT version FROM _sqlx_migrations ORDER BY version)"
$historyQuery = 'SELECT history_id FROM history WHERE singleton=1'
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
    Stop-Service -Name $serviceName
    (Get-Service -Name $serviceName).WaitForStatus('Stopped', [TimeSpan]::FromSeconds(60))
    $sentinel = [guid]::NewGuid().ToString('D')
    $null = [AlarmAcceptanceSqlite]::Query($db, @"
CREATE TABLE acceptance_534_sentinel (value TEXT NOT NULL);
INSERT INTO acceptance_534_sentinel VALUES ('$sentinel');
"@, $true)
    Start-Service -Name $serviceName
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
