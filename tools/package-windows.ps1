# SPDX-License-Identifier: AGPL-3.0-only
# Run with PowerShell 7 on a Windows x64 MSVC build host.
#Requires -Version 7.0
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$originalFlags = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $root
try {
    $metadata = cargo metadata --no-deps --format-version 1 --locked | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'Cannot read Cargo metadata' }
    $version = ($metadata.packages | Where-Object name -eq 'MiaoStep').version
    $target = 'x86_64-pc-windows-msvc'
    # Preserve custom flags and keep local source paths out of panic messages.
    $flags = if ($originalFlags) { $originalFlags -split [char]31 } else { $env:RUSTFLAGS -split '\s+' }
    $sysroot = rustc --print sysroot
    if ($LASTEXITCODE -ne 0) { throw "Cannot locate Rust's toolchain" }
    $prefixes = @($HOME, $env:CARGO_HOME, $env:RUSTUP_HOME, $sysroot, $metadata.target_directory, $root)
    $maps = $prefixes | Where-Object { $_ } | ForEach-Object { "--remap-path-prefix=$_=." }
    $env:CARGO_ENCODED_RUSTFLAGS = (@($flags | Where-Object { $_ }) + @($maps)) -join [char]31
    cargo build --release --locked --target $target
    if ($LASTEXITCODE -ne 0) { throw 'Windows build failed' }
    $exe = Join-Path $metadata.target_directory "$target/release/MiaoStep.exe"
    if ((Get-Item -LiteralPath $exe).VersionInfo.FileVersion -ne $version) {
        throw "The Windows executable does not have the expected version $version"
    }

    $stage = Join-Path $metadata.target_directory ("package-" + [guid]::NewGuid())
    $bundle = New-Item -ItemType Directory -Path (Join-Path $stage 'MiaoStep') -Force
    $dist = New-Item -ItemType Directory -Path (Join-Path $root 'dist') -Force
    $archive = Join-Path $dist.FullName "MiaoStep-$version-Windows-x64-Portable.zip"
    try {
        Copy-Item -LiteralPath $exe, 'defaults.json', 'cat.ico', 'Panel.cmd', 'Preview.cmd', 'README.md', 'LICENSE' -Destination $bundle.FullName
        # A portable installation may also contain the user's own cats.
        $cats = New-Item -ItemType Directory -Path (Join-Path $bundle.FullName 'cats')
        Copy-Item -LiteralPath 'cats/01-Black.json', 'cats/02-Columbia.json', 'cats/03-Sesame.json' -Destination $cats.FullName
        Copy-Item -LiteralPath 'notices', 'docs', 'examples' -Destination $bundle.FullName -Recurse
        $program = Join-Path $bundle.FullName 'MiaoStep.exe'
        foreach ($check in '--panel-check', '--smoke') {
            $process = Start-Process -FilePath $program -ArgumentList $check -WorkingDirectory $bundle.FullName -WindowStyle Hidden -Wait -PassThru
            if ($process.ExitCode -ne 0) { throw "$check failed with exit code $($process.ExitCode)" }
            Write-Host "$check passed"
        }
        if (Test-Path -LiteralPath (Join-Path $bundle.FullName 'settings.json')) {
            throw 'A personal profile must not be shipped'
        }
        Compress-Archive -LiteralPath $bundle.FullName -DestinationPath $archive -Force
        Get-FileHash -Algorithm SHA256 -LiteralPath $archive | Format-List
    } finally {
        Remove-Item -LiteralPath $stage -Recurse -Force
    }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $originalFlags
    Pop-Location
}
