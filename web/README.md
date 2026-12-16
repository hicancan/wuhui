# 网页

从仓库根目录生成浏览器绑定，再构建站点。需要 Rust 的 `wasm32-unknown-unknown` 目标、wasm-pack 和 Node.js。原生主机的 CPU 指令集不能传给 WebAssembly。

```powershell
$env:RUSTFLAGS = $null
wasm-pack build crates/wuhui-wasm --target web --out-dir ../../web/src/wasm-pkg --profile wasm-release
npm ci
Set-Location web
npm test
npm run build
npm run test:site
npm run preview
```

## 发布目录

只发布 `web/dist/` 的内容。根路径是棋桌，`/download/` 和 `/protocol/` 是静态页面。后者直接编译[协议](../docs/protocol.md)。构建还会生成 `product.json`、Web 应用清单、离线缓存清单和站点配置。找不到的页面与资源须返回 404，不能重写为棋桌。

正式构建时，将 `WUHUI_RELEASE_DIR` 设为下载目录的绝对路径。目录里需要有本版的三个安装文件和本站发布提交的源码。仅更新网页时，沿用已核验的原生发行包。

- `android/wuhui-<版本>.apk`
- `windows/<应用标识>-win-Setup.exe`
- `windows/<应用标识>-win-Portable.zip`
- `source/wuhui-<版本>-<提交短哈希>-source.zip`

在仓库根目录用 `git archive --format=zip` 从发布提交导出源码，短哈希取 `git rev-parse --short=12 HEAD`。下载页直接链接这份源码。上传前核对压缩包包含权重和许可证，排除本机配置、签名材料和训练数据。

在 `web` 下执行 `npm run build` 与 `npm run test:site`。设置下载目录后，构建从文件本身读取大小，缺失或空文件会报错。本地未设置时不显示大小。下载地址由[产品信息](../product.json)和文件名生成。

网页发布到 EdgeOne Makers 的全球项目 `wuhui`。先核对下载域名下的安装包、便携版、更新包和源码，再发布更新索引。确认文件与本地哈希一致后，从 `web` 执行以下命令。构建时根据[响应头与跳转配置](edgeone.json)和实际生成的文件名设置缓存，缺失的脚本和地址应返回 404。

```powershell
edgeone makers deploy ./dist -n wuhui -e production -a global
```

发布后从[正式域名](https://wuhui.hicancan.top/)验证站点版本与落子，从[下载页](https://wuhui.hicancan.top/download/)复核各端安装和源码。域名只用 DNS 解析到项目分配的 CNAME。下载文件单独由产品信息中的下载地址提供。

## 棋局与离线

对抗赛默认预览中央四子。选「随机开局」后才能调整组数和指定赛程。切回标准开局不提交上一次的赛程参数。裁判按原始报名顺序返回积分、配对净胜、判负局数和得分率区间，网页只格式化并显示。换色只改变本盘棋手所执的颜色。

落子、翻子、悔棋和读谱只依赖规则。棋盘就绪后，网页并行下载本版的权重分片。构建时按同奇偶阶段对线性权重做差分，分列存放高低字节，再与其余参数一起无损压缩。浏览器逐片校验，在独立线程还原后核对原始 `weights/model.bin` 的 SHA-256。只有需要搜索的线程才展开这份权重。对抗赛的本机棋手在每盘开钟前清空旧局记忆并准备好搜索表。裁判线程通过专用消息通道向本机棋手派发请求、收取答复，远程请求也由裁判线程直接收发。页面刷新和存谱不参与交棋。

网页和原生客户端都从根目录安装同一版 Linen UI。引擎按站点版本离线保存。每个页面只编译一次 WebAssembly，各线程共享模块，分别实例化自己的棋局和内存。棋局和搜索分属不同的工作线程，取消思考无需销毁棋局。练习、棋谱和复盘变化存在本站的 IndexedDB 中。收藏的重要棋谱可以导出为 `.games`，再在其他设备打开。清除浏览器站点数据会删除本机记录。

首次联网加载后，在「设置」的「关于」一栏确认「离线对局」已就绪，再断网刷新。可以继续本机棋局和复盘，也能查阅本版的协议和许可。下载、更新与远程棋手仍需联网。缓存根据构建内容更新，已有页面使用同一批资源直到关闭。
