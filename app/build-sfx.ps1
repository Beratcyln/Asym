$ErrorActionPreference = 'Stop'
$csc = 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe'
$wpf = 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319\WPF'
$appDir = 'C:\Users\LENOVO\Desktop\Asym\app'
$outExe = Join-Path $appDir 'AsymSfxStub.exe'
$ico = Join-Path $appDir 'assets\asym.ico'

& $csc /nologo /target:winexe /optimize+ /platform:x64 `
    /win32icon:$ico `
    /out:$outExe `
    /r:System.dll `
    /r:System.Core.dll `
    /r:System.Windows.Forms.dll `
    /r:System.Xaml.dll `
    /r:"$wpf\WindowsBase.dll" `
    /r:"$wpf\PresentationCore.dll" `
    /r:"$wpf\PresentationFramework.dll" `
    "$appDir\SfxStub.cs"

if ($LASTEXITCODE -ne 0) { throw "SFX stub compile failed!" }
$sz = [Math]::Round((Get-Item $outExe).Length / 1KB, 1)
Write-Host "SFX_STUB_BUILD_OK: $outExe ($sz KB)"
