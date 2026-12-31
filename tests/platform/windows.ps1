# Check the extracted Windows distribution without signing credentials.
param([Parameter(Mandatory)][string] $Folder)
$ErrorActionPreference = 'Stop'
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
$dumpbin = & $vswhere -latest -products '*' -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
if (!$dumpbin) { throw "Missing MSVC dumpbin" }
foreach ($binary in "agent-daw.exe", "agent-daw-gui.exe") {
  $imports = & $dumpbin /nologo /dependents "$Folder/$binary"
  if ($LASTEXITCODE -or !($imports -match 'kernel32\.dll')) { throw "Cannot inspect $binary" }
  $crt = $imports -match '(msvcp|vcruntime|concrt)\d.*\.dll'
  if ($crt) { throw "$binary requires the MSVC redistributable ($crt)" }
}
python tests/platform/smoke.py --bin "$Folder/agent-daw.exe"
if ($LASTEXITCODE) { exit $LASTEXITCODE }
python tests/platform/gui.py --bin "$Folder/agent-daw.exe"
if ($LASTEXITCODE) { exit $LASTEXITCODE }
