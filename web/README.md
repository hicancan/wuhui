# 网页

从仓库根目录生成浏览器绑定，再构建站点。需要 Rust 的 `wasm32-unknown-unknown` 目标、wasm-pack 和 Node.js。原生主机的 CPU 指令集不能传给 WebAssembly。

```powershell
$env:RUSTFLAGS = $null
wasm-pack build crates/wuhui-wasm --target web --out-dir ../../web/src/wasm-pkg --profile wasm-release
Set-Location web
npm ci
npm test
npm run build
npm run test:site
npm run preview
```

## 发布目录

只发布 `web/dist/` 的内容。根路径是棋桌，`/download/` 和 `/protocol/` 是静态页面。后者直接编译[协议](../docs/protocol.md)。构建还会生成 `product.json`、Web 应用清单、离线缓存清单和站点配置。找不到的页面与资源须返回 404，不能重写为棋桌。

正式构建时，将 `WUHUI_RELEASE_DIR` 设为下载目录的绝对路径。目录里需要有三份来自同一提交的文件。

- `android/wuhui-<版本>.apk`
- `windows/<应用标识>-win-Setup.exe`
- `source/wuhui-<版本>-source.zip`

在仓库根目录用 `git archive --format=zip` 从发布提交导出源码，保留内置权重和许可证。下载页直接链接这份源码。上传前核对压缩包不含本机配置、签名材料和训练数据。

在 `web` 下执行 `npm run build` 与 `npm run test:site`。设置下载目录后，构建从文件本身读取大小，缺失或空文件会报错。本地未设置时不显示大小。下载地址由[产品信息](../product.json)和文件名生成。

确认安装包、更新清单与源码均已可下载后，在 `web` 下执行 `wrangler deploy`。Cloudflare Workers 按 [站点配置](wrangler.jsonc) 发布静态文件。[响应头](public/_headers)按文件类型区分缓存策略。引擎由 Service Worker 缓存供离线使用，同时写入浏览器 HTTP 缓存曾导致 Chromium 首次加载失败，因此 Wasm 单独使用 `no-store`。

## 棋局与离线

棋局和搜索分属不同的工作线程，取消思考无需销毁棋局。练习、棋谱和复盘变化存在本站的 IndexedDB 中。收藏的重要棋谱可以导出为 `.games`，再在其他设备打开。清除浏览器站点数据会删除本机记录。

首次联网加载后，在「设置」的「关于」一栏确认「离线对局」已就绪，再断网刷新。可以继续本机棋局和复盘，也能查阅本版的协议和许可。下载、更新与远程棋手仍需联网。缓存根据构建内容更新，已有页面使用同一批资源直到关闭。
