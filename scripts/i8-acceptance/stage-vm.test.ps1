# Local synthetic files only, never connect to Hyper-V.
$ErrorActionPreference = 'Stop'
$target = (Resolve-Path "$PSScriptRoot/../../target").Path
$bundle = 'Banto-I8-' + [guid]::NewGuid().ToString('N').Substring(0,8) + '-e1db6098'
$dir = (New-Item -ItemType Directory -Path (Join-Path $target $bundle)).FullName
$script = Join-Path $PSScriptRoot 'stage-vm.ps1'
function Assert-I8BundleRejected([string]$Message) {
    try { & $script -Bundle $bundle -ManifestHash $hash -VerifyOnly }
    catch {
        if ($_.Exception.Message -eq $Message) { return }
        throw
    }
    throw "Expected refusal: $Message"
}
try {
    $files = 'banto-hub.exe','banto-hub-elev.exe','banto-alarm-server.exe',
        'banto-scada-desktop.exe','CDLA-Permissive-2.0.txt','LICENSE-industrial.txt',
        'LICENSE-scada.txt','revisions.txt'
    $lines = foreach ($name in $files) {
        $path = Join-Path $dir $name
        if ($name -eq 'revisions.txt') {
            @('temp-scada ' + $bundle.Substring(9,8) + ('0' * 32)
              'banto-industrial e1db60985d4ba0e6b51294d8186dc5e43ba28425') |
                Set-Content -LiteralPath $path -Encoding ascii
        } else {
            Set-Content -LiteralPath $path -Value $name -Encoding ascii
        }
        (Get-FileHash -LiteralPath $path).Hash.ToLowerInvariant() + " *$name"
    }
    $manifest = Join-Path $dir 'SHA256SUMS.txt'
    $lines | Set-Content -LiteralPath $manifest -Encoding ascii
    $hash = (Get-FileHash -LiteralPath $manifest).Hash
    & $script -Bundle $bundle -ManifestHash $hash -VerifyOnly
    try {
        & $script -Bundle $bundle -ManifestHash $hash -VerifyOnly -RegisterHub
        throw 'Conflicting modes accepted'
    } catch {
        if ($_.Exception.Message -ne 'Choose either verification or registration') { throw }
    }
    foreach ($switches in @(@{ RegisterHub = $true }, @{ VerifyOnly = $true })) {
        try {
            & $script -Bundle $bundle -ManifestHash $hash -InitializeHub @switches
            throw 'Conflicting initialization accepted'
        } catch {
            if ($_.Exception.Message -ne 'Initialization must run alone') { throw }
        }
    }
    $exe = Join-Path $dir $files[0]
    Set-Content -LiteralPath $exe -Value 'changed'
    Assert-I8BundleRejected 'Hash mismatch: banto-hub.exe'
    Add-Content -LiteralPath $manifest -Value 'changed'
    Assert-I8BundleRejected 'Manifest changed'
    Remove-Item -LiteralPath $exe
    Assert-I8BundleRejected 'Unexpected bundle contents'
    Set-Content -LiteralPath (Join-Path $dir 'unexpected.db') -Value 'fixture'
    Assert-I8BundleRejected 'Unexpected bundle entry'
    'PASS changed executable and manifest, missing and unexpected files'
} finally {
    # Only the synthetic files created in this fresh directory.
    if ((Resolve-Path -LiteralPath $dir).Path -ne (Join-Path $target $bundle)) { throw 'Unexpected fixture path' }
    foreach ($name in ($files + 'SHA256SUMS.txt' + 'unexpected.db')) {
        $path = Join-Path $dir $name
        if (Test-Path -LiteralPath $path -PathType Leaf) { Remove-Item -LiteralPath $path }
    }
    [IO.Directory]::Delete($dir)
}
