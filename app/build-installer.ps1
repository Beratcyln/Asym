$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$proj = Split-Path -Parent $root
$distDir = Join-Path $proj 'dist\Asym-v0.9-beta-Win64'
$payloadZip = Join-Path $proj 'dist\Asym-v0.9-beta-Win64-Portable.zip'
$setupOut = Join-Path $proj 'dist\Asym-Setup-v0.9-beta-Win64.exe'
$ico = Join-Path $root 'assets\asym.ico'
$png = Join-Path $root 'assets\asym-icon-256.png'
$csc = 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe'
$wpf = 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319\WPF'

# Refresh portable ZIP first from latest dist/Asym-v0.9-beta-Win64
if (Test-Path $payloadZip) { Remove-Item $payloadZip -Force }
Add-Type -AssemblyName System.IO.Compression.FileSystem
[System.IO.Compression.ZipFile]::CreateFromDirectory($distDir, $payloadZip, [System.IO.Compression.CompressionLevel]::Optimal, $false)

& $csc /nologo /target:winexe /optimize+ /platform:anycpu /utf8output `
    "/win32icon:$ico" `
    "/res:$payloadZip,AsymPayload.zip" `
    "/res:$png,AsymIcon.png" `
    "/out:$setupOut" `
    "/r:$wpf\PresentationCore.dll" `
    "/r:$wpf\PresentationFramework.dll" `
    "/r:$wpf\WindowsBase.dll" `
    /r:System.Xaml.dll `
    /r:System.IO.Compression.dll `
    /r:System.IO.Compression.FileSystem.dll `
    /r:System.Windows.Forms.dll `
    (Join-Path $root 'Installer.cs')

if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$mb = [math]::Round((Get-Item $setupOut).Length / 1MB, 2)
Write-Host "INSTALLER_BUILD_OK: $setupOut ($mb MB)"
