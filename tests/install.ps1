# pwsh -NoProfile -File tests/install.ps1
# Exercise real ZIP extraction and receipt checks with mock GitHub, Authenticode, registry and COM.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/../install.ps1"

function Assert-True($Condition) {
    if (!$Condition) { throw "Assertion failed at $($MyInvocation.Line)" }
}

function Assert-Rejected([scriptblock] $Run, [string] $Expected) {
    try { & $Run } catch {
        if ($_.Exception.Message -like "*$Expected*") { return }
        throw
    }
    throw "Expected an error containing '$Expected'."
}

function Invoke-RestMethod($Uri, [switch] $UseBasicParsing) {
    Assert-True ($Uri -ceq 'https://api.github.com/repos/itsoltech/agent-daw/releases/latest')
    @{tag_name = $script:latestTag}
}

function Invoke-WebRequest($Uri, $OutFile, [switch] $UseBasicParsing) {
    $base = 'https://github.com/itsoltech/agent-daw/releases/download/agent-daw-v0.2.0'
    if ($Uri -ceq "$base/SHA256SUMS") {
        $script:sums | Set-Content -LiteralPath $OutFile
    } elseif ($Uri -ceq "$base/$script:asset") {
        Copy-Item -LiteralPath $script:zip -Destination $OutFile
    } else {
        throw "Unexpected URL $Uri"
    }
}

function Get-AuthenticodeSignature([string] $LiteralPath) {
    $file = Get-Item -LiteralPath $LiteralPath
    Assert-True ($file.Directory.Name -ceq $script:name)
    Assert-True ($file.Directory.Parent.Name -like '.agent-daw-*')
    $script:verified += $file.Name
    $script:signatures[$file.Name]
}

function Get-AgentUserPath { $script:mockPath }
function Set-AgentUserPath([string] $Value) { $script:mockPath = $Value }

function Get-AgentShortcut([string] $Path) {
    if (Test-Path -LiteralPath $Path) {
        return (Get-Content -LiteralPath $Path -Raw | ConvertFrom-Json)
    }
    $link = [pscustomobject]@{Path=$Path; TargetPath=''; Description=''; Arguments=''; WorkingDirectory=''}
    $link | Add-Member -MemberType ScriptMethod -Name Save -Value {
        $this | ConvertTo-Json | Set-Content -LiteralPath $this.Path
    }
    $link
}

$tmpRoot = Join-Path ([IO.Path]::GetTempPath()) ('agent-daw-install-test-' + [Guid]::NewGuid())
$dest = Join-Path $tmpRoot 'Programs/Agent DAW'
$lnk = Join-Path $tmpRoot 'Agent DAW.lnk'
$options = @{ InstallDir = $dest; Shortcut = $lnk }
$basePath = '%USERPROFILE%\bin;C:\Program Files\Other'
$mockPath = $basePath
$name = 'agent-daw-0.2.0-windows-x86_64'
$payload = Join-Path $tmpRoot $name
$asset = "$name.zip"
$zip = Join-Path $tmpRoot $asset
$valid = @{ Status = 'Valid'; SignatureType = 'Authenticode'; SignerCertificate = 'Test' }
$signatures = @{ 'agent-daw.exe' = $valid; 'agent-daw-gui.exe' = $valid }
$verified = @()

try {
    [IO.Directory]::CreateDirectory("$payload/samples") | Out-Null
    foreach ($file in 'agent-daw.exe', 'agent-daw-gui.exe', 'samples/707 Kick.flac') {
        Set-Content -LiteralPath "$payload/$file" -Value 'test'
    }
    Compress-Archive -LiteralPath $payload -DestinationPath $zip
    $hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash

    $sums = "$hash  $name-setup.exe"
    Assert-Rejected { Install-AgentDaw @options -Version '../escape' } 'Expected a release tag'
    foreach ($latestTag in 'v0.2.0', '0.2.0', 'agent-daw-V0.2.0', 'agent-daw-v0.2') {
        Assert-Rejected { Install-AgentDaw @options } 'Expected a release tag'
    }
    $latestTag = 'agent-daw-v0.2.0'
    Assert-Rejected { Install-AgentDaw @options } 'SHA256SUMS'
    $sums = "$hash *$asset", "$hash  $asset"
    Assert-Rejected { Install-AgentDaw @options } 'SHA256SUMS'
    $sums = "$('0' * 64)  $asset"
    Assert-Rejected { Install-AgentDaw @options } 'Checksum mismatch'
    Assert-True (!(Test-Path -LiteralPath $dest))
    Assert-True ($verified.Count -eq 0)
    $sums = "$hash  $name-setup.exe", "$hash *$asset"

    foreach ($result in $null, @{ Status = 'NotSigned' }, @{ Status = 'Valid'; SignatureType = 'Authenticode' }) {
        $signatures['agent-daw.exe'] = $result
        Assert-Rejected { Install-AgentDaw @options } 'Authenticode signature on agent-daw.exe'
    }
    $signatures['agent-daw.exe'] = $valid
    $signatures['agent-daw-gui.exe'] = @{ Status = 'Valid'; SignatureType = 'Catalog'; SignerCertificate = 'Test' }
    Assert-Rejected { Install-AgentDaw @options } 'Authenticode signature on agent-daw-gui.exe'
    $signatures['agent-daw-gui.exe'] = $valid
    Assert-True (!(Test-Path -LiteralPath $dest))
    Assert-True (!(Test-Path -LiteralPath $lnk))
    Assert-True ($mockPath -ceq $basePath)

    [IO.Directory]::CreateDirectory($dest) | Out-Null
    Set-Content -LiteralPath "$dest/agent-daw-gui.exe" 'portable installation'
    Assert-Rejected { Install-AgentDaw @options } 'another installation'
    Assert-Rejected { Install-AgentDaw @options -Uninstall } 'another installation'
    Remove-Item -LiteralPath "$dest/agent-daw-gui.exe"
    Set-Content -LiteralPath $lnk 'other shortcut'
    Assert-Rejected { Install-AgentDaw @options } 'unrelated shortcut'
    Remove-Item -LiteralPath $lnk

    $verified = @()
    Install-AgentDaw @options
    Assert-True (($verified -join ',') -ceq 'agent-daw.exe,agent-daw-gui.exe')
    Assert-True ((Get-AgentShortcut $lnk).TargetPath -eq (Join-Path $dest 'agent-daw-gui.exe'))
    Assert-True (Test-Path -LiteralPath "$dest/agent-daw.exe")
    $latestTag = 'v0.2.0'
    foreach ($version in '0.2.0', 'v0.2.0', 'agent-daw-v0.2.0') {
        Install-AgentDaw @options -Version $version
    }
    $latestTag = 'agent-daw-v0.2.0'
    Assert-True ($mockPath -ceq "$basePath;$dest")
    $receipt = "$dest/.agent-daw-install.json"
    $saved = Get-Content -LiteralPath $receipt -Raw -Encoding UTF8
    $signatures['agent-daw-gui.exe'] = @{ Status = 'HashMismatch'; SignatureType = 'Authenticode'; SignerCertificate = 'Test' }
    Assert-Rejected { Install-AgentDaw @options } 'Authenticode signature on agent-daw-gui.exe'
    $signatures['agent-daw-gui.exe'] = $valid
    Assert-True ((Get-Content -LiteralPath $receipt -Raw -Encoding UTF8) -ceq $saved)
    $invalid = $saved | ConvertFrom-Json
    $invalid.Inventory = @()
    $invalid | ConvertTo-Json | Set-Content -LiteralPath $receipt -Encoding UTF8
    Assert-Rejected { Install-AgentDaw @options -Uninstall } 'contents'
    $saved | Set-Content -LiteralPath $receipt -Encoding UTF8
    if ($env:OS -ne 'Windows_NT') {
        New-Item -ItemType SymbolicLink -Path "$dest/link" -Target $tmpRoot | Out-Null
        Assert-Rejected { Install-AgentDaw @options -Uninstall } 'Unexpected link'
        Remove-Item -LiteralPath "$dest/link"
    }
    Set-Content -LiteralPath "$dest/samples/my song.cdz" 'mine'
    Assert-Rejected { Install-AgentDaw @options -Uninstall } 'contents'
    Assert-Rejected { Install-AgentDaw @options } 'contents'
    Remove-Item -LiteralPath "$dest/samples/my song.cdz"
    Set-Content -LiteralPath "$dest/agent-daw.exe" 'changed'
    Assert-Rejected { Install-AgentDaw @options -Uninstall } 'contents'
    Set-Content -LiteralPath "$dest/agent-daw.exe" 'test'
    Install-AgentDaw @options -Uninstall
    Assert-True (!(Test-Path -LiteralPath $dest))
    Assert-True (!(Test-Path -LiteralPath $lnk))
    Assert-True ($mockPath -ceq $basePath)

    # Respect an existing PATH entry and a shortcut replaced by the user.
    $mockPath = "$dest;$basePath"
    Install-AgentDaw @options -Version v0.2.0
    Set-Content -LiteralPath $lnk '{"TargetPath":"other"}'
    Install-AgentDaw @options -Uninstall
    Assert-True ($mockPath -ceq "$dest;$basePath")
    Assert-True ((Get-AgentShortcut $lnk).TargetPath -eq 'other')
    Write-Host 'install.ps1 checks passed'
} finally {
    Remove-Item -LiteralPath $tmpRoot -Recurse -Force
}
