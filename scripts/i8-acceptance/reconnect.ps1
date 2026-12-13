# Interactive Windows PowerShell on MSI-A13. Launch the client separately without elevation.
param([switch]$RestartAlarm, [switch]$AfterLogout, [switch]$Pending, [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{32}$')][string]$RunId,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{64}$')][string]$Hash,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{64}$')][string]$RuntimeHash)
$ErrorActionPreference='Stop'
$repo=(Resolve-Path "$PSScriptRoot\..\..").Path
Set-Location $repo
if (($RestartAlarm -and $AfterLogout) -or ($Pending -and ($RestartAlarm -or $AfterLogout))) { throw 'Choose one scenario' }
$case=if ($Pending) {'bh'} elseif ($AfterLogout) {'bg'} elseif ($RestartAlarm) {'bf'} else {'bd'}
$log="$repo\target\i8-$case-$RunId.log"
function Write-I8Result($line) {
    $line | Tee-Object -FilePath $log -Append
}
function Get-I8Client {
    $address=@((Get-VMNetworkAdapter -VMName temp-scada-B).IPAddresses | Where-Object { $_ -match '^\d+\.\d+\.\d+\.\d+$' })
    if ($address.Count -ne 1) { throw 'Check VM address' }
    $tcp=Get-NetTCPConnection -RemotePort 18735 -RemoteAddress $address[0] -State Established -ErrorAction SilentlyContinue
    $ids=@($tcp.OwningProcess | Sort-Object -Unique)
    if ($tcp -and $ids.Count -eq 1) {
        $client=Get-Process -Id $ids[0]
        if ($client.Path -ne "$repo\apps\banto-scada\src-tauri\target\release\banto-scada-desktop.exe") { throw 'Unexpected client' }
        return $client
    }
}
try {
    if ((Get-VM -Name temp-scada-B).State -ne 'Running' -or
        (Get-VMSnapshot -VMName temp-scada-B -Name before-I8-20261213).State -ne 'Off') { throw 'Check VM' }
    $guest=Get-Credential -Message 'temp-scada-B Windows sign-in (PowerShell Direct)'
    if (!$guest) { throw 'Cancelled' }
    if (!$Pending) {
        $hub=Get-Credential -UserName i8admin -Message 'Test Hub i8admin'
        if (!$hub -or $hub.UserName -ne 'i8admin') { throw 'Expected test Hub user' }
    }
    $params=@{Hash=$Hash;RuntimeHash=$RuntimeHash;RunId=$RunId}
    if ($Pending) { $params.Pending=$true } elseif ($RestartAlarm) { $params.Personal=$true } else { $params.Reconnect=$true }
    & "$PSScriptRoot\shared-vm.ps1" @params -Mode Start -Credential $guest | ForEach-Object { Write-I8Result $_ }
    $cycleFailed=$false
    Write-I8Result 'READY'
    try {
        for ($n=0;$n -lt 300;$n++) {
            $peer=Get-I8Client
            if ($peer) { break }
            Start-Sleep -Seconds 1
        }
        if (!$peer) { throw 'No initial connection' }
        Write-I8Result "CONNECTED $($peer.Id)"
        if ($Pending) {
            Write-I8Result 'Check both displays and recheck on VM if still pending'
        } elseif ($AfterLogout) {
            if ((Read-Host 'Log in as i8admin on MSI, log out, then enter 1. Check history before ACK') -ne '1') { throw 'Skipped' }
            if ($peer.HasExited -or (Get-I8Client).Id -ne $peer.Id) { throw 'Check client after logout' }
            $g=[pscredential]::new($guest.UserName,$guest.Password.Copy())
            $cycle=@()
            & "$PSScriptRoot\accept-vm.ps1" -Hash $Hash -RuntimeHash $RuntimeHash -RunId $RunId -Mode cycle -GuestCredential $g -HubCredential $hub | ForEach-Object { $cycle+=$_; Write-I8Result $_ }
            if ($cycle -notcontains 'PASS connected Runtime signal cycle' -or $peer.HasExited -or (Get-I8Client).Id -ne $peer.Id) { throw 'Check logout cycle' }
            Write-I8Result "AFTER LOGOUT $($peer.Id)"
        } elseif ($RestartAlarm) {
            if ((Read-Host 'Log in as i8admin on MSI. Enter 1 for trip, return and alarm service restart. Do not ACK yet') -ne '1') { throw 'Skipped' }
            $g=[pscredential]::new($guest.UserName,$guest.Password.Copy())
            $cycle=@()
            & "$PSScriptRoot\accept-vm.ps1" -RunId $RunId -Hash $Hash -RuntimeHash $RuntimeHash -Mode restart -GuestCredential $g -HubCredential $hub | ForEach-Object { $cycle+=$_; Write-I8Result $_ }
            if ($cycle -notcontains 'PASS alarm restarted on loopback' -or $peer.HasExited -or (Get-I8Client).Id -ne $peer.Id) { throw 'Check restart' }
            Write-I8Result "RESTARTED $($peer.Id)"
        } else {
            if ((Read-Host 'Close VM Runtime only. After disconnect, enter 1 to run one cycle') -ne '1') { throw 'Skipped' }
            if ($peer.HasExited -or (Get-I8Client)) { throw 'Check client and outage' }
            Write-I8Result 'PASS same client offline'
            $g=[pscredential]::new($guest.UserName,$guest.Password.Copy())
            $cycle=@()
            & "$PSScriptRoot\accept-vm.ps1" @params -Mode closed -GuestCredential $g -HubCredential $hub | ForEach-Object { $cycle+=$_; Write-I8Result $_ }
            $seq=@($cycle -match '^PASS closed return [0-9]+$')
            if ($seq.Count -ne 1 -or $peer.HasExited -or (Get-I8Client).Id -ne $peer.Id) { throw 'Check reconnect' }
            $number=($seq[0] -split ' ')[-1]
            Write-I8Result "RECONNECTED $($peer.Id)"
        }
    } catch {
        $cycleFailed=$true
        Write-I8Result ("CYCLE ERROR "+$_.Exception.Message+" "+$_.InvocationInfo.ScriptLineNumber)
    }
    do { $end=Read-Host 'Close both test Runtimes (MSI first), then enter F to clean up' } until ($end -eq 'F')
    $audit=@()
    & "$PSScriptRoot\shared-vm.ps1" @params -Mode Finish -Credential $guest | ForEach-Object { $audit+=$_; Write-I8Result $_ }
    if ($cycleFailed) { throw 'Cycle failed before cleanup' }
    if (!$Pending -and !$RestartAlarm -and !$AfterLogout -and (!$number -or ($audit -join ' ') -notmatch "PASS reconnect ack $number\b")) { throw 'Check occurrence' }
    Write-I8Result 'FINISHED'
} catch {
    Write-I8Result ("ERROR "+$_.Exception.Message+" "+$_.InvocationInfo.ScriptLineNumber)
} finally {
    if ($guest) { $guest.Password.Dispose() }
    if ($hub) { $hub.Password.Dispose() }
}
