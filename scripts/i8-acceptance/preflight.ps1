# Windows PowerShell 5.1 or PowerShell 7. Metadata only: no config, credentials, DB or HTTP reads.
# The default locations do not establish which paths a running host actually uses.
[CmdletBinding()]
param([switch]$RequireEmptyHub, [switch]$RequireEmptyGuest)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ([Environment]::OSVersion.Platform -ne 'Win32NT') { throw 'Requires Windows' }

function Get-I8PathState([string]$Base, [string]$Relative) {
    if (!$Base) { return 'unknown' }
    $path = $Base
    foreach ($part in $Relative.Split('/')) {
        $path = Join-Path $path $part
        try {
            $attributes = [IO.File]::GetAttributes($path)
        } catch [IO.FileNotFoundException], [IO.DirectoryNotFoundException] {
            return 'absent'
        } catch [UnauthorizedAccessException] {
            return 'access-denied'
        } catch {
            return 'unknown'
        }
        if ($attributes -band [IO.FileAttributes]::ReparsePoint) { return 'reparse-point' }
    }
    if ($attributes -band [IO.FileAttributes]::Directory) { return 'directory' }
    return 'file'
}

function Assert-I8EmptyHub([object[]]$Inventory, [switch]$Guest, [switch]$Registered) {
    # This is a prerequisite for a fresh test installation only.
    $expected = @{
        'BantoHub' = 'absent'
        'Service/BantoHub' = 'not-registered'
        'TCP/8722' = 'no-listener'
        'TCP/8723' = 'no-listener'
    }
    if ($Registered) {
        $expected['BantoHub'] = 'directory'
        $expected['Service/BantoHub'] = 'Stopped'
        $expected['BantoHub/profiles/default'] = 'directory'
        $expected['BantoHub/profiles/default/config/banto-hub.sqlite3'] = 'absent'
        $expected['BantoHub/identity'] = 'absent'
        $expected['BantoHub/tls'] = 'absent'
    }
    if ($Guest) {
        $expected['BantoAlarmServer'] = 'absent'
        $expected['Service/BantoAlarmServer'] = 'not-registered'
        $expected['temp-scada'] = 'absent'
        foreach ($port in 8725, 8726, 8731, 8740) { $expected["TCP/$port"] = 'no-listener' }
    }
    foreach ($key in $expected.Keys) {
        $rows = @($Inventory | Where-Object { $_.Item -eq $key })
        if ($rows.Count -ne 1 -or $rows[0].State -ne $expected[$key]) {
            throw "Fresh Hub prerequisite failed at $key"
        }
    }
}

function Get-I8Inventory {
    $machine = [Environment]::GetFolderPath('CommonApplicationData')
    $local = [Environment]::GetFolderPath('LocalApplicationData')
    $targets = [ordered]@{
        Hub = @('BantoHub', 'BantoHub/profiles/default', 'BantoHub/profiles/default/config/banto-hub.sqlite3',
                'BantoHub/profiles/default/data', 'BantoHub/tls', 'BantoHub/tls/hub-cert.pem',
                'BantoHub/tls/hub-key.pem', 'BantoHub/identity', 'BantoHub/identity/public-keys.json',
                'BantoHub/identity/issuer-secrets.jsonl')
        Alarm = @('BantoAlarmServer', 'BantoAlarmServer/banto-alarm-server.toml',
                  'BantoAlarmServer/alarm-server.db', 'BantoAlarmServer/identity.json',
                  'BantoAlarmServer/tls/alarm-server.crt', 'BantoAlarmServer/tls/alarm-server.key')
        Scada = @('temp-scada', 'temp-scada/scada-auth.sqlite3', 'temp-scada/operations.db',
                  'temp-scada/server/service.json', 'temp-scada/server/scada-identity.json')
    }
    foreach ($group in $targets.Keys) {
        $base = if ($group -eq 'Scada') { $local } else { $machine }
        foreach ($relative in $targets[$group]) {
            [pscustomobject]@{ Item = $relative; State = Get-I8PathState $base $relative }
        }
    }

    $services = @(Get-CimInstance Win32_Service -Filter "Name='BantoHub' OR Name='BantoAlarmServer'" -Property Name,State)
    foreach ($name in 'BantoHub', 'BantoAlarmServer') {
        $state = 'not-registered'
        foreach ($service in $services) {
            if ($service.Name -eq $name) { $state = $service.State }
        }
        [pscustomobject]@{ Item = "Service/$name"; State = $state }
    }
    $listeners = [Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties().GetActiveTcpListeners()
    foreach ($port in 8722, 8723, 8725, 8726, 8731, 8740) {
        $state = if ($listeners.Port -contains $port) { 'listening' } else { 'no-listener' }
        [pscustomobject]@{ Item = "TCP/$port"; State = $state }
    }
}

# Dot-sourcing exposes the checks to fixture tests without querying Windows.
if ($MyInvocation.InvocationName -eq '.') { return }
$inventory = @(Get-I8Inventory)
$inventory
if ($RequireEmptyHub -or $RequireEmptyGuest) { Assert-I8EmptyHub $inventory -Guest:$RequireEmptyGuest }
