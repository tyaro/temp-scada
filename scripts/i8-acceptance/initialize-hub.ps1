# Guest only, after stage-vm.ps1 has verified the complete Release bundle.
param([Parameter(Mandatory)][string]$Directory, [Parameter(Mandatory)][pscredential]$Admin)
$ErrorActionPreference = 'Stop'
if (!$PSSenderInfo -or $env:COMPUTERNAME -eq 'MSI-A13' -or
    $Directory -notmatch '^C:\\Program Files\\Banto-I8-[0-9a-f]{8}-e1db6098$') {
    throw 'Expected the verified guest session'
}
$base = [Environment]::GetFolderPath('CommonApplicationData')
if ($env:ProgramData -ne $base) { throw 'ProgramData override' }
$hub = Join-Path $base 'BantoHub'
$db = Join-Path $hub 'profiles\default\config\banto-hub.sqlite3'
$exe = Join-Path $Directory 'banto-hub.exe'
$helper = Join-Path $Directory 'banto-hub-elev.exe'
$alarm = Join-Path $Directory 'banto-alarm-server.exe'
$curl = Join-Path $env:SystemRoot 'System32\curl.exe'
function Assert-I8Service([string]$Name, [string]$Binary, [string]$State) {
    $svc = Get-CimInstance Win32_Service -Filter "Name='$Name'"
    if (!$svc -or $svc.StartMode -ne 'Manual' -or $svc.State -ne $State -or
        $svc.StartName -ne 'LocalSystem' -or $svc.PathName -ne ('"' + $Binary + '" run-service')) {
        throw "Unexpected service configuration: $Name"
    }
}
function Invoke-I8Setup([string]$Binary, [string]$Action) {
    $proc = Start-Process -FilePath $Binary -ArgumentList $Action -WorkingDirectory $Directory -WindowStyle Hidden -PassThru -Wait
    if ($proc.ExitCode) { throw "$Action failed with exit code $($proc.ExitCode)" }
    "PASS $Action"
}
Assert-I8Service 'BantoHub' $exe 'Stopped'
if (!(Test-Path -LiteralPath $curl -PathType Leaf)) { throw 'Missing Windows curl' }
foreach ($path in $db, "$db-wal", "$db-shm", "$hub\identity", "$hub\tls", "$base\BantoAlarmServer") {
    if (Test-Path -LiteralPath $path) { throw 'Expected a fresh guest installation' }
}
if (Get-CimInstance Win32_Service -Filter "Name='BantoAlarmServer'") { throw 'Alarm already registered' }
if ($Admin.UserName -ne 'i8admin' -or !$Admin.Password.Length) { throw 'Expected new Hub administrator i8admin' }

# The upstream CLI accepts one UTF-8 line on stdin. Never put it in arguments or a file.
$proc = New-Object System.Diagnostics.Process
$proc.StartInfo.FileName = $exe
$proc.StartInfo.WorkingDirectory = $Directory
$proc.StartInfo.Arguments = 'create-admin --username i8admin'
$proc.StartInfo.UseShellExecute = $false
$proc.StartInfo.CreateNoWindow = $true
$proc.StartInfo.RedirectStandardInput = $true
$bytes = [Text.Encoding]::UTF8.GetBytes($Admin.GetNetworkCredential().Password)
try {
    if ($bytes -contains 10 -or $bytes -contains 13) { throw 'Expected one password line' }
    if (!$proc.Start()) { throw 'Cannot start create-admin' }
    $inputStream = $proc.StandardInput.BaseStream
    $inputStream.Write($bytes, 0, $bytes.Length)
    $inputStream.WriteByte(10)
    $inputStream.Close()
    $proc.WaitForExit()
    if ($proc.ExitCode -ne 0 -or !(Test-Path -LiteralPath $db -PathType Leaf)) {
        throw "create-admin failed: $($proc.ExitCode)"
    }
} finally {
    [Array]::Clear($bytes,0,$bytes.Length)
    $Admin.Password.Dispose()
    $proc.Dispose()
}
'PASS create-admin'
Invoke-I8Setup $helper 'prepare-hub-tls'
Invoke-I8Setup $helper 'prepare-identity'
Invoke-I8Setup $alarm 'install'
Assert-I8Service 'BantoAlarmServer' $alarm 'Stopped'
'PASS Alarm registered, stopped, manual, LocalSystem'
Start-Service -Name BantoHub
