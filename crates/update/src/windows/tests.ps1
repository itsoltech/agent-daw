# pwsh -NoProfile -File crates/update/src/windows/tests.ps1
# Run the real helper and install.ps1 receipt reader against a temporary tree.
# Mock only Windows trust and Inno, without touching registry, PATH or shortcuts.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/../../../../install.ps1"
. "$PSScriptRoot/update.ps1"
Add-Type -AssemblyName System.IO.Compression

function Assert($Condition) {
    if (!$Condition) { throw ('Assertion failed at ' + $MyInvocation.Line) }
}

function Reject([scriptblock] $Run, [string] $Expected) {
    try { & $Run } catch {
        if ($_.Exception.Message.Contains($Expected)) { return }
        throw
    }
    throw ('Expected failure containing ' + $Expected)
}

function Get-AuthenticodeSignature([string] $LiteralPath) {
    $bytes = [IO.File]::ReadAllText($LiteralPath)
    if ($bytes -eq 'unsigned') { return }
    if ($bytes -eq 'swap') { [IO.File]::WriteAllText($LiteralPath, 'modified after verification') }
    return @{
        Status = if ($bytes -eq 'untrusted') { 'NotTrusted' } else { 'Valid' }
        SignatureType = if ($bytes -eq 'catalog') { 'Catalog' } else { 'Authenticode' }
        SignerCertificate = @{ Subject = if ($bytes -eq 'other') { 'CN=Other' } else { 'CN=Agent' } }
        TimeStamperCertificate = ($bytes -ne 'no timestamp')
    }
}

function New-Package([string] $Cli = 'new', [string] $Gui = 'new', [string] $Extra = '') {
    $stream = [IO.File]::Open($asset, 'Create', 'ReadWrite')
    $archive = [IO.Compression.ZipArchive]::new($stream, 'Create')
    try {
        $entries = @{ 'agent-daw.exe' = $Cli; 'samples\707 Kick.flac' = 'sample'; 'licenses/license.txt' = 'terms' }
        if ($Gui) { $entries['agent-daw-gui.exe'] = $Gui }
        foreach ($file in $entries.Keys) {
            $writer = [IO.StreamWriter]::new($archive.CreateEntry($prefix + $file).Open())
            try { $writer.Write($entries[$file]) } finally { $writer.Dispose() }
        }
        if ($Extra) { [void] $archive.CreateEntry($prefix + $Extra) }
    } finally { $archive.Dispose() }
}

$root = [IO.Path]::Combine([IO.Path]::GetTempPath(), ("Agent [2] & O'Brien " + [guid]::NewGuid()))
$dir = [IO.Path]::Combine($root, 'Agent DAW')
$download = [IO.Path]::Combine($root, 'download')
$asset = [IO.Path]::Combine($download, 'asset.zip')
$receipt = [IO.Path]::Combine($dir, '.agent-daw-install.json')
$shortcut = [IO.Path]::Combine([Environment]::GetFolderPath('Programs'), 'Agent DAW.lnk')
$prefix = 'agent-daw-1.2.3-windows-x86_64/'
$env:DAW_UPDATE_EXE = [IO.Path]::Combine($dir, 'agent-daw.exe')
$env:DAW_UPDATE_DIR = $dir
$env:DAW_UPDATE_ASSET = $asset
$env:DAW_UPDATE_VERSION = '1.2.3'
$env:DAW_UPDATE_PARENT = '2147483647'
$env:DAW_UPDATE_SHA256 = ''
$env:DAW_UPDATE_RELAUNCH = '0'
try {
    [void] [IO.Directory]::CreateDirectory($dir)
    [void] [IO.Directory]::CreateDirectory($download)
    [IO.File]::WriteAllText($env:DAW_UPDATE_EXE, 'old')
    [IO.File]::WriteAllText("$dir/agent-daw-gui.exe", 'old')
    $initial = @{
        Format = 'Agent DAW install v1'
        Dir = $dir
        Shortcut = $shortcut
        AddedPath = $true
        Inventory = (Get-AgentInventory $dir | Sort-Object) -join [char]10
    }
    [IO.File]::WriteAllText($receipt, ($initial | ConvertTo-Json), [Text.Encoding]::UTF8)
    Reject { Wait-ForExit $PID 1 } 'Timed out'
    New-Package
    Invoke-AgentUpdate
    Assert ([IO.File]::ReadAllText($env:DAW_UPDATE_EXE) -ceq 'old')
    Assert ([IO.File]::Exists($asset))
    foreach ($bad in 'unsigned', 'untrusted', 'catalog', 'other', 'no timestamp') {
        New-Package -Gui $bad
        Reject { Invoke-AgentUpdate } 'Authenticode'
    }
    New-Package -Cli 'other'
    Reject { Invoke-AgentUpdate } 'publisher'
    New-Package -Gui ''
    Reject { Invoke-AgentUpdate } 'Missing agent-daw-gui.exe'
    foreach ($extra in '../outside', 'samples/../escape.flac', 'samples/con.flac', 'agent-daw.exe',
                       'agent-daw.exe.', 'samples/stream:ads.flac', 'plugin.dll', '.agent-daw-install.json') {
        New-Package -Extra $extra
        Reject { Invoke-AgentUpdate } 'ZIP path'
    }
    Assert ([IO.Directory]::GetDirectories($root).Count -eq 2)

    New-Package
    $old = Read-Install $dir $shortcut
    $backup = [IO.Path]::Combine($root, 'previous')
    $missing = [IO.Path]::Combine($root, 'missing')
    # A failed second move must restore the previous tree.
    Reject { Swap-Install $dir $missing $backup $old '' } 'Move'
    Assert (![IO.Directory]::Exists($backup))
    Assert ((Read-AgentReceipt $dir $shortcut).Inventory -ceq $initial.Inventory)
    [IO.File]::WriteAllText("$dir/project.cdz", 'mine')
    Reject { Invoke-AgentUpdate } 'contents'
    Reject { Swap-Install $dir $missing $backup $old '' } 'contents'
    Assert ([IO.File]::ReadAllText("$dir/project.cdz") -ceq 'mine')
    [IO.File]::Delete("$dir/project.cdz")
    [IO.File]::WriteAllText("$dir/agent-daw-gui.exe", 'modified')
    Reject { Invoke-AgentUpdate } 'contents'
    [IO.File]::WriteAllText("$dir/agent-daw-gui.exe", 'old')
    if ($env:OS -ne 'Windows_NT') {
        [void] [IO.Directory]::CreateSymbolicLink("$dir/link", $root)
        Reject { Invoke-AgentUpdate } 'link'
        [IO.Directory]::Delete("$dir/link")
    }
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    [IO.File]::AppendAllText($asset, 'modified')
    Reject { Invoke-AgentUpdate } 'changed since verification'
    Assert ([IO.File]::ReadAllText($env:DAW_UPDATE_EXE) -ceq 'old')
    Assert ([IO.File]::Exists($asset))
    [IO.File]::WriteAllText("$download/foreign", 'mine')
    New-Package -Gui 'swap'
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Reject { Invoke-AgentUpdate } 'contents'
    Assert ((Read-AgentReceipt $dir $shortcut).Inventory -ceq $initial.Inventory)

    function Start-VerifiedProcess($Info) {
        if ($Info.FileName -eq $asset) {
            $script:flags = $Info.Arguments
            $p = [pscustomobject]@{ ExitCode = 0 }
            $p | Add-Member -MemberType ScriptMethod -Name WaitForExit -Value { }
            $p | Add-Member -MemberType ScriptMethod -Name Dispose -Value { }
            return $p
        }
        Assert ($Info.WorkingDirectory -eq $dir)
        Assert ($Info.FileName -eq [IO.Path]::Combine($dir, 'agent-daw-gui.exe'))
        throw 'Test relaunch failure'
    }
    $env:DAW_UPDATE_RELAUNCH = '1'
    New-Package
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Reject { Invoke-AgentUpdate } 'Test relaunch failure'
    Assert ((Read-AgentReceipt $dir $shortcut).Inventory -ceq $initial.Inventory)
    $env:DAW_UPDATE_RELAUNCH = '0'
    New-Package
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash.ToLowerInvariant()
    Invoke-AgentUpdate
    $updated = Read-AgentReceipt $dir $shortcut
    Assert ($updated.AddedPath -and $updated.Inventory -cne $initial.Inventory)
    Assert ([IO.File]::ReadAllText($env:DAW_UPDATE_EXE) -ceq 'new')
    Assert ([IO.File]::ReadAllText("$dir/samples/707 Kick.flac") -ceq 'sample')
    Assert ([IO.Directory]::GetDirectories($root).Count -eq 2)
    Assert (![IO.File]::Exists($asset))
    Assert ([IO.File]::ReadAllText("$download/foreign") -ceq 'mine')

    function Get-InnoScope($Dir) { return '/CURRENTUSER' }
    $flags = ''
    $env:DAW_UPDATE_VERSION = ''
    $env:DAW_UPDATE_RELAUNCH = '1'
    [IO.File]::WriteAllText($asset, 'other')
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Reject { Invoke-AgentUpdate } 'publisher'
    Assert (!$flags)
    [IO.File]::WriteAllText($asset, 'valid')
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Invoke-AgentUpdate
    Assert ($flags.Contains('/CURRENTUSER') -and $flags.Contains('/SILENT') -and $flags.Contains('/RELAUNCH=1'))
    Start-Setup $asset '/ALLUSERS' $false
    Assert ($flags.Contains('/ALLUSERS') -and !$flags.Contains('/RELAUNCH'))
    Write-Host 'Windows update checks passed'
} finally {
    if ([IO.Directory]::Exists($root)) { [IO.Directory]::Delete($root, $true) }
}
