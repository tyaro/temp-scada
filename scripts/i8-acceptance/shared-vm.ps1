# Windows PowerShell, PowerShell Direct to the isolated test guest only.
param([Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{32}$')][string]$RunId,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{64}$')][string]$Hash,
    [Parameter(Mandatory)][ValidateSet('Start','Finish')][string]$Mode,
    [Parameter(Mandatory)][PSCredential]$Credential, [switch]$Viewer, [switch]$ActiveAck, [switch]$Mixed, [switch]$BuzzerTrace, [switch]$Reconnect, [switch]$Personal, [switch]$Pending,
    [ValidatePattern('^[0-9a-f]{64}$')][string]$RuntimeHash)
$ErrorActionPreference='Stop'
if ($Pending -and (!$RuntimeHash -or $Personal -or $Reconnect -or $Viewer -or $Mixed -or $ActiveAck)) { throw 'Check pending mode' }
if ($Personal -and (!$RuntimeHash -or $Reconnect -or $Viewer -or $Mixed -or $ActiveAck)) { throw 'Check personal mode' }
if ($Reconnect -and (!$RuntimeHash -or $Viewer -or $Mixed -or $ActiveAck)) { throw 'Check reconnect mode' }
if ($BuzzerTrace -and !$Mixed) { throw "Trace only applies to mixed test" }
if ($Mixed -and (!$RuntimeHash -or $ActiveAck -or $Viewer)) { throw "Check mixed mode" }
if ($ActiveAck -and (!$RuntimeHash -or $Viewer)) { throw 'Use -ActiveAck only with RuntimeHash and without Viewer' }
$vm='temp-scada-B'
$dir='C:\Program Files\Banto-I8-4f0ce6dd-e1db6098'
$repo=(Resolve-Path "$PSScriptRoot\..\..").Path
$file="$repo\target\i8-acceptance\target\x86_64-pc-windows-msvc\debug\i8-guest.exe"
$desktopHash='4e4dde36d2816479439d45e433b22336a2e0a449a4f1a5be014171d64f1cf3e1'
$release="$repo\apps\banto-scada\src-tauri\target\release\banto-scada-desktop.exe"
if ($BuzzerTrace) { $release="$repo\target\i8-trace-runtime.exe" }
$newExe="$dir\i8-runtime-$RunId.exe"
if ($RuntimeHash -and ($Viewer -or ($Mode -eq 'Start' -and (Get-FileHash -LiteralPath $release).Hash -ne $RuntimeHash))) { throw 'Check new Runtime' }
if ($env:COMPUTERNAME -ne 'MSI-A13' -or (Get-FileHash -LiteralPath $file).Hash -ne $Hash -or
    (Get-Process banto-scada-desktop -ErrorAction SilentlyContinue)) { throw 'Check MSI host, build and applications' }
$nic=@(Get-VMNetworkAdapter -VMName $vm)
if ($nic.Count -ne 1 -or $nic[0].SwitchName -ne 'Default Switch') { throw 'Unexpected network' }
$local=@((Get-NetIPAddress -InterfaceAlias 'vEthernet (Default Switch)' -AddressFamily IPv4).IPAddress)
$remote=@($nic[0].IPAddresses | Where-Object { $_ -match '^\d+\.\d+\.\d+\.\d+$' })
if ($local.Count -ne 1 -or $remote.Count -ne 1) { throw 'Expected unique IPv4 addresses' }
$client=$local[0]
$ip=$remote[0]
$dest="$dir\i8-$RunId.exe"
$common="$RunId $ip $client"
$session=New-PSSession -VMName $vm -Credential $Credential
$peer=$null
$copied=$false
try {
    if ($Mode -eq 'Start') {
        Invoke-Command -Session $session -FilePath "$PSScriptRoot\probe-hub.ps1" -ArgumentList $dir,$true
    }
    Invoke-Command -Session $session -ArgumentList $dir,$dest,$RunId,$ip,$client,$desktopHash,$Mode,([bool]$Viewer),$RuntimeHash,$newExe,([bool]$ActiveAck),([bool]$Mixed),([bool]$Reconnect),([bool]$Personal) -ScriptBlock {
        param($dir,$dest,$id,$ip,$client,$desktopHash,$mode,$viewer,$newHash,$newExe,$activeAck,$mixed,$reconnect,$personal)
        $global:ErrorActionPreference='Stop'
        $global:desktop="$dir\banto-scada-desktop.exe"
        $global:helper=$dest
        $global:folder=$dir
        $global:rule="I8-$id"
        $global:bind=$ip
        $global:sourceIp=$client
        $global:options="$id $ip $client"
        if ($viewer) { $global:options+=' viewer' }
        if ($env:COMPUTERNAME -eq 'MSI-A13' -or $env:LOCALAPPDATA -ne [Environment]::GetFolderPath('LocalApplicationData') -or
            (Get-Process banto-scada-desktop -ErrorAction SilentlyContinue) -or
            (Test-Path -LiteralPath $dest) -or ((Get-Item -LiteralPath $dir).Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Check guest profile and files' }
        if ($newHash) {
            if ($reconnect) { $global:options+=" reconnect" } elseif ($mixed) { $global:options+=" mixed" } elseif ($activeAck) { $global:options+=' active' } elseif (!$personal) { $global:options+=' dual' }
            $global:desktop=$newExe
            if ((Get-Process -Name "i8-runtime-*" -ErrorAction SilentlyContinue) -or
                ($mode -eq 'Start' -and (Test-Path -LiteralPath $desktop))) { throw 'Check staged Runtime' }
        }
        if ($mode -eq 'Start') {
            $ifIndex=(Get-NetIPAddress -IPAddress $ip).InterfaceIndex
            if (!(Get-NetRoute -InterfaceIndex $ifIndex -DestinationPrefix '0.0.0.0/0' -NextHop $client) -or
                (Get-FileHash -LiteralPath "$dir\banto-scada-desktop.exe").Hash -ne $desktopHash -or
                (Get-NetTCPConnection -LocalPort 18735 -State Listen -ErrorAction SilentlyContinue) -or
                (Get-NetFirewallRule -Name "$rule-*" -ErrorAction SilentlyContinue) -or (Test-Path "$dir\i8-$id.json")) { throw 'Check guest network and release' }
        }
        function global:Open-I8Port($suffix,$program) {
            $name="$rule-$suffix"
            New-NetFirewallRule -Name $name -DisplayName $name -Direction Inbound -Action Allow -Protocol TCP -LocalAddress $bind -RemoteAddress $sourceIp -LocalPort 18735 -Program $program -Profile Any | Out-Null
        }
        function global:Close-I8Port($suffix) {
            $name="$rule-$suffix"
            if (Get-NetFirewallRule -Name $name -ErrorAction SilentlyContinue) { Remove-NetFirewallRule -Name $name }
            if (Get-NetFirewallRule -Name $name -ErrorAction SilentlyContinue) { throw 'Rule remains' }
        }
        function global:Start-I8Process($verb) {
            $p=New-Object Diagnostics.Process
            $p.StartInfo.FileName=$helper
            $p.StartInfo.WorkingDirectory=$folder
            $p.StartInfo.Arguments="$verb $options"
            $p.StartInfo.UseShellExecute=$false
            $p.StartInfo.RedirectStandardInput=$true
            $p.StartInfo.RedirectStandardOutput=$true
            $p.StartInfo.CreateNoWindow=$true
            if (!$p.Start()) { throw 'Guest helper failed' }
            $p
        }
        function global:Read-I8Reply {
            $line=$server.StandardOutput.ReadLineAsync()
            if (!$line.Wait(20000)) { throw 'Guest timeout' }
            $line.Result
        }
    }
    Copy-Item -LiteralPath $file -Destination $dest -ToSession $session
    $copied=$true
    Invoke-Command -Session $session -ArgumentList $Hash -ScriptBlock {
        param($hash)
        if ((Get-FileHash -LiteralPath $helper).Hash -ne $hash) { throw 'Guest hash mismatch' }
    }
    if ($Mode -eq 'Finish') {
        $lines=Invoke-Command -Session $session -ArgumentList ([bool]$Pending) -ScriptBlock {
            param($pending)
            Close-I8Port desktop
            Close-I8Port helper
            foreach ($verb in 'audit','undo') {
                if ($pending -and $verb -eq 'audit') { continue }
                $p=Start-I8Process $verb
                if (!$p.WaitForExit(25000)) { $p.Kill(); if ($verb -eq 'undo') { throw 'Undo timeout' } }
                $output=$p.StandardOutput.ReadToEnd().Trim()
                if ($verb -eq 'audit' -and $p.ExitCode -ne 0) { "FAIL audit: $output" } else { $output }
                if ($verb -eq 'undo' -and $p.ExitCode -ne 0) { throw 'Check guest rollback' }
            }
            if (Get-NetTCPConnection -LocalPort 18735 -State Listen -ErrorAction SilentlyContinue) { throw 'Listener remains' }
            'PASS rules and listener absent'
        }
        $lines
        if (($lines -join ' ') -match 'REVOKED ([a-f0-9-]{36})') {
            Push-Location $repo
            try {
                & $file forget $RunId $ip $client $Matches[1]
                if ($LASTEXITCODE) { throw 'Check temporary terminal credential' }
            } finally { Pop-Location }
        }
        if ($RuntimeHash) {
            Invoke-Command -Session $session -ArgumentList $RuntimeHash -ScriptBlock {
                param($expected)
                if (Test-Path -LiteralPath $desktop) {
                    if ((Get-FileHash -LiteralPath $desktop).Hash -ne $expected) { throw 'Check staged Runtime' }
                    Remove-Item -LiteralPath $desktop -ErrorAction Stop
                    if (Test-Path -LiteralPath $desktop) { throw 'Staged Runtime remains' }
                    'PASS staged Runtime removed'
                }
            }
        }
        if ($BuzzerTrace) {
            # Collect only this run's two test logs, after revocation and listener teardown.
            $guestTrace=Invoke-Command -Session $session -ArgumentList $RunId -ScriptBlock {
                param($rid)
                $path="$env:LOCALAPPDATA\temp-scada\i8-buzzer-$rid.log"
                $item=Get-Item -LiteralPath $path
                if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $item.Length -gt 2MB) {throw 'Unexpected trace'}
                [pscustomobject]@{Path=$path;Hash=(Get-FileHash -LiteralPath $path).Hash}
            }
            $copy="$repo\target\i8-vm-$RunId.log"
            if (Test-Path -LiteralPath $copy) { throw 'Existing trace' }
            Copy-Item -FromSession $session -LiteralPath $guestTrace.Path -Destination $copy
            if ((Get-FileHash -LiteralPath $copy).Hash -ne $guestTrace.Hash) {throw 'Trace copy mismatch'}
            Invoke-Command -Session $session -ArgumentList $RunId,$guestTrace.Hash -ScriptBlock {
                param($rid,$expectedHash)
                $path="$env:LOCALAPPDATA\temp-scada\i8-buzzer-$rid.log"
                if ((Get-FileHash -LiteralPath $path).Hash -ne $expectedHash) {throw 'Trace changed'}
                Remove-Item -LiteralPath $path -ErrorAction Stop
                'PASS guest trace collected'
            }
        }
        $expected=if ($Pending) {'PASS listener restored'} elseif ($Reconnect) {'PASS reconnect ack [0-9]+'} elseif ($Mixed) {'PASS mixed history'} elseif ($ActiveAck) { 'PASS active ACK before recovery, terminals and occurrences' } elseif ($RuntimeHash -and !$Personal) { 'PASS dual ACK, terminals and occurrences' } elseif ($Viewer) { 'PASS viewer ACK, terminal and occurrence' } else { 'PASS personal ACK, terminal and occurrence' }
        if (($lines -join ' ') -notmatch $expected) { throw 'Review guest audit' }
        return
    }
    if ($RuntimeHash) {
        Copy-Item -LiteralPath $release -Destination $newExe -ToSession $session
        Invoke-Command -Session $session -ArgumentList $RuntimeHash -ScriptBlock {
            param($expected)
            if ((Get-FileHash -LiteralPath $desktop).Hash -ne $expected) { throw 'Runtime hash mismatch' }
            'PASS staged Runtime hash'
        }
    }
    $ready=Invoke-Command -Session $session -ScriptBlock {
        Open-I8Port helper $helper
        $global:server=Start-I8Process serve
        Read-I8Reply
    }
    if ($ready -notmatch '^READY ([0-9a-f-]{36}) ([a-f0-9:]+)$') { throw "Guest readiness: $ready" }
    $peer=New-Object Diagnostics.Process
    $peer.StartInfo.FileName=$file
    $peer.StartInfo.WorkingDirectory=$repo
    $peer.StartInfo.Arguments="peer $common $($Matches[1]) $($Matches[2])"
    if ($Mixed) { $peer.StartInfo.Arguments+=' mixed' } elseif ($ActiveAck) { $peer.StartInfo.Arguments+=' active' }
    $peer.StartInfo.UseShellExecute=$false
    $peer.StartInfo.RedirectStandardInput=$true
    $peer.StartInfo.RedirectStandardOutput=$true
    $peer.StartInfo.CreateNoWindow=$true
    if (!$peer.Start()) { throw 'Peer failed' }
    $line=$peer.StandardOutput.ReadLineAsync()
    if (!$line.Wait(20000) -or $line.Result -notmatch '^PAIR ([0-9]{6})$') { throw "Peer handshake: $($line.Status)" }
    $reply=Invoke-Command -Session $session -ArgumentList $Matches[1] -ScriptBlock {
        param($number)
        $server.StandardInput.WriteLine($number)
        Read-I8Reply
    }
    if ($reply -ne 'APPROVED') { throw "Approval failed: $reply" }
    $peer.StandardInput.WriteLine('confirm')
    if (!$peer.WaitForExit(25000)) { throw 'Peer storage timeout' }
    $stored=$peer.StandardOutput.ReadToEnd().Trim()
    if ($stored -notmatch '^STORED ([0-9a-f-]{36})$') { throw "Storage failed: $stored" }
    Invoke-Command -Session $session -ArgumentList $Matches[1],([bool]$Pending) -ScriptBlock {
        param($tid,$pending)
        $server.StandardInput.WriteLine($tid)
        if ((Read-I8Reply) -ne 'PASS pairing' -or !$server.WaitForExit(10000)) { throw 'Pairing incomplete' }
        Close-I8Port helper
        'PASS pairing'
        Open-I8Port desktop $desktop
        $project="$env:LOCALAPPDATA\temp-scada\I8-runtime.project.json"
        if ($options -like '* mixed') { $project="$env:LOCALAPPDATA\temp-scada\I8-mixed.project.json" }
        $action=New-ScheduledTaskAction -Execute $desktop -WorkingDirectory $folder -Argument ('--runtime "'+$project+'"')
        $principal=New-ScheduledTaskPrincipal -UserId ([Security.Principal.WindowsIdentity]::GetCurrent().Name) -LogonType Interactive -RunLevel Limited
        $settings=New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
        Register-ScheduledTask -TaskName $rule -Action $action -Principal $principal -Settings $settings | Out-Null
        try {
            if ($pending) {
                $service=Get-Service -Name BantoAlarmServer -ErrorAction Stop
                if ($service.Status -ne 'Running') { throw 'Check test alarm service' }
                Stop-Service -InputObject $service -ErrorAction Stop
                'PASS alarm stopped before Runtime'
            }
            Start-ScheduledTask -TaskName $rule
            for ($n=0;$n -lt 60;$n++) {
                Start-Sleep -Milliseconds 500
                $tcp=Get-NetTCPConnection -LocalPort 18735 -State Listen -LocalAddress $bind -ErrorAction SilentlyContinue
                if ($tcp -and (Get-Process -Id $tcp.OwningProcess).Path -eq $desktop) {
                    'PASS guest Runtime listening'
                    if ($pending) { Start-Sleep -Seconds 60 }
                    return
                }
            }
            throw 'Guest Runtime not listening'
        } finally {
            try {
                if ($pending -and $service) {
                    $service.Refresh()
                    if ($service.Status -ne 'Running') { Start-Service -InputObject $service -ErrorAction Stop }
                    $service.WaitForStatus('Running',[TimeSpan]::FromSeconds(20))
                    'PASS alarm service running'
                }
            } finally {
                Unregister-ScheduledTask -TaskName $rule -Confirm:$false
            }
            if (Get-ScheduledTask -TaskName $rule -ErrorAction SilentlyContinue) { throw 'Task remains' }
            'PASS task removed'
        }
    }
} finally {
    if ($peer -and !$peer.HasExited) { $peer.StandardInput.Close(); if (!$peer.WaitForExit(5000)) { $peer.Kill() } }
    try {
        if ($copied) {
            Invoke-Command -Session $session -ArgumentList $Hash -ScriptBlock {
                param($hash)
                if ($server -and !$server.HasExited) { $server.StandardInput.Close(); if (!$server.WaitForExit(5000)) { $server.Kill(); $server.WaitForExit() } }
                Close-I8Port helper
                if ((Get-FileHash -LiteralPath $helper).Hash -eq $hash) { Remove-Item -LiteralPath $helper }
                if (Test-Path -LiteralPath $helper) { throw 'Check guest helper' }
                'PASS helper removed'
            }
        }
    } finally { Remove-PSSession $session }
}
