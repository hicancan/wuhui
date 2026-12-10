#requires -Version 7.0
# Build the app contract (crates/verum-app) for Android and generate its Kotlin bindings into
# android/kernel/: jniLibs/<abi>/libverum_app.so and kotlin/.
[CmdletBinding()]
param(
    [string]$NdkPath = 'D:\Dev\Android\Sdk\ndk\28.2.13676358',
    [int]$Platform = 26
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$destination = Join-Path $PSScriptRoot 'kernel'
if (-not (Test-Path -LiteralPath (Join-Path $NdkPath 'source.properties'))) { throw "Android NDK not found at $NdkPath" }
$saved = @{ ANDROID_NDK_HOME = $env:ANDROID_NDK_HOME; RUSTFLAGS = $env:RUSTFLAGS }
# Built afresh: nothing from an earlier build stays to be packaged.
Remove-Item -LiteralPath $destination -Recurse -Force -ErrorAction SilentlyContinue
Push-Location $root
try {
    $env:ANDROID_NDK_HOME = $NdkPath
    # Host CPU flags must not reach the ARM and emulator targets.
    $env:RUSTFLAGS = $null
    # The shared library is a product of this build alone: as a crate type in the manifest it
    # would be linked for every profile the workspace builds verum-app under.
    & cargo ndk -t arm64-v8a -t x86_64 -P $Platform -o (Join-Path $destination 'jniLibs') rustc `
        --locked --release --package verum-app --lib --features uniffi --crate-type cdylib
    if ($LASTEXITCODE -ne 0) { throw "Android library build failed (exit $LASTEXITCODE)" }
    # Generated on the host from the metadata in the library; crates/verum-app/uniffi.toml is
    # found through Cargo metadata.
    & cargo run --locked --package verum-app --features bindgen --bin uniffi-bindgen -- generate `
        (Join-Path $destination 'jniLibs/arm64-v8a/libverum_app.so') `
        --language kotlin --out-dir (Join-Path $destination 'kotlin') --no-format
    if ($LASTEXITCODE -ne 0) { throw "Kotlin binding generation failed (exit $LASTEXITCODE)" }
} finally {
    Pop-Location
    $env:ANDROID_NDK_HOME = $saved.ANDROID_NDK_HOME
    $env:RUSTFLAGS = $saved.RUSTFLAGS
}
Write-Host "The Android kernel and its Kotlin bindings are ready in $destination"
