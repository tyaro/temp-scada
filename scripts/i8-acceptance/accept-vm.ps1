# Elevated Windows PowerShell on MSI-A13. Fresh I8 guest only.
param([Parameter(Mandatory)][ValidatePattern('^[0-9A-F]{64}$')][string]$Hash,
    [ValidateSet('initial','resume','verify','desktop','restart','cycle','mixon','mixoff','mixcycle','conflict','closed','closedcheck','hubgap')][string]$Mode='initial',
    [switch]$Reconnect, [PSCredential]$GuestCredential, [PSCredential]$HubCredential,
    [ValidatePattern('^[0-9a-f]{32}$')][string]$RunId,
    [ValidatePattern('^[0-9a-f]{64}$')][string]$RuntimeHash)
$ErrorActionPreference='Stop'
if ($env:COMPUTERNAME -ne 'MSI-A13') { throw 'Wrong host' }
$vm=Get-VM -Name 'temp-scada-B'
if ($vm.State -ne 'Running' -or (Get-VMSnapshot -VM $vm -Name 'before-I8-20261213').State -ne 'Off') { throw 'Check guest' }
$file=(Resolve-Path "$PSScriptRoot\..\..\target\i8-acceptance\target\x86_64-pc-windows-msvc\debug\i8-guest.exe").Path
if ((Get-FileHash -LiteralPath $file).Hash -ne $Hash) { throw 'Build changed' }
$dir='C:\Program Files\Banto-I8-4f0ce6dd-e1db6098'
$dest=Join-Path $dir "i8-$Hash.exe"
$closed=$Mode -in 'closed','closedcheck'
if ($Reconnect -and !$closed) { throw 'Reconnect requires closed or closedcheck' }
if ($closed -or $Mode -in 'hubgap','restart') {
    $release=(Resolve-Path "$PSScriptRoot/../../apps/banto-scada/src-tauri/target/release/banto-scada-desktop.exe").Path
    if (!$RunId -or !$RuntimeHash -or (Get-FileHash -LiteralPath $release).Hash -ne $RuntimeHash) { throw 'Check closed Runtime build' }
    $staged=Join-Path $dir "i8-runtime-$RunId.exe"
}
if (($RunId -or $RuntimeHash) -and (!$RunId -or !$RuntimeHash -or $Mode -notin 'restart','cycle','mixcycle','closed','closedcheck','hubgap')) { throw 'Expected Runtime cycle' }
$cred=$GuestCredential
if (!$cred) { $cred=Get-Credential -Message 'PowerShell Direct: temp-scada-B Windows account' }
if (!$cred) { throw 'Cancelled' }
$session=$null
$admin=$null
try {
    $session=New-PSSession -VMName $vm.Name -Credential $cred
    Invoke-Command -Session $session -FilePath "$PSScriptRoot\probe-hub.ps1" -ArgumentList $dir,($Mode -ne 'initial')
    Invoke-Command -Session $session -ArgumentList $dir,$dest,$Mode -ScriptBlock {
        param($dir,$dest,$mode)
        $ErrorActionPreference='Stop'
        if ($env:ProgramData -ne 'C:\ProgramData' -or $env:LOCALAPPDATA -ne [Environment]::GetFolderPath('LocalApplicationData')) { throw 'Unexpected profile' }
        $alarm='C:\ProgramData\BantoAlarmServer'
        foreach ($path in $dir,$alarm) {
            $item=Get-Item -LiteralPath $path -Force
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected link' }
            $acl=Get-Acl -LiteralPath $path
            $sid=[Security.Principal.SecurityIdentifier]
            $trusted=@('S-1-5-18','S-1-5-32-544','S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
            if ($acl.GetOwner($sid).Value -notin $trusted) { throw 'Unexpected owner' }
            foreach ($rule in $acl.GetAccessRules($true,$true,$sid)) {
                if ($rule.IdentityReference.Value -eq 'S-1-3-0' -and ($rule.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly)) { continue }
                if ($rule.AccessControlType -ne 'Allow' -or $rule.IdentityReference.Value -in $trusted) { continue }
                if ($path -eq $alarm -or ($rule.FileSystemRights -band [Security.AccessControl.FileSystemRights]'Write,Delete,DeleteSubdirectoriesAndFiles,ChangePermissions,TakeOwnership')) { throw 'Unexpected access' }
            }
        }
        if (Test-Path -LiteralPath $dest) { throw 'Helper exists' }
        if ($mode -eq 'initial' -and ((Test-Path -LiteralPath "$env:LOCALAPPDATA\temp-scada") -or
            (Get-ChildItem -Force -LiteralPath $alarm -Recurse -File) -or
            (Get-NetTCPConnection -State Listen -LocalPort 8725 -ErrorAction SilentlyContinue))) { throw 'Expected fresh guest' }
        $manifest=Join-Path $dir 'SHA256SUMS.txt'
        if ((Get-FileHash -LiteralPath $manifest).Hash -ne '2C06FA1500FC8D2BDF32A99C616BF47A2F58ED17FF3F6AB27E07D5FDAA8346CE') { throw 'Unexpected bundle' }
        foreach ($line in Get-Content -LiteralPath $manifest) {
            if ($line -notmatch '^([0-9a-f]{64}) \*([\w.-]+)$') { throw 'Manifest entry' }
            if ((Get-FileHash -LiteralPath (Join-Path $dir $Matches[2])).Hash -ne $Matches[1]) { throw 'Bundle mismatch' }
        }
        'PASS guest files and permissions'
    }
    $admin=$HubCredential
    if (!$admin) { $admin=Get-Credential -UserName 'i8admin' -Message 'Existing test Hub password (i8admin)' }
    if (!$admin -or $admin.UserName -ne 'i8admin' -or !$admin.Password.Length) { throw 'Expected Hub administrator' }
    Copy-Item -LiteralPath $file -Destination $dest -ToSession $session
    $copied=$false
    try {
        if ($Mode -eq 'hubgap') {
            Invoke-Command -Session $session -FilePath "$PSScriptRoot/hub-gap.ps1"
        }
        if (($closed -or $Mode -eq 'hubgap') -and !$Reconnect) {
            Invoke-Command -Session $session -ArgumentList $staged -ScriptBlock {
                param($path)
                if (Test-Path -LiteralPath $path) { throw 'Runtime already staged' }
            }
            Copy-Item -LiteralPath $release -Destination $staged -ToSession $session
            $copied=$true
        }
        Invoke-Command -Session $session -ArgumentList $dir,$dest,$Hash,$admin,$Mode,$RunId,$RuntimeHash,([bool]$Reconnect) -ScriptBlock {
            param($dir,$dest,$hash,$admin,$mode,$run,$expected,$reconnect)
            $ErrorActionPreference='Stop'
            function Invoke-I8Guest([string]$mode) {
                if ((Get-FileHash -LiteralPath $dest).Hash -ne $hash) { throw 'Helper mismatch' }
                $p=New-Object Diagnostics.Process
                $p.StartInfo.FileName=$dest
                $p.StartInfo.Arguments=$mode
                $p.StartInfo.WorkingDirectory=$dir
                $p.StartInfo.UseShellExecute=$false
                $p.StartInfo.CreateNoWindow=$true
                $p.StartInfo.RedirectStandardInput=$true
                $p.StartInfo.RedirectStandardOutput=$true
                $p.StartInfo.RedirectStandardError=$true
                $bytes=[Text.Encoding]::UTF8.GetBytes($admin.GetNetworkCredential().Password)
                try {
                    if ($bytes -contains 10 -or $bytes -contains 13 -or !$p.Start()) { throw 'Guest start failed' }
                    $stdout=$p.StandardOutput.ReadToEndAsync()
                    $stderr=$p.StandardError.ReadToEndAsync()
                    $stream=$p.StandardInput.BaseStream
                    $stream.Write($bytes,0,$bytes.Length)
                    $stream.WriteByte(10)
                    $stream.Close()
                    $p.WaitForExit()
                    $lines=$stdout.Result -split '\r?\n'
                    $lines | Where-Object { $_ -match '^(PASS|FAIL|HTTP) [a-z0-9 /-]+$' }
                    if ($p.ExitCode -or $lines -match '^FAIL') { throw "Guest $mode failed ($($p.ExitCode))" }
                } finally {
                    [Array]::Clear($bytes,0,$bytes.Length)
                    $p.Dispose()
                }
            }
            if ($mode -eq 'initial') {
                Invoke-I8Guest 'setup'
                Start-Service -Name BantoAlarmServer
                $mode='ack'
            }
            $owner=(Get-CimInstance Win32_Service -Filter "Name='BantoAlarmServer'").ProcessId
            if (!$owner) { throw 'Alarm PID missing' }
            for ($n=0;$n -lt 40;$n++) {
                $tcp=@(Get-NetTCPConnection -State Listen -OwningProcess $owner -ErrorAction SilentlyContinue)
                if ($tcp.Count) { break }
                Start-Sleep -Milliseconds 500
            }
            if ($tcp.Count -ne 1 -or $tcp[0].LocalPort -ne 8725 -or $tcp[0].LocalAddress -ne '127.0.0.1') { throw 'Unexpected Alarm endpoint' }
            'PASS Alarm service loopback'
            if ($mode -in 'mixon','mixoff','conflict') {
                if (Get-Process -Name banto-scada-desktop,'i8-runtime-*' -ErrorAction SilentlyContinue) { throw 'Close test Runtime first' }
                Invoke-I8Guest $mode
                return
            }
            if ($mode -in 'restart','cycle','mixcycle') {
                $prefix=if ($mode -eq 'mixcycle') {'mix'} else {''}
                $name=if ($run) { "i8-runtime-$run" } else { 'banto-scada-desktop' }
                $runtime=Get-Process -Name $name
                if ($expected -and (Get-FileHash -LiteralPath "$dir\$name.exe").Hash -ne $expected) { throw 'Check Runtime hash' }
                $connections=Get-NetTCPConnection -State Established -LocalPort 18735 -OwningProcess $runtime.Id
                $gateway=(Get-NetRoute -DestinationPrefix '0.0.0.0/0').NextHop
                if (@($runtime).Count -ne 1 -or $runtime.Path -ne "$dir\$name.exe" -or
                    !$connections -or @($connections | Where-Object { $_.RemoteAddress -ne $gateway }).Count) {
                    throw 'Check both Runtime connections'
                }
                try {
                    Invoke-I8Guest ($prefix+'raise')
                    Start-Sleep -Seconds 30
                } finally {
                    Invoke-I8Guest ($prefix+'clear')
                }
                if ($runtime.HasExited) { throw 'Guest Runtime exited' }
                Get-NetTCPConnection -State Established -LocalPort 18735 -OwningProcess $runtime.Id -RemoteAddress $gateway | Out-Null
                if ($mode -eq 'restart') {
                    $service=Get-Service -Name BantoAlarmServer
                    if ($service.Status -ne 'Running' -or (Get-CimInstance Win32_Service -Filter "Name='BantoAlarmServer'").ProcessId -ne $owner) { throw 'Alarm service changed' }
                    try {
                        Stop-Service -InputObject $service -ErrorAction Stop
                        'PASS alarm stopped after return'
                        Start-Sleep -Seconds 15
                    } finally {
                        $service.Refresh()
                        if ($service.Status -ne 'Running') { Start-Service -InputObject $service -ErrorAction Stop }
                    }
                    $newPid=(Get-CimInstance Win32_Service -Filter "Name='BantoAlarmServer'").ProcessId
                    if (!$newPid -or $newPid -eq $owner) { throw 'Check new alarm process' }
                    for ($i=0;$i -lt 40;$i++) {
                        $listeners=@(Get-NetTCPConnection -State Listen -OwningProcess $newPid -ErrorAction SilentlyContinue)
                        if ($listeners.Count) { break }
                        Start-Sleep -Milliseconds 500
                    }
                    if ($listeners.Count -ne 1 -or $listeners[0].LocalAddress -ne '127.0.0.1' -or $listeners[0].LocalPort -ne 8725) { throw 'Check restarted endpoint' }
                    Get-NetTCPConnection -State Established -LocalPort 18735 -OwningProcess $runtime.Id -RemoteAddress $gateway | Out-Null
                    'PASS alarm restarted on loopback'
                }
                'PASS connected Runtime signal cycle'
                return
            }
            if ($mode -notin 'desktop','closed','closedcheck','hubgap') {
                Invoke-I8Guest $mode
                return
            }

            # Run the ordinary Release binary in the signed-in user's session.
            $identity=[Security.Principal.WindowsIdentity]::GetCurrent()
            $owners=@(Get-CimInstance Win32_Process -Filter "Name='explorer.exe'" | Where-Object {
                (Invoke-CimMethod -InputObject $_ -MethodName GetOwnerSid).Sid -eq $identity.User.Value
            })
            if ($owners.Count -ne 1 -or !$owners[0].SessionId) { throw 'Sign in to one guest desktop' }
            $exe=Join-Path $dir 'banto-scada-desktop.exe'
            $project=Join-Path $env:LOCALAPPDATA 'temp-scada\I8-runtime.project.json'
            if (Get-Process -Name banto-scada-desktop -ErrorAction SilentlyContinue) { throw 'Desktop already open' }
            if (!(Test-Path -LiteralPath "$env:ProgramFiles\Microsoft\EdgeWebView\Application") -and
                !(Test-Path -LiteralPath (Join-Path ${env:ProgramFiles(x86)} 'Microsoft\EdgeWebView\Application')) -and
                !(Test-Path -LiteralPath "$env:LOCALAPPDATA\Microsoft\EdgeWebView\Application")) { throw 'WebView2 not found' }
            $closed=$mode -in 'closed','closedcheck'
            if ($closed -or $mode -eq 'hubgap') {
                $exe=Join-Path $dir "i8-runtime-$run.exe"
                if ((Get-FileHash -LiteralPath $exe).Hash -ne $expected -or
                    (Get-Process -Name 'i8-runtime-*' -ErrorAction SilentlyContinue)) { throw 'Check staged Runtime and processes' }
                if ($reconnect) {
                    if ((Get-NetTCPConnection -State Listen -LocalPort 18735 -ErrorAction SilentlyContinue) -or
                        !(Get-NetFirewallRule -Name "I8-$run-desktop" -ErrorAction SilentlyContinue)) { throw 'Expected closed trial listener and existing trial rule' }
                    'PASS trial listener offline'
                }
                if ($mode -eq 'hubgap') {
                    Invoke-I8Guest hubidle
                } else {
                    $report=@()
                    Invoke-I8Guest $mode | ForEach-Object { $report+=$_; $_ }
                    $seq=@($report -match '^PASS (closed|pending) return [0-9]+$')
                    if ($seq.Count -ne 1) { throw 'Missing closed cycle' }
                    $number=($seq[0] -split ' ')[-1]
                }
                if (Get-Process -Name banto-scada-desktop,'i8-runtime-*' -ErrorAction SilentlyContinue) { throw 'Runtime opened during cycle' }
            } else {
                Invoke-I8Guest 'prepare'
            }
            $name='temp-scada-I8-'+[guid]::NewGuid().ToString('N')
            $action=New-ScheduledTaskAction -Execute $exe -WorkingDirectory $dir -Argument ('--runtime "'+$project+'"')
            $principal=New-ScheduledTaskPrincipal -UserId $identity.Name -LogonType Interactive -RunLevel Limited
            $settings=New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
            Register-ScheduledTask -TaskName $name -Action $action -Principal $principal -Settings $settings | Out-Null
            try {
                Start-ScheduledTask -TaskName $name
                for ($n=0;$n -lt 60;$n++) {
                    Start-Sleep -Milliseconds 500
                    $ui=@(Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($exe)) -ErrorAction SilentlyContinue | Where-Object {
                        $_.Path -eq $exe -and $_.SessionId -eq $owners[0].SessionId
                    })
                    if ($ui.Count -eq 1) { break }
                }
                if ($ui.Count -ne 1) { throw "Runtime did not start: $((Get-ScheduledTaskInfo -TaskName $name).LastTaskResult)" }
                $runtime=$ui[0]
                if (!$closed) { Start-Sleep -Seconds 20 }
                if ($runtime.HasExited) { throw "Runtime exited: $($runtime.ExitCode)" }
                'PASS Release Runtime process'
            } finally {
                Unregister-ScheduledTask -TaskName $name -Confirm:$false
                if (Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue) { throw 'Check temporary task' }
                'PASS temporary task removed'
            }
            if ($mode -eq 'hubgap') {
                try {
                    Invoke-I8HubGap $runtime $dest $dir $hash
                } catch {
                    "FAIL hub gap line $($_.InvocationInfo.ScriptLineNumber)"
                    if (!$runtime.HasExited) {
                        'FAIL close trial runtime'
                        [void]$runtime.WaitForExit(300000)
                    }
                    throw
                }
                return
            }
            if ($closed) {
                if ($reconnect) {
                    $gateway=(Get-NetRoute -DestinationPrefix '0.0.0.0/0').NextHop
                    for ($n=0;$n -lt 90;$n++) {
                        if ($runtime.HasExited) { throw 'Runtime closed before reconnect' }
                        $tcp=@(Get-NetTCPConnection -LocalPort 18735 -OwningProcess $runtime.Id -State Established -ErrorAction SilentlyContinue)
                        if ($tcp.Count -and !($tcp | Where-Object { $_.RemoteAddress -ne $gateway })) {
                            'PASS shared connection restored'
                            return
                        }
                        Start-Sleep -Seconds 1
                    }
                    throw 'Shared connection not restored'
                }
                if (!$runtime.WaitForExit(900000)) { throw 'Close test Runtime before cleanup' }
                $audit=@()
                Invoke-I8Guest 'closedaudit' | ForEach-Object { $audit+=$_; $_ }
                if ($audit -notcontains "PASS vm ack after return $number") { throw 'Different occurrence' }
                'PASS closed cycle and vm ack'
                return
            }
            if ($runtime.HasExited) { throw 'Runtime closed before signal' }
            try {
                Invoke-I8Guest 'raise'
                Start-Sleep -Seconds 20
            } finally {
                Invoke-I8Guest 'clear'
            }
            if ($runtime.HasExited) { throw 'Runtime closed during signal' }
            'PASS Runtime signal cycle'
        }
    } finally {
        Invoke-Command -Session $session -ArgumentList $dest,$Hash -ScriptBlock {
            param($dest,$hash)
            if ((Get-FileHash -LiteralPath $dest).Hash -ne $hash) { throw 'Check helper manually' }
            Remove-Item -LiteralPath $dest -ErrorAction Stop
            if (Test-Path -LiteralPath $dest) { throw 'Helper remains' }
            'PASS helper removed'
        }
        if ($copied) {
            Invoke-Command -Session $session -ArgumentList $staged,$RuntimeHash -ScriptBlock {
                param($path,$expected)
                if ((Get-FileHash -LiteralPath $path).Hash -ne $expected) { throw 'Staged Runtime changed' }
                Remove-Item -LiteralPath $path -ErrorAction Stop
                if (Test-Path -LiteralPath $path) { throw 'Runtime remains' }
                'PASS staged runtime removed'
            }
        }
    }
} finally {
    if ($session) { Remove-PSSession $session }
    $cred.Password.Dispose()
    if ($admin) { $admin.Password.Dispose() }
}
