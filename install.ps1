# Agent DAW per-user installer for Windows x86_64.
#
#   .\install.ps1
#   .\install.ps1 -Version 0.2.0 -InstallDir 'D:\Apps\Agent DAW'
#   .\install.ps1 -Uninstall
#
# Versions may be X.Y.Z, vX.Y.Z or agent-daw-vX.Y.Z (default latest).
# Also accepts AGENT_DAW_VERSION, AGENT_DAW_INSTALL_DIR and AGENT_DAW_UNINSTALL=1.
# Repeat the same custom install directory for updates and removal. This installer
# verifies the ZIP against SHA256SUMS and checks both Authenticode signatures.
# Use Settings > Apps to remove a separate installation made with setup.exe.
param(
    [string] $Version = $env:AGENT_DAW_VERSION,
    [string] $InstallDir = $env:AGENT_DAW_INSTALL_DIR,
    [switch] $Uninstall = ($env:AGENT_DAW_UNINSTALL -eq '1')
)

function Get-AgentUserPath {
    # Preserve unexpanded references such as %USERPROFILE% in existing entries.
    (Get-Item -LiteralPath 'HKCU:\Environment').GetValue('Path', '', 'DoNotExpandEnvironmentNames')
}

function Set-AgentUserPath([string] $Value) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    try {
        $kind = if ($key.GetValueNames() -contains 'Path') { $key.GetValueKind('Path') } else { 'ExpandString' }
        $key.SetValue('Path', $Value, $kind)
    } finally { $key.Close() }
}

function Get-AgentShortcut([string] $Path) {
    (New-Object -ComObject WScript.Shell).CreateShortcut($Path)
}

function Get-AgentInventory([string] $Root, [string] $Dir = $Root) {
    foreach ($item in Get-ChildItem -LiteralPath $Dir -Force) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Unexpected link in installation at $($item.FullName)."
        }
        $relative = $item.FullName.Substring($Root.Length + 1)
        if ($item.PSIsContainer) {
            "dir $relative"
            Get-AgentInventory $Root $item.FullName
        } elseif ($relative -cne '.agent-daw-install.json') {
            "$((Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash) $relative"
        }
    }
}

# A binary name alone cannot distinguish our files from a portable or Inno install.
# Compare the entire tree. Never pass paths from the receipt to Remove-Item.
function Read-AgentReceipt([string] $Dir, [string] $Shortcut) {
    if (!(Test-Path -LiteralPath $Dir)) { return }
    $item = Get-Item -LiteralPath $Dir -Force
    if (!$item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "$Dir must be a dedicated directory, not a file or link."
    }
    if (!(Get-ChildItem -LiteralPath $Dir -Force | Select-Object -First 1)) { return }

    $path = Join-Path $Dir '.agent-daw-install.json'
    if (!(Test-Path -LiteralPath $path -PathType Leaf) -or
        ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "$Dir belongs to another installation or contains user files. Choose a different -InstallDir."
    }
    $receipt = Get-Content -LiteralPath $path -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($receipt.Format -isnot [string] -or $receipt.Format -cne 'Agent DAW install v1' -or
        $receipt.Dir -isnot [string] -or $receipt.Dir -ne $Dir -or
        $receipt.Shortcut -isnot [string] -or $receipt.Shortcut -ne $Shortcut -or
        $receipt.AddedPath -isnot [bool] -or $receipt.Inventory -isnot [string] -or
        $receipt.Inventory -cne ((Get-AgentInventory $Dir | Sort-Object) -join "`n")) {
        throw "The contents of $Dir or installation paths changed. Preserve your files before continuing."
    }
    $receipt
}

function Install-AgentDaw {
    param([string] $Version, [string] $InstallDir, [string] $Shortcut, [switch] $Uninstall)
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    $repo = 'itsoltech/agent-daw'
    if (![IO.Path]::IsPathRooted($InstallDir) -or $InstallDir -match '^[A-Za-z]:(?![\\/])' -or
        $InstallDir.Contains(';') -or !$Shortcut) {
        throw 'Use an absolute installation directory without semicolons.'
    }
    $dir = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\', '/')
    if (!$dir -or $dir -eq [IO.Path]::GetPathRoot($InstallDir).TrimEnd('\', '/')) {
        throw 'Choose a dedicated installation directory.'
    }
    $gui = Join-Path $dir 'agent-daw-gui.exe'
    $old = Read-AgentReceipt $dir $Shortcut
    if ($Uninstall -and !$old) {
        Write-Host "No Agent DAW installation in $dir."
        return
    }

    $hasShortcut = Test-Path -LiteralPath $Shortcut
    $ownedShortcut = $false
    if ($hasShortcut -and $old) {
        $item = Get-Item -LiteralPath $Shortcut -Force
        if (!$item.PSIsContainer -and !($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            $link = Get-AgentShortcut $Shortcut
            $ownedShortcut = $link.TargetPath -eq $gui -and $link.Description -eq 'Agent DAW' -and !$link.Arguments
        }
    }
    if (!$Uninstall -and $hasShortcut -and !$ownedShortcut) {
        throw "An unrelated shortcut already exists at $Shortcut."
    }
    $running = Get-Process -Name agent-daw, agent-daw-gui -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and (Split-Path -Parent $_.Path) -eq $dir }
    if ($running) { throw 'Close Agent DAW before updating or uninstalling it.' }

    if ($Uninstall) {
        $parts = @([string](Get-AgentUserPath) -split ';')
        if ($ownedShortcut) { Remove-Item -LiteralPath $Shortcut -Force }
        if ($old.AddedPath -and $parts -ccontains $dir) {
            $entries = [Collections.Generic.List[string]]::new([string[]]$parts)
            $entries.RemoveAt([array]::LastIndexOf($parts, $dir))
            Set-AgentUserPath ($entries -join ';')
        }
        Remove-Item -LiteralPath $dir -Recurse -Force
        Write-Host "Uninstalled Agent DAW from $dir."
        return
    }

    if (!$Version -or $Version -eq 'latest') {
        try {
            $tag = (Invoke-RestMethod "https://api.github.com/repos/$repo/releases/latest" -UseBasicParsing).tag_name
        } catch {
            throw "Could not find a latest release of $repo. Check GitHub Releases or specify -Version."
        }
    } else {
        # Only an explicit version may use shorthand. Never reinterpret an upstream tag.
        $tag = 'agent-daw-v' + ($Version -creplace '^(agent-daw-)?v', '')
    }
    if ($tag -isnot [string] -or
        $tag -cnotmatch '^agent-daw-v([0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+([.-][0-9A-Za-z]+)*)?)\z') {
        throw 'Expected a release tag like agent-daw-v0.2.0.'
    }
    $name = "agent-daw-$($Matches[1])-windows-x86_64"
    $asset = "$name.zip"
    $base = "https://github.com/$repo/releases/download/$tag"
    # Stage beside the final directory so a failed rename can be rolled back.
    $tmp = Join-Path ([IO.Path]::GetDirectoryName($dir)) ('.agent-daw-' + [Guid]::NewGuid())
    $backup = Join-Path $tmp 'previous'
    $zip = Join-Path $tmp $asset
    $sums = Join-Path $tmp 'SHA256SUMS'
    $src = Join-Path $tmp $name
    [IO.Directory]::CreateDirectory($tmp) | Out-Null
    try {
        Write-Host "Downloading $asset ($tag)"
        Invoke-WebRequest "$base/SHA256SUMS" -UseBasicParsing -OutFile $sums
        $lines = @(Get-Content -LiteralPath $sums | Where-Object { ($_ -split '\s+\*?', 2)[1] -ceq $asset })
        if ($lines.Count -ne 1 -or $lines[0] -cnotmatch '^([0-9A-Fa-f]{64})\s') {
            throw "Expected one SHA256SUMS entry for $asset."
        }
        $expected = $Matches[1]
        Invoke-WebRequest "$base/$asset" -UseBasicParsing -OutFile $zip
        if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $expected) {
            throw "Checksum mismatch for $asset."
        }

        Expand-Archive -LiteralPath $zip -DestinationPath $tmp
        foreach ($binary in 'agent-daw.exe', 'agent-daw-gui.exe') {
            $path = Join-Path $src $binary
            if (!(Test-Path -LiteralPath $path -PathType Leaf)) {
                throw "Missing $binary in $asset."
            }
            $signature = Get-AuthenticodeSignature -LiteralPath $path
            if (!$signature -or $signature.Status -ne 'Valid' -or
                $signature.SignatureType -ne 'Authenticode' -or !$signature.SignerCertificate) {
                throw "Expected a trusted embedded Authenticode signature on $binary."
            }
        }
        $inventory = (Get-AgentInventory $src | Sort-Object) -join "`n"
        # Check again after the download in case someone changed the directory.
        $current = Read-AgentReceipt $dir $Shortcut
        if ($current.Inventory -cne $old.Inventory) { throw "Installation changed in $dir. Retry." }
        $userPath = [string](Get-AgentUserPath)
        $parts = @($userPath -split ';')
        $addPath = !($parts | Where-Object { $_.TrimEnd('\', '/') -eq $dir })
        $receipt = @{
            Format = 'Agent DAW install v1'
            Dir = $dir
            Shortcut = $Shortcut
            AddedPath = ($addPath -or $old.AddedPath)
            Inventory = $inventory
        }
        $receipt | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $src '.agent-daw-install.json') -Encoding UTF8

        if (Test-Path -LiteralPath $dir) { [IO.Directory]::Move($dir, $backup) }
        try {
            [IO.Directory]::Move($src, $dir)
        } catch {
            if (Test-Path -LiteralPath $backup) { [IO.Directory]::Move($backup, $dir) }
            throw
        }
        if (Test-Path -LiteralPath $backup) { Remove-Item -LiteralPath $backup -Recurse -Force }

        if (!$hasShortcut -and !(Test-Path -LiteralPath $Shortcut)) {
            $link = Get-AgentShortcut $Shortcut
            $link.TargetPath = $gui
            $link.WorkingDirectory = $dir
            $link.Description = 'Agent DAW'
            $link.Save()
        }
        if ($addPath) {
            $updated = if ($userPath) { "$userPath;$dir" } else { $dir }
            Set-AgentUserPath $updated
        }
        Write-Host "Installed Agent DAW $tag in $dir. Launch from Start or run agent-daw in a new terminal after signing in again."
    } finally {
        if (Test-Path -LiteralPath $backup) {
            Write-Warning "Previous installation retained at $backup."
        } else {
            Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

# Dot-sourcing loads the functions for tests without touching the machine.
if ($MyInvocation.InvocationName -ne '.') {
    if ($env:OS -ne 'Windows_NT' -or ![Environment]::Is64BitOperatingSystem -or
        $env:PROCESSOR_ARCHITECTURE -eq 'ARM64' -or $env:PROCESSOR_ARCHITEW6432 -eq 'ARM64') {
        throw 'Agent DAW for Windows requires x86_64.'
    }
    if (!$InstallDir) { $InstallDir = Join-Path $env:LOCALAPPDATA 'Programs\Agent DAW' }
    $shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Agent DAW.lnk'
    # Older Windows PowerShell may omit TLS 1.2. Leave OS defaults in place.
    $protocols = [Net.ServicePointManager]::SecurityProtocol
    try {
        if ($protocols -ne 0) {
            [Net.ServicePointManager]::SecurityProtocol = $protocols -bor [Net.SecurityProtocolType]::Tls12
        }
        Install-AgentDaw -Version $Version -InstallDir $InstallDir -Shortcut $shortcut -Uninstall:$Uninstall
    } finally {
        [Net.ServicePointManager]::SecurityProtocol = $protocols
    }
}
