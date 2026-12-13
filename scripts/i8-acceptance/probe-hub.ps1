# Read-only guest checks. Safe to repeat after initial setup.
param([Parameter(Mandatory)][string]$Directory, [bool]$AlarmRunning=$false)
$ErrorActionPreference = 'Stop'
if (!$PSSenderInfo -or $env:COMPUTERNAME -eq 'MSI-A13' -or
    $Directory -notmatch '^C:\\Program Files\\Banto-I8-[0-9a-f]{8}-e1db6098$') {
    throw 'Expected the verified guest session'
}
$base = [Environment]::GetFolderPath('CommonApplicationData')
if ($env:ProgramData -ne $base) { throw 'ProgramData override' }
$hub = Join-Path $base 'BantoHub'
$cert = Join-Path $hub 'tls\hub-cert.pem'
$public = Join-Path $hub 'identity\public-keys.json'
$exe = Join-Path $Directory 'banto-hub.exe'
$alarm = Join-Path $Directory 'banto-alarm-server.exe'
$curl = Join-Path $env:SystemRoot 'System32\curl.exe'
function Assert-I8Service([string]$Name, [string]$Binary, [string]$State) {
    $svc = Get-CimInstance Win32_Service -Filter "Name='$Name'"
    if (!$svc -or $svc.StartMode -ne 'Manual' -or $svc.State -ne $State -or
        $svc.StartName -ne 'LocalSystem' -or $svc.PathName -ne ('"' + $Binary + '" run-service')) {
        throw "Unexpected service configuration: $Name"
    }
}
if ($AlarmRunning) {
    Assert-I8Service 'BantoAlarmServer' $alarm 'Running'
    'PASS Alarm running, manual, LocalSystem'
} else {
    Assert-I8Service 'BantoAlarmServer' $alarm 'Stopped'
    'PASS Alarm stopped, manual, LocalSystem'
}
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
    $json = & $curl --disable --silent --fail --header 'X-Banto-Client: banto' --max-time 10 --noproxy '*' --cacert $cert "https://127.0.0.1:8723$Path"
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
