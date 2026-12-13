# Package freshly built Release files only. No install, VM access or credentials.
[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot/../..").Path
$industrial = (Resolve-Path "$root/../banto-industrial").Path
$rev = 'e1db60985d4ba0e6b51294d8186dc5e43ba28425'
if ((git -C $industrial rev-parse HEAD) -ne $rev) { throw 'Unexpected industrial revision' }
$changes = git -C $industrial status --porcelain
if ($LASTEXITCODE -or $changes) { throw 'Expected clean industrial tree' }
$scada = git -C $root rev-parse HEAD
if ($LASTEXITCODE -or $scada -notmatch '^[0-9a-f]{40}$') { throw 'Unknown SCADA revision' }
$changes = git -C $root status --porcelain -- apps crates Cargo.toml Cargo.lock package.json pnpm-lock.yaml
if ($LASTEXITCODE -or $changes) { throw 'SCADA build inputs changed' }

$release = "$root/target/i8-deploy/release"
$files = [ordered]@{
    'banto-hub.exe' = "$release/banto-hub.exe"
    'banto-hub-elev.exe' = "$release/banto-hub-elev.exe"
    'banto-alarm-server.exe' = "$release/banto-alarm-server.exe"
    'banto-scada-desktop.exe' = "$root/apps/banto-scada/src-tauri/target/release/banto-scada-desktop.exe"
    'CDLA-Permissive-2.0.txt' = "$industrial/apps/banto-hub/installer/assets/CDLA-Permissive-2.0.txt"
    'LICENSE-industrial.txt' = "$industrial/LICENSE"
    'LICENSE-scada.txt' = "$root/LICENSE"
}
foreach ($source in $files.Values) {
    $item = Get-Item -LiteralPath $source -Force
    if ($item.PSIsContainer -or !$item.Length -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Invalid Release input: $source"
    }
}
$folder = 'Banto-I8-' + $scada.Substring(0,8) + '-' + $rev.Substring(0,8)
$bundle = (New-Item -ItemType Directory -Path "$root/target/$folder").FullName
foreach ($name in $files.Keys) {
    [IO.File]::Copy($files[$name], (Join-Path $bundle $name), $false)
}
@("temp-scada $scada", "banto-industrial $rev") |
    Set-Content -LiteralPath "$bundle/revisions.txt" -Encoding ascii
$lines = foreach ($name in (@($files.Keys) + 'revisions.txt')) {
    $hash = (Get-FileHash -LiteralPath (Join-Path $bundle $name) -Algorithm SHA256).Hash
    "$($hash.ToLowerInvariant()) *$name"
}
$lines | Set-Content -LiteralPath "$bundle/SHA256SUMS.txt" -Encoding ascii
$bundle
$lines
'Manifest SHA256: ' + (Get-FileHash -LiteralPath "$bundle/SHA256SUMS.txt" -Algorithm SHA256).Hash
