# Kit name: verify-db.ps1. Database checks shared by the Migration and VersionCycle phases.
# WinSQLite3 is supplied by Windows.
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

# Mark the old database while the service is stopped, then start the service again.
function Add-DbMarker {
    Stop-Service -Name $serviceName
    (Get-Service -Name $serviceName).WaitForStatus('Stopped', [TimeSpan]::FromSeconds(60))
    $marker = [guid]::NewGuid().ToString('D')
    $null = [AlarmAcceptanceSqlite]::Query($db, @"
CREATE TABLE acceptance_534_sentinel (value TEXT NOT NULL);
INSERT INTO acceptance_534_sentinel VALUES ('$marker');
"@, $true)
    Start-Service -Name $serviceName
    $marker
}

# The installer backs up only when the candidate has migrations to apply, so decide from the
# migration list in the database itself. Returns the applied versions, or nothing.
function Assert-UpdatedDb([string]$Path, [string]$BackupDirectory, [string[]]$PreviousBackups,
    [string]$OriginalMigrations, [string]$OriginalHistory) {
    $newBackups = @(Get-ChildItem -LiteralPath $BackupDirectory -File -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -notin $PreviousBackups })
    $updatedMigrations = [string](Read-Db $Path $migrationQuery)
    $before = $OriginalMigrations -split ','
    $after = $updatedMigrations -split ','
    if (@($before | Where-Object { $_ -notin $after }).Count) { throw 'The update removed a recorded migration.' }
    $applied = @($after | Where-Object { $_ -notin $before })
    Assert-Db $Path $updatedMigrations $OriginalHistory
    if ($applied.Count) {
        if ($newBackups.Count -ne 1) { throw "Expected one new backup before migration, found $($newBackups.Count)." }
        Assert-Db $newBackups[0].FullName $OriginalMigrations $OriginalHistory
    } elseif ($newBackups.Count) {
        throw 'The update created a backup although no migration was applied. Check the db-state decision.'
    }
    $applied
}
