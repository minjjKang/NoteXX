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
    $msi = Get-Item -LiteralPath "dist\NoteXX-$version-x64.msi"
    $hash = Get-FileHash -LiteralPath $msi.FullName -Algorithm SHA256
    if ($version -cnotmatch '^\d+\.\d+\.\d+$' -or $msi.Length -lt 1 -or $msi.Length -gt 50MB) {
        throw 'Invalid stable update package.'
    }
    $manifest = [ordered]@{
        version = $version
        url = "https://github.com/minjjKang/NoteXX/releases/download/v$version/$($msi.Name)"
        sha256 = $hash.Hash.ToLowerInvariant()
        size = $msi.Length
    } | ConvertTo-Json
    [IO.File]::WriteAllText((Join-Path $msi.DirectoryName 'latest.json'), $manifest, [Text.UTF8Encoding]::new($false))
    $hash
} finally { Pop-Location }
