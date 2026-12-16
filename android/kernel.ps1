#requires -Version 7.0
# Build the app contract (crates/wuhui-app) for Android and generate its Kotlin bindings into
# android/kernel/: jniLibs/<abi>/libwuhui_app.so and kotlin/.
[CmdletBinding()]
param(
    [string]$NdkPath = "$env:ANDROID_HOME/ndk/28.2.13676358"
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$destination = Join-Path $PSScriptRoot 'kernel'
$platform = (Get-Content -LiteralPath (Join-Path $root 'product.json') -Raw | ConvertFrom-Json).android.minSdk
if (-not (Test-Path -LiteralPath (Join-Path $NdkPath 'source.properties'))) { throw "Android NDK not found at $NdkPath" }
$saved = @{ ANDROID_NDK_HOME = $env:ANDROID_NDK_HOME; RUSTFLAGS = $env:RUSTFLAGS }
# Built afresh: nothing from an earlier build stays to be packaged.
if (Test-Path -LiteralPath $destination) {
    $dir = Get-Item -LiteralPath $destination -Force
    if ($dir.LinkType -or $dir.FullName -ne [IO.Path]::GetFullPath($destination)) { throw "Unexpected kernel directory: $dir" }
    Remove-Item -LiteralPath $dir.FullName -Recurse -Force
}
Push-Location $root
try {
    $env:ANDROID_NDK_HOME = $NdkPath
    # Host CPU flags must not reach the ARM and emulator targets.
    $env:RUSTFLAGS = $null
    # The shared library is a product of this build alone: as a crate type in the manifest it
    # would be linked for every profile the workspace builds wuhui-app under.
    & cargo ndk -t arm64-v8a -t x86_64 -P $platform -o (Join-Path $destination 'jniLibs') rustc `
        --locked --release --package wuhui-app --lib --features uniffi --crate-type cdylib
    if ($LASTEXITCODE -ne 0) { throw "Android library build failed (exit $LASTEXITCODE)" }
    # Generated on the host from the metadata in the library; crates/wuhui-app/uniffi.toml is
    # found through Cargo metadata.
    & cargo run --locked --package wuhui-app --features bindgen --bin uniffi-bindgen -- generate `
        (Join-Path $destination 'jniLibs/arm64-v8a/libwuhui_app.so') `
        --language kotlin --out-dir (Join-Path $destination 'kotlin') --no-format
    if ($LASTEXITCODE -ne 0) { throw "Kotlin binding generation failed (exit $LASTEXITCODE)" }
} finally {
    Pop-Location
    $env:ANDROID_NDK_HOME = $saved.ANDROID_NDK_HOME
    $env:RUSTFLAGS = $saved.RUSTFLAGS
}
Write-Host "The Android kernel and its Kotlin bindings are ready in $destination"
