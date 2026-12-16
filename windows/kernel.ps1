#requires -Version 7.0
# Build the app contract (crates/wuhui-app) for Windows and generate its C# bindings into
# windows/kernel/: wuhui_app.dll and bindings/.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$destination = Join-Path $PSScriptRoot 'kernel'
$saved = $env:RUSTFLAGS
& 'C:\Program Files\Microsoft Visual Studio\2022\Community\Common7\Tools\Launch-VsDevShell.ps1' -Arch amd64 -HostArch amd64 -SkipAutomaticLocation | Out-Null
# Built afresh: nothing from an earlier build stays to be packaged.
if (Test-Path -LiteralPath $destination) {
    $dir = Get-Item -LiteralPath $destination -Force
    if ($dir.LinkType -or $dir.FullName -ne [IO.Path]::GetFullPath($destination)) { throw "Unexpected kernel directory: $dir" }
    Remove-Item -LiteralPath $dir.FullName -Recurse -Force
}
New-Item -ItemType Directory -Force (Join-Path $destination 'bindings') | Out-Null
Push-Location $root
try {
    # The CPU level every measured result of the engine was taken at.
    $env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
    # The shared library is a product of this build alone: as a crate type in the manifest it
    # would be linked for every profile the workspace builds wuhui-app under.
    & cargo rustc --locked --release --package wuhui-app --lib --features uniffi --crate-type cdylib `
        --target x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { throw "Windows library build failed (exit $LASTEXITCODE)" }
    $dll = Join-Path $root 'target\x86_64-pc-windows-msvc\release\wuhui_app.dll'
    & uniffi-bindgen-cs --library $dll --config (Join-Path $root 'crates\wuhui-app\uniffi.toml') `
        --out-dir (Join-Path $destination 'bindings') --no-format
    if ($LASTEXITCODE -ne 0) { throw "C# binding generation failed (exit $LASTEXITCODE)" }
    Copy-Item -LiteralPath $dll -Destination $destination -Force
} finally {
    Pop-Location
    $env:RUSTFLAGS = $saved
}
Write-Host "The Windows kernel and its C# bindings are ready in $destination"
