$ErrorActionPreference = 'Stop'

$architecture = $env:PROCESSOR_ARCHITEW6432
if (-not $architecture) { $architecture = $env:PROCESSOR_ARCHITECTURE }
switch ($architecture) {
    'AMD64' {
        $arch = 'x86_64'
        $checksum = 'af3002569f571e1e33285fc26fc6000263c904784a99088a5586f6f320444452'
    }
    'ARM64' {
        $arch = 'aarch64'
        $checksum = '67c67cac25c5e4a48e9e4e1661e88fa595fd9e748702a2ac407df842e329c5a0'
    }
    default { throw "Unsupported Windows architecture: $architecture" }
}

$tools = Split-Path -Parent $MyInvocation.MyCommand.Definition
$archive = Join-Path $tools 'zar-rs.zip'
Get-ChocolateyWebFile -PackageName 'zar-rs' -FileFullPath $archive `
    -Url "https://github.com/brmmm3/zar-rs/releases/download/0.22.0/zar-rs-windows-$arch.zip" `
    -Checksum $checksum -ChecksumType 'sha256' | Out-Null
Get-ChocolateyUnzip -FileFullPath $archive -Destination $tools
Remove-Item $archive
New-Item -ItemType File -Path (Join-Path $tools "zar-rs-windows-$arch\zarg.exe.gui") -Force | Out-Null