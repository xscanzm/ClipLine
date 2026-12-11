# ClipLine (桌贴) v3.0.0 — Rust Native Edition

> 📌 **把截图、剪贴文本与彩色便签优雅挂在屏幕顶部，随时随地记一笔、贴上桌面或随取随用。**
>
> **开发者 / 作者**：周一（微信 & 小红书：**xscanzm**）  
> **灵感来源**：macOS 开源热门项目 [alejandrobujan/tendedero](https://github.com/alejandrobujan/tendedero)
>
> **ClipLine（桌贴）v3.0.0** 基于 **Rust + Win32 + Direct2D + DirectWrite + WIC + Windows Runtime OCR + OLE** 原生构建，单文件免安装、零外部运行库依赖；在补齐深浅主题、即时搜索、离线 OCR、Quick Look 预览、截图长期保留与 5 秒撤销的同时，将 19 个模块精简合并为 **17 个高内聚模块**，生产代码行数较重构前砍掉 **49.9%**（`12,776 → 6,407` 行）。

---

## ⚡ v3.0.0 实测指标

| 指标 | 实测结果 | 说明 |
| :--- | :--- | :--- |
| **单文件体积** | **794.0 KB（`813,056` 字节 `dist\ClipLine.exe`）** | 静态链接 CRT，集成全套 v3.0 能力，对比早期 Python/PyQt6 方案（178.34 MB）缩小约 **224×** |
| **代码精简度** | **17 个模块 · 6,407 行生产代码**（总 7,216 行，含 809 行测试） | 较 `e9570f9` 前身基线（19 文件 · 12,776 行生产代码）行数减少 **49.9%** |
| **Release 性能 (`BENCH_V3`)** | 1080p 2× 超采样缩略图 **23.89 ms** · 面板整帧渲染 **14.76 ms**（最短 **12.09 ms**）· 5 张 1080p 拼长图 **205.80 ms** | 纯软件 Direct2D 渲染（`D2D1_RENDER_TARGET_TYPE_SOFTWARE`）与 4 层高斯软阴影 |
| **内存与待机设计** | 收起立即释放渲染画布（`release_surface`）与停止动画定时器 | 基于 `WM_CLIPBOARDUPDATE`、`ReadDirectoryChangesW` 与 `GetLastInputInfo` 事件驱动，待机零轮询 |

---

## 🌟 v3.0.0 核心特性

- **浅色 / 深色双主题与纸张物理质感**：
  - 托盘支持 `跟随系统`、`浅色`、`深色` 三档切换，自动监听 Windows 系统主题（`WM_SETTINGCHANGE`）；3-pass 柔光阴影、抛物线晾衣绳、内裁剪（inner-clip）纸张折角、随机倾角与微风摆动物理。
  - **看不见却随时够得着**：鼠标悬停屏幕最顶端 0.25s 柔顺滑出，移开 0.45s 自动收回；全局快捷键 <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>T</kbd> 随时展开/收起；全屏游戏或视频场景自动免打扰。

- **手写便签 & 贴桌面便利贴（`notes.json` 独立保存 · 永不过期）**：
  - 点击 `+ 便签` 或按 <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>N</kbd> 原地弹出 D2D 自绘编辑窗（4 种纸色可选），原生完美支持中文输入法与 `Ctrl+Z`。
  - **待办清单**：工具栏 `+ 待办` 或 <kbd>Ctrl</kbd> + <kbd>L</kbd> / <kbd>Ctrl</kbd> + <kbd>Enter</kbd> 一键转换 `☐` 待办行，回车自动延续；卡片与浮窗均可单击打勾。
  - **贴桌面 & 卷起透明度**：一键 **「贴桌面」** 变为可缩放、可选置顶的桌面便利贴；**双击标题栏**折叠/展开窗口，**<kbd>Ctrl</kbd> + 滚轮**无级调节不透明度（90–255），用完一键收回顶部。

- **截图全能处理（长期保留 · 贴桌面 · Quick Look · 离线 OCR · 纵/横拼长图）**：
  - **长期保留（`★` 星标防删）**：点击截图右下角 `☆` 或右键「长期保留」，永久置前并以暖金边框标记；不受 10 张容量顶出、48 小时自动清除及「清空历史记录」影响，直到你手动删除（极短横幅/极窄长图同样保持按钮居中不遮挡）。
  - **离线 OCR 识字**：右键截图或于预览窗点击 `OCR`，调用 Windows 内置 WinRT `OcrEngine` 离线提取文字并写入剪贴板（结果缓存持久化）。
  - **Quick Look 大图预览 & 桌面贴图**：中键点击截图（或点右下角预览图标）秒开无边框高清大图，支持直接复制、OCR、贴桌面（贴桌面截图支持 <kbd>Alt</kbd> + 滚轮调透明度与 `1:1` 还原）、唤起画图标注或转存桌面。
  - **多选与拼长图**：按住 <kbd>Ctrl</kbd> / <kbd>Shift</kbd> 或右上角选框按序多选截图，底部浮现悬浮操作胶囊，支持批量复制、**竖拼（`竖拼`）**与**横拼（`横拼`）**长图。

- **全局即时搜索（<kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>F</kbd>）与高效文本流**：
  - 顶部悬浮搜索栏完美支持中文输入法实时过滤，配合 `全部 / 便签 / 截图 / 剪贴 / 链接` 五类过滤胶囊，按 <kbd>Enter</kbd> 直接复制首条匹配。
  - **智能剪贴卡片**：每张 10 条、最多 2 张（20 条可见，60 条存储上限）；支持星标置顶（`★`）防自动清除、`#RGB/#RRGGBB/rgb()` 颜色色块自动预览、URL 蓝字高亮双击打开、多选合并复制及「固定为便签」。
  - **隐私防护**：自动识别剪贴板隐私标志，跳过密码管理器拷贝内容。

- **双向拖拽 & 5 秒后悔药撤销**：
  - **双向拖拽**：支持从挂绳向外拖拽单张/多张已选截图文件或文本到任意桌面应用（OLE `IDropSource`/`IDataObject`）；也支持直接将本地图片文件或文本拖入桌贴收录（`IDropTarget`）。
  - **5 秒撤销胶囊**：误删截图、便签、单条文本或清空历史后，顶部滑出 **5 秒撤销 Toast**（<kbd>Ctrl</kbd> + <kbd>Z</kbd> 或点击 `撤销` 立即还原），超时后再异步移入 Windows 回收站。
  - 完整兼容现有 `%LOCALAPPDATA%\ClipLine\settings.json`、`notes.json` 与 `Screenshots` 目录。

---

## 🚀 快速使用与构建

### 方式一：直接运行单文件可执行程序（零依赖）
```powershell
dist\ClipLine.exe
```

### 方式二：从源码编译构建
环境要求：Windows 10/11 + Rust 工具链（MSVC + Windows SDK）。
```powershell
# 运行单元测试
cargo test

# 运行 Release 性能基准与视觉预览图生成（输出 4 张 PNG 至系统临时目录）
cargo test --release -- --ignored --nocapture

# 静态检查（零警告要求）
cargo clippy --all-targets -- -D warnings

# 编译零依赖单文件 Release
cargo build --release
```

---

## 🛠️ 项目结构（17 个核心模块）

```text
ClipLine/
├── .cargo/config.toml        # 静态链接 CRT（+crt-static），生成零依赖单文件 exe
├── Cargo.toml                # v3.0.0 工程配置与 Win32/D2D/DWrite/WIC/WinRT/OLE 特性声明
├── build.rs                  # 嵌入应用图标、版本信息与 Per-Monitor DPI v2 清单
├── resources/
│   ├── app.manifest          # Windows High-DPI v2 & Common-Controls 清单
│   ├── icon.ico              # 应用与托盘多尺寸图标
│   └── icon.png              # 高清图标源文件
└── src/
    ├── main.rs               # 单实例互斥锁、Panic 日志、DPI v2 与 OLE 初始化
    ├── app.rs                # 统一 Action/DirtyFlags/SideEffect 状态机、托盘菜单与全局热键
    ├── panel.rs              # 无焦点顶层穿透主面板、边缘滑入滑出、物理与上下文菜单交互
    ├── float_win.rs          # 统一浮窗引擎（桌面便签/贴桌面截图/Quick Look 预览/即时搜索栏）
    ├── toast.rs              # 顶部收纳反馈与 5 秒可点击撤销 Toast 悬浮胶囊
    ├── render.rs             # Direct2D 主画布渲染、3-pass 阴影与卡片视觉组装
    ├── draw.rs               # Direct2D/DirectWrite 绘图基元、纸张折角裁剪与声明式矢量图标表
    ├── layout.rs             # 抛物线晾衣绳坐标、动态高度布局与精确命中测试
    ├── state.rs              # 挂绳卡片状态机、过滤搜索、有序多选、撤销栈与定时清理
    ├── model.rs              # 主题色板（浅色/深色）、色值与待办解析、弹簧/掉落物理参数
    ├── imaging.rs            # WIC 2× 超采样缩略图、DIB 互转、纵/横拼长图与离线 WinRT OCR
    ├── transfer.rs           # 多格式剪贴板读写（含隐私过滤）、OLE 双向拖放（拖出/拖入）
    ├── watcher.rs            # ReadDirectoryChangesW 目录监听、画图标注追踪与异步工作线程
    ├── storage.rs            # settings.json / notes.json 原子容错读写与开机自启注册表管理
    ├── sys.rs                # STA 后台异步回收站、Explorer 定位、全屏检测与内存波形音效合成
    ├── win.rs                # Win32/D2D 公共封装（MenuBuilder、分层画布、DWM 外观、自定义时长弹窗）
    └── i18n.rs               # 中/英双语文本与相对时间格式化
```

---

## 👨‍💻 作者与联系方式

- **作者**：周一
- **微信 & 小红书**：`xscanzm`
- 欢迎交流反馈与提出建议！
