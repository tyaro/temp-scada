# Run on MSI-A13 in an elevated Windows PowerShell console.
# Default: copy only. Registration and initial setup require separate explicit switches.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^Banto-I8-[0-9a-f]{8}-e1db6098$')][string]$Bundle,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ManifestHash,
    [switch]$InitializeHub,
    [switch]$RegisterHub,
    [switch]$VerifyOnly
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($InitializeHub -and ($VerifyOnly -or $RegisterHub)) { throw 'Initialization must run alone' }
if ($RegisterHub -and $VerifyOnly) { throw 'Choose either verification or registration' }
$root = (Resolve-Path "$PSScriptRoot/../../target").Path
$source = Join-Path $root $Bundle
$names = @('banto-hub.exe', 'banto-hub-elev.exe', 'banto-alarm-server.exe',
    'banto-scada-desktop.exe', 'CDLA-Permissive-2.0.txt', 'LICENSE-industrial.txt',
    'LICENSE-scada.txt', 'revisions.txt')
$manifest = 'SHA256SUMS.txt'
if ((Get-Item -LiteralPath $source -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw 'Unexpected bundle link'
}
$entries = @(Get-ChildItem -LiteralPath $source -Force)
if ($entries.Count -ne ($names.Count + 1)) { throw 'Unexpected bundle contents' }
foreach ($item in $entries) {
    if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        $item.Name -cnotin ($names + $manifest)) { throw 'Unexpected bundle entry' }
}
if ((Get-FileHash -LiteralPath "$source/$manifest").Hash -ne $ManifestHash) { throw 'Manifest changed' }
$expected = @{}
$lines = @(Get-Content -LiteralPath "$source/$manifest")
if ($lines.Count -ne $names.Count) { throw 'Incomplete manifest' }
for ($i = 0; $i -lt $names.Count; $i++) {
    $name = $names[$i]
    $hash = (Get-FileHash -LiteralPath "$source/$name").Hash.ToLowerInvariant()
    if ($lines[$i] -cne "$hash *$name") { throw "Hash mismatch: $name" }
    $expected[$name] = $hash
}
$expected[$manifest] = $ManifestHash
$revisions = @(Get-Content -LiteralPath (Join-Path $source 'revisions.txt'))
if ($revisions.Count -ne 2 -or $revisions[0] -cnotmatch '^temp-scada ([0-9a-f]{40})$' -or
    $revisions[1] -cne 'banto-industrial e1db60985d4ba0e6b51294d8186dc5e43ba28425' -or
    $Bundle -cne ('Banto-I8-' + $Matches[1].Substring(0,8) + '-e1db6098')) {
    throw 'Bundle revisions do not match'
}
if ($VerifyOnly) { return 'PASS local bundle hashes' }

if ($env:COMPUTERNAME -ne 'MSI-A13') { throw 'Wrong host' }
. "$PSScriptRoot/preflight.ps1"
$vm = Get-VM -Name 'temp-scada-B'
if ($vm.State -ne 'Running') { throw 'Guest is not running' }
$saved = @(Get-VMSnapshot -VM $vm | Where-Object { $_.Name -eq 'before-I8-20261213' -and $_.State -eq 'Off' })
if ($saved.Count -ne 1) { throw 'Expected the existing preservation checkpoint' }

$cred = Get-Credential -Message 'PowerShell Direct: temp-scada-B Windows account'
if (!$cred) { throw 'Cancelled' }
$session = $null
try {
    $session = New-PSSession -VMName $vm.Name -Credential $cred
    $rows = @(Invoke-Command -Session $session -FilePath "$PSScriptRoot/preflight.ps1")
    Assert-I8EmptyHub $rows -Guest -Registered:$InitializeHub
    $destination = Invoke-Command -Session $session -ArgumentList $Bundle,($RegisterHub -or $InitializeHub) -ScriptBlock {
        param($folder,$existing)
        $ErrorActionPreference = 'Stop'
        if (![Environment]::Is64BitProcess) { throw 'Expected a 64-bit guest session' }
        $variables = @('PORT','BANTO_BIND','BANTO_DB','BANTO_HUB_ROOT','BANTO_HUB_PROFILE',
            'BANTO_HUB_DATA','BANTO_HUB_TLS_PORT','BANTO_HUB_TLS_CERT','BANTO_HUB_TLS_KEY',
            'BANTO_HUB_LAN_TLS_LISTEN','BANTO_HUB_LAN_TLS_CERT','BANTO_HUB_LAN_TLS_KEY')
        foreach ($scope in 'Machine','User','Process') {
            foreach ($key in $variables) {
                if ($null -ne [Environment]::GetEnvironmentVariable($key,$scope)) {
                    throw "Unexpected override: $scope/$key"
                }
            }
        }
        function Assert-I8Protected([string]$Path) {
            $item = Get-Item -LiteralPath $Path -Force
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected reparse point' }
            $acl = Get-Acl -LiteralPath $Path
            $sid = [Security.Principal.SecurityIdentifier]
            $trusted = @('S-1-5-18','S-1-5-32-544',
                'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
            if ($acl.GetOwner($sid).Value -notin $trusted) { throw "Unexpected owner: $Path" }
            $write = [Security.AccessControl.FileSystemRights]'Write,Delete,DeleteSubdirectoriesAndFiles,ChangePermissions,TakeOwnership'
            foreach ($rule in $acl.GetAccessRules($true,$true,$sid)) {
                if ($rule.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly) { continue }
                if ($rule.AccessControlType -eq 'Allow' -and $rule.IdentityReference.Value -notin $trusted -and
                    ($rule.FileSystemRights -band $write)) { throw "Unexpected write access: $Path" }
            }
        }
        $base = [Environment]::GetFolderPath('ProgramFiles')
        if ($base -ne 'C:\Program Files') { throw 'Unexpected Program Files location' }
        Assert-I8Protected $base
        $path = Join-Path $base $folder
        if (!$existing) {
            if (Test-Path -LiteralPath $path) { throw 'Destination already exists' }
            New-Item -Path $path -ItemType Directory | Out-Null
        }
        Assert-I8Protected $path
        $path
    }
    if ($destination -ne "C:\Program Files\$Bundle") { throw 'Guest destination mismatch' }
    if (!$RegisterHub -and !$InitializeHub) {
        foreach ($name in ($names + $manifest)) {
            Copy-Item -LiteralPath "$source/$name" -Destination "$destination\$name" -ToSession $session
        }
    }
    Invoke-Command -Session $session -ArgumentList $destination,$expected -ScriptBlock {
        param($path,$hashes)
        $ErrorActionPreference = 'Stop'
        Assert-I8Protected $path
        $items = @(Get-ChildItem -LiteralPath $path -Force)
        if ($items.Count -ne $hashes.Count) { throw 'Unexpected guest file count' }
        foreach ($file in $items) {
            Assert-I8Protected $file.FullName
            if ($file.PSIsContainer -or !$hashes.ContainsKey($file.Name) -or
                (Get-FileHash -LiteralPath $file.FullName).Hash -ne $hashes[$file.Name]) {
                throw "Guest verification failed: $($file.Name)"
            }
        }
        "PASS $($items.Count) guest files, ACL and SHA256 at $path"
    }
    if ($InitializeHub) {
        $admin = Get-Credential -UserName 'i8admin' -Message 'NEW Hub test administrator i8admin - choose a new password (12+ characters)'
        if (!$admin) { throw 'Cancelled' }
        try {
            Invoke-Command -Session $session -FilePath "$PSScriptRoot/initialize-hub.ps1" -ArgumentList $destination,$admin
        } finally {
            $admin.Password.Dispose()
        }
        Invoke-Command -Session $session -FilePath "$PSScriptRoot/probe-hub.ps1" -ArgumentList $destination
    }
    if ($RegisterHub) {
        Invoke-Command -Session $session -FilePath "$PSScriptRoot/register-hub.ps1" -ArgumentList $destination,$ManifestHash
    }
} finally {
    if ($session) { Remove-PSSession $session }
    $cred.Password.Dispose()
}
