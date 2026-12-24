using namespace System.Security.Cryptography
using namespace System.Security.Cryptography.X509Certificates
# PowerShell 7. Local test builds only. No certificate store or trust changes.
param([string]$Tool,[string]$Package,[string]$PublicFile)
$ErrorActionPreference='Stop'
if ($PSVersionTable.PSVersion.Major -lt 7) {throw 'Run -TestSign in PowerShell 7.'}
$dir=[IO.Directory]::CreateDirectory("$PSScriptRoot\..\.tools\signing").FullName
$keyFile="$dir\NoteXX.dpapi"
$pass=[Convert]::ToBase64String([RandomNumberGenerator]::GetBytes(32))
$tmp="$dir\$([guid]::NewGuid()).pfx"
try {
    if (Test-Path -LiteralPath $keyFile) {
        $bytes=[ProtectedData]::Unprotect([IO.File]::ReadAllBytes($keyFile),$null,[DataProtectionScope]::CurrentUser)
        $cert=[X509Certificate2]::new($bytes,'',([X509KeyStorageFlags]::EphemeralKeySet -bor [X509KeyStorageFlags]::Exportable))
    } else {
        $key=[RSA]::Create(3072)
        $request=[CertificateRequest]::new('CN=NoteXX Development',$key,[HashAlgorithmName]::SHA256,[RSASignaturePadding]::Pkcs1)
        $eku=[OidCollection]::new()
        [void]$eku.Add([Oid]::new('1.3.6.1.5.5.7.3.3'))
        $request.CertificateExtensions.Add([X509EnhancedKeyUsageExtension]::new($eku,$true))
        $request.CertificateExtensions.Add([X509KeyUsageExtension]::new([X509KeyUsageFlags]::DigitalSignature,$true))
        $request.CertificateExtensions.Add([X509BasicConstraintsExtension]::new($false,$false,0,$true))
        $cert=$request.CreateSelfSigned([DateTimeOffset]::Now.AddMinutes(-10),[DateTimeOffset]::Now.AddYears(1))
        $bytes=$cert.Export([X509ContentType]::Pfx,'')
        [IO.File]::WriteAllBytes($keyFile,[ProtectedData]::Protect($bytes,$null,[DataProtectionScope]::CurrentUser))
    }
    [IO.File]::WriteAllBytes($tmp,$cert.Export([X509ContentType]::Pfx,$pass))
    & $Tool sign /fd SHA256 /f $tmp /p $pass $Package
    if ($LASTEXITCODE) {throw 'Test signing failed'}
    [IO.File]::WriteAllBytes($PublicFile,$cert.Export([X509ContentType]::Cert))
} finally {
    if ($cert) {$cert.Dispose()}
    if ($key) {$key.Dispose()}
    if (Test-Path -LiteralPath $tmp) {Remove-Item -LiteralPath $tmp}
}
