$ErrorActionPreference='Stop'
$path=Join-Path $env:LOCALAPPDATA "NoteXX\Updates\NoteXX-$env:NOTEXX_VERSION-x64.msi"
$exe=Join-Path $env:LOCALAPPDATA 'Programs\NoteXX\NoteXX.exe'
$parent=Get-Process -Id $env:NOTEXX_PID -ErrorAction SilentlyContinue
if ($parent -and !$parent.WaitForExit(30000)){exit 1}
try {
    $lock=[IO.File]::OpenRead($path)
    try {
        $sha=[Security.Cryptography.SHA256]::Create()
        try {$hash=[BitConverter]::ToString($sha.ComputeHash($lock)).Replace('-','')} finally {$sha.Dispose()}
        if ($hash -ne $env:NOTEXX_HASH) {throw 'Digest mismatch'}
        $msi=Start-Process -FilePath "$env:SystemRoot\System32\msiexec.exe" -ArgumentList @('/i',('"'+$path+'"'),'/passive','/norestart') -Wait -PassThru
        if($msi.ExitCode -notin @(0,3010)){throw 'Installation failed'}
    } finally {$lock.Dispose()}
    Remove-Item -LiteralPath $path -ErrorAction SilentlyContinue
    Start-Process -FilePath $exe
} catch {
    Add-Type -AssemblyName System.Windows.Forms
    [Windows.Forms.MessageBox]::Show('Update failed. Please reopen NoteXX and try again.','NoteXX')
}
