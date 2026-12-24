$ErrorActionPreference='Stop'
$repo='minjjKang/NoteXX'
function Get-UpdateAsset($release,[version]$current) {
    if ($release.draft -or $release.prerelease -or $release.tag_name -cnotmatch '^v([0-9]+\.[0-9]+\.[0-9]+)$') {throw 'Invalid release'}
    $version=[version]$Matches[1]
    if ($version -le $current) {return}
    $name="NoteXX-$version-x64.msix"
    $asset=@($release.assets | Where-Object { $_.name -ceq $name })
    if ($asset.Count -ne 1 -or $asset[0].digest -notmatch '^sha256:[0-9a-f]{64}$' -or
        $asset[0].size -lt 1 -or $asset[0].size -gt 52428800 -or
        $asset[0].browser_download_url -cne "https://github.com/$repo/releases/download/v$version/$name") {throw 'Invalid asset'}
    return $asset[0]
}
if ($MyInvocation.InvocationName -eq '.') {return}
[Net.ServicePointManager]::SecurityProtocol=[Net.SecurityProtocolType]::Tls12
$r=Invoke-RestMethod "https://api.github.com/repos/$repo/releases/latest" -UserAgent NoteXX -TimeoutSec 20
$a=Get-UpdateAsset $r ([version]$env:NOTEXX_VERSION)
if (!$a) {Write-Output 'current';exit 0}
$ProgressPreference='SilentlyContinue'
$path=Join-Path $env:LOCALAPPDATA "NoteXX\Updates\$($a.name)"
[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path)) | Out-Null
$tmp="$path.$([guid]::NewGuid()).tmp"
try {
    Invoke-WebRequest -UseBasicParsing -Uri $a.browser_download_url -OutFile $tmp -TimeoutSec 120
    $sha=[Security.Cryptography.SHA256]::Create()
    $stream=[IO.File]::OpenRead($tmp)
    try {$hash=[BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','')} finally {$stream.Dispose();$sha.Dispose()}
    if ("sha256:$hash" -ne $a.digest -or (Get-Item -LiteralPath $tmp).Length -ne $a.size) {throw 'Digest mismatch'}
    Move-Item -LiteralPath $tmp -Destination $path -Force
    Write-Output "$($r.tag_name) $hash"
} finally {
    if(Test-Path -LiteralPath $tmp){Remove-Item -LiteralPath $tmp}
}
