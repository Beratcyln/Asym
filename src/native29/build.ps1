$ErrorActionPreference='Stop'
$z=Join-Path $PSScriptRoot '..\..\tools\zig\zig-x86_64-windows-0.15.2\zig.exe'
& $z c++ -O3 -std=c++17 -shared -DAS6_POLICY=4 -DAS7_PROFILE=20 -DAS6_TUNE=6 -DAS8_RAW=0 -DAS7_SAMPLE=16384 (Join-Path $PSScriptRoot "$($args[0]).cpp") -o (Join-Path $PSScriptRoot "$($args[0]).dll")
if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
