<div align="center">

# 无悔 · Wuhui

**三端原生黑白棋（Othello / Reversi）对弈与精确复盘系统**

[![Version](https://img.shields.io/badge/version-2.3.0-0E382C?style=flat-square)](https://wuhui.hicancan.top/download/)
[![Online](https://img.shields.io/badge/online-wuhui.hicancan.top-1F4E9E?style=flat-square)](https://wuhui.hicancan.top/)
[![Platforms](https://img.shields.io/badge/platforms-Web%20%7C%20Windows%20%7C%20Android-2E6F5E?style=flat-square)](https://wuhui.hicancan.top/download/)
[![Core](https://img.shields.io/badge/core-Rust%20%2B%20WASM-B7410E?style=flat-square)](#从问题找代码)
[![UI](https://img.shields.io/badge/UI-Linen%20UI-3A78C9?style=flat-square)](https://github.com/hicancan/linen-ui)
[![License](https://img.shields.io/badge/license-AGPL--3.0-445566?style=flat-square)](LICENSE)

[在线对局](https://wuhui.hicancan.top/) · [三端安装包与源码](https://wuhui.hicancan.top/download/) · [远程引擎协议](https://wuhui.hicancan.top/protocol/) · [跨端原生 UI 库 Linen UI](https://github.com/hicancan/linen-ui)

</div>

一套共享 Rust 内核驱动的跨端黑白棋引擎与复盘工具：支持人机、双人与外部引擎 9 种组合随时切换，可从实战中任意一手分叉试走，并基于严格真值区间量化单手与整盘累计失分。

![无悔对局。打开提示后，棋盘在各个落点标出行棋方的预计子差](README.assets/play.png)

| 维度 | 核心能力 |
| --- | --- |
| **三端原生一致** | Web（React + WASM）、Windows（WinUI 3）、Android（Jetpack Compose）共享同一套 Rust 棋规与引擎，复用自研开源原生控件库 [Linen UI](https://github.com/hicancan/linen-ui) |
| **网页零后端运行** | 通过内核拆包先载与同奇偶阶段权重差分无损压缩，纯静态部署于公网，普通对局与复盘全程在浏览器本地完成 |
| **高棋力搜索与估值** | 64 位位棋盘、PVS 剪枝、64 字节单缓存行 4 路无锁置换表、30 阶段分层 GMRF 线性棋型表 + 64 维残差网络 |
| **可证区间精确复盘** | 显式隔离估分与精确真值，基于单盘守恒与 $O(n)$ 路径区间传播计算严格累计失分下界，支持跨局审计与独立验算 |
| **开放协议与对抗赛** | 支持 WebSocket + JSON 与 GTP 接入外部 AI，内置 XOT 随机开局换色赛程、递增请求编号防乱序与严格单手计时 |

## 试一手

把 [两局示例棋谱](bench/chance.games) 导入「复盘」，选第一局的第 59 手。你执黑，盘面还剩两个空格。D8 和 H4 都翻四子。先点「自己再想想」，选一个落点。

- 实战黑下 D8，白收 H4。黑 29，白 35，黑负 6 子。
- 换成 H4，白方无处可下，只能停一手。余下的 D8 仍归黑方，黑胜 6 子。

这一手丢了 **12 子**。保留变化，回到原局，比分仍是 29 比 35。再打开第二局，便能核对这条变化。两局前 58 手相同，都是演示棋路。

![从第 59 手比较两条变化，原局、替代走法和整盘失分分开显示](README.assets/review.png)

三个客户端共用棋规、裁判、引擎和棋谱。通用控件采用 [Linen UI](https://github.com/hicancan/linen-ui)，在仓库根目录运行 `npm ci` 即可为三端准备同一份依赖。各自的构建与操作说明见 [网页](web/README.md)、[Android](android/README.md)、[Windows](windows/README.md)。在「对局」里点棋手名可以中途换人、调整棋力或接入[远程引擎](docs/protocol.md)。已下的棋保留。在「复盘」里点「我的棋谱」挑选实战，也可以从一幅棋图开始。

## 让两位棋手比一场

「对抗赛」默认从中央四子开始。选两位棋手和每手时限，各执黑一次。第二盘黑白互换，记分牌上的两位棋手始终留在原位。胜一盘得 1 分，和棋各得半分。一胜一负就是 1 比 1，哪怕一方输 4 子、赢 14 子，也只是在这组里平均每盘净胜 5 子。

想看双方应对不同局面的表现，选「随机开局」。从 3,623 个已下 8 手的 XOT 局面里抽取，组内换色，组间不重复。点「换开局」换一批，点「指定赛程」输入编号可重现同一顺序。编号和组数决定赛程，导出的棋谱保留预定赛程和实际下完的对局。

比较得分能力时，在看局面和成绩之前抽一次编号，定好组数、双方版本和预算，打完全部组。得分率按第一位棋手所得积分除以已赛盘数计算。只有按计划完成多组换色且没有判负，才给出[按开局计算的区间](docs/results.md#23-对抗赛)。区间跨过或碰到 50% 时，证据不足以判断哪一方得分更高。手挑开局、临时加赛或多次重抽后只报告最好的一次，均不能照此推断。

每盘双方的本机引擎在开钟前准备好。裁判发出行棋请求才计时，直到收到答复。联网等待算在远程棋手的时间里。限时赛即使重用编号，也可能因机器负载而走出不同的棋。想逐手复现实验，可用下面的固定节点命令。

## 子差、选着与失分

设 $s$ 包含棋盘和行棋方，$T(s,a)$ 是落子或停手后的局面。每一步都交换行棋方。终局从当前一方看子差，余下空格计给胜方，和棋计零。其余局面满足

$$
Q^*(s,a)=-V^*(T(s,a)), \qquad
V^*(s)=\max_a Q^*(s,a), \qquad
R(s,a)=V^*(s)-Q^*(s,a).
$$

只有一个选择时，失分必为零。开局四个落点可以靠旋转和反射互相重合，任意一手的失分也为零。两条结论都不必先求出局面的绝对分数。

第 58 手给了另一个例子。白下 H4 能赢 4 子，有时仅凭「H5 最多赢 4 子」就能确定 H4 最优。要回答实战走 H5 到底丢了多少，还得继续算。这里 H5 实际输 6 子，白在这一手丢了 10 子。

内核用百分之一子为单位，分别保存**证明的区间**和**可选的估分及其推演手数**。终局子差为偶数，估分可以更细。建议着法回答「现在下哪里」，各候选的估分可能来自不同深度。界不足以当作估分，未看过的选择也不能按零失分计入复盘。

有些着法没算到底，也足以确认至少丢了几子。用每手 1,000 个节点复盘示例第一局，白方 29 次选择里有 3 次算清了，合计丢 10 子。把其他手已经证明的最低损失也算上，白方至少丢了 44 子。整盘估计丢 180 子，仍可能随复盘深入而改变。

整盘复盘还要让相邻两手对同一局面的判断相容。假如白方上一次落子前至少能赢 24 子，这次落子后只能赢 14 子，中间黑方即使出错也只会帮白方。白方两手合计就至少丢了 10 子，有时还不能说是哪一手丢的。[实战反例和计算方法](docs/results.md#为什么知道总数却不知道错在哪手)说明了这个区别。

固定黑方视角，取双方开始自由选择时的局面 $s_0$。逐手消去前后局面值，每盘自然结束的棋都有

$$
D_\text{黑}=V^*_\text{黑}(s_0)+\sum_{\text{白}} R-\sum_{\text{黑}} R.
$$

看示例第一局的最后三次选择。第 57 手前，黑方能赢 2 子。黑下 A8 丢了 6 子，白下 H5 丢了 10 子，黑下 D8 再丢 12 子。余下的 H4 是白方唯一能下的地方。黑方的完美子差一路从 $+2$ 变到 $-4$、$+6$、$-6$，恰好是 $2-6+10-12=-6$。这一段黑方累计丢了 18 子，白方丢了 10 子。双方能反复交出胜机，所以一盘棋的累计失分可以超过 64 子。

同一开局换色下两盘，记 A 两局净胜子数之和为 $s$，双方在这两局的总失分为 $R_A,R_B$。开局项抵消，因此

$$
s=R_B-R_A,\qquad (R_A,R_B)=\bigl(\max(0,-s),\max(0,s)\bigr)+(c,c),\quad c\ge 0.
$$

若第一组净胜 6 子，第二组净负 6 子，系列赛在子差上打平，但双方都至少丢过 6 子。先逐组取下界，再相加。不能从平手推断双方都下得完美。判负只影响积分，缺少任一终局就不能用这组推断子差和失分。

无悔的两个目标是同等计算资源下比最强对手少丢子，以及让自己的失分趋近零。配对比赛揭示两者的失分之差。复盘能继续约束双方共同丢掉、在差值中看不出来的那部分。

## 从源码运行

使用 Rust 2024 工具链。以下是支持 x86-64-v3 的 Windows 主机上的 PowerShell 示例，先进入 Visual Studio 的 x64 开发环境。其他架构请去掉目标 CPU 设置。

```powershell
$env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
cargo test --locked --release
cargo build --locked --release -p wuhui-cli
$w = '.\target\release\wuhui.exe'

# 第 58 手和第 59 手。手号从 1 开始，停手也占一手
& $w search --games bench/chance.games --game 1 --ply 58 --all-moves
& $w search --games bench/chance.games --game 1 --ply 59 --all-moves
& $w search --games bench/chance.games --game 1 --nodes 1000 --tt-mb 2

# 按题或按实战选择导出证据。报告写入新文件
& $w search --file bench/mid.obf --depth 20 --report mid.jsonl
& $w search --games bench/chance.games --nodes 8800 --report review.jsonl

# 标准四子，双方各执黑一次
& $w match 'engine[level=14,tt=16]' 'engine[level=21,tt=16]' --move-time 2000

# 重放客户端的 42 号赛程，每手固定节点，保存两组换色棋局
& $w match 'engine[nodes=6400,tt=16]' 'engine[nodes=7200,tt=16]' --schedule 42 --pairs 2 --record match.games --report match.jsonl

# 以 GTP 或 WebSocket 接受外部请求，分别运行
& $w gtp --threads 1
& $w serve --bind 127.0.0.1:9001
```

`match --schedule` 选择开局排列，`--start` 跳过指定个数的开局。省略 `--schedule` 时严格按开局文件的原顺序，方便用 `--xot` 指定事先冻结的样本。`--seed` 单独控制探索和随机着法。比较棋力前先定下编号、开局库、组数和预算，按组统计，保留报告里的开局摘要和判负记录。

报告中的 `played` 是实战落点，`recorded` 保留当时的局面分、是否声称精确、建议着法和用时。复盘从棋盘重新推演，`before`、`after` 和 `loss` 分别给出局面、实战选择和失分的已证区间。只查一手时，`interval` 是该局面的已证区间。两种查询都能对照棋手的原话。

单线程、相同初始记忆和固定深度或节点预算，适合逐题回归。限时对弈另测。原生引擎内置权重，[网页](web/README.md)在构建时用 SHA-256 锁定同一份权重。比较两版时分别构建，再用 `wuhui match` 让两个程序参赛。命令、实测范围和局限见[实验结果](docs/results.md)，已有反例见[否决记录](docs/refuted.md)。

## 从问题找代码

| 问题 | 归属 |
| --- | --- |
| 哪里能下，翻哪些子，何时结束 | [棋规](crates/wuhui/src/board.rs) |
| 棋局发生过什么，谁有权落子，成绩怎么算 | [棋谱](crates/wuhui/src/game/record.rs)、[裁判](crates/wuhui/src/game/referee.rs)、[系列赛](crates/wuhui/src/game/series.rs) |
| 什么已经证明，一手最多能丢多少 | [证据](crates/wuhui/src/evidence.rs)、[复盘](crates/wuhui/src/audit.rs) |
| 有限资源下如何判断，怎样找到一手棋 | [模型](crates/wuhui/src/model)、[搜索](crates/wuhui/src/search)、[引擎](crates/wuhui/src/engine.rs) |
| 当前轮到谁，正看到哪里，试走如何保存 | [应用](crates/wuhui-app/src)、[设计语言](design/language.md) |
| 怎样接到别的程序和设备上 | [命令行](crates/wuhui-cli)、[协议](crates/wuhui-protocol)、[浏览器绑定](crates/wuhui-wasm)、[训练绑定](crates/wuhui-py) |
| 如何提出和检验下一版 | [训练](train/train.py)、[入选权重](weights/model.bin)、[冻结题与独立验算](bench) |

## 训练

用 `match --record` 收集带评估的对局，必要时给本机棋手设置探索率，如 `engine[depth=12,eps=0.1]`。特征、着法重放、权重读写和最终整数评估由 Rust 提供。训练端按首个有监督信号的局面分组，旋转和镜像归到同一组，再从验证集剔除与训练集重叠的局面。

```powershell
Set-Location train
uv sync --locked
$data = Get-ChildItem data -Filter *.games -File | Sort-Object Name | ForEach-Object FullName
.\.venv\Scripts\python.exe train.py --data $data --out checkpoints\candidate.bin
```

棋谱里的 `exact` 是原报标记。训练对这些位置直接拟合原报分数，对其他位置混合搜索估分和实战终局。`--reported-exact-weight` 调整前者的相对权重。验证报告里的 `reported_exact_mae_discs` 衡量与原报的偏差。要度量与完美着法的差距，需要独立求解或已核准的标签。

训练数据和中间权重留在本机。新权重旁的 `.bin.json` 记录输入摘要、划分、参数和验证结果。需要拟合概率剪枝时，用 `wuhui search --games <棋谱> --calibrate <深度> --out <文件>` 生成数据，训练时传入 `--mpc-csv`。候选必须另行验证，训练过程不会替换已发布的引擎。

代码采用 [GNU AGPL v3](LICENSE)。
