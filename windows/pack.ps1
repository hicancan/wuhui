#requires -Version 7
[CmdletBinding()]
param([Parameter(Mandatory)][string]$PublishDir, [Parameter(Mandatory)][string]$OutputDir)
$ErrorActionPreference = 'Stop'
$product = Get-Content -Raw -Encoding utf8 (Join-Path $PSScriptRoot '../product.json') | ConvertFrom-Json
if (!(Test-Path -LiteralPath (Join-Path $PublishDir 'Verum.exe'))) { throw 'Publish the x64 application first.' }
& vpk pack --packId $product.id --packVersion $product.version --packDir $PublishDir --mainExe Verum.exe --packTitle $product.name --icon (Join-Path $PSScriptRoot 'Assets/Verum.ico') --outputDir $OutputDir
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
