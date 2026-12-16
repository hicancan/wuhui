# Windows

应用面向 Windows 10 2004（内部版本 19041）及以上，要求 x64 处理器支持 x86-64-v3 指令集。发行版带有 Windows App SDK 和本机引擎。

## 构建

准备 Visual Studio 2022 的 x64 C++ 开发工具、.NET 10 SDK、Rust MSVC、Node.js、`uniffi-bindgen-cs` 和 Velopack 的 `vpk`。用 PowerShell 7 从仓库根目录执行，输出目录使用空目录。三端共用根目录锁定的 Linen UI，Windows 直接导入其中的 WinUI 源码、控件模板和设计值。

```powershell
npm ci
& ./windows/kernel.ps1
$publish = Join-Path $PWD 'windows/bin/publish'
$release = Join-Path $PWD 'windows/bin/release'
dotnet publish windows/Wuhui.csproj -c Release -r win-x64 -o $publish
& ./windows/pack.ps1 -PublishDir $publish -OutputDir $release
```

`kernel.ps1` 生成 C# 绑定和 `wuhui_app.dll`。`pack.ps1` 生成安装版、便携版、更新包和索引，本身不执行代码签名。安装版按用户安装，更新源位于产品下载地址的 `/windows` 下。保留 `releases.win.json` 和它引用的每个包，先上传文件再更新索引。只有安装版自动检查更新，下载后重启应用生效。

## 使用

- 点击黑白棋手切换席位。练习时按方向键在可下位置间移动，回车落子。`Ctrl+Z` 回到上一次可由人选择的位置，`Ctrl+N` 开新局。
- 新对抗赛自动抽取赛程。点「换开局」或「新对抗赛」时，首局盘面都会换新。输入 0 到 4294967295 的赛程编号可重现开局顺序。每组交换黑白各下一局，增加开局数保留原有顺序。每手时限从裁判派发该手起算，按时限对局的走法和结果可能因设备负载而变化。
- 从棋谱或局势图跳到某一手，试走后可以保留变化，也可以回原局。选择「从这里另开一局」会另起练习，对抗赛成绩保持不变。
- 跟随系统主题时，切换明暗应保留当前选择和键盘焦点。页面内容截图不包含系统材质和标题栏按钮。
- 安装版的练习、棋谱和设置保存在 `%LocalAppData%\Wuhui`，与安装目录分开。便携版解压到可写目录后使用，数据放在启动程序旁的 `data` 目录。搬动时连同它一起带走。测试时可在启动前用 `WUHUI_DATA_DIR` 指定独立的数据目录。
