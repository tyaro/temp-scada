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
'PASS installer parsing, fingerprints and rollback decisions (22 checks)'
