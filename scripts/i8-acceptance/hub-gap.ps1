# Loaded only in the checked PowerShell Direct session. Never emit TOML contents.
if (!$PSSenderInfo -or $env:COMPUTERNAME -eq 'MSI-A13') { throw 'Guest only' }
function global:Read-I8Relay($process) {
    $read=$process.StandardOutput.ReadLineAsync()
    if (!$read.Wait(10000)) { throw 'Relay timeout' }
    $read.Result
}
function global:Wait-I8Alarm {
    $owner=(Get-CimInstance Win32_Service -Filter "Name='BantoAlarmServer'").ProcessId
    if (!$owner) { throw 'Missing Alarm process' }
    for ($i=0;$i -lt 50;$i++) {
        $sockets=@(Get-NetTCPConnection -State Listen -OwningProcess $owner -ErrorAction SilentlyContinue)
        if ($sockets.Count) { break }
        Start-Sleep -Milliseconds 400
    }
    if ($sockets.Count -ne 1 -or $sockets[0].LocalAddress -ne '127.0.0.1' -or $sockets[0].LocalPort -ne 8725) { throw 'Check Alarm listener' }
}
function global:Invoke-I8HubGap($runtime,$helper,$folder,$digest) {
    $ErrorActionPreference='Stop'
    $path='C:\ProgramData\BantoAlarmServer\banto-alarm-server.toml'
    $backup="$path.i8-original"
    $stage="$path.i8-stage"
    if ((Test-Path -LiteralPath $backup) -or (Test-Path -LiteralPath $stage) -or
        ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        (Get-FileHash -LiteralPath $helper).Hash -ne $digest) { throw 'Check trial files' }
    Invoke-I8Guest hubidle
    $original=(Get-FileHash -LiteralPath $path).Hash
    $text=[IO.File]::ReadAllText($path)
    $line='url = "https://127.0.0.1:8723"'
    if (($text -split "\r?\n" -ceq $line).Count -ne 1 -or $text.IndexOf($line) -ne $text.LastIndexOf($line)) { throw 'Unexpected Hub endpoint' }
    $p=New-Object Diagnostics.Process
    $p.StartInfo.FileName=$helper
    $p.StartInfo.WorkingDirectory=$folder
    $p.StartInfo.Arguments='hubrelay'
    $p.StartInfo.UseShellExecute=$false
    $p.StartInfo.CreateNoWindow=$true
    $p.StartInfo.RedirectStandardInput=$true
    $p.StartInfo.RedirectStandardOutput=$true
    $raised=$false
    $stopped=$false
    if (!$p.Start()) { throw 'Relay start failed' }
    try {
        $reply=Read-I8Relay $p
        if ($reply -notmatch '^PORT ([0-9]{4,5})$') { throw 'Relay not ready' }
        $port=[uint16]$Matches[1]
        if (!(Get-NetTCPConnection -State Listen -LocalAddress '127.0.0.1' -LocalPort $port -OwningProcess $p.Id)) { throw 'Check relay' }
        $data=[Text.Encoding]::UTF8.GetBytes($text.Replace($line,$line.Replace('8723',"$port")))
        $out=[IO.File]::Open($stage,'CreateNew','Write','None')
        try { $out.Write($data,0,$data.Length) } finally { $out.Dispose(); [Array]::Clear($data,0,$data.Length) }
        $trial=(Get-FileHash -LiteralPath $stage).Hash
        if ((Get-FileHash -LiteralPath $path).Hash -ne $original) { throw 'Configuration changed' }
        $stopped=$true
        Stop-Service -Name BantoAlarmServer -ErrorAction Stop
        [IO.File]::Replace($stage,$path,$backup)
        'PASS alarm stopped for trial'
        Start-Sleep -Seconds 15
        Start-Service -Name BantoAlarmServer
        Wait-I8Alarm
        Invoke-I8Guest hubidle
        if ($runtime.HasExited) { throw 'Runtime closed' }
        'PASS relay monitoring'
        Start-Sleep -Seconds 5
        $raised=$true
        Invoke-I8Guest raise
        $lines=@()
        Invoke-I8Guest hubactive | ForEach-Object { $lines+=$_; $_ }
        $active=@($lines -match '^PASS active trip [0-9]+$')
        if ($active.Count -ne 1) { throw 'Missing active event' }
        $seq=($active[0] -split ' ')[-1]
        $p.StandardInput.WriteLine('cut')
        if ((Read-I8Relay $p) -ne 'PASS cut') { throw 'Cut failed' }
        Invoke-I8Guest hubdown | ForEach-Object { $lines+=$_; $_ }
        if ($lines -notcontains "PASS unavailable held $seq") { throw 'No held alarm' }
        $raised=$false
        Start-Sleep -Seconds 25
        $p.StandardInput.WriteLine('resume')
        if ((Read-I8Relay $p) -ne 'PASS resume') { throw 'Resume failed' }
        Invoke-I8Guest hubback | ForEach-Object { $lines+=$_; $_ }
        if ($lines -notcontains "PASS marked return $seq") { throw 'Missing mark' }
        if (!$runtime.WaitForExit(900000)) { throw 'Close Runtime' }
        Invoke-I8Guest closedaudit | ForEach-Object { $lines+=$_; $_ }
        if ($lines -notcontains "PASS vm ack after return $seq") { throw 'Check ACK occurrence' }
        'PASS hub outage cycle'
    } finally {
        try {
            if ($stopped) {
                if (Test-Path -LiteralPath $backup) {
                    if ((Get-FileHash -LiteralPath $path).Hash -ne $trial -or
                        (Get-FileHash -LiteralPath $backup).Hash -ne $original) { throw 'Unexpected config change' }
                    Stop-Service -Name BantoAlarmServer -ErrorAction Stop
                    [IO.File]::Replace($backup,$path,$stage)
                }
                if ((Get-FileHash -LiteralPath $path).Hash -ne $original) { throw 'Check original configuration' }
                Start-Service -Name BantoAlarmServer
                Wait-I8Alarm
                'PASS original config and service restored'
                if ($raised) { Invoke-I8Guest clear }
                Invoke-I8Guest hubidle
            }
        } finally {
            $p.StandardInput.Close()
            if (!$p.WaitForExit(5000)) { $p.Kill(); $p.WaitForExit() }
            $p.Dispose()
            if ((Test-Path -LiteralPath $stage) -and (Get-FileHash -LiteralPath $stage).Hash -eq $trial) {
                Remove-Item -LiteralPath $stage -ErrorAction Stop
            }
            if ((Test-Path -LiteralPath $backup) -or (Test-Path -LiteralPath $stage)) { throw 'Check trial configuration files' }
            'PASS relay and trial files removed'
        }
    }
}
