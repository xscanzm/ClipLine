# ClipLine (桌贴) v2.0.0 — Rust Native Edition

> 📌 **把截图与复制的便签优雅贴在屏幕顶部，随取随用，彻底告别凌乱桌面。**
>
> **开发者 / 作者**：周一（微信 & 小红书：**xscanzm**）  
> **灵感来源**：macOS 开源热门项目 [alejandrobujan/tendedero](https://github.com/alejandrobujan/tendedero)
>
> **ClipLine（桌贴）v2.0.0** 使用 **Rust + Win32 + Direct2D + DirectWrite + WIC + OLE** 全面原生重构，单文件免安装、无需任何运行库，带来百倍级体积压缩与极速零干扰体验。

---

## ⚡ 原生版实测对比（v1.1.0 Python/PyQt6 → v2.0.0 Rust 原生）

| 指标 | v1.1.0 (Python + PyQt6) | v2.0.0 (Rust + Win32/D2D) | 实测提升 |
| :--- | :--- | :--- | :--- |
| **分发体积** | 178.34 MB（445 个文件） | **0.58 MB（596.0 KB 单文件 `ClipLine.exe`）** | **缩小 306×** |
| **内存占用** | 空闲 41.18 MB 私有 / 62.80 MB 工作集；满载 82.18 MB 私有 / 120.77 MB 工作集 | **待机 2.00 MB 私有 / 9.96 MB 工作集**；展开后 **12.71 MB 私有 / 28.61 MB 工作集** | **待机私有缩小 20.6×，满载/展开对比缩小 6.5×～41×** |
| **启动与响应** | 119.6 ms 模块导入；首帧软渲染 517.6 ms；5 张 1080p 拼长图 251.0 ms | **29.3 ms** 进程启动壁钟；满载渲染 **13.76 ms/帧**（无首帧卡顿）；拼长图 **188.5 ms** | **首帧响应提速 25×+** |
| **待机功耗** | 60Hz 动画 + 7–16s 后台吹风重绘 + 30Hz 鼠标轮询 + 180ms 剪贴板轮询 + 1.5s 扫盘 | **0% CPU**（`WM_CLIPBOARDUPDATE` + `ReadDirectoryChangesW` + 收起停定时器 + `GetLastInputInfo` 自适应） | **后台唤醒趋近于 0** |

---

## 🌟 核心特性

- **看不见，却随时够得着**：
  - 平时静静藏在屏幕顶端之外，不占任何任务栏与桌面空间。
  - 将鼠标指针移到屏幕最顶端停留 0.25 秒，桌贴轻柔滑下；移开指针 0.45 秒平滑收起并释放画布缓冲。
  - 新截图拍下时自动滑下展示 3.5 秒后收回；新复制文本收录时，屏幕顶部居中轻滑出迷你胶囊提示（`已收录 · 内容预览`）配合轻提示音，1.5 秒自动收回，点击或悬停可直接拉出完整桌贴；全局快捷键 <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>T</kbd> 随时钉住显示或收起。

- **图文混排 · 拟物便签卡片（智能动态编排 · 10 条/张 · 最多 2 张）**：
  - **动态灵动定位**：纯文字时便签居中；有截图时截图排左侧、便签自动贴右侧共同居中平衡展开。
  - **自适应变长**：1～5 条保持紧凑高度（144px），6～10 条自动平滑拉长（最高 254px，10 条一览无余），超过 10 条自动向右展开第 2 张天空蓝便签（最多保留 20 条，自动去重置顶）。
  - **截图容量控制与收纳箱同步**：绳上最多保留最近 10 张截图；在软件内删除、清空或超出容量自动顶出时，收纳箱内对应文件同步移入 Windows 回收站，不留残留。
  - **自动清除历史（默认 48 小时 · 使用顺延）**：支持在托盘菜单中选择 `24 小时`、`48 小时（默认）`、`7 天`、`自定义` 或 `不自动清除`；期间凡被复制或拖出使用的历史条目都会自动从使用时刻起顺延计时，过期条目自动清理（收纳箱内过期截图同步移入回收站）。
  - **便签多选后合并复制**：支持 <kbd>Ctrl</kbd> / <kbd>Shift</kbd> 点选，或点击右上角 `☑ 多选` 勾选多行（支持 `全选` / `退出`），底部浮现 `[ 📋 复制所选 ]`（或按 <kbd>Ctrl</kbd> + <kbd>C</kbd>）以换行符拼接复制。
  - **截图多选批量复制 & 拼长图**：按 <kbd>Ctrl</kbd>/<kbd>Shift</kbd> 或点击截图右上角 `⭕` 多选，底部浮现 `[ 📋 批量复制 ]`（直接往微信/QQ/飞书批量粘贴发图）与 `[ 🖼️ 拼长图 ]`（WIC + Direct2D 后台高画质圆角纵向拼图写入剪贴板）。
  - **单击秒复制 & 链接直达**：未多选时单击任意便签行或截图立刻复制并弹出 `✓ 已复制` 气泡；网址自动蓝字高亮，双击直接用默认浏览器打开。

- **灵动的物理与原生质感**：
  - 随机倾角（-2.2° ~ +2.2°）、阻尼弹簧摆动、展开态自然微风摇曳、取下重力掉落动画、内存实时合成清脆音效（`tink` / `pop` / 系统回收站音效）。
  - `WS_EX_NOACTIVATE` 无焦点点击不抢输入法与当前窗口焦点；空白区 `WM_NCHITTEST` 透明穿透；多显示器与 Per-Monitor DPI v2 自适应；全屏游戏/视频自动免打扰。
  - 完整保留 `%LOCALAPPDATA%\ClipLine\settings.json` 与 `Screenshots` 目录结构，与历史版本无缝兼容。

---

## 🚀 快速使用与构建

### 方式一：直接运行单文件可执行程序（零依赖）
直接运行编译产物（无需安装 Python 或任何运行库）：
```powershell
dist\ClipLine.exe
```

### 方式二：从源码编译构建
环境要求：Windows 10/11 + Rust 工具链（MSVC + Windows SDK）。
```powershell
# 运行单元测试
cargo test

# 运行静态检查
cargo clippy --all-targets

# 编译极小单文件 Release（输出位于 target\release\ClipLine.exe）
cargo build --release
```

---

## 🛠️ 项目结构

```text
ClipLine/
├── .cargo/config.toml        # 静态链接 CRT（+crt-static），生成零依赖单文件 exe
├── Cargo.toml                # 工程配置与精简 Win32/D2D/DWrite/WIC/OLE 特性声明
├── build.rs                  # 嵌入图标、版本信息与 Per-Monitor v2 清单
├── resources/
│   ├── app.manifest          # Windows High-DPI v2 & Common-Controls 清单
│   ├── icon.ico              # 应用与托盘多尺寸图标
│   └── icon.png              # 高清图标源文件
└── src/
    ├── main.rs               # 单实例互斥锁、Panic 日志、Per-Monitor DPI v2 与 OLE 初始化
    ├── app.rs                # 托盘图标与右键菜单、全局热键、剪贴板事件分发
    ├── config.rs             # settings.json 原子读写与开机自启注册表管理
    ├── dialog.rs             # 原生 High-DPI 自定义自动清除时长弹窗
    ├── model.rs              # 卡片与便签数据模型、尺寸计算、弹簧/掉落物理模拟
    ├── state.rs              # 挂绳状态机、去重/容量限制、双页便签生命周期与持久化
    ├── layout.rs             # 抛物线坐标、O(N) 卡片布局与精确命中测试
    ├── renderer.rs           # Direct2D / DirectWrite / WIC 分层透明窗口自绘引擎
    ├── icons.rs              # Direct2D 极细线性矢量图标库（复制/拼图/勾选/叉号）
    ├── toast.rs              # 复制收录顶部迷你胶囊轻提示窗口与交互
    ├── panel.rs              # 无焦点顶层穿透窗、自适应边缘滑入/滑出、交互与右键菜单
    ├── imaging.rs            # WIC 缩略图、剪贴板 DIB/PNG 互转与 D2D 后台拼长图
    ├── clipboard.rs          # 原生剪贴板多格式读取与批量文件流/位图写入
    ├── drag_drop.rs          # OLE IDropSource / IDataObject 跨应用拖出文件与文本
    ├── watcher.rs            # ReadDirectoryChangesW 目录监听与后台异步处理线程
    ├── shell_ops.rs          # 回收站、画图标注唤起、资源管理器定位与全屏检测
    └── sound.rs              # 内存正弦波合成音效与非阻塞播放
```

---

## 👨‍💻 作者与联系方式

- **作者**：周一
- **微信 & 小红书**：`xscanzm`
- 欢迎交流反馈与提出建议！
