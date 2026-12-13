# HackStudio

**简体中文** · [English](README.en.md)

HackStudio 是用 Rust 编写的 Windows 桌面工作台。你可以在无限画布上连接节点，把图像识别、键鼠操作、进程内存查看和屏幕绘制组合成可重复运行的流程。界面使用 GPUI 和 GPUikit。

![工作区全景，左侧是工作区列表，中间是节点画布，右侧是 AI 面板](readme-img/ai-panel.png)

每个工作区都有独立的画布和视图。右下角的小地图可以帮你找到散落在画布上的节点。

## 从源码运行

在 Windows 上准备支持 Rust 2024 的稳定版 Rust 工具链、Visual Studio C++ 生成工具和 Windows SDK。在 PowerShell 中运行以下命令。已有源码时，直接在项目根目录执行最后一行。

```powershell
git clone https://github.com/LRolinx/HackStudio.git
cd HackStudio
cargo run --locked
```

运行 `cargo build --release --locked` 构建发布版。默认输出文件为 `target\release\hack_studio.exe`。调试版和发布版启动时都不会另开控制台窗口。

## 第一个流程 · 在图片里查找图标

准备一张截图，再从中裁出一个有明显细节的图标作为模板。使用本地图片可以重复验证结果，无需连接外部进程或配置 AI。

![右键菜单中的节点分类、搜索框和子菜单](readme-img/context-menu.png)

1. 点击左侧的 **＋** 新建工作区。在画布空白处右键搜索并添加「自动化开始」和「CV 识图」。
2. 从开始节点的执行输出拖到识图节点的执行输入。拖入两张图片，生成两个图像输入节点。
3. 将图标接到「图像」，完整截图接到「画面」。按 **F5** 运行，查看匹配分数和中心坐标。
4. 断开「画面」输入后再次运行，程序会搜索当前屏幕。可分别连接「找到」和「未找到」两个分支，按结果执行不同操作。

文件匹配返回图片内的坐标，屏幕匹配返回桌面坐标。如果选中的图标位置不对，尝试裁入更多周围细节。

## 编辑与运行

| 操作 | 快捷方式 |
| --- | --- |
| 缩放 / 平移 | 滚轮 / 中键拖动或空格加左键拖动 |
| 显示全部节点 | F |
| 多选 / 复制 / 粘贴 | Shift 或 Ctrl 加单击 / Ctrl+C / Ctrl+V |
| 编辑选中的图片 | Ctrl+E |
| 运行 / 停止 | F5 |
| 打开 / 保存工作区 | Ctrl+O / Ctrl+S |
| 切换 AI 面板 / 打开设置 | Ctrl+J / Ctrl+, |

执行线决定运行顺序，数据线传递数值、图像等内容。只有从开始节点沿执行线可达的操作才会运行。没有循环时流程执行一轮，持续循环可用 F5 停止。修改自动化参数后重新运行才能生效。

### 屏幕绘制

![绘制节点旁的颜色选择器，包含色轮、亮度和透明度控件](readme-img/hdr-color-picker.png)

点击绘制节点的色块，调整色相、亮度和透明度，或输入十六进制颜色。透明叠加层可显示线条、矩形、圆形、文字和图片，鼠标操作会穿透到下方窗口。

### AI 助手（可选）

![AI 设置中的服务商、模型与连接测试](readme-img/ai-settings.png)

在设置中选择服务商，填写模型和所需凭据，再点击「测试连接」。可以让助手解释当前流程或整理节点布局。关闭自动应用后，可以先检查建议再应用。当前助手尚不能编辑自动化节点参数。

## 文件与数据

- **工作区**　按 Ctrl+S 保存为 `.hackspace`。打开旧版 `.hackflow` 或 `.kmflow` 后，首次保存会另存为新格式。关闭前请保存改动。
- **本机状态**　`%APPDATA%\HackStudio\app-state.json` 记录工作区列表和上次选择。从列表移除工作区会保留磁盘文件。
- **AI 配置**　`%APPDATA%\HackStudio\ai-settings.json` 包含 API 密钥，请勿分享。使用远程模型前，请检查将发送给服务商的内容。
- **进程访问**　仅在有权调试的程序上使用内存功能。Windows 可能拒绝访问，写入操作会改变目标程序的运行状态。

## 项目结构

```text
HackStudio/
├── .cargo/config.toml
├── Cargo.toml
├── Cargo.lock
├── assets/voice/
├── CEProject/
├── readme-img/
├── README.md
├── README.en.md
└── src/
    ├── main.rs
    ├── shell.rs
    ├── app_state.rs
    ├── ui_dialog.rs
    ├── editor.rs
    ├── editor/
    │   ├── workspace.rs
    │   ├── clipboard.rs
    │   ├── automation.rs
    │   ├── automation/
    │   │   ├── choice.rs
    │   │   ├── files.rs
    │   │   └── preview.rs
    │   ├── base_finder.rs
    │   ├── pointer_list.rs
    │   └── self_finder.rs
    ├── canvas_core.rs
    ├── model.rs
    ├── runtime.rs
    ├── kmauto/
    │   ├── mod.rs
    │   ├── model.rs
    │   ├── ui.rs
    │   ├── execution.rs
    │   └── vision.rs
    ├── overlay.rs
    ├── hack.rs
    ├── base_scan.rs
    ├── base_scan/
    │   ├── rescan.rs
    │   └── tests.rs
    ├── self_scan.rs
    ├── target_scan.rs
    ├── ai.rs
    ├── ai_http.rs
    └── voice.rs
```

| 模块 | 主要职责 |
| --- | --- |
| [main](src/main.rs) · [shell](src/shell.rs) | 创建窗口，管理工作区切换和关闭流程 |
| [editor](src/editor.rs) · [canvas_core](src/canvas_core.rs) | 编辑节点与连线，计算画布坐标和可见范围 |
| [model](src/model.rs) · [runtime](src/runtime.rs) | 定义节点、端口与图结构，执行流程 |
| [editor/automation](src/editor/automation.rs) · [kmauto](src/kmauto/) | 编辑自动化参数、预览图片、执行键鼠动作和图像匹配 |
| [overlay](src/overlay.rs) | 在透明窗口中绘制图形、文字和图像 |
| `hack.rs` · `*_scan.rs` | Windows 进程访问与内存扫描 |
| [ai](src/ai.rs) · [ai_http](src/ai_http.rs) | 处理模型配置、节点图指令和 HTTP 请求 |

[旧版中文手册与性能测试记录](https://github.com/LRolinx/HackStudio/blob/dfaefeb20b2f846bb7b45a4b383276dd6b4c667b/README.md) 对应提交 `dfaefeb`，界面和数据以该版本为准。
