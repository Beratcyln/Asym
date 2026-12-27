$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$csc = 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe'
$wpf = 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319\WPF'
$out = Join-Path $root 'Asym.exe'
$ico = Join-Path $root 'assets\asym.ico'

$sources = @(
    (Join-Path $root 'ArchiveBackend.cs'),
    (Join-Path $root 'ShellIntegration.cs'),
    (Join-Path $root 'ShellIcons.cs'),
    (Join-Path $root 'ThemeAndLoc.cs'),
    (Join-Path $root 'UiTemplates.cs'),
    (Join-Path $root 'Dialogs.cs'),
    (Join-Path $root 'MainWindow.cs'),
    (Join-Path $root 'Program.cs')
)

& $csc /nologo /target:winexe /optimize+ /platform:anycpu /utf8output `
    "/win32icon:$ico" `
    "/out:$out" `
    "/r:$wpf\PresentationCore.dll" `
    "/r:$wpf\PresentationFramework.dll" `
    "/r:$wpf\WindowsBase.dll" `
    /r:System.Xaml.dll `
    /r:System.IO.Compression.dll `
    /r:System.IO.Compression.FileSystem.dll `
    /r:System.Windows.Forms.dll `
    /r:System.Drawing.dll `
    @sources

if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$kb = [math]::Round((Get-Item $out).Length / 1KB, 1)
Write-Host "GUI_BUILD_OK: $out ($kb KB)"
