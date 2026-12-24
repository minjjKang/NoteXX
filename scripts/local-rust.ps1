# Optional x64 toolchain for Windows 11. All downloads are pinned by SHA-256.
# These tools are used only for compilation and are not shipped with the app.
$ErrorActionPreference = 'Stop'
$toolsRoot = Join-Path (Split-Path $PSScriptRoot -Parent) '.tools'
$cache = Join-Path $toolsRoot 'dist'
$rust = Join-Path $toolsRoot 'rust'
New-Item -ItemType Directory -Force -Path $cache, $rust | Out-Null

function Receive-NoteXXArchive([string]$Url, [string]$FileName, [string]$Sha256) {
    $path = Join-Path $cache $FileName
    if (-not (Test-Path -LiteralPath $path -PathType Leaf) -or
        (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $Sha256) {
        Write-Host "Downloading $FileName"
        curl.exe --proto '=https' --proto-redir '=https' -fsSL --retry 3 --connect-timeout 20 $Url --output $path
        if ($LASTEXITCODE -ne 0) { throw "Download failed for $FileName." }
        if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $Sha256) {
            throw "SHA-256 mismatch for $FileName. Nothing was extracted."
        }
    }
    return $path
}

$target = 'x86_64-pc-windows-gnu'
$packages = @(
    @('rustc', 'rustc', 'D22D212FAE56034ED225DC690816ADD8C5C66E79EF9B1BF2099487ABEC7A7E35'),
    @('cargo', 'cargo', 'BD14749FE374B07FEC634468CA97030ABE0FBE881AC5BBEE4B526ECE1A17D09C'),
    @('rust-std', "rust-std-$target", '3A0F58898D137DD68C8CFC3533989914420D7F4135CDE62FBEFEC2D9A83058D6'),
    @('rust-mingw', 'rust-mingw', '57952DE9D26E918229A67875AAC81729E18932592AF6C21A2DE1224594DA63A6'),
    @('rustfmt', 'rustfmt-preview', 'AFD648C7AE9855ADF942804D8AD41FF31B0D9636E9347C26EA45EA0211400FA2'),
    @('clippy', 'clippy-preview', 'DDB7236296386EF5CE56A45E0620D8A70ABABC35827DD85D5821BD62B3BCF784')
)
foreach ($entry in $packages) {
    $package, $component, $hash = $entry
    $name = "$package-1.100.1-$target"
    $archive = Receive-NoteXXArchive "https://static.rust-lang.org/dist/2026-11-27/$name.tar.xz" "$package.tar.xz" $hash
    tar.exe -xf $archive -C $rust --strip-components 2 "$name/$component"
    if ($LASTEXITCODE -ne 0) { throw "Cannot extract $package." }
}

# llvm-ar includes LLVM's dlltool driver, selected by its executable name.
# This lets Rust link directly in folders with non-ASCII names.
$name = "llvm-tools-1.100.1-$target"
$archive = Receive-NoteXXArchive "https://static.rust-lang.org/dist/2026-11-27/$name.tar.xz" 'llvm-tools.tar.xz' 'E3852EA07A1D5C01F090D435A6688F04EBCB379CCD4AF1AC13D75041655AE1D8'
tar.exe -xf $archive -C $cache --strip-components 6 "$name/llvm-tools-preview/lib/rustlib/$target/bin/llvm-ar.exe"
if ($LASTEXITCODE -ne 0) { throw 'Cannot extract LLVM tools.' }
Move-Item -LiteralPath "$cache\llvm-ar.exe" -Destination "$rust\bin\llvm-dlltool.exe" -Force
Set-Content -LiteralPath (Join-Path $toolsRoot 'ready-1.100.1') -Value $target -Encoding ASCII
