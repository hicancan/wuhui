# Android

应用面向 Android 8.0 及以上，安装包包含 `arm64-v8a` 和 `x86_64`。棋规、席位、时钟、复盘和分析来自 Rust 应用层，Compose 负责呈现和设备操作。

## 构建

准备 Node.js、JDK 21、Android SDK 36、Build Tools 36.1.0、NDK 28.2.13676358、cargo-ndk，以及 Rust 的 `aarch64-linux-android` 和 `x86_64-linux-android` 目标。设置 `JAVA_HOME` 和 `ANDROID_HOME`，从仓库根目录执行。

```powershell
npm ci
& ./android/kernel.ps1
Set-Location android
./gradlew.bat :app:assembleDebug :app:assembleDebugAndroidTest :app:lintRelease :app:assembleRelease
```

`npm ci` 从根目录的锁文件安装 Linen UI。Gradle 直接编译其中的 Compose 组件与 Android 设计变量。`kernel.ps1` 生成 Kotlin 绑定和两个架构的动态库。NDK 位于其他目录时传 `-NdkPath`。Gradle 从 [product.json](../product.json) 读取应用标识、版本和最低系统要求。

`app/build/outputs/apk/release/app-release-unsigned.apk` 是未签名的发行包。用仓库外的发行密钥和 [apksigner](https://developer.android.com/tools/apksigner) 签名。显式关闭 v1 和 v4，启用 v2 和 v3。密码从标准输入传入，不写进参数、日志或项目文件。下载目录使用 `android/wuhui-<版本>.apk`。

用 `apksigner verify --verbose --print-certs` 读取成品。无悔发行证书的 SHA-256 指纹为 `a4a8e8fbfe9a513ba9bacad41efb2fa802190c8dc2cca075b97d0041f510916d`。分发前在独立设备上分别验证首次安装和保留棋谱的更新安装。应用检查更新时核对站点公布的应用标识、版本和下载地址。

## 在单台测试设备上验收

先用 `ANDROID_SERIAL` 指定设备。下列操作会安装测试应用并在它的私有目录写入棋局。

```powershell
adb install -r -t app/build/outputs/apk/debug/app-debug.apk
adb install -r -t app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
adb shell am instrument -w top.hicancan.wuhui.test/androidx.test.runner.AndroidJUnitRunner
```

[交互测试](app/src/androidTest/java/top/hicancan/wuhui/PlayThrough.kt)覆盖实际点格落子、双方中途换人、自动对弈、回合失效、对局复盘与试走、棋谱选择、粘贴局面和设置。传 `-e capture true` 时，截图保存到测试应用的 `files/acceptance/`。

对抗赛默认从四子开局交换黑白下两盘。测试核对两局复盘都从第一手开始，并验证切到随机开局后能保留棋手和时限。随机赛程用编号 42 核对前两组开局、换色和得分率区间。提前收赛、有判负或只有一组开局时均不展示区间。计时测试还会让派发前的准备工作和界面停顿超过一手的时限。

另有两种需要外部输入的路径，不传参数时会跳过。

- 在主机启动 `wuhui serve --bind 127.0.0.1:9001`，用 `adb reverse tcp:9001 tcp:9001` 把测试设备端口接到主机，在 `-w` 后加 `-e remote ws://127.0.0.1:9001`。检验连接失败不会换人，接通后可下完整一盘，断线不会产生虚构子差。另用每手 37 秒的对抗赛确认远程棋手能在普通对局的 30 秒等待上限之后交棋。测试后执行 `adb reverse --remove tcp:9001`。
- 在 `-w` 后加 `-e fixture <文件名>`，提供一份能从系统选择器打开的 54 手棋谱，下一手 H8 须迫使对方停手。

[性能配置](profile/src/main/java/top/hicancan/wuhui/profile/BoardProfile.kt)分别采集冷启动与对局。需要重新采集时，连接专用测试设备执行 `./gradlew.bat :app:generateReleaseBaselineProfile`，再构建发行包。
