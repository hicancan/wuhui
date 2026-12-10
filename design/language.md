# 无悔 Verum 设计语言

## 立场

白天，白桌上放着一张棋盘。屏幕上只有棋盘是"实物"：有毛毡、有厚度、有光，棋子有重量；其余一切都是印在纸上的字和一条发丝线。Verum 说话只用墨色：评估值、推荐着、真值线，都是黑字，因为它说的是事实，不是推销。唯一的情绪色是朱红，只用来标"悔"。

## 颜色与材质（值见 `tokens.json`）

| 角色 | 浅色 | 深色 | 唯一含义 |
|---|---|---|---|
| paper / surface | #FFFFFF / #F5F5F4 | #161617 / #1E1E20 | 纸面与分组底 |
| ink / muted | #1D1D1F / #6E6E73 | #F2F2F0 / #A1A1A6 | 正文；次要字（≥4.5:1，实测 5.07 / 7.03） |
| felt | #2C6A56（光源处 #357A63，暗角 #235645，侧边 #1A4537） | #285E4D | 棋盘，全产品唯一的饱和面 |
| action | #1E6B53（6.4:1） | #7CC4A6（8.9:1） | 毛毡绿的延伸：轮到你、主操作、已连接 |
| regret | #C8372D（5.2:1） | #FF7A6E | 只表示悔着与失分 |

- 不用霓虹、不发光、不加渐变文字；深色是中性灰，不偏蓝也不偏青。
- 棋子两种主题完全相同（黑：抛光，有一点高光；白：哑光瓷，有倒角），光源固定在左上。深色主题下，棋盘外的黑子图标加一圈 1px 的边缘光。

## 字体

- 系统字体，不内嵌字体文件。Web 用 `-apple-system / SF Pro → Segoe UI Variable → PingFang SC / Microsoft YaHei UI / Noto Sans SC`；Android 用 Roboto + Noto Sans CJK；Windows 用 Segoe UI Variable + Microsoft YaHei UI。
- 凡是会变的数字都用等宽数字（`tnum`）。字号：display 44/48（子数，字重 400）、title 26、heading 17、body 15、label 13、caption 11.5（最小值）。
- 品牌只出现在一个地方：“无悔”二字是 Noto Serif SC 600 转出来的矢量轮廓，不用衬线字体排实时文本。不用全大写，不在标题上加眉标，元信息用中文逗号连接，不用“·”串起来。
- 精度看写法就知道：精确值写整数（`−6`），估值写 `≈` 加一位小数（`≈−7.1`）。

## 版式

- **手机竖屏（<720）**：两个席位左右对称（黑左白右，子数大字），下面是满宽棋盘、价值条、读数、四个工具（后退 / 分支 / 提示 / 新对局）、Verum 的建议、真值线、棋谱。底部是悬浮的玻璃标签栏：对局、系列赛、复盘、设置。
- **平板与桌面（≥720）**：顶栏用文字导航，下面一条发丝线。左边是舞台：席位行、棋盘、价值条、工具栏围成一个对称的整体；右边是 384px 的检查器：建议、真值线、棋谱。两栏作为整体居中。
- **宽屏（≥1360）**：棋盘最大 640px，只放大留白，不加新面板。

## 棋盘与棋子

- 格宽为 c。毛毡外边距 0.18c，圆角 0.22c，噪点用 soft-light 叠加，左上打光，底边有 2.5px 侧面表示厚度。网格线 1px，四个星位。坐标印在棋盘外的纸面上。
- 棋子直径 0.84c，厚度 0.07c（两个面加两层夹片）；阴影分两层，接触阴影加环境阴影。
- **可下位置**：0.18c 的圆点，颜色随行棋方（白点或黑点；黑点带一圈淡白描边，保证在毛毡上看得见）。**推荐着**：行棋方颜色的虚影圆环。**悬停**：半透明的预览棋子。**最后一手**：棋子中心一个小点。**热力图**：用“光”表示：越好的着法，格子上的光越亮，标签是整数价值（行棋方视角）。
- **复盘里的悔着**：显示落子之前的局面，实际下的那手画成虚影加朱红细叉，Verum 的推荐画成圆环。
- **翻子**：新子从 26px 高处落下（200ms，standard 曲线）。被翻的棋子在 120ms 后开始翻，每往外一圈晚 55ms。每颗翻 440ms，曲线 `cubic-bezier(.45,.05,.25,1)`，中途抬高 0.18c，阴影同时变远变虚。翻转轴垂直于“落子点到这颗子”的方向，所以棋子是朝远离落子点的方向倒过去的。
- **停一手**：棋盘顶部弹出玻璃胶囊，“黑方无子可下，停一手”，1.6 秒后消失。**终局**：棋盘稍微压暗，中间浮起一块玻璃卡片：胜方、`38 : 26`、净胜子数，按钮是“复盘”和“再来一局”；检查器换成本局悔值汇总。

## 动效与触感

- quick 120ms（按下），standard 240ms，sheet 340ms，exit 比 enter 快。不用弹跳；Compose 里用弹簧（阻尼 0.82，刚度 620）。
- 减弱动态效果时，棋子在 160ms 内淡入淡出换色，不旋转、不抬起，标记和数值照常更新。
- 触感：落子 light（Android `CONFIRM`），停一手 soft tick，终局 medium 一次，非法格没有反馈。Windows 不做触感。

## 玻璃

只用在功能层：顶栏、手机标签栏、席位选择（桌面 popover，手机 sheet）、终局卡片、停一手提示。不用在棋盘、卡片、列表、真值线上。Regular 规格：模糊 28、饱和度 1.5、65% 填充、0.5px 内描边。开启减少透明度时改为不透明的 surfaceRaised。

## 三端原生映射

| | Web（CSS） | Android（Compose） | Windows（WinUI 3） |
|---|---|---|---|
| 令牌 | `tokens.css` 自定义属性，由 tokens.json 生成 | `VerumTokens` + `ColorScheme`，`isSystemInDarkTheme()` | `ResourceDictionary`，按 Light/Dark 两套 ThemeDictionaries |
| 棋盘 | DOM + CSS 3D | `Canvas`：`drawCircle` 配径向渐变 `Brush`，阴影用 `drawIntoCanvas` 加模糊 | Win2D 或 Composition `SpriteVisual` |
| 翻子 | 用 WAAPI 做 `rotate3d(ax, ay, 0)` | 用嵌套的 `graphicsLayer`（rotationZ θ → rotationY φ → rotationZ −θ）合成任意轴，加 `cameraDistance` | Composition 原生支持 `RotationAxis`（Vector3）+ `RotationAngleInDegrees` |
| 玻璃 | `backdrop-filter` | 不用玻璃：用不透明的 `surfaceContainer` 加色调层级（Android 上模糊开销大且不统一） | 窗口底用 Mica，Flyout / ContentDialog 用 Acrylic |
| 导航 | 顶栏文字标签 / 底部玻璃标签栏 | `NavigationBar` / `NavigationRail` | `NavigationView`（Top 模式） |
| 席位选择 | popover / sheet | `ModalBottomSheet` / `DropdownMenu` | `Flyout` |
