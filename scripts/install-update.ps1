$ErrorActionPreference='Stop'
function Read-NoteXXIdentity($path, $version) {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip=[IO.Compression.ZipFile]::OpenRead($path)
    try {
        $entry=$zip.GetEntry('AppxManifest.xml')
        if (!$entry -or $entry.Length -gt 1048576) {throw 'Invalid manifest'}
        $reader=$entry.Open()
        try {
            $doc=New-Object System.Xml.XmlDocument
            $doc.XmlResolver=$null
            $doc.Load($reader)
        } finally {$reader.Dispose()}
        $id=$doc.Package.Identity
        if ($id.Name -cne 'minjjKang.NoteXX' -or $id.Version -cne ($version+'.0') -or
            $id.ProcessorArchitecture -cne 'x64' -or !$id.Publisher -or
            $doc.Package.Applications.Application.Id -cne 'Editor') {throw 'Unexpected package'}
        return $id
    } finally {$zip.Dispose()}
}
if ($MyInvocation.InvocationName -eq '.') {return}
$path=Join-Path $env:LOCALAPPDATA ('NoteXX\Updates\NoteXX-'+$env:NOTEXX_VERSION+'-x64.msix')
$parent=Get-Process -Id $env:NOTEXX_PID -ErrorAction SilentlyContinue
if ($parent -and !$parent.WaitForExit(30000)){exit 1}
try {
    $lock=[IO.File]::OpenRead($path)
    try {
        $sha=[Security.Cryptography.SHA256]::Create()
        try {$hash=[BitConverter]::ToString($sha.ComputeHash($lock)).Replace('-','')} finally {$sha.Dispose()}
        if ($hash -ne $env:NOTEXX_HASH) {throw 'Digest mismatch'}
        $id=Read-NoteXXIdentity $path $env:NOTEXX_VERSION
        $previous=Get-AppxPackage -Name $id.Name | Where-Object {$_.PackageFamilyName -ceq $env:NOTEXX_FAMILY}
        if ($env:NOTEXX_FAMILY -and (!$previous -or $previous.Publisher -cne $id.Publisher -or
            [version]$previous.Version -ge [version]$id.Version)) {throw 'Package family or version mismatch'}
        if ((Get-AuthenticodeSignature -LiteralPath $path).Status -ne 'Valid'){throw 'Untrusted signature'}
        Add-AppxPackage -Path $path -ErrorAction Stop
    } finally {$lock.Dispose()}
    $app=Get-AppxPackage -Name $id.Name | Where-Object {$_.Publisher -ceq $id.Publisher -and $_.Version -eq $id.Version}
    if (!$app) {throw 'Installation failed'}
    Remove-Item -LiteralPath $path -ErrorAction SilentlyContinue
    Start-Process -FilePath (Join-Path $app.InstallLocation 'NoteXX.exe') -WorkingDirectory $env:LOCALAPPDATA
} catch {
    Add-Type -AssemblyName System.Windows.Forms
    [Windows.Forms.MessageBox]::Show(('Update failed. Please reopen NoteXX. '+$_.Exception.Message),'NoteXX')
}
