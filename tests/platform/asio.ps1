# Run from the checkout in a fresh pwsh step on windows-2022 after setting up Rust.
# Steinberg SDK under its GPLv3 option. This job only builds and tests locally.
#requires -Version 7.4
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

function Expand-AsioSdk([string] $Archive, [string] $Destination) {
    $sha256 = 'ef5c3d2d6ce0ee83adfd90dad9fc1c77a7e0e82e46218312ff610919503d8da6'
    if ((Get-FileHash -LiteralPath $Archive -Algorithm SHA256).Hash -ne $sha256) {
        throw 'Unexpected ASIO SDK checksum'
    }
    Expand-Archive -LiteralPath $Archive -DestinationPath $Destination
    $sdk = Join-Path $Destination 'ASIOSDK'
    foreach ($path in 'common/asio.h', 'common/asiosys.h', 'host/asiodrivers.h', 'host/pc/asiolist.h') {
        if (!(Test-Path -LiteralPath (Join-Path $sdk $path) -PathType Leaf)) {
            throw "ASIO SDK missing $path"
        }
    }
    $env:CPAL_ASIO_DIR = $sdk
    $env:INCLUDE = "$sdk;$env:INCLUDE"
    # bindgen uses shell quoting. Keep paths with spaces and Windows separators intact.
    $env:BINDGEN_EXTRA_CLANG_ARGS_x86_64_pc_windows_msvc = '-I"' + $sdk.Replace('\', '/') + '"'
}

function Assert-AudioHosts($Reply, [string] $Selected) {
    $data = $Reply.data
    if (!$Reply.ok -or $data.audio_hosts[0] -cne 'WASAPI' -or
        $data.audio_hosts -cnotcontains 'ASIO' -or $data.default_audio_host -cne 'WASAPI' -or
        $data.audio_host -cne $Selected -or $data.warnings.Count) {
        throw "Expected WASAPI as default and $Selected selected, got $($Reply | ConvertTo-Json -Compress)"
    }
}

# Preload MSVC so asio-sys never has to invoke vcvarsall and print its environment.
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
$vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'MSVC C++ tools are required' }
& "$vs/Common7/Tools/Launch-VsDevShell.ps1" -Arch amd64 -HostArch amd64 -SkipAutomaticLocation
if (!$env:VCINSTALLDIR -or !$env:INCLUDE -or (Test-Path Env:DOCS_RS)) { throw 'Expected MSVC and real ASIO bindings' }
$env:LIBCLANG_PATH = Join-Path $env:ProgramFiles 'LLVM/bin'
$env:CLANG_PATH = Join-Path $env:LIBCLANG_PATH 'clang.exe'
if (!(Test-Path "$env:LIBCLANG_PATH/libclang.dll")) { throw 'LLVM libclang is required' }
& $env:CLANG_PATH --version

# asio-sys reuses existing bindings in OUT_DIR even when CPAL_ASIO_DIR changes.
$tempRoot = $env:RUNNER_TEMP ?? [System.IO.Path]::GetTempPath()
$work = (New-Item -ItemType Directory -Path (Join-Path $tempRoot ([guid]::NewGuid().ToString('N')))).FullName
Write-Output "Using temporary build directory $work"
$env:CARGO_TARGET_DIR = Join-Path $work 'target'
$zip = Join-Path $work 'sdk.zip'
$uri = 'https://download.steinberg.net/sdk_downloads/ASIO-SDK_2.3.5_2026-12-10.zip'
Invoke-WebRequest -Uri $uri -MaximumRedirection 0 -OutFile $zip
Expand-AsioSdk $zip $work

$target = 'x86_64-pc-windows-msvc'
$env:AGENT_DAW_AUDIO_HOST = $null
cargo test --locked --target $target -p cadenza-engine --features audio-asio --lib audio_host::tests::
cargo build --locked --target $target -p agent-daw --features audio-asio --bin agent-daw
$cli = Join-Path $env:CARGO_TARGET_DIR "$target/debug/agent-daw.exe"
foreach ($hostName in 'WASAPI', 'ASIO') {
    if ($hostName -eq 'ASIO') { $env:AGENT_DAW_AUDIO_HOST = $hostName }
    $reply = & $cli --home "$work/state" --json devices --hosts | ConvertFrom-Json
    Assert-AudioHosts $reply $hostName
}
