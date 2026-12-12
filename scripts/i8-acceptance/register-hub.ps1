# Guest only. Called by stage-vm.ps1 -RegisterHub after the full bundle check.
param([Parameter(Mandatory)][string]$Directory, [Parameter(Mandatory)][string]$ManifestHash)
$ErrorActionPreference = 'Stop'
if (!$PSSenderInfo -or $env:COMPUTERNAME -eq 'MSI-A13' -or
    $Directory -notmatch '^C:\\Program Files\\Banto-I8-[0-9a-f]{8}-e1db6098$') {
    throw 'Expected the verified guest session'
}
$actor = [Security.Principal.WindowsIdentity]::GetCurrent()
if (!([Security.Principal.WindowsPrincipal]::new($actor)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Guest administrator required'
}
$serviceName = 'BantoHub'
$operators = 'BantoHub Operators'
$hubRoot = Join-Path ([Environment]::GetFolderPath('CommonApplicationData')) 'BantoHub'
if (Get-CimInstance Win32_Service -Filter "Name='BantoHub'") { throw 'Service already exists' }
if (Test-Path -LiteralPath $hubRoot) { throw 'Hub root already exists' }
if (Get-LocalGroup | Where-Object { $_.Name -eq $operators }) { throw 'Operators group already exists' }
$manifest = Join-Path $Directory 'SHA256SUMS.txt'
if ((Get-FileHash -LiteralPath $manifest).Hash -ne $ManifestHash) { throw 'Manifest changed' }
$lines = Get-Content -LiteralPath $manifest
foreach ($file in 'banto-hub.exe','banto-hub-elev.exe') {
    $exe = Join-Path $Directory $file
    Assert-I8Protected $exe
    $hash = (Get-FileHash -LiteralPath $exe).Hash.ToLowerInvariant()
    if ($lines -cnotcontains "$hash *$file") { throw 'Hub file changed' }
}
$helper = Join-Path $Directory 'banto-hub-elev.exe'
$process = Start-Process -FilePath $helper -ArgumentList 'service-install' -WorkingDirectory $Directory -WindowStyle Hidden -PassThru -Wait
"service-install exit: $($process.ExitCode)"
$svc = Get-CimInstance Win32_Service -Filter "Name='BantoHub'"
if (!$svc) { throw 'Hub service not registered' }
"Hub: $($svc.State), $($svc.StartMode), $($svc.StartName)"
$command = '"' + (Join-Path $Directory 'banto-hub.exe') + '" run-service'
if ($svc.PathName -ne $command -or $svc.State -ne 'Stopped' -or
    $svc.StartMode -ne 'Manual' -or $svc.StartName -ne 'LocalSystem') {
    throw 'Unexpected Hub registration'
}
$group = Get-LocalGroup -Name $operators
$members = @(Get-LocalGroupMember -Group $group)
if ($members.Count -ne 1 -or $members[0].SID.Value -ne $actor.User.Value) {
    throw 'Unexpected Operators membership'
}
$descriptor = (& "$env:SystemRoot\System32\sc.exe" sdshow $serviceName | Out-String).Trim()
if ($LASTEXITCODE) { throw 'Cannot read service permissions' }
$dacl = [Security.AccessControl.RawSecurityDescriptor]::new($descriptor).DiscretionaryAcl
$grants = @($dacl | Where-Object { $_.SecurityIdentifier.Value -eq $group.SID.Value })
if ($grants.Count -ne 1 -or $grants[0].AceType -ne 'AccessAllowed' -or $grants[0].AccessMask -ne 0x35) {
    throw 'Unexpected Operators service permissions'
}
'PASS service path, stopped, manual, LocalSystem, operator and service ACL'
$dir = Join-Path $hubRoot 'profiles\default'
$acl = Get-Acl -LiteralPath $dir
$sidType = [Security.Principal.SecurityIdentifier]
$rules = $acl.GetAccessRules($true, $true, $sidType)
$modify = @($rules | Where-Object {
    $_.IdentityReference.Value -eq $actor.User.Value -and $_.AccessControlType -eq 'Allow' -and
    ([int]$_.FileSystemRights -band 0x1301bf) -eq 0x1301bf
})
if (!$acl.AreAccessRulesProtected -or $acl.GetOwner($sidType).Value -ne 'S-1-5-32-544' -or !$modify.Count) {
    throw 'Unexpected default profile permissions'
}
foreach ($relative in 'identity','tls','profiles\default\config\banto-hub.sqlite3') {
    if (Test-Path -LiteralPath (Join-Path $hubRoot $relative)) { throw "Unexpected Hub data: $relative" }
}
if ($process.ExitCode -ne 0) { throw 'Registration was incomplete' }
'PASS protected profile, no DB, no TLS or identity directory'
