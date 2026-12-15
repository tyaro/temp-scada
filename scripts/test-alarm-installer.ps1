$ErrorActionPreference = 'Stop'
$source = "$PSScriptRoot/../apps/banto-scada/src-tauri/installer/alarm-service.ps1"
$tokens = $null
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($source, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw ($errors | Out-String) }

# Load helper functions without taking the elevated installer entry point.
$definitions = $ast.FindAll({
    param($node)
    $node -is [Management.Automation.Language.FunctionDefinitionAst]
}, $false)
. ([scriptblock]::Create(($definitions.Extent.Text -join "`n")))

function Assert-InstallerResult($Expected, $Actual) {
    if ($Expected -cne $Actual) { throw "Expected '$Expected', got '$Actual'." }
}

$check = @'
banto-alarm-server: db-migration=apply
banto-alarm-server: db-state=apply:7
banto-alarm-server: rollback=restore
banto-alarm-server: rollback-determined=yes
'@
Assert-InstallerResult 'apply' (Get-Field $check 'db-migration')
Assert-InstallerResult 'apply:7' (Get-Field $check 'db-state')
Assert-InstallerResult 'restore' (Get-Field $check 'rollback')
Assert-InstallerResult 'yes' (Get-Field $check 'rollback-determined')
$fixture = "banto-alarm-server: check: db-migration=none$([char]0xFF08)explanation$([char]0xFF09)`r`n" +
    'banto-alarm-server: db-state=none'
$nativeScript = @'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
[Console]::WriteLine(('line ending in Japanese ' + [char]0x3002))
[Console]::WriteLine(('banto-alarm-server: check: db-migration=none' + [char]0xFF08 + 'text' + [char]0xFF09))
[Console]::Error.WriteLine('banto-alarm-server: db-state=none')
exit 7
'@
$encodedScript = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($nativeScript))
$windowsPowerShell = Join-Path $env:SystemRoot 'System32/WindowsPowerShell/v1.0/powershell.exe'
$captured = Invoke-AlarmCommand $windowsPowerShell @('-NoProfile', '-EncodedCommand', $encodedScript)
Assert-InstallerResult 7 $captured.ExitCode
Assert-InstallerResult $true ($captured.Output.Contains([string][char]0x3002))
Assert-InstallerResult ("none$([char]0xFF08)text$([char]0xFF09)") (Get-Field $captured.Output 'db-migration')
Assert-InstallerResult 'none' (Get-Field $captured.Output 'db-state')
function Invoke-Checked { $fixture }
$checked = Get-CheckedDb 'fixture'
Assert-InstallerResult 'none' $checked.Migration
Assert-InstallerResult 'none' $checked.State
$fixture = [Text.Encoding]::GetEncoding(932).GetString([Text.Encoding]::UTF8.GetBytes($fixture))
$checked = Get-CheckedDb 'fixture'
Assert-InstallerResult 'none' $checked.Migration
Assert-InstallerResult 'none' $checked.State
Assert-InstallerResult 'exe-only' (Get-RollbackAction 'none' '' $false)
Assert-InstallerResult 'set-aside' (Get-RollbackAction 'new-db' '' $false)
Assert-InstallerResult 'restore' (Get-RollbackAction 'apply:7' '' $true)
Assert-InstallerResult 'restore' (Get-RollbackAction 'unknown' '' $true)
Assert-InstallerResult 'unrecoverable' (Get-RollbackAction 'apply:7' '' $false)
Assert-InstallerResult 'unrecoverable' (Get-RollbackAction 'none' 'restore' $false)
Assert-InstallerResult 'exe-only' (Get-RollbackAction 'apply:7' 'exe-only' $false)
Assert-InstallerResult 'set-aside' (Get-RollbackAction 'none' 'set-aside' $false)
Assert-InstallerResult 'unrecoverable' (Get-RollbackAction 'none' 'unexpected' $true)

function Invoke-Checked {
    'SHA-256: ' + ((@('AB') * 32) -join ':')
}
Assert-InstallerResult ('ab' * 32) (Get-AlarmFingerprint 'fixture')

# Exercise the guest kit preflight without running any setup.
Set-StrictMode -Version Latest
$guestAst = [Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/test-alarm-installer-guest.ps1", [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw ($errors | Out-String) }
$guestFunctions = $guestAst.FindAll({
    param($node)
    $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -in 'Assert-Hash', 'Assert-Kit'
}, $false)
. ([scriptblock]::Create(($guestFunctions.Extent.Text -join "`n")))
$kit = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $kit
try {
    foreach ($name in 'old-setup.exe', 'candidate-setup.exe', 'migration-fault-setup.exe', 'banto-alarm-server.exe', 'banto-alarm-server.toml.example') {
        Set-Content -LiteralPath (Join-Path $kit $name) -Value $name -Encoding ascii
    }
    Copy-Item -LiteralPath $source -Destination (Join-Path $kit 'alarm-service.ps1')
    Copy-Item -LiteralPath "$PSScriptRoot/alarm-installer-set-aside-guest.ps1" -Destination (Join-Path $kit 'verify-set-aside.ps1')
    Copy-Item -LiteralPath "$PSScriptRoot/alarm-installer-migration-guest.ps1" -Destination (Join-Path $kit 'verify-migration.ps1')
    function Get-KitHash([string]$Name) { (Get-FileHash -LiteralPath (Join-Path $kit $Name)).Hash }
    $manifest = [pscustomobject]@{
        version = '1.0.0'
        candidateVersion = '1.0.1'
        worker = Get-KitHash 'alarm-service.ps1'
        example = Get-KitHash 'banto-alarm-server.toml.example'
        alarm = [pscustomobject]@{ old = 'old'; candidate = 'new'; fixture = Get-KitHash 'banto-alarm-server.exe' }
        setups = [pscustomobject]@{
            old = Get-KitHash 'old-setup.exe'
            candidate = Get-KitHash 'candidate-setup.exe'
            'migration-fault' = Get-KitHash 'migration-fault-setup.exe'
        }
    }
    function Get-KitError([string]$Phase) {
        try { Assert-Kit $kit; '' } catch { $_.Exception.Message }
    }
    foreach ($phaseName in 'Fresh', 'Migration', 'MigrationResume', 'SetAside', 'SetAsideBlocked', 'VersionCycle') {
        Assert-InstallerResult '' (Get-KitError $phaseName)
    }
    $missing = @(
        @('SetAside', 'verify-set-aside.ps1'), @('SetAsideBlocked', 'alarm-service.ps1'),
        @('SetAside', 'banto-alarm-server.exe'), @('SetAside', 'banto-alarm-server.toml.example'),
        @('SetAside', 'old-setup.exe'), @('Migration', 'verify-migration.ps1'), @('VersionCycle', 'candidate-setup.exe')
    )
    foreach ($case in $missing) {
        $path = Join-Path $kit $case[1]
        Move-Item -LiteralPath $path -Destination "$path.away"
        Assert-InstallerResult $true ((Get-KitError $case[0]).StartsWith("The acceptance kit is missing $($case[1])."))
        Move-Item -LiteralPath "$path.away" -Destination $path
    }
    Add-Content -LiteralPath (Join-Path $kit 'banto-alarm-server.exe') -Value 'changed' -Encoding ascii
    Assert-InstallerResult $true ((Get-KitError 'SetAside').StartsWith('SHA-256 mismatch:'))
    $manifest.alarm.fixture = Get-KitHash 'banto-alarm-server.exe'
    Set-Content -LiteralPath (Join-Path $kit 'alarm-service.ps1') -Value 'changed' -Encoding ascii
    $manifest.worker = Get-KitHash 'alarm-service.ps1'
    Assert-InstallerResult 'The production worker changed. Review both fixture injection points.' (Get-KitError 'SetAside')
    $manifest.candidateVersion = $manifest.version
    Assert-InstallerResult 'Expected a candidate with a distinct alarm version and executable.' (Get-KitError 'VersionCycle')
} finally {
    Remove-Item -LiteralPath $kit -Recurse -Force
}
'PASS installer parsing, fingerprints, rollback decisions and kit preflight (38 checks)'
