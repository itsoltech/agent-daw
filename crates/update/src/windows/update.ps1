# Embedded in the signed executable. Windows PowerShell 5.1, no profile, no
# external scripts or downloads. All variable inputs are passed as data.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

function Get-TrustedPublisher([string] $Path, [string] $Expected) {
    $sig = Get-AuthenticodeSignature -LiteralPath $Path
    if (!$sig -or $sig.Status -ne 'Valid' -or $sig.SignatureType -ne 'Authenticode' -or
        !$sig.SignerCertificate -or !$sig.TimeStamperCertificate) {
        throw ('Expected a trusted, timestamped Authenticode signature on ' + $Path)
    }
    # Match the complete subject, allowing certificate renewal by the same publisher.
    $subject = $sig.SignerCertificate.Subject
    if ([string]::IsNullOrWhiteSpace($subject) -or
        ($Expected -and ![string]::Equals($subject, $Expected, [StringComparison]::Ordinal))) {
        throw ('Unexpected Authenticode publisher on ' + $Path)
    }
    return $subject
}

function Wait-ForExit([int] $ProcessId, [int] $Timeout = 60000) {
    try { $process = [Diagnostics.Process]::GetProcessById($ProcessId) }
    catch [ArgumentException] { return } # already exited
    try {
        if (!$process.WaitForExit($Timeout)) { throw 'Timed out waiting for Agent DAW to exit.' }
    } finally { $process.Dispose() }
}

function Get-InnoScope([string] $Dir) {
    # cadenza.iss has one AppId, but can be installed in either scope. Do not
    # silently switch scopes or request elevation for a per-user installation.
    $key = 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{B479276C-A93C-48F9-9610-BE19E659937F}_is1'
    $scope = @()
    foreach ($hive in 'HKEY_CURRENT_USER', 'HKEY_LOCAL_MACHINE') {
        $location = [Microsoft.Win32.Registry]::GetValue(($hive + '\' + $key), 'InstallLocation', '')
        if ($location -and [string]::Equals($location.TrimEnd('\'), $Dir, [StringComparison]::OrdinalIgnoreCase)) {
            if ($hive -eq 'HKEY_CURRENT_USER') { $scope += '/CURRENTUSER' } else { $scope += '/ALLUSERS' }
        }
    }
    if ($scope.Count -ne 1) { throw 'Cannot identify the Agent DAW Setup installation. Run Setup manually.' }
    return $scope[0]
}

function Start-VerifiedProcess([Diagnostics.ProcessStartInfo] $Info) {
    $Info.UseShellExecute = $false
    foreach ($name in @($Info.EnvironmentVariables.Keys)) {
        if ($name -like 'DAW_UPDATE_*' -or $name -eq 'PSModulePath') {
            $Info.EnvironmentVariables.Remove($name)
        }
    }
    return [Diagnostics.Process]::Start($Info)
}

function Start-Setup([string] $Path, [string] $Scope, [bool] $Relaunch) {
    $flags = $Scope + ' /SP- /SILENT /SUPPRESSMSGBOXES /NORESTART /NOCLOSEAPPLICATIONS /NORESTARTAPPLICATIONS'
    if ($Relaunch) { $flags += ' /RELAUNCH=1' }
    $setup = [Diagnostics.ProcessStartInfo]::new($Path, $flags)
    $process = Start-VerifiedProcess $setup
    try {
        $process.WaitForExit()
        if ($process.ExitCode -ne 0) { throw 'Agent DAW Setup did not complete.' }
    } finally { $process.Dispose() }
}

# Keep the exact, sorted inventory format used by install.ps1. During rollback
# checks also collect the enumerated items, children first, for non-recursive
# removal. Never construct a filesystem path from a receipt entry.
function Get-Inventory([string] $Root, [string] $Dir = $Root, $Items = $null) {
    foreach ($item in Get-ChildItem -LiteralPath $Dir -Force) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected link in installation.' }
        $relative = $item.FullName.Substring($Root.Length + 1)
        if ($item.PSIsContainer) {
            'dir ' + $relative
            Get-Inventory $Root $item.FullName $Items
        } elseif ($relative -cne '.agent-daw-install.json') {
            (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash + ' ' + $relative
        }
        if ($null -ne $Items) { $Items.Add($item) }
    }
}

function Read-Install([string] $Dir, [string] $Shortcut, [string] $Root = $Dir, $Items = $null) {
    $path = [IO.Path]::Combine($Root, '.agent-daw-install.json')
    foreach ($entry in $Root, $path) {
        if ([IO.File]::GetAttributes($entry) -band [IO.FileAttributes]::ReparsePoint) {
            throw 'Unexpected link in installation.'
        }
    }
    $receipt = [IO.File]::ReadAllText($path) | ConvertFrom-Json
    if ($receipt.Format -isnot [string] -or $receipt.Format -cne 'Agent DAW install v1' -or
        $receipt.Dir -isnot [string] -or $receipt.Dir -ne $Dir -or
        $receipt.Shortcut -isnot [string] -or $receipt.Shortcut -ne $Shortcut -or
        $receipt.AddedPath -isnot [bool] -or $receipt.Inventory -isnot [string] -or
        ![IO.File]::Exists([IO.Path]::Combine($Root, 'agent-daw.exe')) -or
        ![IO.File]::Exists([IO.Path]::Combine($Root, 'agent-daw-gui.exe')) -or
        $receipt.Inventory -cne ((Get-Inventory $Root $Root $Items | Sort-Object) -join [char]10)) {
        throw 'Installation contents or paths changed. Preserve your files before updating with install.ps1.'
    }
    return $receipt
}

function Expand-Payload($Stream, [string] $Version, [string] $Stage, $Created) {
    Add-Type -AssemblyName System.IO.Compression
    $archive = [IO.Compression.ZipArchive]::new($Stream, 'Read', $true)
    $prefix = 'agent-daw-' + $Version + '-windows-x86_64/'
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $directories = [Collections.Generic.HashSet[string]]::new()
    try {
        # package.ps1 has exactly two executable paths and two data directories.
        # Materialize only regular files, never archive links, ADS or device names.
        $total = 0L
        foreach ($entry in $archive.Entries) {
            $name = $entry.FullName.Replace('\', '/')
            if (!$name.StartsWith($prefix, [StringComparison]::Ordinal) -or !$seen.Add($name)) {
                throw 'Unexpected or duplicate ZIP path.'
            }
            $file = $name.Substring($prefix.Length)
            if ($entry.Length -eq 0 -and $file -cin '', 'licenses/', 'samples/') { continue }
            if (($file -cnotmatch '\A(agent-daw(-gui)?\.exe|LICENSE(-basic-pitch)?|README(-Cadenza)?\.md)\z' -and
                 $file -cnotmatch '\Alicenses/[a-zA-Z0-9][a-zA-Z0-9._ +()-]*\.(md|txt|json)\z' -and
                 $file -cnotmatch '\Asamples/(CREDITS\.md|[a-zA-Z0-9][a-zA-Z0-9._ +()-]*\.flac)\z') -or
                $file -match '/(CON|PRN|AUX|NUL|COM[0-9]|LPT[0-9]) *\.') {
                throw 'Unexpected ZIP path.'
            }
            $total += $entry.Length
            if ($total -gt 2GB) { throw 'Windows update is too large.' }
            $file = $file.Replace([char]47, [IO.Path]::DirectorySeparatorChar)
            $path = [IO.Path]::Combine($Stage, $file)
            $folder = [IO.Path]::GetDirectoryName($file)
            if ($folder -and $directories.Add($folder)) {
                [void] [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path))
                'dir ' + $folder
            }
            $output = [IO.File]::Open($path, 'CreateNew', 'ReadWrite', 'None')
            try {
                $Created.Add($path)
                $inputStream = $entry.Open()
                try { $inputStream.CopyTo($output) } finally { $inputStream.Dispose() }
                if ($output.Length -ne $entry.Length) { throw 'Damaged ZIP entry.' }
                # Bind the receipt to the extracted bytes while still exclusively
                # locked. A later modification cannot become part of the receipt.
                $output.Position = 0
                (Get-FileHash -InputStream $output -Algorithm SHA256).Hash + ' ' + $file
            } finally { $output.Dispose() }
        }
    } finally { $archive.Dispose() }
}

function Swap-Install($Dir, $Stage, $Backup, $Old, $Inventory, $Relaunch) {
    [IO.Directory]::Move($Dir, $Backup)
    try {
        # Recheck at the new location to catch changes up to the rename itself.
        $items = [Collections.Generic.List[IO.FileSystemInfo]]::new()
        $previous = Read-Install $Dir $Old.Shortcut $Backup $items
        if ($previous.Inventory -cne $Old.Inventory -or $previous.AddedPath -ne $Old.AddedPath) {
            throw 'Installation changed during the update.'
        }
        [IO.Directory]::Move($Stage, $Dir)
        try {
            $gui = [IO.Path]::Combine($Dir, 'agent-daw-gui.exe')
            $lock = [IO.File]::OpenRead($gui)
            try {
                $installed = Read-Install $Dir $Old.Shortcut
                if ($installed.Inventory -cne $Inventory -or $installed.AddedPath -ne $Old.AddedPath) {
                    throw 'Staged update changed during the update.'
                }
                if ($Relaunch) {
                    $info = [Diagnostics.ProcessStartInfo]::new($gui)
                    $info.WorkingDirectory = $Dir
                    (Start-VerifiedProcess $info).Dispose()
                }
            } finally { $lock.Dispose() }
        } catch {
            [IO.Directory]::Move($Dir, $Stage)
            throw
        }
    } catch {
        # If rollback itself fails, never clean up the original install.
        [IO.Directory]::Move($Backup, $Dir)
        throw
    }
    try {
        foreach ($item in $items) { $item.Delete() }
        [IO.Directory]::Delete($Backup)
    } catch { } # e.g. a lock or a newly added file. Leave the remainder alone.
}

function Update-Zip($Stream, $Version, $Publisher, $Dir, $Shortcut, $Apply, $Relaunch) {
    $old = Read-Install $Dir $Shortcut
    # Stage beside the installation, including when TEMP is on a different drive.
    $work = [IO.Path]::Combine([IO.Path]::GetDirectoryName($Dir), ('.agent-daw-' + [guid]::NewGuid()))
    $stage = [IO.Path]::Combine($work, 'new')
    $backup = [IO.Path]::Combine($work, 'previous')
    $created = [Collections.Generic.List[string]]::new()
    [void] [IO.Directory]::CreateDirectory($stage)
    try {
        $inventory = (Expand-Payload $Stream $Version $stage $created | Sort-Object) -join [char]10
        foreach ($binary in 'agent-daw.exe', 'agent-daw-gui.exe') {
            $path = [IO.Path]::Combine($stage, $binary)
            if (![IO.File]::Exists($path)) { throw ('Missing ' + $binary + ' in ZIP.') }
            [void] (Get-TrustedPublisher $path $Publisher)
        }
        if (!$Apply) { return }
        # Preserve PATH ownership and the shortcut. Its target stays at the same path.
        $next = $old.PSObject.Copy()
        $next.Inventory = $inventory
        $receipt = [IO.Path]::Combine($stage, '.agent-daw-install.json')
        $writer = [IO.StreamWriter]::new([IO.File]::Open($receipt, 'CreateNew'))
        try {
            $created.Add($receipt)
            $writer.Write(($next | ConvertTo-Json))
        } finally { $writer.Dispose() }
        Swap-Install $Dir $stage $backup $old $inventory $Relaunch
    } finally {
        if ([IO.Directory]::Exists($stage)) {
            foreach ($path in $created) { try { [IO.File]::Delete($path) } catch { } }
            foreach ($sub in 'licenses', 'samples', '') {
                try { [IO.Directory]::Delete([IO.Path]::Combine($stage, $sub)) } catch { }
            }
        }
        try { [IO.Directory]::Delete($work) } catch { }
    }
}

function Invoke-AgentUpdate {
    $env:PSModulePath = [IO.Path]::Combine($PSHOME, 'Modules')
    $exe = $env:DAW_UPDATE_EXE
    $asset = $env:DAW_UPDATE_ASSET
    $version = $env:DAW_UPDATE_VERSION
    $dir = [IO.Path]::GetDirectoryName($exe)
    $digest = $env:DAW_UPDATE_SHA256
    $apply = ![string]::IsNullOrEmpty($digest)
    $relaunch = $env:DAW_UPDATE_RELAUNCH -eq '1'
    if ($apply) { Wait-ForExit $env:DAW_UPDATE_PARENT }
    foreach ($path in $asset, [IO.Path]::GetDirectoryName($asset)) {
        if ([IO.File]::GetAttributes($path) -band [IO.FileAttributes]::ReparsePoint) {
            throw 'Unexpected link in update download.'
        }
    }
    # Hold a read-only, deny-write/delete handle across hashing and use.
    $stream = [IO.File]::OpenRead($asset)
    $verified = $false
    try {
        if ($apply) {
            if ((Get-FileHash -InputStream $stream -Algorithm SHA256).Hash -ne $digest) {
                throw 'Windows update changed since verification.'
            }
            $verified = $true
            $stream.Position = 0
        }
        $publisher = Get-TrustedPublisher $exe
        $other = Get-Process -Name agent-daw, agent-daw-gui -ErrorAction SilentlyContinue |
            Where-Object { $_.Id -ne $env:DAW_UPDATE_PARENT -and $_.Path -and [IO.Path]::GetDirectoryName($_.Path) -eq $dir }
        if ($other) { throw 'Close other copies of Agent DAW before updating.' }
        if ($version) {
            if ($dir -ne $env:DAW_UPDATE_DIR) { throw 'Unexpected installation directory.' }
            $shortcut = [IO.Path]::Combine([Environment]::GetFolderPath('Programs'), 'Agent DAW.lnk')
            Update-Zip $stream $version $publisher $dir $shortcut $apply $relaunch
        } else {
            [void] (Get-TrustedPublisher $asset $publisher)
            $scope = Get-InnoScope $dir
            if ($apply) { Start-Setup $asset $scope $relaunch }
        }
    } finally {
        $stream.Dispose()
        if ($verified) {
            try {
                [IO.File]::Delete($asset)
                [IO.Directory]::Delete([IO.Path]::GetDirectoryName($asset))
            } catch { } # never recursively delete the download folder
        }
    }
}
