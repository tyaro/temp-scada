# PowerShell 7. Only stages the upstream integration test inside target.
param([string]$Industrial = "$PSScriptRoot/../../../banto-industrial", [switch]$BuildOnly, [switch]$HostProbe, [switch]$WindowsCredential, [switch]$CredentialRestart, [switch]$BuildGuest, [switch]$BuildPeer, [switch]$Desktop, [string]$ListenIP, [string]$PeerIP)
$ErrorActionPreference = "Stop"
if ($BuildGuest -and (!$IsWindows -or $PSBoundParameters.Count -ne 1)) { throw 'Use -BuildGuest alone on Windows' }
if ($HostProbe -and (!$IsWindows -or $WindowsCredential -or $CredentialRestart -or $BuildOnly -or $BuildPeer -or $Desktop -or $ListenIP -or $PeerIP -or !$env:I8_ALARM_PORT -or !$env:I8_ALARM_PID)) {
    throw "Use hosts.py for the isolated console test"
}
if (($WindowsCredential -or $CredentialRestart) -and (($WindowsCredential -and $CredentialRestart) -or !$IsWindows -or $BuildOnly -or $BuildPeer -or $Desktop -or $ListenIP -or $PeerIP)) {
    throw "Select only one Windows credential test on Windows"
}
$ind = (Resolve-Path -LiteralPath $Industrial).Path.Replace('\','/')
$scada = (Resolve-Path -LiteralPath "$PSScriptRoot/../..").Path.Replace('\','/')
# v0.3.0-alpha.12 keeps the classes; v0.3.0-alpha.11 is the release before it.
$revs = @{
    'e9429228c5a0dcf433c9955a5a1474aba5cbbc2c' = 'i8-acceptance'
    '134255df814d321eb92a84092be58a84e2cf199f' = 'i8-acceptance-alpha11'
}
$rev = git -C $ind rev-parse HEAD
if (!$revs.ContainsKey("$rev")) { throw "Expected banto-industrial $($revs.Keys -join ' or ')" }
$env:I8_ALARM_CLASSES = if ($rev.StartsWith('e9429228')) { '1' } else { '0' }
$changes = git -C $ind status --porcelain
if ($LASTEXITCODE -ne 0 -or $changes) { throw "Expected a clean banto-industrial checkout" }
$dir = "$scada/target/$($revs["$rev"])"
$tests = "$ind/apps/banto-alarm-server/core/tests"
New-Item -ItemType Directory -Force "$dir/src" | Out-Null
# Cargo releases its build lock before running the test executable. Hold
# a separate lock through staging and execution to avoid Windows LNK1104.
$lock = [IO.File]::Open("$dir/run.lock", 'OpenOrCreate', 'ReadWrite', 'None')
try {
    $manifest = (Get-Content -Raw "$PSScriptRoot/Cargo.toml.in").Replace('@SCADA@',$scada).Replace('@IND@',$ind)
    Set-Content -Encoding utf8NoBOM "$dir/Cargo.toml" $manifest
    if (!(Test-Path "$dir/Cargo.lock")) { Copy-Item "$ind/Cargo.lock" "$dir/Cargo.lock" }
    # Plant is private to this test. Compile our case in its module, retaining
    # the original common fixture and pointing sqlx at the original migrations.
    $plant = Get-Content -Raw "$tests/e2e_plc_sim.rs"
    $plant = $plant.Replace('mod common;', "#[path = `"$tests/common/mod.rs`"] mod common;")
    if ($Desktop) {
        if ($ListenIP -or $PeerIP -or !$env:I8_DESKTOP) { throw "Use desktop.mjs for the isolated desktop test" }
        $project = Get-Content -Raw -LiteralPath "$env:I8_DESKTOP/process.project.json" | ConvertFrom-Json
        $projectId = [guid]::Parse($project.manifest.projectId)
        $alarmId = [guid]::Parse($project.alarms.definitions[0].id)
        $plant = $plant.Replace('"project-a"', ('"' + $projectId + '"')).Replace('"alarm-1"', ('"' + $alarmId + '"'))
    }
    $migrations = [IO.Path]::GetRelativePath($dir, "$ind/apps/banto-hub/core/migrations-sqlite").Replace([char]92,[char]47)
    $issuer = (Get-Content -Raw "$tests/issuer/mod.rs").Replace('../../banto-hub/core/migrations-sqlite',$migrations)
    Set-Content -Encoding utf8NoBOM "$dir/src/issuer.rs" $issuer
    $mirror = "#[path = `"$scada/apps/banto-scada/src-tauri/src/server_alarm.rs`"] #[allow(dead_code)] mod runtime_mirror;"
    $parts = foreach ($name in 'acceptance','recovery','sessions','buzzer','restart','desktop','release_editor','definitions','labels','rollback','switching') {
        Get-Content -Raw -LiteralPath "$PSScriptRoot/$name.rs"
    }
    Set-Content -Encoding utf8NoBOM "$dir/src/lib.rs" ("#![cfg(test)]`n" + $plant + "`n" + $mirror + "`n" + ($parts -join "`n"))
    Copy-Item -LiteralPath "$PSScriptRoot/windows_credential.rs" -Destination "$dir/src/windows_credential.rs"
    if ($BuildGuest) {
        New-Item -ItemType Directory -Force "$dir/src/bin" | Out-Null
        New-Item -ItemType Directory -Force "$dir/src/bin/runtime_guest" | Out-Null
        New-Item -ItemType Directory -Force "$dir/src/bin/shared_vm" | Out-Null
        Copy-Item "$PSScriptRoot/shared_vm.rs" "$dir/src/bin/shared_vm/mod.rs"
        Copy-Item "$PSScriptRoot/hub_gap.rs" "$dir/src/bin/runtime_guest/hub_gap.rs"
        Copy-Item "$PSScriptRoot/closed.rs" "$dir/src/bin/runtime_guest/closed.rs"
        Copy-Item "$PSScriptRoot/conflict.rs" "$dir/src/bin/runtime_guest/conflict.rs"
        Copy-Item "$PSScriptRoot/runtime_guest.rs" "$dir/src/bin/runtime_guest/mod.rs"
        Copy-Item "$PSScriptRoot/guest.rs" "$dir/src/bin/i8-guest.rs"
        # The clean Windows guest has no Visual C++ Redistributable.
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
        cargo build --offline --manifest-path "$dir/Cargo.toml" --target x86_64-pc-windows-msvc --bin i8-guest -j 8
        exit $LASTEXITCODE
    }
    if ($BuildPeer) {
        New-Item -ItemType Directory -Force "$dir/src/bin" | Out-Null
        Copy-Item "$PSScriptRoot/peer.rs" "$dir/src/bin/i8-peer.rs"
        cargo build --offline --manifest-path "$dir/Cargo.toml" --bin i8-peer -j 4
        exit $LASTEXITCODE
    }
    $argsList = @('test','--offline','--manifest-path',"$dir/Cargo.toml",'--lib','-j','4')
    if ($BuildOnly) { $argsList += '--no-run' }
    if ($HostProbe) {
        $owner = Get-NetTCPConnection -State Listen -LocalAddress '127.0.0.1' -LocalPort ([uint16]$env:I8_ALARM_PORT) -OwningProcess ([uint32]$env:I8_ALARM_PID)
        if (!$owner -or (Get-Process -Id $owner.OwningProcess).Path -ne (Resolve-Path "$scada/target/i8-hosts/debug/banto-alarm-server.exe").Path) {
            throw "Expected disposable Alarm Server"
        }
        cargo @argsList -- --exact --ignored i8_host_refusal
    } elseif ($CredentialRestart) {
        cargo @argsList -- --exact --ignored --nocapture windows_credential::restart
    } elseif ($WindowsCredential) {
        cargo @argsList -- --exact --ignored --nocapture i8_windows_credential_acceptance
    } elseif ($Desktop) {
        cargo @argsList -- --exact --ignored --nocapture i8_desktop_acceptance
    } elseif ($ListenIP -and $PeerIP) {
        $env:I8_LISTEN = $ListenIP
        $env:I8_PEER = $PeerIP
        cargo @argsList -- --exact --ignored --nocapture i8_lan_acceptance
    } elseif ($ListenIP -or $PeerIP) { throw "Specify both addresses" }
    else { cargo @argsList -- --exact i8_scada_acceptance i8_recovery_acceptance i8_sessions_acceptance i8_buzzer_acceptance i8_restart_acceptance i8_definition_acceptance i8_labels_acceptance i8_switching_acceptance --test-threads=1 }
    exit $LASTEXITCODE
} finally {
    $lock.Dispose()
}
