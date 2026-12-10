# Windows

Build the bindings with `windows/kernel.ps1` and use the x64 .NET 10 SDK in a Visual Studio developer PowerShell:

```powershell
cd windows
dotnet publish -c Release -r win-x64 -o $publishDir
./pack.ps1 -PublishDir $publishDir -OutputDir $releaseDir
```

The unpackaged WinUI application carries the Windows App SDK and the native game library. Velopack installs per user and reads the Windows feed at the product download origin. Theme, board marks and saved remote addresses are kept per user; `VERUM_DATA_DIR` can isolate them in a portable directory.

The board uses native XAML shapes and Composition animation. Legal squares, all game records, search replies, and color-swapped series standings come from the shared contract. Scrub the chart or select a numbered move to preview it; returning to the game leaves the record intact. Ctrl+N starts a new game; Ctrl+Z returns to the last human decision. The arrow keys step among available squares, and Enter plays the focused square.
