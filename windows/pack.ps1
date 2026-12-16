#requires -Version 7
[CmdletBinding()]
param([Parameter(Mandatory)][string]$PublishDir, [Parameter(Mandatory)][string]$OutputDir)
$ErrorActionPreference = 'Stop'
$product = Get-Content -Raw -Encoding utf8 (Join-Path $PSScriptRoot '../product.json') | ConvertFrom-Json
if (!(Test-Path -LiteralPath (Join-Path $PublishDir 'Wuhui.exe'))) { throw 'Publish the x64 application first.' }
& vpk pack --runtime win-x64 --packId $product.id --packVersion $product.version --packDir $PublishDir --mainExe Wuhui.exe --packTitle $product.name --packAuthors hicancan --icon (Join-Path $PSScriptRoot 'Assets/Wuhui.ico') --outputDir $OutputDir
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
