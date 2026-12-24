[CmdletBinding()]
param(
    [switch]$LocalRust,
    [switch]$Check,
    [switch]$Package,
    [switch]$TestSign,
    [string]$Thumbprint
)
$ErrorActionPreference = 'Stop'
$oldPath = $env:PATH
$oldCargoHome = $env:CARGO_HOME
$oldTargetDir = $env:CARGO_TARGET_DIR
$oldEncodedFlags = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location -LiteralPath $PSScriptRoot
try {
    if ($TestSign -and $Thumbprint) {throw 'Choose one signing mode.'}
    if ($TestSign -or $Thumbprint) {$Package=$true}
    if ($LocalRust) {
        if (-not (Test-Path -LiteralPath '.tools\ready-1.100.1') -or
            -not (Test-Path -LiteralPath '.tools\rust\bin\llvm-dlltool.exe')) {
            & "$PSScriptRoot\scripts\local-rust.ps1"
        }
        $env:PATH = "$PSScriptRoot\.tools\rust\bin;$oldPath"
        $env:CARGO_HOME = "$PSScriptRoot\.tools\cargo"
    }
    if (-not (Get-Command cargo.exe -ErrorAction SilentlyContinue)) {
        throw 'Install Rust or run .\build.ps1 -LocalRust for a local Windows x64 toolchain.'
    }
    if ($LocalRust -or $Package) {
        # Paths recorded in Rust diagnostics should not disclose a local username.
        # Encode arguments separately so names containing spaces stay intact.
        $flags = @()
        if ($LocalRust) {
            $flags = @('-Clinker=rust-lld.exe', '-Clinker-flavor=ld.lld',
                '-Clink-self-contained=yes', '-Cdlltool=llvm-dlltool.exe',
                '-Clink-arg=--no-insert-timestamp')
        } elseif ($oldEncodedFlags) {
            $flags = @($oldEncodedFlags.Split([char]31))
        } elseif ($env:RUSTFLAGS) {
            $flags = @($env:RUSTFLAGS.Trim() -split '\s+')
        }
        $cargoRoot = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
        $flags += "--remap-path-prefix=$PSScriptRoot=/notexx"
        $flags += "--remap-path-prefix=$cargoRoot=/cargo"
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    }
    $env:CARGO_TARGET_DIR = "$PSScriptRoot\target"
    if ($Check) {
        cargo.exe fmt --all -- --check
        if ($LASTEXITCODE) { throw 'Formatting check failed.' }
        cargo.exe clippy --all-targets --locked -- -D warnings
        if ($LASTEXITCODE) { throw 'Clippy failed.' }
        cargo.exe test --locked
        if ($LASTEXITCODE) { throw 'Tests failed.' }
    }
    cargo.exe build --release --locked
    if ($LASTEXITCODE) { throw 'Release build failed.' }
    New-Item -ItemType Directory -Path 'dist' -Force | Out-Null
    $exe = "$PSScriptRoot\dist\NoteXX.exe"
    if (Get-Process -Name NoteXX -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe }) {
        $exe = "$PSScriptRoot\dist\release\NoteXX.exe"
        New-Item -ItemType Directory -Force -Path "$PSScriptRoot\dist\release" | Out-Null
    }
    Copy-Item -LiteralPath 'target\release\NoteXX.exe' -Destination $exe -Force
    if ($Package) {
        if ($TestSign) {& "$PSScriptRoot\scripts\installer.ps1" -TestSign}
        elseif ($Thumbprint) {& "$PSScriptRoot\scripts\installer.ps1" -Thumbprint $Thumbprint}
        else {& "$PSScriptRoot\scripts\installer.ps1"}
        $meta = cargo.exe metadata --locked --format-version 1 --no-deps | ConvertFrom-Json
        if ($LASTEXITCODE) { throw 'Cannot read Cargo metadata.' }
        $version = $meta.packages[0].version
        $hostInfo = rustc.exe -vV
        $arch = (($hostInfo | Where-Object { $_ -like 'host:*' }) -split ' ')[1].Split('-')[0]
        if ($arch -eq 'x86_64') { $arch = 'x64' }
        $base = "$PSScriptRoot\dist\NoteXX-$version"
        $guide = (Get-ChildItem -LiteralPath 'docs' -File -Filter '*.md').FullName
        Compress-Archive -LiteralPath @($exe, $guide, "$PSScriptRoot\THIRD-PARTY-NOTICES.txt") -DestinationPath "$base-windows-$arch.zip" -Force
        $source = @('src', 'assets', 'docs', 'scripts', 'build.rs', 'build.ps1', 'Cargo.toml', 'Cargo.lock', 'README.md', 'THIRD-PARTY-NOTICES.txt', '.gitignore')
        Compress-Archive -LiteralPath $source -DestinationPath "$base-source.zip" -Force
    }
    Write-Host "Built $exe ($((Get-Item -LiteralPath $exe).Length) bytes)"
    Write-Host "SHA-256 $((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash)"
}
finally {
    Pop-Location
    $env:PATH = $oldPath
    $env:CARGO_HOME = $oldCargoHome
    $env:CARGO_TARGET_DIR = $oldTargetDir
    $env:CARGO_ENCODED_RUSTFLAGS = $oldEncodedFlags
}
