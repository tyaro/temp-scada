[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$AlarmRelease,
    [switch]$ReuseDebugBuild
)

$ErrorActionPreference = 'Stop'
$source = (Resolve-Path -LiteralPath $AlarmRelease).Path
$app = (Resolve-Path -LiteralPath "$PSScriptRoot/../apps/banto-scada").Path
$payload = Join-Path $app 'src-tauri/target/alarm-installer/payload'
& "$PSScriptRoot/prepare-alarm-installer-template.ps1" -OutputDirectory (Split-Path -Parent $payload)
$manifest = @{}
foreach ($line in Get-Content -LiteralPath (Join-Path $source 'SHA256SUMS.txt')) {
    if (!$line.Trim()) { continue }
    if ($line -notmatch '^([0-9a-fA-F]{64})\s+\*?([A-Za-z0-9_.+-]+)$' -or $manifest.ContainsKey($Matches[2])) {
        throw 'Invalid SHA256SUMS.txt.'
    }
    $manifest[$Matches[2]] = $Matches[1]
}
$alarmNames = @($manifest.Keys | Where-Object { $_ -match '^banto-alarm-server-v[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.+-]+)?-windows-x86_64\.exe$' })
$sampleName = 'banto-alarm-server.toml.example'
if ($alarmNames.Count -ne 1 -or !$manifest.ContainsKey($sampleName)) {
    throw 'The release must list one Windows x64 alarm server and its configuration example.'
}
$alarmName = $alarmNames[0]
$version = $alarmName -replace '^banto-alarm-server-v', '' -replace '-windows-x86_64\.exe$', ''
foreach ($name in @($alarmName, $sampleName)) {
    $file = Get-Item -LiteralPath (Join-Path $source $name) -Force
    if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        (Get-FileHash -LiteralPath $file.FullName).Hash -ne $manifest[$name]) {
        throw "Invalid release asset: $name"
    }
}
if (!(Test-Path -LiteralPath $payload)) { $null = New-Item -ItemType Directory -Path $payload }
Copy-Item -LiteralPath (Join-Path $source $alarmName) -Destination (Join-Path $payload 'banto-alarm-server.exe') -Force
Copy-Item -LiteralPath (Join-Path $source $sampleName) -Destination (Join-Path $payload $sampleName) -Force
@{ version = $version; exeSha256 = $manifest[$alarmName]; exampleSha256 = $manifest[$sampleName] } |
    ConvertTo-Json | Set-Content -LiteralPath (Join-Path $payload 'alarm-package.json') -Encoding ascii

Push-Location $app
try {
    $config = 'src-tauri/tauri.alarm-installer.conf.json'
    if ($ReuseDebugBuild) {
        if (!(Test-Path -LiteralPath 'src-tauri/target/debug/banto-scada-desktop.exe')) { throw 'Run the SCADA debug build first.' }
        cargo tauri bundle --debug --bundles nsis --config $config --ci --no-sign
    } else {
        cargo tauri build --bundles nsis --config $config --ci --no-sign -- --locked
    }
    if ($LASTEXITCODE -ne 0) { throw 'SCADA NSIS bundling failed.' }
} finally {
    Pop-Location
}
