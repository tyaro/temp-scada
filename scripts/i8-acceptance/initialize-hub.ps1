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
$cert = Join-Path $hub 'tls\hub-cert.pem'
$public = Join-Path $hub 'identity\public-keys.json'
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
$keys = Get-Content -LiteralPath $public -Raw -Encoding UTF8 | ConvertFrom-Json
if ($keys.iss -cnotmatch '^[0-9a-f]{32}$' -or $keys.key -cnotmatch '^[0-9a-f]{64}$' -or !$keys.keyList) {
    throw 'Unexpected public issuer data'
}
$der = [Convert]::FromBase64String(((Get-Content -LiteralPath $cert -Raw) -replace '-----[A-Z ]+-----',''))
$keyBytes = [byte[]]@(for ($i=0; $i -lt 64; $i+=2) { [Convert]::ToByte($keys.key.Substring($i,2),16) })
$sha = [Security.Cryptography.SHA256]::Create()
try {
    'TLS SHA256 ' + [BitConverter]::ToString($sha.ComputeHash($der)).Replace('-','')
    'Issuer ' + $keys.iss
    'Key SHA256 ' + [BitConverter]::ToString($sha.ComputeHash($keyBytes)).Replace('-','')
} finally { $sha.Dispose() }

Invoke-I8Setup $alarm 'install'
Assert-I8Service 'BantoAlarmServer' $alarm 'Stopped'
'PASS Alarm registered, stopped, manual, LocalSystem'
Start-Service -Name BantoHub
Assert-I8Service 'BantoHub' $exe 'Running'
$owner = (Get-CimInstance Win32_Service -Filter "Name='BantoHub'").ProcessId
for ($attempt=0; $attempt -lt 20; $attempt++) {
    $tcp = @(Get-NetTCPConnection -OwningProcess $owner -State Listen -ErrorAction SilentlyContinue)
    if ($tcp.LocalPort -contains 8723) { break }
    Start-Sleep -Milliseconds 500
}
if ($tcp.Count -ne 2 -or $tcp.LocalPort -notcontains 8722 -or $tcp.LocalPort -notcontains 8723 -or
    @($tcp | Where-Object LocalAddress -ne '127.0.0.1').Count) { throw 'Unexpected Hub listeners' }
function Get-I8HubPublic([string]$Path) {
    $json = & $curl --disable --silent --fail --max-time 10 --noproxy '*' --cacert $cert "https://127.0.0.1:8723$Path"
    if ($LASTEXITCODE) { throw "Hub TLS probe failed: $Path ($LASTEXITCODE)" }
    $json | ConvertFrom-Json
}
$status = Get-I8HubPublic '/api/local-admin/status'
if ($status.lockedDown -ne $true) { throw 'Lockdown not confirmed' }
$live = Get-I8HubPublic '/api/identity/bootstrap'
if ($live.iss -cne $keys.iss -or $live.key -cne $keys.key -or $live.keyList -cne $keys.keyList) {
    throw 'Issuer mismatch'
}
'PASS Hub running, loopback, TLS, lockdown and issuer bootstrap'
