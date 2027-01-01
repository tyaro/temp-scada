param([int]$TargetPid)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @"
using System.Runtime.InteropServices;
public static class CgAcceptanceConsole {
    [DllImport("kernel32.dll", SetLastError=true)] public static extern bool FreeConsole();
    [DllImport("kernel32.dll", SetLastError=true)] public static extern bool AttachConsole(uint pid);
    [DllImport("kernel32.dll", SetLastError=true)] public static extern uint GetConsoleProcessList(uint[] list, uint count);
    [DllImport("kernel32.dll", SetLastError=true)] public static extern bool SetConsoleCtrlHandler(System.IntPtr handler, bool add);
    [DllImport("kernel32.dll", SetLastError=true)] public static extern bool GenerateConsoleCtrlEvent(uint signal, uint processGroup);
}
"@
$null = [CgAcceptanceConsole]::FreeConsole()
if (-not [CgAcceptanceConsole]::AttachConsole($TargetPid)) { exit 41 }
try {
    $members = New-Object 'uint32[]' 4
    if ([CgAcceptanceConsole]::GetConsoleProcessList($members, 4) -ne 2 -or
        -not ($members -contains $TargetPid) -or -not ($members -contains $PID)) { exit 42 }
    if (-not [CgAcceptanceConsole]::SetConsoleCtrlHandler([IntPtr]::Zero, $true)) { exit 43 }
    if (-not [CgAcceptanceConsole]::GenerateConsoleCtrlEvent(0, 0)) { exit 44 }
    Start-Sleep -Milliseconds 300
} finally {
    $null = [CgAcceptanceConsole]::FreeConsole()
}
