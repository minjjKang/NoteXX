param([string]$Wix="$PSScriptRoot\..\.tools\wix")
$ErrorActionPreference='Stop'
Push-Location (Split-Path $PSScriptRoot)
try {
    $version=([regex]::Match((Get-Content Cargo.toml -Raw),'(?m)^version = "([^"]+)"')).Groups[1].Value
    $exe=(Resolve-Path 'target\release\NoteXX.exe').Path
    if ((Get-Item $exe).VersionInfo.FileVersion -ne $version) { throw 'Rebuild the executable first.' }
    & "$Wix\candle.exe" -nologo -arch x64 "-dVersion=$version" "-dExe=$exe" -out target\NoteXX.wixobj scripts\NoteXX.wxs
    if ($LASTEXITCODE) { throw 'WiX compilation failed.' }
    & "$Wix\light.exe" -nologo -spdb -sval -out "dist\NoteXX-$version-x64.msi" target\NoteXX.wixobj
    if ($LASTEXITCODE) { throw 'MSI packaging failed.' }
    Get-FileHash -LiteralPath "dist\NoteXX-$version-x64.msi"
} finally { Pop-Location }
