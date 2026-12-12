$ErrorActionPreference = 'Stop'

$architecture = $env:PROCESSOR_ARCHITEW6432
if (-not $architecture) { $architecture = $env:PROCESSOR_ARCHITECTURE }
switch ($architecture) {
    'AMD64' {
        $arch = 'x86_64'
        $checksum = '178cda819fedab45a825ebfa2736c0056d4f95f53d9cf1258e2a3472771e1cf0'
    }
    'ARM64' {
        $arch = 'aarch64'
        $checksum = '67097f10cbfed0165a8f672b040f40691a7071cc944299837453abe1866a07fa'
    }
    default { throw "Unsupported Windows architecture: $architecture" }
}

$tools = Split-Path -Parent $MyInvocation.MyCommand.Definition
$archive = Join-Path $tools 'zar-rs.zip'
Get-ChocolateyWebFile -PackageName 'zar-rs' -FileFullPath $archive `
    -Url "https://github.com/brmmm3/zar-rs/releases/download/0.21.0/zar-rs-windows-$arch.zip" `
    -Checksum $checksum -ChecksumType 'sha256' | Out-Null
Get-ChocolateyUnzip -FileFullPath $archive -Destination $tools
Remove-Item $archive
New-Item -ItemType File -Path (Join-Path $tools "zar-rs-windows-$arch\zarg.exe.gui") -Force | Out-Null