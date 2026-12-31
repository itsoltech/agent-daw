#requires -Version 7.0
using namespace System.Reflection.PortableExecutable
using namespace System.Security.Cryptography.Pkcs

# pwsh -NoProfile -File packaging/windows/verify.tests.ps1
# Reuse a signed PE from Microsoft's PowerShell distribution as inert test data.
# Only Windows' trust decision is mocked. No cert store, network or signing key needed.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Get-AuthenticodeSignature([string] $LiteralPath) {
    if (!$results.ContainsKey($LiteralPath)) { throw "Unexpected signature request for $LiteralPath." }
    return $results[$LiteralPath]
}

function Assert-Rejected([string] $Expected) {
    try { & "$PSScriptRoot/verify.ps1" @options } catch {
        if ($_.Exception.Message.Contains($Expected)) { return }
        throw
    }
    throw "Expected an error containing '$Expected'."
}

$bytes = [IO.File]::ReadAllBytes("$PSHOME/System.AppContext.dll")
$pe = [PEReader]::new([IO.MemoryStream]::new($bytes))
try { $table = $pe.PEHeaders.PEHeader.CertificateTableDirectory }
finally { $pe.Dispose() }
if (!$table.Size) { throw 'Tests require an official PowerShell build with signed .NET assemblies.' }
$start = $table.RelativeVirtualAddress + 8
$size = $table.Size - 8
$cms = [SignedCms]::new()
$cms.Decode([byte[]] $bytes[$start..($start + $size - 1)])
$signer = $cms.SignerInfos[0]
$attribute = $signer.UnsignedAttributes | Where-Object { $_.Oid.Value -eq '1.3.6.1.4.1.311.3.3.1' }
$timestamp = [SignedCms]::new()
$timestamp.Decode($attribute.Values[0].RawData)
$valid = @{
    Status = 'Valid'
    SignatureType = 'Authenticode'
    SignerCertificate = $signer.Certificate
    TimeStamperCertificate = $timestamp.SignerInfos[0].Certificate
}

$root = Join-Path ([IO.Path]::GetTempPath()) ("agent daw verify " + [guid]::NewGuid())
$version = '1.2.3-dev.1234+test'
$name = "agent-daw-$version-windows-x86_64"
$bin = Join-Path $root $name
$cli = Join-Path $bin 'agent-daw.exe'
$gui = Join-Path $bin 'agent-daw-gui.exe'
$setup = Join-Path $root "$name-setup.exe"
$zip = Join-Path $root "$name.zip"
$options = @{
    Version = $version
    BinDir = $bin
    OutDir = $root
    Publisher = $signer.Certificate.GetNameInfo('SimpleName', $false)
}
$results = @{}
try {
    [void] [IO.Directory]::CreateDirectory($bin)
    foreach ($path in $cli, $gui, $setup) {
        [IO.File]::WriteAllBytes($path, $bytes)
        $results[$path] = $valid.Clone()
    }
    Set-Content -LiteralPath "$bin/README.md" -Value 'test'
    Compress-Archive -LiteralPath $bin -DestinationPath $zip
    & "$PSScriptRoot/verify.ps1" @options

    foreach ($path in $cli, $gui, $setup) {
        $results[$path].Status = 'NotTrusted'
        Assert-Rejected 'NotTrusted'
        $results[$path].Status = 'Valid'
        $results[$path].TimeStamperCertificate = $null
        Assert-Rejected 'Missing timestamp'
        $results[$path] = $valid.Clone()
    }
    $results[$cli].SignatureType = 'Catalog'
    Assert-Rejected 'embedded Authenticode'
    $results[$cli] = $null
    Assert-Rejected 'No Authenticode result'
    $results[$cli] = $valid.Clone()
    $options.Publisher = ' '
    Assert-Rejected 'Publisher'
    $options.Publisher = '*'
    Assert-Rejected 'Unexpected publisher'
    $options.Publisher = $signer.Certificate.GetNameInfo('SimpleName', $false)

    # A reported timestamper alone must not satisfy the RFC 3161 check.
    $results[$setup].TimeStamperCertificate = $signer.Certificate
    Assert-Rejected 'RFC 3161'
    $results[$setup] = $valid.Clone()
    $signer.RemoveUnsignedAttribute($attribute.Values[0])
    $withoutTimestamp = $bytes.Clone()
    [Array]::Clear($withoutTimestamp, $start, $size)
    $cms.Encode().CopyTo($withoutTimestamp, $start)
    [IO.File]::WriteAllBytes($setup, $withoutTimestamp)
    Assert-Rejected 'RFC 3161'
    [IO.File]::WriteAllBytes($setup, $bytes)

    foreach ($path in $cli, $gui) {
        Set-Content -LiteralPath $path -Value 'changed'
        Compress-Archive -LiteralPath $bin -DestinationPath $zip -Force
        [IO.File]::WriteAllBytes($path, $bytes)
        Assert-Rejected 'ZIP hash mismatch'
    }
    Compress-Archive -LiteralPath $bin -DestinationPath $zip -Force
    $archive = [IO.Compression.ZipFile]::Open($zip, 'Update')
    try { [void] [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $cli, "$name/agent-daw.exe") }
    finally { $archive.Dispose() }
    Assert-Rejected 'duplicate ZIP executable'
    Remove-Item -LiteralPath $gui
    Compress-Archive -LiteralPath $bin -DestinationPath $zip -Force
    [IO.File]::WriteAllBytes($gui, $bytes)
    Assert-Rejected 'Missing ZIP executable'
    $archive = [IO.Compression.ZipFile]::Open($zip, 'Update')
    try { [void] $archive.CreateEntry("$name/agent-daw-gui.exe.") } finally { $archive.Dispose() }
    Assert-Rejected 'Unexpected ZIP path'
    Write-Host 'verify.ps1 checks passed'
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force
}
