# HackStudio

HackStudio 是一个纯 Rust 的 Windows 内存工具与自动化工作台。界面使用 GPUI 和 GPUikit，左侧菜单可在“透视画布”和“KMAuto”之间切换

## 功能

- 双工作区：左侧菜单切换透视内存画布与完整 KMAuto 自动化编辑器。
- 共享画布核心：两套工作区共用网格、视口变换、端口几何、贝塞尔连线、箭头绘制和曲线命中检测。
- 无限画布：自适应网格、鼠标中心缩放、中键或空格拖动平移、节点拖拽、视口裁剪和缩略图。
- 节点流程：开始、循环、进程、模块、内存链读取、内存链写入、绘制方框/矩形/线条/曲线/圆形/文字/图片、准星和注释。
- 类型端口：流程、进程、基址和数值端口分色显示，并校验连接类型。
- 流程运行：解析进程、模块、内存链和叠加节点。无循环节点时执行一轮后结束；接入循环节点后持续执行循环后的分支，直到再次按下 F5。
- 节点状态：已执行节点显示绿色高亮；执行失败的节点显示红色边框，并把具体错误直接展示在节点内部。
- 原生叠加层：透明、置顶、输入穿透的 GPUI 窗口，绘制由 GPU 提交，不在 CPU 生成整屏位图；支持半透明颜色、文字标签和图片叠加。
- **AI 助手**：透视画布右侧内置 AI 聊天面板，可对话、解释流程、自动添加节点与连线、自动排版、检查并运行流程。
- **AI 设置弹窗**：支持 OpenAI 兼容（DeepSeek、通义千问、Moonshot、智谱、OpenRouter、硅基流动、Ollama）、Anthropic Claude、Google Gemini 等主流 API，可配置 Base URL、API Key、模型、温度、自定义系统提示与自动应用开关。
- **HDR 风格颜色选择器**：色轮 + SV 方块 + H/S/V/A 渐变条 + 亮度预设 + 色板，支持拖动实时取色与十六进制输入。
- **KMAuto 同款右键菜单**：左侧分类 + 右侧二级菜单 + 顶部搜索 + 最近使用，支持悬停展开、↑↓ 选择、Enter 添加、Esc 关闭。
- 流程文件：`.hackflow` 为 JSON，可保存和打开。
- 内存后端：保留 64 位地址、多层指针链读写和 Win32 错误信息。
- KMAuto：保留其模型、执行引擎、图像处理、CV 识图、键鼠自动化和原有工作流文件格式。


## 界面预览

![AI 聊天面板](readme-img/ai-panel.png)

![AI 助手与设置](readme-img/ai-settings.png)

![HDR 颜色选择器](readme-img/hdr-color-picker.png)

![KMAuto 风格右键菜单](readme-img/context-menu.png)

## 运行

```powershell
cargo run --locked
```

发布构建：

```powershell
cargo build --release --locked
```

## 画布操作

- 滚轮：以鼠标位置缩放。
- Shift + 滚轮：平移画布。
- 中键拖动：平移画布。
- 空格 + 左键拖动：平移画布。
- 拖动节点标题栏：移动节点；节点主体只用于选择和编辑参数。
- 右键画布或点击“添加”：打开与 KMAuto 同款的节点菜单（左侧分类、右侧二级菜单、顶部搜索、最近使用；悬停展开、↑↓ 选择、Enter 添加、Esc 关闭）。
- 拖动输出端口到输入端口：建立连线。
- “查找进程”节点里的“打开进程列表”按钮会列出当前运行进程及程序图标，可按进程名或 PID 搜索并直接选择。
- 点击节点里的颜色色块：打开 HDR 风格颜色选择器。
- 点击“F5 绘制”：启动节点流程和绘制；再次点击“F5 停止”结束。
- `F5`：启动节点流程并开始 GPU 绘制，再次按下停止流程并关闭绘制。
- `Delete` / `Backspace`：删除所选节点或连线。
- `F`：适应全部节点。
- `Ctrl+O` / `Ctrl+S`：打开、保存流程。
- `Ctrl+J`：展开 / 收起右侧 AI 聊天面板。
- `Ctrl+,`：打开 AI 设置弹窗。
- `Esc`：取消连线、关闭菜单 / 设置弹窗 / 颜色选择器。

打开或保存流程后，程序会将工程路径记录到 `%APPDATA%\HackStudio\app-state.json`。下次启动会自动恢复上一次打开的工程；文件缺失或无效时回退到默认流程。

只有从“开始”节点沿执行线可达的读取和绘制节点才会运行。未连接或只连接了数据端口的绘制节点不会显示。

内存读写的“地址”输入既可连接“获取模块”的模块地址，也可直接连接“查找进程”的句柄。直连句柄且偏移留空时，按 `ReadProcessMemory(handle, address)` 直接读取绝对地址；填写偏移后才按指针链逐层读取。

关闭主窗口时，程序会检查透视画布和 KMAuto。任一工作区存在未保存修改时会询问保存、放弃或取消退出。

## AI 助手

透视画布右侧是 AI 聊天面板（`Ctrl+J` 折叠）。你可以直接描述目标，例如“帮我搭建一个读取坐标并绘制方框与文字的透视流程”，AI 会：

- 解释当前流程、指出缺少的输入或可能的错误；
- 自动添加/修改/删除节点、建立连线并整理排版；
- 在用户明确要求时自动开始运行（`F5` 同效）。

顶部“AI 设置”（或 `Ctrl+,`）里可以选择提供商并填写 Base URL、API Key、模型、温度与自定义系统提示，也可以开启/关闭“自动应用 AI 改动”。设置保存在 `%APPDATA%\HackStudio\ai-settings.json`，不会上传到其它地方。

内置提供商预设（都走标准协议，可自行改成兼容服务）：

| 提供商 | 协议 | 默认 Base URL |
| --- | --- | --- |
| DeepSeek | OpenAI 兼容 | `https://api.deepseek.com/v1` |
| 通义千问 DashScope | OpenAI 兼容 | `https://dashscope.aliyuncs.com/compatible-mode/v1` |
| Moonshot Kimi | OpenAI 兼容 | `https://api.moonshot.cn/v1` |
| 智谱 GLM | OpenAI 兼容 | `https://open.bigmodel.cn/api/paas/v4` |
| OpenAI | OpenAI 兼容 | `https://api.openai.com/v1` |
| OpenRouter | OpenAI 兼容 | `https://openrouter.ai/api/v1` |
| 硅基流动 | OpenAI 兼容 | `https://api.siliconflow.cn/v1` |
| Anthropic Claude | Anthropic Messages | `https://api.anthropic.com/v1` |
| Google Gemini | Gemini generateContent | `https://generativelanguage.googleapis.com/v1beta` |
| Ollama 本地 | OpenAI 兼容 | `http://127.0.0.1:11434/v1` |

网络请求由系统自带的 WinHTTP 完成，不依赖额外的网络库；“测试连接”会真实请求一次 API 并显示错误信息。

AI 回复里附带的 ```json 指令块会被解析成节点图操作（`add_node` / `update_node` / `remove_node` / `connect` / `layout` / `run` 等），即使模型只返回普通文字也不会破坏画布；关闭“自动应用”时会先显示待应用改动，确认后才写入。


## 节点参数

节点参数在内部逐项编辑：文本值点击后精确输入，百分比、尺寸、粗细和透明度支持滑块拖动，写入节点的数据类型可循环切换，颜色通过 HDR 风格选择器（色轮 + SV 方块 + H/S/V/A 渐变条 + 亮度预设 + 色板）实时调整，图片节点可以直接选择本地文件。画布支持框选、Shift/Ctrl 多选和整组拖动。

“读取内存链”节点会把 `f32`、`f64`、`u8`、`u16`、`u32`、`u64` 和原始字节全部列出。点击类型即可切换单选结果，每种类型下方会实时显示当前内存字节按该类型解析出的数值。数量设置为 `1` 时读取单值，设置为 `2–16` 时按当前类型读取并显示连续值；不再显示无意义的字节长度控件。运行停止或读取失败时显示 `—`。

| 节点 | 参数格式 |
| --- | --- |
| 循环 | 无参数，连接执行线后持续循环后续绘制 |
| 查找进程 | `cstrike_win64.exe` |
| 获取模块 | `server.dll` |
| 读取内存链 | 地址、偏移链、类型和连续数量（1–16） |
| 写入内存链 | `0x70A478 ; 0x164 ; u32 ; 100` |
| 绘制方框 | `42, 24, 16, 44, #78B5FF`，坐标为屏幕百分比 |
| 绘制矩形 | `42, 24, 16, 44, #78B5FF`，实心填充 |
| 绘制线条 | `20, 20, 80, 80, 2, #FF5A5A`，两端坐标 + 粗细 + 颜色 |
| 绘制曲线 | `10,80;30,20;70,20;90,80 ; 2 ; #59C98E`，点列按 Catmull-Rom 平滑 |
| 绘制圆形 | `50, 50, 10, 0, #FFD34D`，X、Y、半径百分比、是否实心 |
| 绘制文字 | `42, 68, 16, 目标, #FFFFFF`，坐标、字号、文字、颜色 |
| 绘制图片 | `40, 20, 20, 20, C:\img\logo.png, 100`，坐标、尺寸、路径、透明度 |
| 绘制准星 | `18, #59C98E` |
| 注释 | 任意说明文字 |

叠加层颜色按 `0xAARRGGBB` 保存，高字节为 0 时视为不透明，旧流程文件仍然兼容；颜色为空时显示为 `#RRGGBB`，带透明度时显示为 `#AARRGGBB`。

支持的内存类型为 `u8`、`u16`、`u32`、`u64`、`f32`、`f64` 和 `bytes`。偏移链前面的元素按指针解引用，最后一个元素作为最终偏移。

## 工程结构

```text
src/main.rs      原生窗口与启动
src/shell.rs     左侧工作区菜单
src/canvas_core.rs 两边共用的画布几何、网格与连线
src/editor.rs    无限画布、节点、连线和节点内参数编辑
src/ai.rs        AI 设置、主流 API 协议适配、节点图指令解析与自动排版
src/ai_http.rs   基于 WinHTTP 的轻量 HTTP 客户端（后台线程执行）
src/app_state.rs 最近工程与启动恢复状态
src/overlay.rs   GPU 透明叠加层、输入穿透与图形/文字/图片绘制
src/model.rs     流程模型、端口类型和序列化
src/hack.rs      Windows 进程与内存读写
src/ui_dialog.rs 原生文件对话框期间的 UI 更新保护
src/kmauto/      KMAuto 模型、执行、视觉与完整无限画布
```

## 说明

叠加层窗口需要目标程序具备可读取或可写入权限；权限不足时，Win32 接口会返回对应错误。AI 功能需要自备对应平台的 API Key，密钥只写入本机 `%APPDATA%\HackStudio\ai-settings.json`，不会随流程文件保存或上传；AI 只能通过你配置的 API 访问网络。项目仅用于学习和本地调试，请勿用于非法用途。
