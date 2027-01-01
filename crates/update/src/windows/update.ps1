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

function Start-ChildProcess([Diagnostics.ProcessStartInfo] $Info) {
    return [Diagnostics.Process]::Start($Info)
}

function Start-VerifiedProcess([Diagnostics.ProcessStartInfo] $Info) {
    $Info.UseShellExecute = $false
    foreach ($name in @($Info.EnvironmentVariables.Keys)) {
        if ($name -like 'DAW_UPDATE_*' -or $name -eq 'PSModulePath') {
            $Info.EnvironmentVariables.Remove($name)
        }
    }
    return Start-ChildProcess $Info
}

function Get-QuotedPath([string] $Path) {
    # Windows PowerShell 5.1 has no ArgumentList. A Windows filename cannot
    # contain a double quote. Double trailing backslashes before the end quote.
    if (!$Path -or $Path -match '["\x00-\x1f]') { throw 'Invalid Windows path.' }
    return '"' + $Path + ('\' * ($Path.Length - $Path.TrimEnd('\').Length)) + '"'
}

function Start-Setup([string] $Path, [string] $Scope, [string] $Dir) {
    $flags = $Scope + ' /SP- /SILENT /SUPPRESSMSGBOXES /NORESTART /NOCLOSEAPPLICATIONS /NORESTARTAPPLICATIONS'
    # Setup handles its own elevation. Only the original helper starts the GUI.
    $flags += ' /DIR=' + (Get-QuotedPath $Dir)
    $setup = [Diagnostics.ProcessStartInfo]::new($Path, $flags)
    $process = Start-VerifiedProcess $setup
    try {
        $process.WaitForExit()
        if ($process.ExitCode -ne 0) { throw 'Agent DAW Setup did not complete.' }
    } finally { $process.Dispose() }
}

function Get-LocalAppData {
    return [Environment]::GetFolderPath('LocalApplicationData')
}

function Get-PersonalDirectory([string] $Requested) {
    $local = Get-LocalAppData
    $target = [IO.Path]::Combine($local, 'Agent DAW Portable')
    if (![IO.Path]::IsPathRooted($local) -or
        ![string]::Equals($target, $Requested, [StringComparison]::OrdinalIgnoreCase) -or
        ([IO.File]::GetAttributes($local) -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Unexpected personal installation directory.'
    }
    # Test the entry itself, including dangling links. Directory.Move below
    # still refuses to replace a destination created after this check.
    try { [void] [IO.File]::GetAttributes($target) }
    catch [IO.FileNotFoundException] { return $target }
    catch [IO.DirectoryNotFoundException] { return $target }
    throw 'The personal installation directory already exists.'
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

function Confirm-ZipInstall($Dir, $Root, $Expected, $Items = $null) {
    $receipt = Read-Install $Dir $Expected.Shortcut $Root $Items
    if ($receipt.Inventory -cne $Expected.Inventory -or $receipt.AddedPath -ne $Expected.AddedPath) {
        throw 'Installation changed during the update.'
    }
}

function Complete-Install($Dir, $Publisher, $Relaunch, $Receipt = $null) {
    $gui = [IO.Path]::Combine($Dir, 'agent-daw-gui.exe')
    foreach ($entry in $Dir, $gui) {
        if ([IO.File]::GetAttributes($entry) -band [IO.FileAttributes]::ReparsePoint) {
            throw 'Unexpected link in installation.'
        }
    }
    # Keep the installed image locked from inventory and publisher verification
    # through process creation. Release the handle before any rollback.
    $lock = [IO.File]::OpenRead($gui)
    try {
        if ($Receipt) { Confirm-ZipInstall $Dir $Dir $Receipt }
        if ($Relaunch) {
            [void] (Get-TrustedPublisher $gui $Publisher)
            $info = [Diagnostics.ProcessStartInfo]::new($gui)
            $info.WorkingDirectory = $Dir
            if ($env:DAW_UPDATE_REOPEN) {
                $info.Arguments = Get-QuotedPath $env:DAW_UPDATE_REOPEN
            }
            (Start-VerifiedProcess $info).Dispose()
        }
    } finally { $lock.Dispose() }
}

function Move-InstallToBackup($Dir, $Backup, $Receipt, $Items) {
    [IO.Directory]::Move($Dir, $Backup)
    try {
        # Recheck at the new location to catch changes up to the rename itself.
        Confirm-ZipInstall $Dir $Backup $Receipt $Items
    } catch {
        [IO.Directory]::Move($Backup, $Dir)
        throw
    }
}

function Remove-InstallBackup($Backup, $Items) {
    try {
        foreach ($item in $Items) { $item.Delete() }
        [IO.Directory]::Delete($Backup)
    } catch { } # e.g. a lock or a newly added file. Leave the remainder alone.
}

function Swap-Install($Dir, $Stage, $Backup, $Old, $Next, $Relaunch, $Publisher) {
    $items = [Collections.Generic.List[IO.FileSystemInfo]]::new()
    if ($Old) { Move-InstallToBackup $Dir $Backup $Old $items }
    try {
        # A first personal install must never move aside an existing target.
        [IO.Directory]::Move($Stage, $Dir)
        try {
            Complete-Install $Dir $Publisher $Relaunch $Next
        } catch {
            if ($Old) {
                [IO.Directory]::Move($Dir, $Stage)
            } else {
                # Roll back only our own unchanged files after a failed launch.
                Move-InstallToBackup $Dir $Backup $Next $items
                Remove-InstallBackup $Backup $items
            }
            throw
        }
    } catch {
        # If rollback itself fails, never clean up the original install.
        if ($Old) { [IO.Directory]::Move($Backup, $Dir) }
        throw
    }
    if ($Old) { Remove-InstallBackup $Backup $items }
}

function Update-Zip($Stream, $Version, $Publisher, $Dir, $Shortcut, $Apply, $Relaunch, $Personal) {
    $old = $null
    if (!$Personal) { $old = Read-Install $Dir $Shortcut }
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
        if ($Personal) {
            # Record the standard shortcut path for future updates. This install
            # creates no shortcut and claims no ownership of any PATH entry.
            $next = [pscustomobject]@{
                Format = 'Agent DAW install v1'
                Dir = $Dir
                Shortcut = $Shortcut
                AddedPath = $false
                Inventory = $inventory
            }
        } else {
            $next = $old.PSObject.Copy()
            $next.Inventory = $inventory
        }
        $receipt = [IO.Path]::Combine($stage, '.agent-daw-install.json')
        $writer = [IO.StreamWriter]::new([IO.File]::Open($receipt, 'CreateNew'))
        try {
            $created.Add($receipt)
            $writer.Write(($next | ConvertTo-Json))
        } finally { $writer.Dispose() }
        if ($Personal) { Confirm-ZipInstall $Dir $stage $next }
        Swap-Install $Dir $stage $backup $old $next $Relaunch $Publisher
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
    $personal = $env:DAW_UPDATE_PERSONAL -eq '1'
    # The editor may also run as "agent-daw.exe gui". Only the Rust editor
    # flow sets the personal flag, and only a confirmed restart may apply it.
    if ($personal -and (!$version -or
        [IO.Path]::GetFileName($exe) -notin 'agent-daw-gui.exe', 'agent-daw.exe' -or ($apply -and !$relaunch))) {
        throw 'A personal ZIP installation requires an editor restart.'
    }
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
            if ($personal) {
                $dir = Get-PersonalDirectory $env:DAW_UPDATE_DIR
            } elseif ($dir -ne $env:DAW_UPDATE_DIR) {
                throw 'Unexpected installation directory.'
            }
            $shortcut = [IO.Path]::Combine([Environment]::GetFolderPath('Programs'), 'Agent DAW.lnk')
            Update-Zip $stream $version $publisher $dir $shortcut $apply $relaunch $personal
        } else {
            [void] (Get-TrustedPublisher $asset $publisher)
            $scope = Get-InnoScope $dir
            if ($apply) {
                Start-Setup $asset $scope $dir
                if ($relaunch) { Complete-Install $dir $publisher $true }
            }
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
