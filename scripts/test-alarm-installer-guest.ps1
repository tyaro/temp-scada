[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidateSet('Fresh', 'Cycle', 'GuiCycle', 'Migration', 'MigrationResume', 'SetAside', 'SetAsideBlocked', 'VersionCycle')]
    [string]$Phase,
    [Parameter(Mandatory)][string]$ExpectedComputerName
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = [Security.Principal.WindowsPrincipal]::new($identity)
if (![Environment]::Is64BitProcess -or
    !$principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) -or
    $env:COMPUTERNAME -ne $ExpectedComputerName -or
    $env:COMPUTERNAME -eq 'MSI-A13' -or
    (Get-CimInstance Win32_ComputerSystem).Model -ne 'Virtual Machine') {
    throw 'Use 64-bit Administrator Windows PowerShell in the named disposable Hyper-V guest.'
}

$serviceName = 'BantoAlarmServer'
$alarmRoot = Join-Path $env:ProgramFiles $serviceName
$dataRoot = Join-Path $env:ProgramData $serviceName
$scadaRoot = Join-Path $env:ProgramFiles 'Banto SCADA'
$alarm = Join-Path $alarmRoot 'banto-alarm-server.exe'
$config = Join-Path $dataRoot 'banto-alarm-server.toml'
$cert = Join-Path $dataRoot 'tls/alarm-server.crt'
$db = Join-Path $dataRoot 'alarm-server.db'
$manifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'acceptance.json') -Raw | ConvertFrom-Json

function Assert-Hash([string]$Path, [string]$Expected) {
    if ((Get-FileHash -LiteralPath $Path).Hash -ne $Expected) { throw "SHA-256 mismatch: $Path" }
}

function Start-Setup([string]$Path, [string[]]$Arguments) {
    $process = if ($Arguments.Count) {
        Start-Process -FilePath $Path -ArgumentList $Arguments -WindowStyle Hidden -PassThru
    } else {
        Start-Process -FilePath $Path -PassThru
    }
    if (!$process.WaitForExit(300000)) { throw 'Setup still running. Inspect the setup before retrying.' }
    $process.ExitCode
}

function Assert-Ready([string]$ExpectedHash, [string]$ExpectedVersion = $manifest.version) {
    Assert-Hash $alarm $ExpectedHash
    $deadline = [DateTime]::UtcNow.AddSeconds(60)
    do {
        $service = Get-CimInstance Win32_Service -Filter "Name='$serviceName'"
        if ($service.State -eq 'Running' -and
            (Get-NetTCPConnection -LocalAddress 127.0.0.1 -LocalPort 9000 -State Listen -OwningProcess $service.ProcessId -ErrorAction SilentlyContinue)) {
            try {
                $status = Invoke-RestMethod -Uri 'http://127.0.0.1:9000/api/v1/status' -TimeoutSec 2
                if ($status.version -eq $ExpectedVersion -and $status.PSObject.Properties['engine']) {
                    return $service.ProcessId
                }
            } catch {
                # Wait for the management API while the service is starting.
            }
        }
        Start-Sleep -Seconds 1
    } while ([DateTime]::UtcNow -lt $deadline)
    throw 'Service status did not match the SCM listener PID and expected version.'
}

function Install-Setup([string]$Role) {
    $name = "$Role-setup.exe"
    $file = Join-Path $PSScriptRoot $name
    Assert-Hash $file $manifest.setups.$Role
    if ($Phase -eq 'GuiCycle' -and $Role -ne 'old') {
        Write-Host "Finish and close the $Role setup window without launching SCADA."
        return Start-Setup $file @()
    }
    $setupArgs = if ($Role -eq 'old' -or $Phase -eq 'Fresh') { @('/S') } else { @('/S', '/UPDATE') }
    Start-Setup $file $setupArgs
}

# Check everything the phase needs before the first setup changes the guest.
function Assert-Kit([string]$Root) {
    $roles = switch ($Phase) {
        'Fresh' { 'candidate' }
        'Migration' { 'old', 'migration-fault' }
        'MigrationResume' { 'migration-fault' }
        'VersionCycle' { 'old', 'candidate' }
        { $_ -in 'SetAside', 'SetAsideBlocked' } { 'old' }
        default { 'old', 'rollback-test', 'candidate' }
    }
    foreach ($role in $roles) {
        $setup = Join-Path $Root "$role-setup.exe"
        if (!(Test-Path -LiteralPath $setup -PathType Leaf)) { throw "The acceptance kit is missing $role-setup.exe." }
        Assert-Hash $setup $manifest.setups.$role
    }
    if ($Phase -eq 'VersionCycle' -and
        (!$manifest.candidateVersion -or $manifest.candidateVersion -eq $manifest.version -or
            $manifest.alarm.candidate -eq $manifest.alarm.old)) {
        throw 'Expected a candidate with a distinct alarm version and executable.'
    }
    $helpers = [ordered]@{}
    if ($Phase -in 'Migration', 'MigrationResume') { $helpers['verify-migration.ps1'] = 'alarm-installer-migration-guest.ps1' }
    if ($Phase -in 'Migration', 'MigrationResume', 'VersionCycle') { $helpers['verify-db.ps1'] = 'alarm-installer-db-guest.ps1' }
    if ($Phase -in 'SetAside', 'SetAsideBlocked') { $helpers['verify-set-aside.ps1'] = 'alarm-installer-set-aside-guest.ps1' }
    foreach ($name in $helpers.Keys) {
        if (!(Test-Path -LiteralPath (Join-Path $Root $name) -PathType Leaf)) {
            throw "The acceptance kit is missing $name. Copy scripts/$($helpers[$name]) under that name."
        }
    }
    if ($Phase -in 'SetAside', 'SetAsideBlocked') {
        $kitPreflight = $true
        . (Join-Path $Root 'verify-set-aside.ps1')
    }
}

Assert-Kit $PSScriptRoot

if ($Phase -eq 'MigrationResume') {
    $fixtureConfig = Get-Content -LiteralPath $config -Raw
    if ($fixtureConfig -notmatch '(?m)^hub_id = "acceptance-hub"\r?$' -or
        $fixtureConfig -notmatch '(?m)^url = "https://127\.0\.0\.1:1"\r?$') {
        throw 'Resume requires the existing isolated migration fixture configuration.'
    }
    $null = Assert-Ready $manifest.alarm.old
    $tlsHash = (Get-FileHash -LiteralPath $cert).Hash
    $configHash = (Get-FileHash -LiteralPath $config).Hash
    . (Join-Path $PSScriptRoot 'verify-migration.ps1')
    return
}

if ((Get-Service -Name $serviceName -ErrorAction SilentlyContinue) -or
    (Test-Path -LiteralPath $alarmRoot) -or (Test-Path -LiteralPath $dataRoot) -or
    (Test-Path -LiteralPath $scadaRoot)) {
    throw 'Restore the clean checkpoint before starting this phase.'
}
if (Get-NetTCPConnection -LocalPort 1,9000 -State Listen -ErrorAction SilentlyContinue) {
    throw 'The isolated fixture ports are in use.'
}
$first = if ($Phase -eq 'Fresh') { 'candidate' } else { 'old' }
if ((Install-Setup $first) -ne 0) { throw 'Initial SCADA setup failed.' }
$service = Get-CimInstance Win32_Service -Filter "Name='$serviceName'"
if ($service.State -ne 'Stopped' -or $service.StartMode -ne 'Manual' -or
    $service.PathName -notlike "*$alarm*" -or (Test-Path -LiteralPath $config) -or
    !(Test-Path -LiteralPath (Join-Path $dataRoot 'banto-alarm-server.toml.example')) -or
    !(Test-Path -LiteralPath (Join-Path $scadaRoot 'banto-scada-desktop.exe'))) {
    throw 'Fresh install failed the service registration or initial file checks.'
}
Assert-Hash $alarm $manifest.alarm.$first
$tlsHash = (Get-FileHash -LiteralPath $cert).Hash
$pem = (Get-Content -LiteralPath $cert -Raw).Trim()
@"
hub_id = "acceptance-hub"
listen = "127.0.0.1:9000"
[hub]
url = "https://127.0.0.1:1"
api_key = "bh_acceptance.test"
tls_pinned_certs = ["""
$pem
"""]
"@ | Set-Content -LiteralPath $config -Encoding ascii
& $alarm prepare-place | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Could not prepare the isolated alarm configuration.' }
Start-Service -Name $serviceName
$initialPid = Assert-Ready $manifest.alarm.$first
$configHash = (Get-FileHash -LiteralPath $config).Hash
Write-Output "PASS $Phase initial install, manual start, configured HTTP listener and service PID"

if ($Phase -eq 'Fresh') {
    $uninstaller = Join-Path $scadaRoot 'uninstall.exe'
    if (!(Test-Path -LiteralPath $db -PathType Leaf)) { throw 'Database is missing before uninstall.' }
    $temp = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString('N')))
    $copy = Join-Path $temp.FullName 'uninstall.exe'
    try {
        Copy-Item -LiteralPath $uninstaller -Destination $copy
        # Run the NSIS worker directly so Start-Setup gets its exit code.
        $exitCode = Start-Setup $copy @('/S', "_?=$scadaRoot")
        if ($exitCode -ne 0) { throw "SCADA uninstaller exited with code $exitCode." }
    } finally {
        if (Test-Path -LiteralPath $copy) { Remove-Item -LiteralPath $copy -ErrorAction SilentlyContinue }
        Remove-Item -LiteralPath $temp.FullName -ErrorAction SilentlyContinue
    }
    if (Get-Service -Name $serviceName -ErrorAction SilentlyContinue) {
        throw 'Alarm service remains registered after uninstall.'
    }
    if ((Test-Path -LiteralPath $alarm) -or (Test-Path -LiteralPath $uninstaller) -or
        (Test-Path -LiteralPath (Join-Path $scadaRoot 'banto-scada-desktop.exe'))) {
        throw 'Installed SCADA or alarm executables remain after uninstall.'
    }
    if (!(Test-Path -LiteralPath $db -PathType Leaf)) { throw 'Database is missing after uninstall.' }
    Assert-Hash $cert $tlsHash
    Assert-Hash $config $configHash
    Write-Output 'PASS Fresh uninstall preserved database, configuration and TLS certificate'
    return
}

if ($Phase -eq 'Migration') {
    . (Join-Path $PSScriptRoot 'verify-migration.ps1')
    return
}

if ($Phase -in @('SetAside', 'SetAsideBlocked')) {
    $kitPreflight = $false
    . (Join-Path $PSScriptRoot 'verify-set-aside.ps1')
    return
}

if ($Phase -eq 'VersionCycle') {
    $candidateVersion = $manifest.candidateVersion
    . (Join-Path $PSScriptRoot 'verify-db.ps1')
    $sentinel = Add-DbMarker
    $initialPid = Assert-Ready $manifest.alarm.old
    $originalMigrations = Read-Db $db $migrationQuery
    $originalHistory = Read-Db $db $historyQuery
    if (!$originalMigrations -or !$originalHistory) { throw 'Unexpected baseline schema.' }
    Assert-Db $db $originalMigrations $originalHistory
    $backups = Join-Path $dataRoot 'backups/alarm-server.db'
    $previousBackups = @(Get-ChildItem -LiteralPath $backups -File -ErrorAction SilentlyContinue |
        Select-Object -ExpandProperty Name)
    if ((Install-Setup 'candidate') -ne 0) { throw 'Distinct-version update failed.' }
    $newPid = Assert-Ready $manifest.alarm.candidate $candidateVersion
    Assert-Hash $cert $tlsHash
    Assert-Hash $config $configHash
    if ($newPid -eq $initialPid -or
        (Test-Path -LiteralPath "$alarm.previous") -or (Test-Path -LiteralPath (Join-Path $alarmRoot 'update-in-progress'))) {
        throw 'Service restart or update cleanup check failed.'
    }
    $applied = @(Assert-UpdatedDb $db $backups $previousBackups $originalMigrations $originalHistory)
    $dbResult = if ($applied.Count) {
        "migrations $($applied -join ',') applied, old DB backed up"
    } else { 'no migration needed, no backup created' }
    Write-Output "PASS $Phase alarm HTTP version changed from $($manifest.version) to $candidateVersion; $dbResult; DB contents and configuration/TLS preserved"
    return
}

$scadaExe = Join-Path $scadaRoot 'banto-scada-desktop.exe'
$scadaBefore = (Get-FileHash -LiteralPath $scadaExe).Hash
$uninstallKey = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Banto SCADA'
$scadaVersionBefore = (Get-ItemProperty -LiteralPath $uninstallKey).DisplayVersion
if ((Install-Setup 'rollback-test') -eq 0) { throw 'The intentionally mismatched setup unexpectedly succeeded.' }
$restoredPid = Assert-Ready $manifest.alarm.old
if ($restoredPid -eq $initialPid) {
    throw 'The fault setup failed before the alarm service was restarted. Rollback has not been verified.'
}
Assert-Hash $cert $tlsHash
Assert-Hash $config $configHash
Assert-Hash $scadaExe $scadaBefore
if ((Get-ItemProperty -LiteralPath $uninstallKey).DisplayVersion -ne $scadaVersionBefore) {
    throw 'The failed alarm update changed the installed SCADA version.'
}
Write-Output "PASS $Phase failed update restored the alarm service and preserved the old SCADA installation"

if ((Install-Setup 'candidate') -ne 0) { throw 'Candidate SCADA update failed.' }
$null = Assert-Ready $manifest.alarm.candidate
if ($Phase -eq 'GuiCycle') {
    Assert-Hash $scadaExe $manifest.scadaCandidate.sha256
    if ((Get-ItemProperty -LiteralPath $uninstallKey).DisplayVersion -ne $manifest.scadaCandidate.version -or
        $manifest.scadaCandidate.version -eq $scadaVersionBefore -or
        $manifest.scadaCandidate.sha256 -eq $scadaBefore) {
        throw 'The GUI update did not install a distinct SCADA version and executable.'
    }
}
Assert-Hash $cert $tlsHash
Assert-Hash $config $configHash
if (!(Test-Path -LiteralPath $db) -or (Test-Path -LiteralPath "$alarm.previous") -or
    (Test-Path -LiteralPath (Join-Path $alarmRoot 'update-in-progress'))) {
    throw 'Database or update cleanup check failed.'
}
Write-Output "PASS $Phase old-to-candidate update resumed the service with preserved database, configuration and TLS certificate"
