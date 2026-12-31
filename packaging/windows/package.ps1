# .\packaging\windows\package.ps1 -Version 0.1.0 -BinDir target/release -OutDir dist
# Set ISCC to the path to ISCC.exe for a nonstandard Inno Setup installation.
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?\z')]
    [string] $Version,
    [string] $BinDir = 'target/release',
    [string] $OutDir = 'dist'
)
$ErrorActionPreference = 'Stop'

$compiler = $env:ISCC
if (-not $compiler) {
    $compiler = 'ISCC.exe'
    :search foreach ($major in 7, 6) {
        foreach ($dir in $env:ProgramFiles, ${env:ProgramFiles(x86)}, "$env:LOCALAPPDATA/Programs") {
            if ($dir -and (Test-Path -LiteralPath "$dir/Inno Setup $major/ISCC.exe" -PathType Leaf)) {
                $compiler = "$dir/Inno Setup $major/ISCC.exe"
                break search
            }
        }
    }
}
if (-not (Get-Command $compiler -CommandType Application -ErrorAction SilentlyContinue)) {
    throw 'Install Inno Setup 6.3+ or set ISCC to the path to ISCC.exe.'
}

$root = (Get-Item -LiteralPath "$PSScriptRoot/../..").FullName
$out = (New-Item -ItemType Directory -Force -Path $OutDir).FullName
$name = "agent-daw-$Version-windows-x86_64"
$work = Join-Path $out ('.agent-daw-' + [Guid]::NewGuid())
$payload = Join-Path $work $name
$zip = Join-Path $work "$name.zip"
$installer = Join-Path $work "$name-setup.exe"
try {
    # Both formats use exactly this fresh staging directory, never the entire build tree.
    New-Item -ItemType Directory -Path "$payload/licenses", "$payload/samples" -Force | Out-Null
    foreach ($binary in 'agent-daw.exe', 'agent-daw-gui.exe') {
        Copy-Item -LiteralPath "$BinDir/$binary" -Destination $payload
    }
    foreach ($file in 'LICENSE', 'README.md', 'README-Cadenza.md', 'crates/notes/models/LICENSE-basic-pitch') {
        Copy-Item -LiteralPath "$root/$file" -Destination $payload
    }
    Copy-Item -LiteralPath "$root/crates/notes/models/README.md" -Destination "$payload/licenses/README-basic-pitch.md"
    Copy-Item -LiteralPath "$root/crates/app/assets/fonts/OFL-IBM-Plex.txt" -Destination "$payload/licenses"
    Copy-Item -LiteralPath "$root/crates/library/packs/core/pack.json" -Destination "$payload/licenses/core-pack.json"
    Copy-Item -LiteralPath "$root/assets/samples/CREDITS.md" -Destination "$payload/samples"
    $samples = @(Get-ChildItem -LiteralPath "$root/assets/samples" -File -Filter '*.flac')
    if (!$samples.Count) { throw 'No factory samples found.' }
    $samples | Copy-Item -Destination "$payload/samples"

    $numeric = ($Version -split '[-+]')[0]
    & $compiler "/DAppVersion=$Version" "/DNumericVersion=$numeric" "/DDist=$payload" `
        "/DOutputDir=$work" (Join-Path $PSScriptRoot 'cadenza.iss')
    if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $installer -PathType Leaf)) {
        throw "ISCC failed to build $name-setup.exe (exit $LASTEXITCODE)."
    }
    Compress-Archive -LiteralPath $payload -DestinationPath $zip
    Move-Item -LiteralPath $zip, $installer -Destination $out -Force
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
