# Graft — 基于 GPUI Kit 复刻 Rebased（IntelliJ Int UI 风格）桌面 Git 客户端技术方案

## 1. 方案定位与核心目标

[DetachHead/rebased](https://github.com/detachhead/rebased) 本质上是裁切版的 `JetBrains/intellij-community`，移除了除 Git 集成外的 IDE 插件，并补充了将 Git Log 置于主编辑区、禁用项目根目录 `.idea`、关闭全局索引等改进。本方案的目标不是对 JVM 代码做“迁移”，而是使用 **Rust + [longbridge/gpui-kit](https://github.com/longbridge/gpui-kit)** 从零构建一个原生、GPU 加速（120 FPS）、低内存占用、秒开、**原生支持中英文双语无缝切换、多编程语言语法高亮、一等公民 Git Worktree 管理与内置 Coding Agent 管理**，且在视觉与核心工作流上高度贴近 **IntelliJ New UI（Int UI） / Rebased** 的跨平台桌面 Git 客户端。

### 1.1 项目命名与品牌图标（Project Identity & App Icon）

* **项目名称**：**Graft**（CLI 命令：`graft`，Bundle ID：`dev.graft.app`）

* **命名寓意**：取自植物学“嫁接”，一语三关——精准呼应 **`git rebase`**（将提交嫁接到新基线）、一等公民 **`git worktree`**（同一根系并行生长多条工作树）与 **多 Coding Agent 并行协作**；单音节、易拼读、适合终端命令与开源品牌传播。

* **App Icon 视觉规范**：

  * **底板**：macOS / Int UI 桌面圆角矩形（Squircle），采用 Int UI Dark 深石墨灰微渐变（`#2B2D30` → `#1E1F22`）配 1px 柔和内描边高光。

  * **主图形**：几何化 Git 分支“嫁接”徽标——单一主干平滑分叉为两条平行向上的轨道与圆形提交节点，使用 JetBrains Int UI 焦点蓝渐变（`#3574F0` → `#5EA3FF`）配微弱辉光；纯图形无文字，保证从 `16×16` 托盘/状态栏到 `1024×1024` 桌面大图标均清晰锐利。

  * **双端图标导出清单**：以 `assets/icons/app-icon.svg` 为唯一矢量源，打包前生成 macOS `app-icon.icns`（16–1024px @1x/@2x）与 Windows `app-icon.ico`（16/24/32/48/64/256px），并在 `Cargo.toml` 的 `[package.metadata.packager]` 中统一声明。

**基准矢量源码（`assets/icons/app-icon.svg`）**：

```
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="512" height="512">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#2B2D30" />
      <stop offset="100%" stop-color="#1E1F22" />
    </linearGradient>
    <linearGradient id="accent" x1="0" y1="1" x2="0" y2="0">
      <stop offset="0%" stop-color="#3574F0" />
      <stop offset="100%" stop-color="#5EA3FF" />
    </linearGradient>
    <filter id="glow" x="-20%" y="-20%" width="140%" height="140%">
      <feGaussianBlur stdDeviation="8" result="blur" />
      <feMerge>
        <feMergeNode in="blur" />
        <feMergeNode in="SourceGraphic" />
      </feMerge>
    </filter>
  </defs>
  
  <rect x="24" y="24" width="464" height="464" rx="108" fill="url(#bg)" stroke="#43454A" stroke-width="4" />
  
  <g fill="none" stroke="url(#accent)" stroke-width="24" stroke-linecap="round" stroke-linejoin="round" filter="url(#glow)">
    <path d="M 196 404 L 196 108" />
    <path d="M 196 340 C 196 276 316 288 316 232 L 316 108" />
  </g>
  
  <g fill="#1E1F22" stroke="url(#accent)" stroke-width="18">
    <circle cx="196" cy="356" r="24" />
    <circle cx="196" cy="248" r="24" />
    <circle cx="196" cy="156" r="24" />
    <circle cx="316" cy="248" r="24" />
    <circle cx="316" cy="156" r="24" />
  </g>
</svg>

```

### 1.2 总体技术选型

| 层次 | 选型方案 | 选型理由 | 
| ----- | ----- | ----- | 
| **UI 框架与组件层** | `gpui-kit`（固定配套 GPUI + `gpui-base` + `gpui-component`） | 单一依赖即可获得 Dock 布局、数十万行虚拟列表/表格、20 万行级 Tree-sitter 代码编辑器及 75+ 现成组件，省去裸写 GPUI 的基础控件成本 | 
| **主题与设计系统** | Figma Int UI Kit（设计规范）+ JetBrains Jewel（代码级 Token 源）→ `gpui-kit` `ThemeConfig` JSON + `gpui-base` 局部自绘 | 兼顾开发效率与像素级 Int UI 还原度 | 
| **字体打包方案** | 内嵌 `Inter`（UI）+ `JetBrains Mono`（代码）+ 系统 CJK 回退 | 与 IntelliJ New UI 全平台字体完全一致；两款核心字体均为 **SIL OFL-1.1** 开源许可，体积小且 Windows / macOS 双端视觉统一 | 
| **多语言语法高亮** | `gpui-kit` 内置 `tree-sitter 0.27` + `LanguageRegistry` 自定义注册 + `ThemeConfig.highlight` | 替代 Rebased 的 TextMate 包，支持按需启用主流语言并扩展 Vue/Kotlin 等自定义 grammar，解析更快且无需 IDE 索引 | 
| **国际化（i18n）** | `rust-i18n` + `gpui_kit::component::set_locale` + `sys-locale` | 与 `gpui-component` 底层共用同一套 `rust-i18n` 机制，编译期内嵌 YAML 翻译零 I/O 开销，支持运行时中英文热切换（无需重启应用） | 
| **Git 读引擎** | `gix`（gitoxide）或 `git2`（libgit2） | 后台线程零阻塞读取状态、Commit DAG、Worktree 拓扑、文件树与 Diff，保证 UI 120 FPS | 
| **Git 写与复杂流程** | 系统 `git` CLI（子进程封装，固定 `LC_ALL=C`） | 规避纯库实现在 SSH/GPG 签名、credential helper、Hooks、Submodule、Worktree、Interactive Rebase 上的兼容性深坑，同时避免系统语言影响 CLI 解析 | 
| **Diff 与三方 Merge 引擎** | `imara-diff` / `similar` + 参考 `intellij-community/platform/diff-impl`（Apache-2.0）移植三方切分与冲突状态机 | 行/词级 Diff 高性能计算，并直接借鉴 IntelliJ 开源的三方合并算法与对齐模型，规避核心逻辑黑盒试错 | 
| **内置 Agent 管理模块** | 自研 `crates/agent-manager`（借鉴 [herdrdev/herdr](https://github.com/herdrdev/herdr) 核心管理设计，零外部依赖） | 全部管理逻辑用 Rust 原生新写、UI 完全复用 Int UI 体系；聚焦 Agent 进程托管、5 态检测与 Worktree/Diff 联动，不内嵌重型终端模拟器 | 
| **打包分发与自动更新** | GitHub Actions + `cargo-packager` + GitHub Releases（`latest.json`） | 首期聚焦 Windows 与 macOS 双端原生安装包（Linux 暂缓至后续版本），客户端基于静态清单 + SHA256 实现零服务器成本自动更新 | 
| **可选扩展层** | `gpui-shell`（可选） | 后续如需轻量脚本扩展，可通过 Rust 托管 JS 运行时按能力授权加载 | 

### 1.3 系统分层架构

```
flowchart TB
    A["外壳与交互层 (ui-shell): 顶部工具栏 / Tool Window Stripe / Dock / 状态栏"] --> B["主题与图标层 (theme-intui): Int UI JSON Token + highlight 配色 + Inter/JetBrains Mono + 16x16 SVG"]
    A --> G["国际化层 (i18n): rust-i18n + gpui-kit locale 联动 + 中英术语表"]
    A --> U["更新模块 (updater): GitHub Releases latest.json + SHA256 校验"]
    A --> C["业务视图层: Worktree 与 Agents 管理面板 / 分支树 / Commit Log + Canvas DAG / Diff & 3-Way Merge"]
    C --> H["语法高亮层 (syntax): tree-sitter 0.27 + LanguageRegistry + 扩展名路由"]
    C --> D["应用状态与异步调度层 (GPUI Entity + 后台任务池)"]
    D --> E["Git 读引擎 (gix / git2): Status / Log / Worktree / Tree / Blame / Diff"]
    D --> F["Git 写执行器 (git CLI, LC_ALL=C): Commit / Push / Pull / Worktree / Rebase / Hooks / 鉴权"]
    D --> K["自研 Agent 管理引擎 (agent-manager): 轻量 PTY 托管 / OSC 7501 & Hooks 5 态检测 / 环形日志缓冲"]


```

## 2. 设计资产溯源：Figma Int UI Kit 与 JetBrains Jewel 双源协同

不要参考针对 `jetbrains.com` 官网营销页抓取的网页设计规范（浅色营销大字号、亮蓝+洋红撞色），而应以 JetBrains 官方桌面端 **Int UI** 的两大一手资料为基准，建立「**视觉查 Figma，数值抄 Jewel**」的双源工作流。

### 2.1 Figma Int UI Kit (Community) 的职责与用法

JetBrains 在 Figma 社区官方发布的 **Int UI Kit (Community)** 覆盖完整的 Light / Dark 语义色板（如 `UI Colors` 节点）、间距系统、圆角规则和桌面控件状态规范。在工程中用于解决“**空间感与交互规范**”问题：

1. **提取布局尺寸红线**：量取主工具栏高度、左右/底部 Tool Window Stripe（窄图标条）宽度、树节点与列表行高（22–26px）、面板分割线（1px）以及弹窗内边距。

2. **核对控件交互态**：对照 Default / Hover / Pressed / Focused / Disabled / Selected-Active / Selected-Inactive 七种核心状态（桌面 IDE 非常强调“窗口或面板失焦时的非激活选中态”）。

3. **沉淀 AI 协同规范文件（`INT_UI_DESIGN.md`）**：将 Figma 中的布局红线、排版规则、文案规范整理为项目根目录的 `INT_UI_DESIGN.md`，配合 `gpui-kit` 官方 Agent Skills（`npx skills add longbridge/gpui-kit`）一起提供给 AI 编码助手，避免生成偏 Web 风格的宽大留白。

### 2.2 JetBrains Jewel（`JetBrains/jewel`）的职责与用法

[JetBrains/jewel](https://www.google.com/search?q=https%3A%2F%2Fgithub.com%2FJetBrains%2Fjewel) 是 JetBrains 官方的 Compose for Desktop Int UI 实现（现已迁入 `JetBrains/intellij-community` 的 `platform/jewel/` 目录持续维护）。其中两个独立模块最具参考价值：

* **`int-ui-standalone`**：包含脱离 IntelliJ 宿主也能直接使用的完整 Int UI 视觉定义（调色板、语义颜色、字体字号、边框、组件度量）。

* **`int-ui-decorated-window`**：包含自定义窗口标题栏、主工具栏与窗口边框的桌面级度量。

**核心提取项（直接翻译为 Rust / JSON Token）：**

| 设计维度 | Int UI（Jewel / 桌面端）基准规范 | 对比常规 Web / 默认 `gpui-component` | 
| ----- | ----- | ----- | 
| **字体与基准字号** | UI 字体 **`Inter`** `13px`（正文/树/列表）、`12px`（次要标签/状态栏）；代码等宽 **`JetBrains Mono`** `13px` | 默认常为 `14px`–`16px` 系统字体，偏大且 Windows / macOS 不统一 | 
| **中性灰阶** | 14 阶中性灰体系（从 `#1E1F22` 深色底层画布、`#2B2D30` 面板表面到 `#FFFFFF`） | 需压低纯黑与高对比卡片阴影 | 
| **主强调与焦点色** | `#3574F0`（JetBrains 默认焦点蓝 / 主按钮色） | 避免官网营销页的 `#18a3fa` + `#f31199` | 
| **组件几何尺寸** | 默认按钮高度 `28px`，通用圆角 `4px`，复选框 `16px` / 圆角 `2px`，列表行高 `22–24px` | 默认 `gpui-component` 圆角 `6px`、行高偏宽松 | 
| **图标与主题联动** | `16×16` 细线条 SVG，支持 Light/Dark 变体及基于主题色替换关键路径色 | 需替换默认 Lucide 图标集并统一 16px 视觉重心 | 

### 2.3 Jewel Token → `gpui-kit` `ThemeConfig` 映射机制

`gpui-component` 的 `ThemeConfig`（对应 `.theme-schema.json`）已暴露完整的全局配置项，可直接承接从 Jewel 提取的数值：

* **排版与几何字段**：`font_size`（设为 `13.0`）、`font_family`（设为 `"Inter"`）、`mono_font_family`（设为 `"JetBrains Mono"`）、`mono_font_size`（`13.0`）、`radius`（设为 `4`）、`radius_lg`（设为 `6` 或 `8`）、`shadow`（桌面 IDE 面板建议关闭或仅保留浮层轻微阴影）。两款字体均通过 GPUI 的 `add_fonts` 在启动时从内嵌资源加载，避免依赖用户本机安装。

* **语义色彩字段（`colors`）**：将 Jewel 的 14 阶灰阶、`#3574F0` 焦点色、以及 Git 语义色（新增绿、修改蓝、删除灰、冲突红、未跟踪棕/红）映射到 `ThemeConfigColors` 的 `background`、`secondary`、`border`、`primary`、`list_active`、`list_hover`、`accent`、`danger`、`warning`、`success` 等字段。

* **代码高亮字段（`highlight`）**：`ThemeConfig.highlight` 兼容 Zed 主题语法高亮格式，可按 IntelliJ Dark / Light 代码配色方案编写一份对应的语法高亮映射，供编辑器与 Diff 视图复用。

* **扩展自定义业务 Token**：`gpui-component` 的 `ThemeColor` 不包含 Git 专属色（如多条分支泳道色、Diff 行内词级增删高亮底色、Merge 冲突区色带、Agent 5 态信号灯色），在 `crates/theme-intui` 中定义一个 `GitThemeExt` 结构体，随 `ThemeMode` 联动切换。

## 3. 在 `gpui-kit` 中落地 Int UI 的双层定制方案

不建议抛弃 `gpui-component` 从零重写 75+ 控件，也不建议只改几个颜色就草草收工。最佳实践是 **80% 走 `gpui-component` 主题覆盖 + 20% 招牌外壳走 `gpui-base` 自绘**。

### 3.1 Layer 1：用 `ThemeRegistry` 实现 Int UI 热重载主题（搞定 80% 界面）

利用 `gpui-component` 的 `ThemeRegistry::watch_dir()` 在开发期监听项目 `themes/` 目录，修改 JSON 保存后毫秒级热更新所有打开的窗口，极大加速对着 Figma / IDEA 像素级调色：

```
{
  "$schema": "https://raw.githubusercontent.com/longbridge/gpui-kit/main/.theme-schema.json",
  "name": "IntelliJ Int UI",
  "themes": [
    {
      "name": "Int UI Dark",
      "mode": "dark",
      "font_family": "Inter",
      "font_size": 13,
      "mono_font_family": "JetBrains Mono",
      "mono_font_size": 13,
      "radius": 4,
      "radius_lg": 6,
      "shadow": false,
      "colors": {
        "background": "#1E1F22",
        "secondary": "#2B2D30",
        "foreground": "#BCBEC4",
        "muted_foreground": "#6F737A",
        "border": "#393B40",
        "primary": "#3574F0",
        "primary_foreground": "#FFFFFF",
        "list_active": "#2E436E",
        "list_hover": "#2B2D30"
      }
    }
  ]
}


```

*(注：上述核心色值取自 Int UI Dark 典型基准，实际完整 100+ 语义字段应参照 `gpui-kit` 的 `.theme-schema.json` 与 `platform/jewel/int-ui/int-ui-standalone` 源码逐项补齐 Light 与 Dark 两套完整色板。)*

**字体打包与 SIL OFL-1.1 开源合规策略**：

* **内嵌核心字体**：在 `assets/fonts/` 中打包开源的 **`Inter`**（IntelliJ New UI 全平台默认 UI 字体）与 [**JetBrains Mono**](https://github.com/JetBrains/JetBrainsMono)（代码、Commit Hash 与 Diff 等宽字体），通过 `add_fonts` 在应用初始化时注册，确保 Windows 与 macOS 双端视觉完全一致且增量体积极小。

* **中文 CJK 回退**：`Inter` 与 `JetBrains Mono` 均不含中文字形，默认回退至各平台原生中文字体（macOS `PingFang SC`、Windows `Microsoft YaHei UI`），零额外体积与版权负担；若后续需要双端中文像素级一致，可作为可选项内嵌 **Noto Sans SC / 思源黑体**（同样为 SIL OFL-1.1）。

* **SIL OFL-1.1 合规要求**：`Inter` 与 `JetBrains Mono` 均采用 **SIL Open Font License 1.1**，允许在开源或商业软件中免费内嵌分发，但须遵守三点：（1）在 `assets/fonts/` 及发行包 `LICENSE` / 关于弹窗中保留完整的版权声明与 `OFL.txt` 原文；（2）不得单独售卖字体文件本身；（3）若修改字形，衍生字体不得使用保留字体名。**切勿打包 JetBrains 品牌专用字体 `JetBrains Sans`**（该字体用于官网与品牌宣传，非开源且非 IDE 默认 UI 字体）。

**图标替换策略**：在 `Cargo.toml` 中关闭 `gpui-kit` 默认的 `assets` feature，自建 `assets/icons/` 目录存放 `16×16` Int UI 风格 SVG（遵循 Apache-2.0 协议的开源 IDE 图标或自绘线条图标），并实现 `AssetSource` 注入 `gpui_kit::application().with_assets(...)`。

### 3.2 Layer 2：基于 `gpui-base` 定制 4 块 IntelliJ 招牌外壳（搞定 20% 灵魂）

对于几何结构高度固定、直接决定“像不像 IDEA / Rebased”的 4 个区域，直接复用 `gpui-base` 的无样式交互原语（Focus、键盘导航、AccessKit 无障碍）并自写 GPUI 布局样式：

1. **顶部紧凑主工具栏（Main Toolbar，高度 \~36–40px）**：左侧放仓库 / **活跃 Worktree 与分支选择器**（点击弹出带搜索框的 Worktrees + Branches 浮层树），右侧放高频动作图标组（Update Project / Commit / Push / Stash / Settings）。

2. **左右与底部 Tool Window 窄图标条（Tool Window Stripe，宽度 \~36–40px）**：固定贴边，每个图标对应一个可折叠的 Dock 面板（如左侧 `Commit`、`Worktrees`、`Agents`、`Branches`、`Project`，底部 `Git Log`、`Console`），点击即切换对应面板显隐与焦点；同时支持 Rebased 招牌配置——默认将 **Git Log 放在主中心区域**，并允许一键切换回底部 Tool Window。

3. **Git 专属高密度列表行**：

   * 变更文件树节点（22–24px 行高，带状态色、父路径弱化灰字、右侧 hover 显示 Diff/Rollback 快捷图标）。

   * Commit Log 行（左侧 Canvas 分支图 + 居中分支/Tag 彩色胶囊标签与 Worktree 占用徽标 + 提交标题 + 右侧作者与时间）。

4. **底部状态栏（Status Bar，高度 \~24–26px）**：展示当前仓库与活跃 Worktree 路径、后台 Git 任务进度条、**Agent 汇总信号灯（如 `2 blocked · 1 done`）**、未推送/未拉取计数、更新就绪提示、换行符与编码信息。

## 4. 核心业务与高难模块技术设计

### 4.1 Git 底层读写分离架构

| 操作类型 | 执行通道 | 关键实现细节 | 
| ----- | ----- | ----- | 
| **高频只读**（Status、Log DAG、Worktree 列表与状态、Commit 详情、文件树、Diff、Blame） | `gix` / `git2`（独立异步线程池） | 配合文件监听（`notify` crate）做防抖增量刷新；只推送变更后的轻量 ViewModel 到 GPUI `Entity`，严禁在主渲染线程做磁盘 I/O | 
| **写入与复杂工作流**（Commit、Amend、Push/Pull、Fetch、Checkout、Worktree 增删移锁、Merge、Cherry-pick、Interactive Rebase、Stash） | 系统 `git` CLI（`tokio::process::Command` / 异步子进程） | 自动继承用户本机 `~/.gitconfig`、SSH Agent、GPG 签名、Git Credential Helper 与 Pre-commit Hooks；**子进程固定注入 `LC_ALL=C`** 确保输出解析不受系统语言影响，同时实时流式捕获 `stderr` 进度更新底部状态栏与 Git Console 面板 | 

### 4.2 十万级 Commit Log 与 Canvas DAG 分支图

* **数据层**：使用 `gix` 懒加载分页拉取提交图（首批拉取 500–2000 条，滚动到底部增量追加），在后台线程运行确定性泳道分配算法（为每个活跃分支分配 lane index 与颜色索引，计算当前行的连线起止坐标与合流/分叉拓扑）。

* **渲染层**：外层直接复用 `gpui-kit` 的虚拟列表/数据表格（仅渲染可视区域行）；每行最左侧单元格使用 GPUI `canvas` + `PathBuilder` 绘制抗锯齿直线、圆点节点（普通提交实心圆、Merge 提交双环或空心圆）与三次贝塞尔曲线分支连线。

### 4.3 Diff 视图与三方 Merge 演进设计（最高难度模块）

不要在第一版就死磕完整的三方 Merge，建议分两阶段落地；同时充分利用 IntelliJ 开源的 Diff / Merge 引擎源码作为算法蓝本，避免从零摸索边界情况：

* **阶段 A：高性能只读双栏/统一 Diff + 按块暂存（MVP 必做）**

  * 使用 `imara-diff` 计算行级 Hunk 与行内词级变更区间。

  * 利用 `gpui-kit` 的代码编辑器与 `DiffSpanHighlight` 能力渲染语法高亮 + 增删底色；双栏模式下在行少的一侧插入虚拟对齐空行（Alignment Padding），实现左右逐行齐平与单一滚动条联动。

  * 在每个 Hunk 的 Gutter 旁提供复选框与快捷按钮，生成局部 Patch 通过 `git apply --cached` 实现按块/按行 Partial Stage 与 Revert。

* **阶段 B：基于 `intellij-community/platform/diff-impl` 移植的可编辑 Diff 与三方 Merge**

  * IntelliJ 的整套三方冲突解决源码在 `JetBrains/intellij-community` 的 `platform/diff-api` 与 `platform/diff-impl`（含 `com.intellij.diff.merge.TextMergeViewer`）下以 **Apache-2.0** 协议开源。落地时采取 **“逻辑翻译 + 渲染重写”** 的分层拆解：

  * **纯逻辑层移植到 `crates/diff-engine`**：

    * **三方切分与无冲突自动合并**：对照 `platform/diff-impl` 的三方比对逻辑，实现基于 `Base / Local / Remote` 的片段切分、冲突类型分类（单侧修改、双侧相同修改、真冲突），以及 IntelliJ 招牌的 **“一键应用所有无冲突改动（魔术棒）”** 规则。

    * **冲突块交互状态机**：移植 `Accept Left` / `Accept Right` / `Accept Both（按点击顺序拼接）` / `Ignore` 状态流转；当用户在中间 Result 栏手动编辑文本时，根据行范围标记对应冲突块为已解决，并与撤销/重做栈（Undo/Redo）联动回退状态。

    * **三栏视觉对齐与同步滚动算法**：移植行号映射锚点（Anchor Map）计算公式，解决左右中三栏因增删行数不对等导致的滚动错位问题，实现按视觉区块平滑联动滚动。

  * **渲染与交互层在 `crates/views` 用 GPUI 原生重写**：

    * 彻底解耦原版对 Swing 与 IntelliJ Editor（Document / RangeMarker / MarkupModel）的依赖：左右两栏采用只读代码视图 + 虚拟对齐占位行，中间 Result 栏挂载完整可编辑的 `gpui-kit` 代码编辑器。

    * 中间两条窄 Gutter 使用 GPUI `canvas` 绘制多边形/贝塞尔连接色带，并在色带边缘动态挂载可点击的 `<<` / `>>` / `×` 图标按钮。

  * **MVP 兜底与开源合规**：在阶段 B 完工前，遇到合并冲突可先一键拉起外部 Merge 工具（如 VS Code / Zed / Meld / P4Merge）；凡直接参考或移植自 `intellij-community` 的模块，须按 **Apache-2.0** 协议在仓库 `NOTICE` 与对应文件头保留版权与许可声明。

### 4.4 IntelliJ 风格键盘流与微交互

* **Speed Search**：为树形列表和 Commit 列表封装统一的键盘拦截器，焦点在列表内时直接打字即可在右上角弹出紧凑过滤框并高亮匹配子串（无需先按 `Ctrl+F`）。

* **全局命令面板（Search Everywhere / Actions）**：监听自定义快捷键（如 `Cmd/Ctrl+K` 或双击 `Shift`），通过 `gpui-component` 浮层弹窗检索 Worktree、Agent、分支、Commit、文件与 Git Action。

* **跨平台细节验证**：早期即在目标系统（Windows 11 与 macOS）上验证中文输入法（IME）在 Commit 输入框与编辑器中的光标跟随、高 DPI 缩放下的 1px 边框清晰度以及系统原生窗口标题栏适配。

* **macOS / Windows 核心快捷键映射表（对齐 IntelliJ / Rebased 肌肉记忆）**：

| 核心动作 | macOS | Windows | 说明 |
| :--- | :--- | :--- | :--- |
| Commit / 打开提交面板 | `Cmd + K` | `Ctrl + K` | 聚焦变更树与 Commit 输入框 |
| Push | `Cmd + Shift + K` | `Ctrl + Shift + K` | 打开推送预览弹窗 |
| Update Project（Fetch/Pull） | `Cmd + T` | `Ctrl + T` | 同步远端最新提交 |
| 查看选中文件 Diff | `Cmd + D` | `Ctrl + D` | 在双栏/统一视图间快速比对 |
| Rollback / 还原选中变更 | `Cmd + Option + Z` | `Ctrl + Alt + Z` | 触发安全确认后还原改动 |
| 全局命令面板（Actions） | `Cmd + Shift + A` / 双击 `Shift` | `Ctrl + Shift + A` / 双击 `Shift` | 检索 Worktree、Agent、分支与命令 |
| 快速切换 Worktree / 分支 | `Cmd + Shift + B` | `Ctrl + Shift + B` | 弹出 Worktrees + Branches 浮层树 |
| 列表 Speed Search | 聚焦列表直接打字 | 聚焦列表直接打字 | 右上角实时过滤并高亮匹配项 |

### 4.5 中英文多语言（i18n）与 CJK 排版设计

相比 IntelliJ / Rebased 需要额外安装中文语言包并重启 IDE，本方案在架构层面原生内置中英文（`zh-CN` / `en`）热切换能力：

1. **与 `gpui-kit` 同源的零重启切换机制**：

   * `gpui-component` 内部本身使用 `longbridge/rust-i18n`，其 `set_locale` 为进程级全局状态。应用侧同样接入 `rust-i18n`，并在启动时用 `sys-locale` 自动探测操作系统语言（优先匹配用户持久化配置 `state.json`，其次跟随系统，默认回退 `en`）。

   * 切换语言时同时调用 `rust_i18n::set_locale(locale)` 与 `gpui_kit::component::set_locale(locale)`，并通知全局 `AppState` 触发窗口重绘——应用文案与 `gpui-component` 内置组件文案（如 Dialog 的确定/取消、空状态、表格右键菜单）将同步实时刷新，无需重启。

2. **YAML 翻译组织与命名空间规范**：

   * 在 `locales/` 下维护 `en.yml` 与 `zh-CN.yml`，按模块划分层级 key（如 `toolbar.update_project`、`commit.button.commit_and_push`、`worktree.action.create`、`agent.state.blocked`、`log.filter.branch`），使用命名参数插值（如 `%{count} 个文件已更改` / `%{count} files changed`），禁止在代码里硬编码拼接词句。

   * 结合 CI 脚本检查 `en.yml` 与 `zh-CN.yml` 的 key 完整性，避免漏翻导致界面出现裸 key。

3. **JetBrains 风格 Git 术语一致性表**：

   * 在 `locales/glossary.md` 中固化中英文映射，尽量贴合 JetBrains 官方中文习惯，同时保留开发者更习惯的专有名词：

| 英文原词 | 建议中文译法 | 说明 | 
| ----- | ----- | ----- | 
| Commit / Amend | 提交 / 修正提交 | 高频核心动作，统一用中文 | 
| Push / Pull / Fetch | 推送 / 拉取 / 获取 | 与 IntelliJ 中文包保持一致 | 
| Rebase / Interactive Rebase | 变基 / 交互式变基 | 弹窗内操作项（`Pick`/`Reword`/`Squash`/`Fixup`/`Drop`）可考虑中英对照或保留缩写提示 | 
| Cherry-Pick | 遴选（或保留 Cherry-Pick） | 视团队习惯二选一并全局统一 | 
| Stash / Shelve | 储藏 / 搁置 | 区分 Git 原生 Stash 与本地补丁搁置 | 
| Stage / Unstage Hunk | 暂存代码块 / 取消暂存 | Diff Gutter 快捷操作 | 
| HEAD / Fast-Forward / Worktree | 保留英文原词 | 强技术概念直译反而增加理解成本 | 

4. **CJK 字体回退与中英混排弹性布局**：

   * **字体与行高**：在 `Inter` + `JetBrains Mono` `13px` 基准字号下，中文自动回退到系统 CJK 字体（macOS `PingFang SC`、Windows `Microsoft YaHei UI`），列表与树节点行高保持 `22–24px`，避免中文偏高导致上下裁切。

   * **防截断与防溢出**：英文通常比中文长 30%–60%（如 `Commit and Push...` vs `提交并推送...`），所有按钮、标签页、表单 Label 一律采用 `min_w` + 水平内边距自适应，禁止写死仅够中文宽度的固定像素；工具栏长分支名与 Commit 标题统一启用省略号截断（`truncate`）配 Tooltip 全文提示。

5. **CLI 输出与 UI 展示解耦**：

   * 所有调用系统 `git` CLI 的子进程统一设置 `LC_ALL=C`（强制英文标准输出），确保解析冲突列表、进度百分比、错误类型时绝对稳定；业务层将解析后的结构化错误码通过 `t!()` 映射为对应语言的人性化提示，原始日志仍可在 Git Console 中查看。

### 4.6 多编程语言语法高亮与 Int UI 代码配色映射

Rebased 通过补充 TextMate 包来扩展无语言插件时的代码高亮（如 Vue），而在 `gpui-kit` 1.0 中可以直接基于内置的 **`tree-sitter 0.27`** 构建更轻量、零索引负担的增量语法高亮体系：

1. **内置语言按需勾选（Cargo Features）**：

   * 在 `Cargo.toml` 中启用 `gpui-kit` 的 `tree-sitter` 以及高频语言的 `tree-sitter-<language>` feature（建议首批纳入 Rust、TypeScript/JavaScript、TSX、Python、Java、Go、C/C++、HTML/CSS、JSON、YAML、TOML、Markdown、SQL、Bash、Diff）。

   * 不建议无脑全量开启所有冷门语言 feature，以免显著拖慢增量编译时间并膨胀安装包体积。

2. **自定义扩展语言注册（`LanguageRegistry`）**：

   * 对于未包含在默认 feature 中的语言（如 **Vue**、Kotlin、Swift、Dart、Protobuf、Dockerfile、Liquid 等），在独立模块 `crates/syntax` 中引入适配 **`tree-sitter 0.27`** 的外部 grammar crate 与对应的 `highlights.scm` 查询文件。

   * 应用启动初始化阶段，通过 `LanguageRegistry::singleton()` 配合 `LanguageConfig::new(...)` 完成注册，即可与内置语言共享同一套编辑器与 Diff 渲染管线。

3. **文件类型自动路由与大文件降级**：

   * 在 `crates/syntax` 中维护统一的文件识别器，按优先级匹配：**精确文件名**（`Dockerfile`、`Makefile`、`Cargo.lock`、`.gitignore`）→ **文件扩展名**（`.rs`、`.ts`、`.vue`、`.kt`）→ **首行 Shebang**（`#!/usr/bin/env python3`）。

   * 对超大单行/压缩文件（如 `*.min.js`、超长 lockfile）或二进制文件自动关闭 Tree-sitter 解析，降级为纯文本或二进制变更摘要，确保切换 Diff 瞬时响应。

4. **Int UI 代码配色映射（`ThemeConfig.highlight`）**：

   * Tree-sitter 捕获名（Capture Names）直接映射到 `themes/int-ui-dark.json` / `themes/int-ui-light.json` 中的 `highlight` 字段（兼容 Zed 语法高亮主题格式），按 **IntelliJ Dark（New UI）** 经典代码色板对齐：

| 语法捕获类型 | Int UI Dark 典型色值参考 | 对应代码元素示例 | 
| ----- | ----- | ----- | 
| `keyword` / `keyword.control` | `#CF8E6D` | `fn`, `pub`, `async`, `return`, `import` | 
| `function` / `function.method` | `#56A8F5` | 函数声明与方法名 | 
| `type` / `constructor` | `#BCBEC4` / `#B5B6E3` | 结构体、类、Trait、类型标注 | 
| `string` / `string.escape` | `#6AAB73` / `#CF8E6D` | 字符串字面量与转义符 | 
| `number` / `constant.numeric` | `#2AACB8` | 数字常量 | 
| `comment` / `comment.doc` | `#7A7E85` / `#5F826B` | 单行/多行注释与文档注释 | 
| `property` / `variable.member` | `#C77DBB` | 结构体字段与对象属性 | 
| `attribute` / `annotation` | `#B3AE60` | Rust `#[derive(...)]`、Java `@Override` | 

* **Diff 底色叠加原则**：语法高亮前景色与 Diff 新增（浅绿底）/ 删除（浅红底）/ 词级变更（深一层底色）叠加时，需在 Light 与 Dark 两套主题下分别调低 Diff 底色透明度，确保彩色代码字仍保持清晰的视觉对比度。

5. **预留语义增强接口**：`gpui-component::input` 提供了 `DocumentRangeSemanticTokensProvider` 可在 Tree-sitter 之上叠加语义高亮，但作为轻量 Git 客户端默认保持纯 Tree-sitter 即可，避免引入 LSP 进程带来内存膨胀。

### 4.7 Windows / macOS 双端打包分发（`cargo-packager`）与 GitHub Releases 自动更新

首期集中精力打磨 **Windows 与 macOS 双端**（Linux 与 Nix 分发留待后续版本），采用 **「GitHub Actions + `cargo-packager` 产双端原生安装包 + GitHub Releases 托管静态清单实现自动更新」** 的轻量方案：

1. **双端打包矩阵（GitHub Actions + `cargo-packager`）**：

   * 在 `Cargo.toml` 中通过 `[package.metadata.packager]` 统一声明应用元数据、图标与内嵌资源，打 Tag 触发 `.github/workflows/release.yml` 矩阵构建：

| 目标平台 | GitHub Actions Runner | 产出品与分发渠道 | 签名与安装说明 | 
| ----- | ----- | ----- | ----- | 
| **macOS** | `macos-latest`（aarch64 / x86_64） | `.app`、`.dmg` + Homebrew Cask | 条件允许时接入 Apple `codesign` + `notarytool` 公证；未公证版本需在 Release Note 注明 `xattr -rd com.apple.quarantine` 说明 | 
| **Windows** | `windows-latest`（x86_64 / aarch64） | NSIS `.exe` / `.msi` + 便携 `.zip` + `winget` | 开源项目可参考 Rebased 申请 SignPath.io 免费代码签名，减少 SmartScreen 拦截 | 
| *(Linux AppImage / `.deb` / Nix 支持暂不纳入首期范围，待 Win/macOS 稳定后再评估补齐。)* |  |  |  | 

2. **基于 GitHub Releases 的轻量自动更新（`crates/updater`）**：

   * **静态清单绕开 API 限流**：每次 Release 流水线在上传安装包后，自动生成一份 `latest.json`（包含 SemVer 版本号、发布时间、各平台/架构下载直链、SHA256 哈希、可选 `minisign` 签名、以及中英文简要更新日志）作为 Release Asset。客户端启动后异步拉取 `https://github.com/<owner>/<repo>/releases/latest/download/latest.json`，彻底避开未登录 GitHub API 的 60 次/小时限流。

   * **后台静默下载与完整性校验**：发现新版本后在后台线程下载至系统临时目录，强制校验 SHA256（及可选公钥签名），校验通过后在底部状态栏与设置页提示「新版本已就绪，点击重启更新」。

   * **双端更新替换策略**：

     * **Windows**：退出当前进程并拉起新版安装器（或便携版通过重命名旧 `.exe` 实现自替换后重启）。

     * **macOS**：校验解压新版 `.app` 后原子替换现有应用目录并重新拉起；若检测到通过 Homebrew（`/opt/homebrew` / `/usr/local/Cellar`）等包管理器安装，则自动屏蔽内置自更新交由 `brew upgrade` 接管。

### 4.8 Git Worktree 一等公民增强设计（超越 IntelliJ / Rebased 的核心差异化）

IntelliJ 长期将每个 Worktree 视为独立重型 Project 窗口，割裂且吃内存；在 AI Coding Agent（如 `claude --worktree` 等多分支并行会话）成为常态的背景下，本方案将 Worktree 提升为客户端的核心一等公民能力：

1. **单窗口多 Worktree 上下文秒切**：

   * 同一仓库标签页内共享底层的 `.git` 公共对象库与 Commit Log DAG；左侧常驻 `Worktrees` 面板（同时在 Branches 树顶部聚合展示），实时列出主工作区与所有 Linked Worktrees 的目录名、当前分支 / Detached HEAD、**未提交文件数（Dirty 角标）**、Ahead/Behind、以及 `Locked` / `Prunable` 状态。

   * 点击任意 Worktree，当前窗口内的 **Commit 面板、变更文件树、Staging 区与 Diff 视图毫秒级切换至该 Worktree 上下文**，无需多开窗口或重新加载历史图。

2. **分支占用感知与智能跳转**：

   * 在 Branches 树和 Commit Log 的分支胶囊上渲染专属 **Worktree 占用徽标**（Hover 显示对应目录路径）。

   * 当用户尝试 checkout 一个已被其他 Worktree 签出的分支时，不再直接抛出冷冰冰的 Git 冲突错误，而是提供一键 **「切换到对应 Worktree」** 或 **「从该提交创建新 Worktree」**。

3. **全生命周期可视化操作与 Windows 长路径兼容**：

   * **创建**：右键任意分支 / Tag / Commit → `Create Worktree`，支持自定义路径命名模板（如 `../<repo>-worktrees/<branch>`）以及可选同步新建分支。

   * **维护**：内置 `Lock / Unlock`（支持填写锁定原因，防误删）、`Move`（迁移目录位置并自动修复 `.git` 指针）、一键 `Prune`（清理已被手动删除目录的残留引用）。

   * **安全删除与 Windows 长路径兼容**：删除前强制检测未提交改动与未推送提交（Dirty Guard 确认弹窗）；在 Windows 平台执行 `git worktree remove` / 目录清理时自动注入 `-c core.longpaths=true` 并采用长路径安全删除逻辑，彻底规避传统 260 字符路径导致的删除失败。

4. **AI 并行开发工作流联动**：

   * 后台通过 `notify` 对活跃 Worktrees 建立轻量级文件监听（显式过滤 `.git/`、`target/`、`node_modules/` 等高频噪音目录并做防抖聚合）。

   * 当 AI Agent 在某个后台 Worktree 写入代码时，左侧对应 Worktree 卡片实时点亮变更计数；开发者点一下即可直接 Review Diff、按 Hunk 暂存提交、Cherry-Pick / Merge 回主分支，并支持右键一键 **「在外部编辑器（VS Code / Cursor / Zed / IDEA）中打开」** 或 **「在终端中打开」**。

### 4.9 内置 Coding Agent 管理设计（借鉴 Herdr 核心管理思想，全自研）

借鉴 [herdrdev/herdr](https://github.com/herdrdev/herdr) 的核心 Agent 管理模型，但**不依赖外部 `herdr` 运行时，也不内嵌重型终端模拟器**——核心管理逻辑全部在 `crates/agent-manager` 中用 Rust 原生新写，界面 100% 融入我们的 Int UI 体系：

1. **轻量进程与 PTY 托管层（`crates/agent-manager`）**：

   * 通过跨平台轻量 PTY 库（如 `portable-pty`，macOS 原生 PTY + Windows ConPTY）在指定 Worktree 目录拉起并托管本机已安装的任意终端 Coding Agent（Claude Code、Codex、Gemini CLI、Cursor CLI、OpenCode 等），不魔改 Agent 本体。

   * 后台为每个托管会话维护定长环形缓冲区（Ring Buffer，如最近 500 行去 ANSI 清洗文本），专供状态检测与只读日志抽屉展示，**避免引入完整终端网格渲染器带来的复杂度与内存开销**。

   * 架构上预留可选的本地守护进程拆分边界：MVP 阶段随主进程运行，后续若需“关窗不断任务”，可将 `agent-manager` 核心抽为同源轻量本地 daemon 通过 IPC 通信。

2. **5 态状态机与分层状态检测（借鉴 Herdr 核心思想）**：

   * 统一定义 5 种状态并按紧急度排序：**`blocked`**（红灯，等待人工审批/确认，置顶 + 桌面通知）→ **`done`**（绿灯，任务完成待验收）→ **`working`**（黄/蓝灯，执行中）→ **`idle`**（空闲）→ **`unknown`**（未知）。

   * **三层递进检测**：

     1. **开放协议层**：解析 PTY 输出流中的 **OSC 7501** 状态转义序列（标准 Agent 状态上报协议）；

     2. **生命周期 Hook 层**：为支持的 Agent（如 Claude Code / Gemini CLI）提供轻量 Hook 回调入口（通过本地 IPC / 状态文件上报 `working` / `blocked` / `done`），精准无误报；

     3. **启发式兜底层**：对不支持协议/Hook 的 Agent，结合输出流活跃度、静默超时与常见审批提示词规则推导状态。

3. **Int UI 原生 `Agents` 面板与 Worktree / Diff 闭环**：

   * 左侧 Tool Window Stripe 常驻 `Agents` 面板（严格遵循 Int UI 13px 密度、`#3574F0` 焦点态与中英文 `rust-i18n`），按 **仓库 / Worktree** 分组展示每个 Agent 的名称、类型、运行时长与 5 态信号灯；底部状态栏常驻 `blocked / done` 汇总角标。

   * **全管理闭环**：

     * **一键启动**：在 `Worktrees` 面板右键任意 Worktree（或新建 Worktree 时勾选）→「在此 Worktree 启动 Agent」，选择预置模板（Claude Code / Codex / Gemini CLI / 自定义命令）并命名。

     * **秒切 Diff Review**：点击处于 `done` 或 `blocked` 的 Agent，主窗口直接切到对应 Worktree 展示 Tree-sitter 双栏 Diff，审完直接按 Hunk 暂存提交或回滚。

     * **轻量控制与交互**：右侧/底部只读日志抽屉实时查看清洗后的最近输出；提供输入框向 Agent 写入下一条 Prompt、快捷发送审批按键（如同意/拒绝/`Ctrl+C`）、重命名、停止/重启，或一键在系统外部终端中打开该 Worktree 目录进行深度操作。

### 4.10 配置持久化、状态隔离与零污染原则

继承 Rebased「不污染项目根目录」的核心理念，**严禁在用户 Git 仓库根目录生成 `.graft/`、`.idea/` 等任何隐藏目录或配置文件**，所有数据统一收敛到操作系统标准应用数据目录：

| 平台 | 配置与状态目录 | 说明 | 
| ----- | ----- | ----- | 
| **macOS** | `~/Library/Application Support/dev.graft.app/` | 遵循 Apple 应用沙盒与备份规范 | 
| **Windows** | `%APPDATA%\graft\` | 兼容漫游配置与非管理员权限写入 | 

* **`settings.json`（用户偏好，可手动编辑与跨机同步）**：存储主题模式（Dark/Light）、界面语言（`en`/`zh-CN`）、字体缩放、Git Log 默认停靠位置（主编辑区 / 底部）、Worktree 默认路径模板、外部编辑器/终端预设、以及 Coding Agent 启动模板列表。

* **`state.json`（运行态快照，自动维护）**：存储最近打开的仓库列表、每个仓库上次激活的 Worktree 路径、窗口尺寸与 Dock 面板折叠宽度；与 `settings.json` 彻底分离，避免程序自动写状态覆盖用户手改偏好。

* **原子落盘与版本迁移**：所有 JSON 写入均走「写 `.tmp` 临时文件 → `flush/sync` → 原子 `rename`」流程，并携带 `schema_version` 字段支持平滑升级；不持久化任何 Git 密码、SSH 私钥或 API Token。

### 4.11 核心跨 Crate 接口契约与异步并发模型

为确保多人或本地 CLI Agent 按 Issue 分阶段开发时各 Crate 边界清晰、无循环依赖，预先锁定核心数据契约与并发策略：

```
/// High-level async event bus pushed from background workers to GPUI Entities.
pub enum WorkbenchEvent {
    RepoStatusUpdated { worktree: PathBuf, dirty_count: usize },
    CommitGraphLoaded { total: usize, page_offset: usize },
    WorktreeTopologyChanged { worktrees: Vec<WorktreeInfo> },
    AgentStateChanged { agent_id: String, state: AgentState },
    GitCommandProgress { task_id: u64, stderr_line: String },
}

```

* **过期请求取消（`CancellationToken`）**：当用户在 Commit Log 或变更文件树中快速上下翻动时，立即取消上一次尚未完成的 Diff 计算或 Tree-sitter 解析任务，防止旧结果回写覆盖当前视图。

* **后台防抖与背压**：`notify` 文件监听事件按 Worktree 维度做 `150ms–300ms` 防抖合并，并将同一 Worktree 的并发 `git status` 刷新合并为单飞任务（Single-Flight），避免 AI Agent 高频写文件时触发刷新风暴。

* **Windows ConPTY 进程树可靠回收**：在 Windows 平台启动托管 Coding Agent 时，将其 ConPTY 子进程加入配置了 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 的 Windows Job Object；用户点击停止 Agent 或关闭 Graft 主窗口时，确保连带回收孙进程（如 Agent 拉起的构建/测试子进程），杜绝孤儿进程占用 Worktree 文件锁。

### 4.12 高危操作护栏、特殊仓库边界与本地崩溃诊断

1. **高危操作护栏与 Reflog 兜底**：
   - **默认安全策略**：所有强制推送默认优先使用 `--force-with-lease` 替代 `--force`；对 `Hard Reset`、`Discard All Changes`、`Force Push`、`Delete Unmerged Branch`、`Drop Commit` 强制弹出带影响摘要的二次确认框（明确标出受影响的提交数或未暂存文件数）。
   - **轻量 Reflog 视图与误操作回溯**：提供只读 **Reflog 历史面板**（按当前仓库 / Worktree 展示近期 `HEAD` 变更记录），支持右键一键 `Checkout` 或 `Reset` 回溯，避免手滑或批量回滚 AI Agent 改动时丢失提交。
2. **特殊仓库与跨平台边界兼容**：
   - **行尾符与非 UTF-8 编码**：在 Windows 与 macOS 协作场景下，Diff 视图提供 **「忽略空白与行尾符（Ignore Whitespace / CRLF）」** 快捷开关；读取历史遗留非 UTF-8 文件（如 GBK、Shift-JIS、UTF-16）时通过编码探测安全解码展示并标注原始编码，严禁因非法 UTF-8 字节导致 Panic 或乱码。
   - **Git LFS 透明兼容**：写操作交由系统 `git` CLI 透明透传 LFS 过滤器；Diff 视图识别到 LFS 指针文件（`version https://git-lfs.github.com/spec/v1`）时渲染友好的指针元数据摘要（OID / 文件大小），不尝试按源码高亮。
   - **Submodule 渐进支持**：MVP 阶段在文件树与状态区识别 Submodule 脏状态与提交哈希变更，支持一键在新标签页打开子模块仓库，暂不内置复杂递归批量修改操作。
3. **本地滚动日志与崩溃诊断（Crash Diagnostics）**：
   - **结构化滚动日志**：使用 `tracing-appender` 将运行日志按天滚动写入应用数据目录 `logs/`（默认保留最近 7 天、单文件限容），写入前自动过滤常见凭据模式（Token / 密码 / Authorization Header）。
   - **全局 Panic Hook**：注册自定义 Panic Hook，异常崩溃时将最小崩溃堆栈与版本号落盘至 `logs/crash-<timestamp>.log`，并在下次启动时提供非侵入式提示（「检测到上次异常退出，打开日志目录 / 提交 Issue」），同时在设置页提供一键打开日志目录入口，便于 Windows 与 macOS 真机排障。

## 5. 推荐工程结构与分阶段实现路径

### 5.1 Cargo Workspace 目录规划

```
graft/
├── Cargo.toml                  # Workspace 定义，统一锁定 gpui-kit、rust-i18n 与 cargo-packager 配置
├── LICENSE                     # Apache License 2.0 开源协议原文
├── NOTICE                      # 第三方开源许可声明（含 Apache-2.0 与 SIL OFL-1.1 署名）
├── CONTRIBUTING.md             # 全英文开源协作规范、测试门禁与评审指南
├── AGENTS.md                   # 本地 CLI Agent 自动执行协议（连续按单开发 + 测试与评审闭环）
├── INT_UI_DESIGN.md            # 从 Figma + Jewel 提炼的 AI 协同设计规范
├── docs/
│   └── ISSUES.md               # Phase 0–4 全英文规划单索引
├── scripts/
│   ├── create-issues.sh        # 基于 gh CLI 一键在 GitHub 创建 6 张规划单
│   └── check-i18n.py           # CI 翻译词典 key 完整性校验脚本
├── .github/
│   └── workflows/
│       ├── ci.yml              # Windows / macOS 双端编译测试 + 翻译 key 完整性校验
│       └── release.yml         # Tag 触发 cargo-packager 双端打包 + 生成 latest.json 发布到 GitHub Releases
├── locales/
│   ├── en.yml                  # 英文翻译词典（编译期内嵌）
│   ├── zh-CN.yml               # 简体中文翻译词典（编译期内嵌）
│   └── glossary.md             # Git 中英文术语一致性规范
├── themes/
│   ├── int-ui-dark.json        # Int UI Dark 完整主题（含 colors + highlight 代码配色）
│   └── int-ui-light.json       # Int UI Light 完整主题（含 colors + highlight 代码配色）
├── assets/
│   ├── fonts/                  # 内嵌 Inter + JetBrains Mono 字体文件及各自 OFL.txt
│   ├── icons/                  # app-icon.svg 应用图标源（含 macOS icns / Windows ico）与 16x16 Int UI 图标集
│   └── queries/                # 自定义扩展语言的 highlights.scm 查询文件（如 Vue/Kotlin）
└── crates/
    ├── app/                    # 入口、窗口初始化、字体加载、快捷键绑定、配置与语言持久化
    ├── i18n/                   # rust-i18n 初始化、sys-locale 探测与双端 locale 切换封装
    ├── theme-intui/            # ThemeRegistry 加载、GitThemeExt 扩展色、图标枚举
    ├── syntax/                 # Tree-sitter 0.27 LanguageRegistry 注册、文件类型路由与大文件降级
    ├── updater/                # GitHub Releases latest.json 检查、SHA256 校验与双端替换重启
    ├── agent-manager/          # 自研 Agent 管理引擎：轻量 PTY 托管、OSC 7501/Hooks 5 态检测、环形日志缓冲与指令注入
    ├── ui-shell/               # 顶部工具栏、Tool Window Stripe、Dock 组装、状态栏
    ├── git-core/               # 读写分离引擎（gix/git2 读 + git CLI[LC_ALL=C] 写 + 多 Worktree 状态聚合与文件监听）
    ├── diff-engine/            # 行/词级 Diff、Hunk Patch、移植自 platform/diff-impl 的三方切分/状态机/对齐模型
    └── views/                  # Commit 面板、Worktree 与 Agents 管理、Log + Canvas DAG、Diff & 3-Way Merge 视图


```

### 5.2 分阶段里程碑（Roadmap）

| 阶段 | 周期估算 | 核心交付物 | 验收标准 | 
| ----- | ----- | ----- | ----- | 
| **Phase 0：主题、规范、i18n 与语法底座** | 1 周 | 完成 `INT_UI_DESIGN.md`、`themes/int-ui-{dark,light}.json`（含 `highlight` 代码色板）、`Inter` + `JetBrains Mono` 字体内嵌（附 `OFL.txt`）、16×16 SVG 图标注入、`crates/i18n` 与 `crates/syntax` 基础框架，接入 `gpui-kit` Agent Skills | 启动空白壳子即可热切换 Light/Dark 主题与中/英文语言（含内置组件文案），字体、13px 密度、4px 圆角、`#3574F0` 焦点态与 Figma Int UI Kit 一致，并能正确高亮常见编程语言示例 | 
| **Phase 1：Rebased 外壳、Worktree 秒切与只读闭环** | 2–3 周 | 顶部工具栏 + 左右/底部 Tool Window Stripe + `gpui-kit` Dock 布局；接入 `gix` 展示分支树、**Worktrees 列表与单窗口上下文只读秒切**、变更文件树、十万行虚拟 Commit Log + Canvas DAG 图；所有 UI 文案强制走 `t!()` | 打开大型仓库秒开、滚动 DAG 图稳定 120 FPS、单窗口切换不同 Worktree 零重载、支持将 Git Log 在主区域与底部面板间切换、中英文界面均无截断溢出 | 
| **Phase 2：日常写入闭环、双栏 Diff 与 Worktree 联动** | 2–3 周 | `git` CLI（`LC_ALL=C`）执行层与 Git Console 日志；Commit / Amend / Push / Pull / Fetch / Checkout / Stash；**分支 Worktree 占用徽标、智能跳转与多 Worktree 变更实时监听**；只读双栏 Diff + Tree-sitter 多语言高亮（含 Vue/Kotlin 等自定义扩展）+ 词级变更 + Hunk 级暂存与回滚；列表 Speed Search | 可完全替代日常 80% Git 操作与多 Worktree AI 并行 Review 工作流，Hooks、SSH/GPG 鉴权正常工作，主流语言 Diff 高亮与 IntelliJ 视觉一致 | 
| **Phase 3：进阶工作流、Worktree 全生命周期、自研 Agent 管理与打包更新** | 3–4 周 | **Worktree 全生命周期管理（路径模板创建、Lock/Move/Prune、Dirty Guard、Windows 长路径安全删除、一键外调 IDE/终端）**；**自研 `crates/agent-manager` 与 Int UI `Agents` 面板（轻量 PTY 托管、5 态检测与置顶提醒、只读日志抽屉、发 Prompt / 快捷审批、与 Worktree/Diff 双向联动）**；Interactive Rebase 弹窗、Cherry-pick、File History、Blame、多仓库标签页、外部 Merge 工具；落地 `release.yml`（`cargo-packager` Win/macOS 双端出包 + `latest.json`）与 `crates/updater` | 覆盖 Rebased 独占特性、一等公民 Worktree 与零外部依赖的内置 Agent 管理闭环，Windows 与 macOS 安装包均可一键发布且支持 GitHub Releases 自动更新 | 
| **Phase 4：三方 Merge 与生态扩展** | 4–6 周+ | 参照 `intellij-community/platform/diff-impl`（Apache-2.0）将三方切分、无冲突自动合并、冲突状态机与对齐算法移植到 `crates/diff-engine`，并在 `crates/views` 用 GPUI 重写三栏联动编辑器与 Gutter 贝塞尔色带；按需评估引入 `gpui-shell` 与 `agent-manager` 独立 daemon 保活 | 解决冲突体验逼近 IntelliJ 原生三方合并器，且关键边界用例与原版行为一致 | 

### 5.3 开源协作、按单持续开发流与 UI + 功能全自动测试闭环

项目采用 **Apache-2.0** 开源协议并坚持 **全英文工程开发**（仓库源码、注释、README、Issue、PR 与 Commit Message 全英文；应用运行时界面仍原生支持 `en` / `zh-CN` 热切换）。为了把 **核心功能、UI 交互与 UI 视觉** 全部纳入可自动验证的工程闭环，建立以下四层测试体系与六步自愈工作流：

#### 1. 四层全自动测试体系（覆盖逻辑、功能、UI 交互与 UI 视觉）

* **L1 纯逻辑单测 + 快照测试（`cargo test` + `insta`，毫秒级）**：

  * 将 85% 业务逻辑下沉到无 GPU 依赖的纯 Rust Crate，覆盖 DAG 泳道分配、`git worktree list --porcelain` 解析、OSC 7501 状态机与 ANSI 清洗、三方 Merge 冲突状态机、Diff Hunk Patch 生成、SemVer 与 SHA256 校验，并通过 `insta` 快照断言锁死复杂输出。

* **L2 真实 Git 仓库 & Mock Agent 集成测试（`tempfile`，5–15 秒）**：

  * 动态创建临时真实 Git 仓库，自动化验证 Worktree 创建/锁定/移动/清理、Dirty Guard、Windows `-c core.longpaths=true` 与 `LC_ALL=C` 命令解析。

  * 使用轻量 Mock Agent 脚本输出 `OSC 7501` 序列与模拟审批提示，跑真实 `portable-pty` / Windows ConPTY，验证 5 态流转以及停止后进程树零残留。

* **L3 功能 + UI 交互闭环（`#[gpui::test]` + `VisualTestContext`，无头运行）**：

  * 无需弹出真实桌面窗口，直接在 GPUI 无头测试上下文挂载真实视图（主工具栏、`Worktrees`、`Agents`、`Commit Log`、`Diff`），通过 `simulate_click` / `simulate_keystrokes` 走完端到端交互路径（如切 Worktree → Speed Search → 暂存 Hunk → 提交并断言真实 `HEAD` 变更；热切 `en`/`zh-CN` 与 Dark/Light）。

  * 专门断言桌面 IDE 高发交互边界：焦点环流转、失焦后的 `Selected-Inactive` 态、弹窗 `Esc` 关闭与快捷键冲突。

* **L4 UI 视觉与布局闭环（`graft --ui-capture <scenario>` + `--smoke-test`）**：

  * 为 `graft-app` 内置确定性场景驱动模式，基于固定 Fixture 数据启动真实 GPU 窗口，导出核心界面 PNG（覆盖 Dark/Light、`en`/`zh-CN`、常规屏与高 DPI，含主窗口 DAG、Worktree 弹窗、双栏 Diff、Agents 面板与日志抽屉），并执行三道防线：

    1. **程序化布局断言（Layout Invariants）**：检查关键控件边界框（Bounds），自动拦截中英文切换后的按钮/标签文本溢出、控件重叠、行高偏离 `22–24px` 或 `0px` 塌陷。

    2. **像素级视觉回归（Visual Diff）**：对比新截图与 `tests/ui-golden/` 基准图，超阈值自动输出差异高亮图并阻断验收。

    3. **AI 多模态视觉自审（Vision Review）**：本地 CLI Agent 读取截图对照 `INT_UI_DESIGN.md`（13px 密度、4px 圆角、`#3574F0` 焦点、CJK 对齐、Diff 对比度）逐项复核，发现视觉缺陷立即修复并重拍验证。

#### 2. 单 Issue 级「开发 → 测试 → 发现 → 修复 → 评审提交」六步闭环

所有检查统一收口为单条门禁命令（`scripts/verify.sh` / `cargo xtask verify`），每张 Issue 必须严格跑通以下闭环才可推进下一单（规则已写入 `CONTRIBUTING.md` 与 `AGENTS.md`）：

1. **开发与测试同步**：按 Roadmap Issue 顺序连续推进，实现功能的同时补齐对应的 L1/L2/L3 测试用例。

2. **执行一键验收门禁**：顺序运行 `cargo fmt --all -- --check` → `cargo clippy --workspace --all-targets -- -D warnings` → `python3 scripts/check-i18n.py` → `cargo test --workspace`（含 L1–L3）→（涉及 UI 改动时）`graft --smoke-test` 与 `--ui-capture`。

3. **发现问题先写回归用例**：

   * **功能/交互 Bug**：先补一条最小复现单测或 `#[gpui::test]` 锁死问题，再修复代码，杜绝回归；

   * **UI 样式/排版 Bug**：根据 Layout Invariant 报错、Visual Diff 差异图或视觉自审意见调整 `themes/` 或 `ui-shell`/`views`，重跑 `--ui-capture` 复验确认后更新 Golden 基准图。

4. **循环修复直到全绿**：门禁存在任何失败项或验收标准未满足时，持续修复并重跑，绝不带红灯进入下一单。

5. **单后强制 Code Review 与清理**：全绿后执行 `git diff` 自审（检查生产路径 `unwrap()`、Apache-2.0 SPDX 头、Windows 长路径/ConPTY 边界、死代码与冗余结构），整理后再重跑一次全量门禁确认全绿。

6. **常规提交并推进下一单**：将代码评审与清理修复以规范的独立提交（如 `fix:` / `refactor:`）直接追加提交，**不改写已有提交历史、无需 force-push**，确保安全推送到远端后立即进入下一张 Issue。

### 5.4 资源占用预算与持续优化策略（CPU / 内存 / GPU / 句柄）

**低资源占用**是 Graft 相比 JVM（IntelliJ / Rebased）与 Electron 客户端的核心优势，开发全程须守住以下量化红线并在每个 Issue 评审时及时优化，严禁把性能债拖到后期：

| 指标项 | 目标红线 | 测量基准 / 说明 | 
| ----- | ----- | ----- | 
| **冷启动时间** | `< 300 ms` | 从进程启动到首帧 Int UI 主窗口可交互（不含超大仓库首次扫描） | 
| **单仓常驻内存（RSS）** | `< 100 MB` | 打开常规中型仓库（1–5 万提交），长时间运行无明显内存爬升 | 
| **静息 CPU / GPU 占用** | CPU `< 0.5%` / GPU `0%` | 无交互且无后台任务时零空转轮询、零无效重绘 | 
| **10 万提交 DAG 滚动帧率** | 稳定 `120 FPS`（60Hz 屏满帧） | 虚拟列表 + GPUI Canvas 仅绘制可视区行与连线 | 
| **单窗口 Worktree 上下文切换** | `< 50 ms` | 共享 `.git` 与 DAG，仅切换工作区 Status/Diff 视图上下文 | 
| **托管 Agent 内存开销** | `< 1 MB / 会话` | 仅维护定长环形清洗日志缓冲，不渲染完整终端网格 | 

**关键资源管控与及时优化机制**：

1. **事件驱动、杜绝空转轮询**：GPUI 仅在用户交互、`notify` 文件变更、PTY 输出或后台任务回报时按需重绘；窗口最小化或失焦时自动暂停非必要动画与状态刷新。

2. **有界缓存与即时释放**：Commit Log 采用分页懒加载 + LRU 上限淘汰；Tree-sitter 语法树与 Diff 缓存仅保留当前激活视图，切换或关闭标签页立即 `drop` 释放；超大文件（`> 2 MB` 或超长单行）强制跳过语法解析。

3. **后台 I/O 与线程并发限流**：多 Worktree 文件监听严格过滤 `.git/objects/`、`target/`、`node_modules/`、`dist/` 并做 `150–300ms` 防抖 + 单飞锁（Single-Flight）；Git 后台读线程池限流（`<= 4` 并发），防止 AI Agent 高频写文件或并行编译时打满磁盘与 CPU。

4. **句柄与子进程零泄漏**：托管 Coding Agent 退出或主窗口关闭时立即关闭 PTY 句柄并释放环形缓冲；Windows 侧通过 ConPTY + Job Object 确保连带清理孙进程。

5. **单后资源审计（及时优化）**：`graft --smoke-test` 自动打印启动耗时与峰值 RSS；每个 Issue 结束做 Code Review 时同步排查内存泄漏、冗余克隆（`.clone()`）、未取消异步任务与无效重绘，超标当场优化（配合 `tracing` / `dhat` / macOS Instruments / Windows 任务管理器定位）。

## 6. 关键风险与避坑清单

 1. **不要直接翻译全部 Swing / Jewel 组件**：Jewel 里有大量面向 IntelliJ 插件生态的历史概念（如复杂 PSI 导航、多级 Tool Window 拖拽分窗），客户端 MVP 阶段只取其**视觉 Token 与核心交互模式**即可。

 2. **警惕 `gpui-component` 预设几何与 Int UI 的冲突**：遇到行高、圆角、内边距无法通过 `ThemeConfig` 调整到位的局部高频控件（如工具栏按钮、树节点），果断切到 `gpui-base` 封装自己的轻量包装组件，不要在样式层打补丁。

 3. **字体与开源许可合规**：仅打包开源的 `Inter` 与 `JetBrains Mono`（均遵循 SIL OFL-1.1），在仓库和安装包中随附完整 `OFL.txt` 与版权声明，切勿误打包 JetBrains 非开源品牌字体 `JetBrains Sans`；若移植 `intellij-community/platform/diff-impl` 的三方 Merge 逻辑，须在 `NOTICE` 中按 Apache-2.0 规范署名。

 4. **尽早做 Windows 与 macOS 双端实机验证**：GPUI 在 macOS（Metal）上体验最成熟，Windows（DirectX）在中文输入法（IME）、CJK 字体回退、剪贴板、高 DPI 缩放和系统原生标题栏上更容易出现边角问题，建议从 Phase 1 末尾就开启 CI 双平台构建与实测。

 5. **`git` CLI 解析必须与界面语言解耦**：不要依赖用户终端默认 locale 去解析 `git` 输出（中文系统下 `git status` / `git merge` 的输出文案会变化导致正则失效），务必在子进程固定 `LC_ALL=C`，把展示层翻译完全收口到 `rust-i18n`。

 6. **自定义 Tree-sitter Grammar 版本对齐与体积控制**：`gpui-kit` 1.0 已升级至 `tree-sitter 0.27`，引入第三方 grammar crate（如 Vue、Kotlin 等）时需确认其 ABI 与 `tree-sitter 0.27` 兼容，并通过 Cargo feature 按需裁剪语言列表以控制编译速度与二进制体积。

 7. **多 Worktree 文件监听资源控制与 Windows 长路径**：同时监听多个 Worktree 时务必忽略 `target/`、`node_modules/`、`.git/objects/` 等高频大目录并限制并发刷新，防止文件句柄耗尽或 CPU 飙升；Windows 下删除深层嵌套 Worktree 时须启用 `core.longpaths=true` 与长路径安全删除逻辑。

 8. **自研 Agent 管理严守“只管不嵌终端”与跨平台 PTY 边界**：只做轻量 PTY 进程托管、5 态检测与环形日志快照，不往客户端里塞完整终端模拟器；Windows 下注意 ConPTY 进程树清理（关闭/停止 Agent 时连带回收子进程，防止孤儿进程残留）。

 9. **自更新与包管理器环境隔离**：客户端必须识别 Homebrew（`/opt/homebrew` / `/usr/local/Cellar`）等包管理器安装路径并自动屏蔽内置自更新；同时通过静态 `latest.json` + SHA256 校验替代直接轮询 GitHub API，避免限流与中间人篡改风险。
