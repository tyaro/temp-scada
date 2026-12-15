[CmdletBinding()]
param([Parameter(Mandatory)][string]$OutputDirectory)

$ErrorActionPreference = 'Stop'
$version = '2.9.4'
$expectedHash = '20F4ECC730DEFB71F1342EAEAEC4021DF13BE3D843ABBA0EFFE88EA5835FA079'
$relative = 'src/bundle/windows/nsis/installer.nsi'
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$upstream = Join-Path $OutputDirectory 'installer.upstream.nsi'
$null = New-Item -ItemType Directory -Path $OutputDirectory -Force
if (!(Test-Path -LiteralPath $upstream)) {
    $registry = Join-Path $cargo 'registry/src'
    $source = Get-ChildItem -LiteralPath $registry -Directory -ErrorAction SilentlyContinue |
        ForEach-Object { Join-Path $_.FullName "tauri-bundler-$version/$relative" } |
        Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if ($source) {
        Copy-Item -LiteralPath $source -Destination $upstream
    } else {
        $uri = "https://raw.githubusercontent.com/tauri-apps/tauri/tauri-bundler-v$version/crates/tauri-bundler/$relative"
        Invoke-WebRequest -UseBasicParsing -Uri $uri -OutFile $upstream
    }
}
if ((Get-FileHash -LiteralPath $upstream).Hash -ne $expectedHash) {
    throw 'Unexpected upstream Tauri NSIS template. Verify the pinned Tauri bundler and template.'
}
$content = [IO.File]::ReadAllText($upstream).Replace("`r`n", "`n")

# A previous NSIS install must go through in-place alarm update.
$anchor = '  ${IfThen} "$R0$R1" == "" ${|} Abort ${|}'
$content = $content.Replace($anchor, "$anchor`n  ; Banto SCADA: skip the uninstall-before-update page.`n  Abort")

$anchor = @'
  !insertmacro CheckIfAppIsRunning "${MAINBINARYNAME}.exe" "${PRODUCTNAME}"

  ; Copy main executable
'@ -replace '\r?\n', "`n"
$staged = @'
  !insertmacro CheckIfAppIsRunning "${MAINBINARYNAME}.exe" "${PRODUCTNAME}"

  ; Stage alarm assets outside the application. An alarm rollback leaves
  ; the existing SCADA files and the installed uninstaller untouched.
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  {{#each resources_dirs}}
    CreateDirectory "$PLUGINSDIR\\{{this}}"
  {{/each}}
  {{#each resources}}
    File /a "/oname={{this.[1]}}" "{{no-escape @key}}"
  {{/each}}
  !insertmacro BANTO_SCADA_INSTALL_STAGED_ALARM
  SetOutPath $INSTDIR

  ; Copy main executable
'@ -replace '\r?\n', "`n"
if (!$content.Contains($anchor)) { throw 'Could not locate the SCADA file installation section.' }
$content = $content.Replace($anchor, $staged)

$anchor = @'
Section Uninstall

  !ifmacrodef NSIS_HOOK_PREUNINSTALL
    !insertmacro NSIS_HOOK_PREUNINSTALL
  !endif

  !insertmacro CheckIfAppIsRunning "${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
'@ -replace '\r?\n', "`n"
$uninstall = @'
Section Uninstall

  ; Allow cancellation before stopping or removing the alarm service.
  !insertmacro CheckIfAppIsRunning "${MAINBINARYNAME}.exe" "${PRODUCTNAME}"

  !ifmacrodef NSIS_HOOK_PREUNINSTALL
    !insertmacro NSIS_HOOK_PREUNINSTALL
  !endif
'@ -replace '\r?\n', "`n"
if (!$content.Contains($anchor)) { throw 'Could not locate the SCADA uninstaller check.' }
$content = $content.Replace($anchor, $uninstall)
[IO.File]::WriteAllText((Join-Path $OutputDirectory 'installer.nsi'), $content, [Text.UTF8Encoding]::new($false))
