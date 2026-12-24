$ErrorActionPreference='Stop'
$dir=Join-Path $PSScriptRoot '..\.tools'
$version='10.0.26100.9457'
$archive=Join-Path $dir 'sdk.zip'
$target=Join-Path $dir 'sdk'
if (Test-Path -LiteralPath "$target\bin\10.0.26100.0\x64\makeappx.exe") {return}
[IO.Directory]::CreateDirectory($dir) | Out-Null
$url="https://api.nuget.org/v3-flatcontainer/microsoft.windows.sdk.buildtools/$version/microsoft.windows.sdk.buildtools.$version.nupkg"
Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $archive
if ((Get-FileHash -LiteralPath $archive).Hash -ne '4C2E0D85F3490E7F7C065C35B4C47FE913B1BC9627E9711AE349B2CDC7EDC791') {throw 'Unexpected Windows SDK download'}
Expand-Archive -LiteralPath $archive -DestinationPath $target -Force
