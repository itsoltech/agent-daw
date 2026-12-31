#requires -Version 7.0
using namespace System.Reflection.PortableExecutable
using namespace System.Security.Cryptography.Pkcs
using namespace System.Security.Cryptography.X509Certificates

# Run on a clean Windows runner with its default public trust store, after signing Setup.
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?\z')]
    [string] $Version,
    [string] $BinDir = 'target/release',
    [string] $OutDir = 'dist',
    [Parameter(Mandatory)]
    [ValidatePattern('\S')]
    [string] $Publisher
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Get-EmbeddedSigner([IO.FileInfo] $File) {
    # PE's certificate directory uses a file offset. Expect one WIN_CERTIFICATE
    # (revision 2, PKCS#7) from the signing step, with up to 7 bytes of padding.
    $stream = $File.OpenRead()
    $reader = [IO.BinaryReader]::new($stream)
    try {
        $pe = [PEReader]::new($stream, [PEStreamOptions]::LeaveOpen)
        try { $table = $pe.PEHeaders.PEHeader.CertificateTableDirectory }
        finally { $pe.Dispose() }
        if ($table.Size -le 8 -or $table.RelativeVirtualAddress -gt $stream.Length - $table.Size) {
            throw "Invalid PE certificate directory in $File."
        }
        $stream.Position = $table.RelativeVirtualAddress
        $length = $reader.ReadUInt32()
        if ($length -le 8 -or $length -gt $table.Size -or $table.Size - $length -ge 8 -or
            $reader.ReadUInt16() -ne 0x0200 -or $reader.ReadUInt16() -ne 2) {
            throw "Invalid or ambiguous embedded signature in $File."
        }
        $cms = [SignedCms]::new()
        $cms.Decode($reader.ReadBytes($length - 8))
        if ($cms.SignerInfos.Count -ne 1) { throw "Expected one signer in $File." }
        return $cms.SignerInfos[0]
    } finally {
        $reader.Dispose()
    }
}

function Assert-SignedFile([IO.FileInfo] $File) {
    $signature = Get-AuthenticodeSignature -LiteralPath $File.FullName
    if (!$signature) { throw "No Authenticode result for $File." }
    if ($signature.Status -ne 'Valid' -or $signature.SignatureType -ne 'Authenticode' -or
        !$signature.SignerCertificate) {
        throw "Expected a trusted embedded Authenticode signature on $File. Got $($signature.Status)."
    }
    $actual = $signature.SignerCertificate.GetNameInfo([X509NameType]::SimpleName, $false)
    if (![string]::Equals($actual, $Publisher, [StringComparison]::Ordinal)) {
        throw "Unexpected publisher on $File. Expected '$Publisher', got '$actual'."
    }
    if (!$signature.TimeStamperCertificate) { throw "Missing timestamp on $File." }

    # Windows reports a timestamper for legacy countersignatures too. Require the
    # Authenticode RFC 3161 attribute and verify the token covers this signature.
    $signer = Get-EmbeddedSigner $File
    if (!$signature.SignerCertificate.Equals($signer.Certificate)) {
        throw "Embedded signer differs from the Windows-verified signer on $File."
    }
    foreach ($attribute in $signer.UnsignedAttributes) {
        if ($attribute.Oid.Value -ne '1.3.6.1.4.1.311.3.3.1') { continue }
        foreach ($value in $attribute.Values) {
            $token = $tsa = $null
            $read = 0
            if ([Rfc3161TimestampToken]::TryDecode($value.RawData, [ref]$token, [ref]$read) -and
                $read -eq $value.RawData.Length -and
                $token.VerifySignatureForSignerInfo($signer, [ref]$tsa, $null) -and
                $signature.TimeStamperCertificate.Equals($tsa)) { return }
        }
    }
    throw "Missing or invalid RFC 3161 timestamp on $File."
}

$name = "agent-daw-$Version-windows-x86_64"
$expected = [Collections.Generic.Dictionary[string,string]]::new()
foreach ($binary in 'agent-daw.exe', 'agent-daw-gui.exe') {
    $file = Get-Item -LiteralPath "$BinDir/$binary"
    Assert-SignedFile $file
    $expected.Add("$name/$binary", (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash)
}
Assert-SignedFile (Get-Item -LiteralPath "$OutDir/$name-setup.exe")

# Stream ZIP entries directly. GetEntry alone would silently ignore duplicate names.
$zip = [IO.Compression.ZipFile]::OpenRead((Get-Item -LiteralPath "$OutDir/$name.zip").FullName)
try {
    foreach ($entry in $zip.Entries) {
        $path = $entry.FullName.Replace('\', '/')
        # Reject Windows path aliases such as a trailing dot, '..' or alternate data stream.
        if (!$path.StartsWith("$name/", [StringComparison]::Ordinal) -or $path -match ':|[. ](/|$)') {
            throw "Unexpected ZIP path '$path'."
        }
        if ($path -notmatch '\.exe$') { continue }
        if (!$expected.ContainsKey($path)) { throw "Unexpected or duplicate ZIP executable '$path'." }
        $stream = $entry.Open()
        try { $hash = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash }
        finally { $stream.Dispose() }
        if ($hash -ne $expected[$path]) { throw "ZIP hash mismatch for '$path'." }
        [void] $expected.Remove($path)
    }
    if ($expected.Count) { throw "Missing ZIP executable(s) $($expected.Keys -join ', ')." }
} finally {
    $zip.Dispose()
}
Write-Host "Verified Authenticode publisher '$Publisher', RFC 3161 timestamps and ZIP hashes for $name."
