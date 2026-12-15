[CmdletBinding()]
param([Parameter(Mandatory)][ValidateSet('Install', 'Uninstall')][string]$Action)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$serviceName = 'BantoAlarmServer'
$programFiles = [Environment]::GetFolderPath('ProgramFiles')
$programData = [Environment]::GetFolderPath('CommonApplicationData')
if (![Environment]::Is64BitProcess) { throw 'Use 64-bit Windows PowerShell.' }
$installRoot = Join-Path $programFiles $serviceName
$dataRoot = Join-Path $programData $serviceName
$registeredExe = Join-Path $installRoot 'banto-alarm-server.exe'
$previousExe = "$registeredExe.previous"
$recoveryMarker = Join-Path $installRoot 'update-in-progress'

function Assert-OrdinaryPath([string]$Path) {
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue
    if ($null -ne $item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Reparse point is outside the supported install layout: $Path"
    }
}

function Get-AlarmRegistration {
    Get-CimInstance Win32_Service -Filter "Name='$serviceName'"
}

function Assert-RegisteredPath($Registration) {
    if ($null -ne $Registration) {
        $command = [string]$Registration.PathName
        $expected = '^(?:"' + [regex]::Escape($registeredExe) + '"|' +
            [regex]::Escape($registeredExe) + ')(?:\s|$)'
        if ($command -notmatch $expected) { throw 'The service is registered at a different path.' }
    }
}

function Invoke-AlarmCommand([string]$Executable, [string[]]$Arguments) {
    $start = [Diagnostics.ProcessStartInfo]::new($Executable)
    # Windows PowerShell 5.1 requires a Windows command-line string.
    $start.Arguments = ($Arguments | ForEach-Object {
        '"' + ($_ -replace '(\\*)"', '$1$1\"' -replace '(\\+)$', '$1$1') + '"'
    }) -join ' '
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = [Text.Encoding]::UTF8
    $start.StandardErrorEncoding = [Text.Encoding]::UTF8
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        $process.WaitForExit()
        [pscustomobject]@{
            ExitCode = $process.ExitCode
            Output = $stdout.GetAwaiter().GetResult() + "`n" + $stderr.GetAwaiter().GetResult()
        }
    } finally {
        $process.Dispose()
    }
}

function Invoke-Checked([string]$Executable, [string[]]$Arguments) {
    $result = Invoke-AlarmCommand $Executable $Arguments
    if ($result.ExitCode -ne 0) {
        throw "banto-alarm-server $($Arguments[0]) failed ($($result.ExitCode)). $($result.Output.Trim())"
    }
    $result.Output
}

function Get-Field([string]$Output, [string]$Field) {
    $match = [regex]::Match($Output, '(?m)^(?:banto-alarm-server:[ \t]+)?(?:check:[ \t]+)?' +
        [regex]::Escape($Field) + '=([^\r\n]+)')
    if ($match.Success) { $match.Groups[1].Value.Trim() }
}

function Get-CheckedDb([string]$Executable) {
    $output = Invoke-Checked $Executable @('check')
    # Read the ASCII token independently of how Windows PowerShell decodes the
    # localized explanation that follows it.
    $migrationField = [string](Get-Field $output 'db-migration')
    $migration = [regex]::Match($migrationField, '^[a-z-]+').Value
    $state = Get-Field $output 'db-state'
    if ($migration -notin @('none', 'apply', 'unknown', 'new-db') -or
        $state -notmatch '^(none|apply:.+|unknown|new-db)$') {
        throw 'Could not determine the database migration state.'
    }
    [pscustomobject]@{ Migration = $migration; State = $state }
}

function Get-BackupPath([string]$Output) {
    $path = Get-Field $Output 'backup-file'
    if (!$path -or ![IO.Path]::IsPathRooted($path)) { return }
    $root = Join-Path $dataRoot 'backups'
    $path = [IO.Path]::GetFullPath($path)
    if (!$path.StartsWith("$root\", [StringComparison]::OrdinalIgnoreCase)) { return }
    $parent = $path
    while ($parent.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)) {
        Assert-OrdinaryPath $parent
        $parent = Split-Path -Parent $parent
    }
    if (Test-Path -LiteralPath $path -PathType Leaf) { $path }
}

function Get-RollbackAction([string]$State, [string]$ActionFromServer, [bool]$HasBackup) {
    $mode = $ActionFromServer
    if (!$mode) {
        $mode = switch ($State) {
            'none' { 'exe-only' }
            'new-db' { 'set-aside' }
            default { 'restore' }
        }
    }
    if ($mode -eq 'restore' -and !$HasBackup) { return 'unrecoverable' }
    if ($mode -notin @('exe-only', 'restore', 'set-aside')) { return 'unrecoverable' }
    $mode
}

function Get-AlarmFingerprint([string]$Executable) {
    $output = Invoke-Checked $Executable @('tls-fingerprint')
    $match = [regex]::Match($output, '(?i)\b([0-9a-f]{2}(?::[0-9a-f]{2}){31})\b')
    if (!$match.Success) { throw 'Could not determine the alarm TLS fingerprint.' }
    $match.Groups[1].Value.Replace(':', '').ToLowerInvariant()
}

function Wait-AlarmState([string]$State, [int]$Seconds = 90) {
    (Get-Service -Name $serviceName).WaitForStatus($State, [TimeSpan]::FromSeconds($Seconds))
}

function Stop-Alarm {
    if ((Get-Service -Name $serviceName).Status -ne 'Stopped') {
        $controller = Get-Service -Name $serviceName
        if ($controller.Status -ne 'StopPending') { $controller.Stop() }
        Wait-AlarmState 'Stopped'
    }
}

function Start-Alarm {
    $controller = Get-Service -Name $serviceName
    if ($controller.Status -eq 'Stopped') { $controller.Start() }
    Wait-AlarmState 'Running' 60
}

# The live management listener is the configured listener. Resolve it from the
# SCM-owned process so a separate HTTP process or the TLS port cannot qualify.
function Get-AlarmStatus([string]$ExpectedVersion, [uri]$KnownEndpoint) {
    $deadline = [DateTime]::UtcNow.AddSeconds(60)
    do {
        $registration = Get-AlarmRegistration
        if ($registration -and $registration.State -eq 'Running' -and $registration.ProcessId) {
            $listeners = Get-NetTCPConnection -State Listen -OwningProcess $registration.ProcessId -ErrorAction SilentlyContinue
            foreach ($listener in $listeners) {
                $ip = $null
                if (![Net.IPAddress]::TryParse($listener.LocalAddress, [ref]$ip) -or ![Net.IPAddress]::IsLoopback($ip)) { continue }
                $url = [UriBuilder]::new('http', $ip.ToString(), $listener.LocalPort, 'api/v1/status').Uri
                if ($KnownEndpoint -and $url -ne $KnownEndpoint) { continue }
                try {
                    $response = Invoke-RestMethod -Uri $url -TimeoutSec 2
                    $pidAfter = (Get-AlarmRegistration).ProcessId
                    if ($pidAfter -eq $registration.ProcessId -and
                        $response.PSObject.Properties['engine'] -and
                        $response.PSObject.Properties['version'] -and $response.version -and
                        (!$ExpectedVersion -or $response.version -eq $ExpectedVersion)) {
                        return [pscustomobject]@{ Version = $response.version; Endpoint = $url }
                    }
                } catch {
                    # A TLS listener or a service still starting does not prove readiness.
                }
            }
        }
        Start-Sleep -Milliseconds 300
    } while ([DateTime]::UtcNow -lt $deadline)
    throw 'Alarm server status did not match the service PID, management listener and version.'
}

function Install-Fresh([string]$Candidate) {
    if (Test-Path -LiteralPath $registeredExe) { throw 'Unregistered executable already exists.' }
    Copy-Item -LiteralPath $Candidate -Destination $registeredExe
    try {
        $null = Invoke-Checked $registeredExe @('install')
        $null = Invoke-Checked $registeredExe @('prepare-tls', '--if-missing')
        if ((Get-Service -Name $serviceName).Status -ne 'Stopped') { throw 'Fresh service must be stopped.' }
    } catch {
        if (Get-AlarmRegistration) {
            Stop-Alarm
            $null = Invoke-Checked $registeredExe @('uninstall')
            if (Get-AlarmRegistration) { throw 'Alarm server service deletion is pending.' }
        }
        Remove-Item -LiteralPath $registeredExe -Force
        throw
    }
}

function Update-Alarm([string]$Candidate, [string]$Version) {
    $wasRunning = (Get-Service -Name $serviceName).Status -eq 'Running'
    $before = if ($wasRunning) { Get-AlarmStatus } else { $null }
    $null = Invoke-Checked $Candidate @('prepare-tls', '--if-missing')
    $null = Get-CheckedDb $Candidate
    $fingerprint = Get-AlarmFingerprint $Candidate
    $moved = $false
    $startAttempted = $false
    $backup = $null
    $state = $null
    $step = 'stop'
    try {
        Stop-Alarm
        $step = 'offline-check'
        $db = Get-CheckedDb $Candidate
        $state = $db.State
        if ($db.Migration -in @('apply', 'unknown') -or $state -eq 'unknown' -or $state -like 'apply:*') {
            $step = 'backup'
            $backup = Get-BackupPath (Invoke-Checked $Candidate @('backup'))
            if (!$backup) { throw 'The backup command did not return a usable file.' }
        }
        $step = 'replace'
        $null = New-Item -ItemType File -Path $recoveryMarker
        Move-Item -LiteralPath $registeredExe -Destination $previousExe
        $moved = $true
        Copy-Item -LiteralPath $Candidate -Destination $registeredExe
        $step = 'register'
        $null = Invoke-Checked $registeredExe @('install')
        $null = Invoke-Checked $registeredExe @('prepare-tls', '--if-missing')
        if ($wasRunning) {
            $step = 'start-and-verify'
            $startAttempted = $true
            Start-Alarm
            $null = Get-AlarmStatus $Version $before.Endpoint
        }
        if ((Get-AlarmFingerprint $registeredExe) -ne $fingerprint) { throw 'Alarm server TLS fingerprint changed.' }
    } catch {
        $failure = $_.Exception.Message
        $mode = 'none'
        $determined = 'yes'
        try {
            if ($moved) {
                Stop-Alarm
                $mode = 'exe-only'
                if ($startAttempted) {
                    $probe = Invoke-AlarmCommand $Candidate @('check', '--after-stop', $state)
                    $serverMode = Get-Field $probe.Output 'rollback'
                    $determined = Get-Field $probe.Output 'rollback-determined'
                    if (!$serverMode -or $determined -ne 'yes') { $determined = 'no' }
                    $mode = Get-RollbackAction $state $serverMode ([bool](Get-BackupPath "backup-file=$backup"))
                }
                if (Test-Path -LiteralPath $registeredExe) { Remove-Item -LiteralPath $registeredExe -Force }
                Move-Item -LiteralPath $previousExe -Destination $registeredExe
                switch ($mode) {
                    'restore' { $null = Invoke-Checked $registeredExe @('restore', '--from', $backup) }
                    'set-aside' { $null = Invoke-Checked $Candidate @('set-aside-db') }
                    'unrecoverable' { throw 'No safe database recovery action.' }
                }
            }
            if ($wasRunning) {
                Start-Alarm
                $null = Get-AlarmStatus $before.Version $before.Endpoint
            }
            if (Test-Path -LiteralPath $recoveryMarker) { Remove-Item -LiteralPath $recoveryMarker -Force }
        } catch {
            throw "Alarm update failed at $step. $failure Rollback failed ($mode, determined=$determined): $($_.Exception.Message) Keep the service stopped. Backups: $dataRoot\backups. Service log: $dataRoot\logs\banto-alarm-server-service.log"
        }
        throw "Alarm update failed at $step. $failure Rollback: $mode (determined=$determined)."
    }
    Remove-Item -LiteralPath $previousExe -Force
    Remove-Item -LiteralPath $recoveryMarker -Force
}

foreach ($path in @($programFiles, $programData, $installRoot, $dataRoot, $registeredExe, $previousExe, $recoveryMarker)) {
    Assert-OrdinaryPath $path
}
$registration = Get-AlarmRegistration
Assert-RegisteredPath $registration
if ((Test-Path -LiteralPath $previousExe) -or (Test-Path -LiteralPath $recoveryMarker)) {
    throw 'A previous update is unfinished. Check the service and database before retrying.'
}

if ($Action -eq 'Uninstall') {
    if ($null -ne $registration) {
        Stop-Alarm
        $null = Invoke-Checked $registeredExe @('uninstall')
        if (Get-AlarmRegistration) { throw 'Alarm server service deletion is pending.' }
    }
    if (Test-Path -LiteralPath $registeredExe) { Remove-Item -LiteralPath $registeredExe -Force }
    Write-Output "Alarm server removed. Configuration, data and TLS files remain at $dataRoot."
    return
}

$package = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'alarm-package.json') -Raw | ConvertFrom-Json
$payload = Join-Path $PSScriptRoot 'banto-alarm-server.exe'
$example = Join-Path $PSScriptRoot 'banto-alarm-server.toml.example'
if ((Get-FileHash -LiteralPath $payload).Hash -ne $package.exeSha256 -or
    (Get-FileHash -LiteralPath $example).Hash -ne $package.exampleSha256) { throw 'Alarm payload failed SHA-256 validation.' }
if (!(Test-Path -LiteralPath $installRoot)) { $null = New-Item -ItemType Directory -Path $installRoot }
$candidate = Join-Path $installRoot ('.candidate-' + [guid]::NewGuid().ToString('N') + '.exe')
Copy-Item -LiteralPath $payload -Destination $candidate
try {
    if ($registration) { Update-Alarm $candidate $package.version }
    else { Install-Fresh $candidate }
    Assert-OrdinaryPath $dataRoot
    $installedExample = Join-Path $dataRoot 'banto-alarm-server.toml.example'
    Assert-OrdinaryPath $installedExample
    Copy-Item -LiteralPath $example -Destination $installedExample -Force
    Write-Output "Alarm server ready. Configure from $installedExample before starting a new installation."
} finally {
    if (Test-Path -LiteralPath $candidate) { Remove-Item -LiteralPath $candidate -Force }
}
