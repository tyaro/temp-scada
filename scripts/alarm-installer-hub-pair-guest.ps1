[CmdletBinding()]
param([Parameter(Mandatory)][string]$ExpectedComputerName)
$ErrorActionPreference = 'Stop'
if ($env:COMPUTERNAME -ne $ExpectedComputerName -or $env:COMPUTERNAME -eq 'MSI-A13' -or
    (Get-CimInstance Win32_ComputerSystem).Model -ne 'Virtual Machine') {
    throw 'Use the isolated Hyper-V guest under the same Windows account as SCADA.'
}
if (Get-Process -Name banto-scada-desktop -ErrorAction SilentlyContinue) {
    throw 'Close SCADA before registering the Hub key, then reopen SCADA under this Windows account.'
}
$exe = Join-Path $PSScriptRoot 'pair_isolated_hub.exe'
$key = Read-Host 'SCADA Hub API key' -AsSecureString
try {
    $bytes = [Text.Encoding]::UTF8.GetBytes([pscredential]::new('hub', $key).GetNetworkCredential().Password)
    try {
        if ($bytes.Length -eq 0 -or $bytes -contains 10 -or $bytes -contains 13) { throw 'Expected one key line.' }
        $start = [Diagnostics.ProcessStartInfo]::new($exe, $ExpectedComputerName)
        $start.UseShellExecute = $false
        $start.RedirectStandardInput = $true
        $process = [Diagnostics.Process]::Start($start)
        try {
            $inputStream = $process.StandardInput.BaseStream
            $inputStream.Write($bytes, 0, $bytes.Length)
            $inputStream.WriteByte(10)
            $process.StandardInput.Close()
            if (!$process.WaitForExit(60000) -or $process.ExitCode -ne 0) { throw 'SCADA Hub pairing failed.' }
        } finally { $process.Dispose() }
    } finally { [Array]::Clear($bytes, 0, $bytes.Length) }
} finally { $key.Dispose() }
