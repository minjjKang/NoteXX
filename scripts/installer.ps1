[CmdletBinding(DefaultParameterSetName='Unsigned')]
param(
    [Parameter(ParameterSetName='Test',Mandatory)][switch]$TestSign,
    [Parameter(ParameterSetName='Release',Mandatory)][ValidatePattern('^[0-9a-fA-F]{40}$')][string]$Thumbprint,
    [string]$SdkBin="$PSScriptRoot\..\.tools\sdk\bin\10.0.26100.0\x64"
)
$ErrorActionPreference='Stop'
Push-Location (Split-Path $PSScriptRoot)
try {
    if (!$PSBoundParameters.ContainsKey('SdkBin')) {& "$PSScriptRoot\msix-tools.ps1"}
    foreach ($tool in 'makeappx.exe','signtool.exe') {
        if ((Get-AuthenticodeSignature -LiteralPath "$SdkBin\$tool").Status -ne 'Valid') {throw "Invalid SDK signature: $tool"}
    }
    $version=([regex]::Match((Get-Content Cargo.toml -Raw),'(?m)^version = "([^"]+)"')).Groups[1].Value
    $exe=Get-Item -LiteralPath 'target\release\NoteXX.exe'
    if ($exe.VersionInfo.FileVersion -ne $version) {throw 'Rebuild the executable first.'}
    $stage="$PWD\target\msix-$([guid]::NewGuid().ToString('N'))"
    [IO.Directory]::CreateDirectory("$stage\Assets") | Out-Null
    [IO.Directory]::CreateDirectory("$PWD\dist") | Out-Null
    Copy-Item -LiteralPath $exe.FullName,'THIRD-PARTY-NOTICES.txt' -Destination $stage
    [xml]$manifest=Get-Content assets\AppxManifest.xml -Raw -Encoding UTF8
    $manifest.Package.Identity.Version="$version.0"
    if ($Thumbprint) {
        $cert=Get-Item -LiteralPath "Cert:\CurrentUser\My\$Thumbprint"
        if (!$cert.HasPrivateKey) {throw 'Signing key unavailable'}
        $manifest.Package.Identity.Publisher=$cert.Subject
    }
    $manifest.Save("$stage\AppxManifest.xml")
    Add-Type -AssemblyName System.Drawing
    $icon=[Drawing.Image]::FromFile("$PWD\assets\notexx.png")
    try {
        foreach ($pair in (@{Small=44;Medium=150;StoreLogo=50}).GetEnumerator()) {
            $bitmap=[Drawing.Bitmap]::new($icon,$pair.Value,$pair.Value)
            try {$bitmap.Save("$stage\Assets\$($pair.Key).png",[Drawing.Imaging.ImageFormat]::Png)} finally {$bitmap.Dispose()}
        }
    } finally {$icon.Dispose()}
    $out="$PWD\dist\NoteXX-$version-x64"
    $suffix=if($TestSign){'-test'}elseif($Thumbprint){''}else{'-unsigned'}
    $package="$out$suffix.msix"
    $temp="$stage.msix"
    & "$SdkBin\makeappx.exe" pack /o /d $stage /p $temp /h SHA256
    if ($LASTEXITCODE) {throw 'MSIX validation failed'}
    if ($TestSign) {
        & "$PSScriptRoot\test-sign.ps1" -Tool "$SdkBin\signtool.exe" -Package $temp -PublicFile "$out-test.cer"
    } elseif ($Thumbprint) {
        & "$SdkBin\signtool.exe" sign /fd SHA256 /sha1 $Thumbprint /tr http://timestamp.digicert.com /td SHA256 $temp
        if ($LASTEXITCODE) {throw 'Signing failed'}
        & "$SdkBin\signtool.exe" verify /pa $temp
        if ($LASTEXITCODE) {throw 'Signature verification failed'}
    }
    Move-Item -LiteralPath $temp -Destination $package -Force
    Get-FileHash -LiteralPath $package
} finally {Pop-Location}
