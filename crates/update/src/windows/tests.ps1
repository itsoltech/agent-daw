# pwsh -NoProfile -File crates/update/src/windows/tests.ps1
# Run the real helper and install.ps1 receipt reader against a temporary tree.
# Mock trust, known folders and process creation. No registry, PATH or shortcut writes.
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
    $script:lastChecked = $LiteralPath
    $bytes = [IO.File]::ReadAllText($LiteralPath)
    if ($bytes -eq 'unsigned') { return }
    if ($bytes -eq 'changed signer' -and [IO.Path]::GetDirectoryName($LiteralPath) -ceq $script:launchDir) {
        $bytes = 'other'
    }
    if ($bytes -eq 'swap') { [IO.File]::WriteAllText($LiteralPath, 'modified after verification') }
    if ($bytes -eq 'collision') {
        # A different install appears after checking the destination.
        [void] [IO.Directory]::CreateDirectory($script:target)
        [IO.File]::WriteAllText("$script:target/foreign", 'mine')
    }
    return @{
        Status = if ($bytes -eq 'untrusted') { 'NotTrusted' } else { 'Valid' }
        SignatureType = if ($bytes -eq 'catalog') { 'Catalog' } else { 'Authenticode' }
        SignerCertificate = @{ Subject = if ($bytes -eq 'other') { 'CN=Other' } else { 'CN=Agent' } }
        TimeStamperCertificate = ($bytes -ne 'no timestamp')
    }
}

function Start-ChildProcess($Info) {
    Assert (!$Info.UseShellExecute)
    foreach ($key in $Info.EnvironmentVariables.Keys) {
        Assert ($key -notlike 'DAW_UPDATE_*' -and $key -ne 'PSModulePath')
    }
    $process = [pscustomobject]@{ ExitCode = $script:setupExit }
    $process | Add-Member -MemberType ScriptMethod -Name Dispose -Value { }
    if ($Info.FileName -ceq $script:asset) {
        $script:events += 'setup'
        $expected = $script:scope + ' /SP- /SILENT /SUPPRESSMSGBOXES /NORESTART /NOCLOSEAPPLICATIONS /NORESTARTAPPLICATIONS'
        Assert ($Info.Arguments -ceq ($expected + ' /DIR="' + $script:dir + '"'))
        $process | Add-Member -MemberType ScriptMethod -Name WaitForExit -Value {
            $script:events += 'wait'
            if ($script:installedGui) {
                [IO.File]::WriteAllText("$script:dir/agent-daw-gui.exe", $script:installedGui)
            }
        }
    } else {
        $script:events += 'gui'
        Assert ($Info.WorkingDirectory -ceq $script:launchDir)
        Assert ($Info.FileName -ceq [IO.Path]::Combine($script:launchDir, 'agent-daw-gui.exe'))
        Assert ($script:lastChecked -ceq $Info.FileName)
        Assert ($Info.Arguments -ceq $script:launchArgs)
        if ($script:editOnLaunch) {
            [IO.File]::WriteAllText("$script:launchDir/project.cdz", 'mine')
        }
        if ($script:failLaunch) { throw 'Test relaunch failure' }
    }
    return $process
}

function Assert-Events([string] $Expected = '') {
    Assert (($script:events -join ' ') -ceq $Expected)
    $script:events = @()
}

function Get-InnoScope($Dir) {
    Assert ($Dir -ceq $script:dir)
    return $script:scope
}

function Get-LocalAppData { return $script:localData }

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

$root = [IO.Path]::Combine([IO.Path]::GetTempPath(), ("Agent [2] & O'Brien " + [char]0x97F3 + [guid]::NewGuid()))
$dir = [IO.Path]::Combine($root, 'Agent DAW')
$project = [IO.Path]::Combine($root, ('Test $($HOME) & %TEMP% [4] ''mix'' ' + [char]0x266B + '.cdz'))
$localData = [IO.Path]::Combine($root, 'Local')
$target = [IO.Path]::Combine($localData, 'Agent DAW Portable')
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
$env:DAW_UPDATE_PERSONAL = '0'
$env:DAW_UPDATE_REOPEN = $project
$events = @()
$launchDir = $dir
$launchArgs = '"' + $project + '"'
$failLaunch = $false
$editOnLaunch = $false
$scope = '/CURRENTUSER'
$setupExit = 0
$installedGui = ''
try {
    Assert ((Get-QuotedPath 'C:\path\') -ceq '"C:\path\\"')
    Reject { Get-QuotedPath 'x" /RELAUNCH=1' } 'Invalid Windows path'
    [void] [IO.Directory]::CreateDirectory($dir)
    [void] [IO.Directory]::CreateDirectory($download)
    [IO.File]::WriteAllText($project, 'saved project')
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

    # Managed ZIP preflight never starts a process, even with a restart flag.
    $env:DAW_UPDATE_SHA256 = ''
    $env:DAW_UPDATE_RELAUNCH = '1'
    New-Package
    Invoke-AgentUpdate
    Assert-Events
    $failLaunch = $true
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Reject { Invoke-AgentUpdate } 'Test relaunch failure'
    Assert-Events 'gui'
    Assert ((Read-AgentReceipt $dir $shortcut).Inventory -ceq $initial.Inventory)
    New-Package -Gui 'changed signer'
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Reject { Invoke-AgentUpdate } 'publisher'
    Assert-Events
    Assert ((Read-AgentReceipt $dir $shortcut).Inventory -ceq $initial.Inventory)
    # A CLI update must ignore any project path and leave the GUI closed.
    $failLaunch = $false
    $env:DAW_UPDATE_RELAUNCH = '0'
    New-Package
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash.ToLowerInvariant()
    Invoke-AgentUpdate
    Assert-Events
    $updated = Read-AgentReceipt $dir $shortcut
    Assert ($updated.AddedPath -and $updated.Inventory -cne $initial.Inventory)
    Assert ([IO.File]::ReadAllText($env:DAW_UPDATE_EXE) -ceq 'new')
    Assert ([IO.File]::ReadAllText("$dir/samples/707 Kick.flac") -ceq 'sample')
    Assert ([IO.Directory]::GetDirectories($root).Count -eq 2)
    Assert (![IO.File]::Exists($asset))
    Assert ([IO.File]::ReadAllText("$download/foreign") -ceq 'mine')

    $env:DAW_UPDATE_RELAUNCH = '1'
    $env:DAW_UPDATE_EXE = [IO.Path]::Combine($dir, 'agent-daw-gui.exe')
    New-Package -Gui 'updated GUI'
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Invoke-AgentUpdate
    Assert-Events 'gui'
    Assert ([IO.File]::ReadAllText($env:DAW_UPDATE_EXE) -ceq 'updated GUI')

    # Setup receives only install flags. Its successful exit must precede the
    # final signature check and the original helper's one GUI launch.
    $env:DAW_UPDATE_VERSION = ''
    $env:DAW_UPDATE_DIR = ''
    [IO.File]::WriteAllText($asset, 'other')
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Reject { Invoke-AgentUpdate } 'publisher'
    [IO.File]::WriteAllText($asset, 'valid')
    $env:DAW_UPDATE_SHA256 = ''
    Invoke-AgentUpdate
    Assert-Events
    $setupExit = 1
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Reject { Invoke-AgentUpdate } 'Setup did not complete'
    Assert-Events 'setup wait'
    $setupExit = 0
    $installedGui = 'other'
    [IO.File]::WriteAllText($asset, 'valid')
    Reject { Invoke-AgentUpdate } 'publisher'
    Assert-Events 'setup wait'
    [IO.File]::WriteAllText($env:DAW_UPDATE_EXE, 'valid')
    $installedGui = 'new'
    $failLaunch = $true
    [IO.File]::WriteAllText($asset, 'valid')
    Reject { Invoke-AgentUpdate } 'Test relaunch failure'
    Assert-Events 'setup wait gui'
    $failLaunch = $false
    [IO.File]::WriteAllText($asset, 'valid')
    Invoke-AgentUpdate
    Assert-Events 'setup wait gui'
    $scope = '/ALLUSERS'
    $env:DAW_UPDATE_REOPEN = ''
    $launchArgs = ''
    [IO.File]::WriteAllText($asset, 'valid')
    Invoke-AgentUpdate
    Assert-Events 'setup wait gui'
    $env:DAW_UPDATE_REOPEN = $project
    $env:DAW_UPDATE_EXE = [IO.Path]::Combine($dir, 'agent-daw.exe')
    $env:DAW_UPDATE_RELAUNCH = '0'
    [IO.File]::WriteAllText($asset, 'valid')
    Invoke-AgentUpdate
    Assert-Events 'setup wait'

    # The personal target comes from a known folder, never a caller's choice.
    # The original editor has no receipt and must remain intact.
    $source = [IO.Path]::Combine($root, 'Original')
    [void] [IO.Directory]::CreateDirectory($localData)
    [void] [IO.Directory]::CreateDirectory($source)
    $editor = [IO.Path]::Combine($source, 'agent-daw-gui.exe')
    [IO.File]::WriteAllText($editor, 'unsigned')
    [IO.File]::WriteAllText("$source/agent-daw.exe", 'old')
    [IO.File]::WriteAllText("$source/project.cdz", 'mine')
    $env:DAW_UPDATE_EXE = $editor
    $env:DAW_UPDATE_DIR = $target
    $env:DAW_UPDATE_PERSONAL = '1'
    $env:DAW_UPDATE_SHA256 = ''
    New-Package
    Reject { Invoke-AgentUpdate } 'requires an editor restart'
    $env:DAW_UPDATE_VERSION = '1.2.3'
    Reject { Invoke-AgentUpdate } 'Authenticode'
    [IO.File]::WriteAllText($editor, 'old')
    $env:DAW_UPDATE_DIR = [IO.Path]::Combine($localData, 'Other')
    Reject { Invoke-AgentUpdate } 'Unexpected personal installation directory'
    $env:DAW_UPDATE_DIR = $target
    [IO.File]::WriteAllText($target, 'mine')
    Reject { Invoke-AgentUpdate } 'already exists'
    Assert ([IO.File]::ReadAllText($target) -ceq 'mine')
    [IO.File]::Delete($target)
    if ($env:OS -ne 'Windows_NT') {
        [void] [IO.Directory]::CreateSymbolicLink($target, $missing)
        Reject { Invoke-AgentUpdate } 'already exists'
        [IO.File]::Delete($target)
    }
    New-Package -Cli 'other'
    Reject { Invoke-AgentUpdate } 'publisher'
    New-Package -Gui 'no timestamp'
    Reject { Invoke-AgentUpdate } 'Authenticode'
    New-Package
    Invoke-AgentUpdate
    Assert (![IO.Directory]::Exists($target))
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Reject { Invoke-AgentUpdate } 'requires an editor restart'
    $env:DAW_UPDATE_RELAUNCH = '1'
    $launchDir = $target
    $launchArgs = '"' + $project + '"'
    [IO.File]::AppendAllText($asset, 'tampered')
    Reject { Invoke-AgentUpdate } 'changed since verification'
    New-Package -Gui 'swap'
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Reject { Invoke-AgentUpdate } 'contents'
    New-Package -Gui 'changed signer'
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Reject { Invoke-AgentUpdate } 'publisher'
    Assert ([IO.Directory]::GetFileSystemEntries($localData).Count -eq 0)
    New-Package -Cli 'collision'
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Reject { Invoke-AgentUpdate } 'Move'
    Assert ([IO.File]::ReadAllText("$target/foreign") -ceq 'mine')
    New-Package
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Reject { Invoke-AgentUpdate } 'already exists'
    Assert ([IO.File]::ReadAllText("$target/foreign") -ceq 'mine')
    [IO.File]::Delete("$target/foreign")
    [IO.Directory]::Delete($target)
    Assert-Events

    $failLaunch = $true
    New-Package
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Reject { Invoke-AgentUpdate } 'Test relaunch failure'
    Assert-Events 'gui'
    Assert ([IO.Directory]::GetFileSystemEntries($localData).Count -eq 0)
    $editOnLaunch = $true
    New-Package
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Reject { Invoke-AgentUpdate } 'contents'
    Assert-Events 'gui'
    Assert ([IO.File]::ReadAllText("$target/project.cdz") -ceq 'mine')
    [IO.Directory]::Move($target, [IO.Path]::Combine($root, 'preserved'))
    $editOnLaunch = $false
    $failLaunch = $false

    # The editor can also be started through the GUI subcommand.
    $env:DAW_UPDATE_EXE = [IO.Path]::Combine($source, 'agent-daw.exe')
    New-Package
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Invoke-AgentUpdate
    Assert-Events 'gui'
    $personalReceipt = Read-AgentReceipt $target $shortcut
    Assert ($personalReceipt -and !$personalReceipt.AddedPath -and $personalReceipt.Shortcut -ceq $shortcut)
    Assert ([IO.File]::ReadAllText($editor) -ceq 'old')
    Assert ([IO.File]::ReadAllText($env:DAW_UPDATE_EXE) -ceq 'old')
    Assert ([IO.File]::ReadAllText("$source/project.cdz") -ceq 'mine')
    Assert ([IO.Directory]::GetFileSystemEntries($source).Count -eq 3)

    # A future ordinary update must recognize this receipt, without claiming PATH.
    $env:DAW_UPDATE_EXE = [IO.Path]::Combine($target, 'agent-daw-gui.exe')
    $env:DAW_UPDATE_PERSONAL = '0'
    $env:DAW_UPDATE_REOPEN = ''
    $launchArgs = ''
    New-Package -Gui 'next GUI'
    $env:DAW_UPDATE_SHA256 = (Get-FileHash -LiteralPath $asset).Hash
    Invoke-AgentUpdate
    Assert-Events 'gui'
    Assert (!(Read-AgentReceipt $target $shortcut).AddedPath)
    Assert ([IO.File]::ReadAllText($env:DAW_UPDATE_EXE) -ceq 'next GUI')
    Assert ([IO.Directory]::GetFileSystemEntries($localData).Count -eq 1)
    Assert ([IO.File]::ReadAllText("$download/foreign") -ceq 'mine')
    Assert ([IO.File]::ReadAllText($project) -ceq 'saved project')
    Write-Host 'Windows update checks passed'
} finally {
    if ([IO.Directory]::Exists($root)) { [IO.Directory]::Delete($root, $true) }
}
