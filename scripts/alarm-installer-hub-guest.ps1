[CmdletBinding()]
param([Parameter(Mandatory)][string]$ExpectedComputerName)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if (![Environment]::Is64BitProcess -or
    !$principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) -or
    $env:COMPUTERNAME -ne $ExpectedComputerName -or $env:COMPUTERNAME -eq 'MSI-A13' -or
    (Get-CimInstance Win32_ComputerSystem).Model -ne 'Virtual Machine') {
    throw 'Run in 64-bit administrator PowerShell in the named disposable Hyper-V guest.'
}
$hubInstall = Join-Path $env:ProgramFiles 'BantoHub'
$alarmInstall = Join-Path $env:ProgramFiles 'BantoAlarmServer'
$scadaInstall = Join-Path $env:ProgramFiles 'Banto SCADA'
$hubData = Join-Path $env:ProgramData 'BantoHub'
$alarmData = Join-Path $env:ProgramData 'BantoAlarmServer'
$services = @('BantoHub','BantoHubSink','BantoAlarmServer')
if (@(Get-Service -Name $services -ErrorAction SilentlyContinue).Count -or
    (@($hubInstall, $alarmInstall, $scadaInstall, $hubData, $alarmData) | Where-Object { Test-Path -LiteralPath $_ }) -or
    (Get-NetTCPConnection -State Listen -LocalPort 8722,8723,8725,8726 -ErrorAction SilentlyContinue)) {
    throw 'Restore the clean checkpoint before installing the isolated Hub and alarm server.'
}

$manifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'payload.json') -Raw | ConvertFrom-Json
function Assert-HubKitHash([string]$Path, [string]$Expected) {
    if ((Get-FileHash -LiteralPath $Path).Hash -ne $Expected) { throw "SHA-256 mismatch: $Path" }
}
function Install-HubKitSetup([string]$Name) {
    $path = Join-Path $PSScriptRoot $Name
    Assert-HubKitHash $path $manifest.$Name
    $proc = Start-Process -FilePath $path -ArgumentList '/S' -WindowStyle Hidden -PassThru
    try {
        if (!$proc.WaitForExit(300000)) { throw "Setup is still running: $Name" }
        if ($proc.ExitCode -ne 0) { throw "Setup failed: $Name ($($proc.ExitCode))" }
    } finally { $proc.Dispose() }
}
Install-HubKitSetup 'hub-setup.exe'
Install-HubKitSetup 'scada-setup.exe'
$hubExe = Join-Path $hubInstall 'banto-hub.exe'
$hubElev = Join-Path $hubInstall 'banto-hub-elev.exe'
Assert-HubKitHash $hubExe $manifest.hub
Assert-HubKitHash (Join-Path $alarmInstall 'banto-alarm-server.exe') $manifest.alarm
if ((Get-Service BantoAlarmServer).Status -ne 'Stopped' -or
    (Test-Path -LiteralPath (Join-Path $alarmData 'banto-alarm-server.toml'))) {
    throw 'Expected the bundled alarm server to be stopped and unconfigured.'
}

Stop-Service BantoHub
(Get-Service BantoHub).WaitForStatus('Stopped', [TimeSpan]::FromSeconds(60))
$secret = Read-Host 'Set a new password for the isolated Hub administrator i8admin' -AsSecureString
$credential = [pscredential]::new('i8admin', $secret)
$bytes = [Text.Encoding]::UTF8.GetBytes($credential.GetNetworkCredential().Password)
$start = [Diagnostics.ProcessStartInfo]::new($hubExe, 'create-admin --username i8admin')
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.RedirectStandardInput = $true
try {
    if ($bytes.Length -eq 0 -or $bytes -contains 10 -or $bytes -contains 13) { throw 'Enter a single nonempty password line.' }
    $proc = [Diagnostics.Process]::Start($start)
    try {
        $stdin = $proc.StandardInput.BaseStream
        $stdin.Write($bytes, 0, $bytes.Length)
        $stdin.WriteByte(10)
        $proc.StandardInput.Close()
        if (!$proc.WaitForExit(60000) -or $proc.ExitCode -ne 0) { throw 'Hub create-admin failed.' }
    } finally { $proc.Dispose() }
} finally {
    [Array]::Clear($bytes, 0, $bytes.Length)
    $secret.Dispose()
}
foreach ($action in 'prepare-hub-tls','prepare-identity') {
    & $hubElev $action | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "Hub $action failed ($LASTEXITCODE)." }
}
Start-Service BantoHub
$until = [DateTime]::UtcNow.AddSeconds(60)
do {
    $hub = Get-CimInstance Win32_Service -Filter "Name='BantoHub'"
    if ($hub.State -eq 'Running' -and $hub.ProcessId -and
        (Get-NetTCPConnection -OwningProcess $hub.ProcessId -State Listen -LocalAddress 127.0.0.1 -LocalPort 8723 -ErrorAction SilentlyContinue)) {
        Write-Output 'PASS Hub and bundled alarm installed, isolated administrator created and Hub TLS listener ready'
        return
    }
    Start-Sleep -Milliseconds 500
} while ([DateTime]::UtcNow -lt $until)
throw 'Hub TLS listener did not start.'
