# HackStudio

[简体中文](README.md) · **English**

HackStudio is a Windows desktop app built with Rust, GPUI and GPUikit. Connect nodes on an infinite canvas to combine image matching, keyboard and mouse actions, process memory inspection and on-screen drawing in one reusable workflow.

![Workspace list on the left, node canvas in the center and AI panel on the right](readme-img/ai-panel.png)

Each workspace keeps its own canvas and view. The minimap in the lower right shows where nodes sit in the larger graph. Screenshots show the Chinese interface.

## Build and run

On Windows, install a stable Rust toolchain that supports the 2024 edition, Visual Studio C++ Build Tools and the Windows SDK. Run these commands in PowerShell. If you already have a checkout, run the last command from the repository root.

```powershell
git clone https://github.com/LRolinx/HackStudio.git
cd HackStudio
cargo run --locked
```

Run `cargo build --release --locked` for an optimized build. The default output is `target\release\hack_studio.exe`. Both builds launch without opening a separate console window.

## First workflow · Find an icon in an image

Start with a screenshot and crop a distinctive icon from it to use as a template. Local images give you a repeatable test without connecting to another process or configuring AI.

![Right-click menu with node categories, search and a submenu](readme-img/context-menu.png)

1. Click **＋** in the sidebar to create a workspace. Right-click the canvas and search for Automation Start (自动化开始) and CV Image Matching (CV 识图).
2. Drag from the start node’s execution output to the matching node’s execution input. Drop both files onto empty canvas space to create two image nodes.
3. Connect the icon to Image (图像) and the full screenshot to Frame (画面). Press **F5** to run and inspect the match score and center coordinates.
4. Disconnect Frame and run again to search the live screen. Connect separate actions to Found (找到) and Not Found (未找到) to handle each outcome.

File matches use coordinates relative to the image. Screen matches use desktop coordinates. If several icons look alike, include more surrounding detail in the crop.

## Editing and execution

| Action | Shortcut |
| --- | --- |
| Zoom / pan | Scroll / drag with the middle button or hold Space and drag |
| Fit all nodes in view | F |
| Select multiple nodes / copy / paste | Shift-click or Ctrl-click / Ctrl+C / Ctrl+V |
| Edit the selected image | Ctrl+E |
| Run / stop | F5 |
| Open / save workspace | Ctrl+O / Ctrl+S |
| Toggle AI panel / open settings | Ctrl+J / Ctrl+, |

Execution wires control the order of actions. Data wires carry values such as numbers and images. An action runs only if an execution path reaches it from a start node. A graph without loops runs once. Press F5 to stop a continuous loop. Restart the workflow after changing automation parameters.

### On-screen drawing

![Color picker beside a drawing node with hue, brightness and opacity controls](readme-img/hdr-color-picker.png)

Click a drawing node’s color swatch to adjust hue, brightness and opacity or enter a hex color. The transparent overlay displays lines, rectangles, circles, text and images. Mouse input passes through to the window underneath.

### Optional AI assistant

![AI settings showing provider, model and connection test](readme-img/ai-settings.png)

Choose a provider, enter the model and any required credentials, then click Test Connection (测试连接). Ask the assistant to explain the graph or arrange nodes. Turn off automatic application to review changes first. The assistant cannot yet edit automation node parameters.

## Files and data

- **Workspaces** — Press Ctrl+S to save a `.hackspace` file. The first save after opening a legacy `.hackflow` or `.kmflow` file prompts for a new file. Save changes before closing.
- **Local state** — `%APPDATA%\HackStudio\app-state.json` tracks the workspace list and last selection. Removing a workspace from the list leaves its file on disk.
- **AI configuration** — `%APPDATA%\HackStudio\ai-settings.json` contains API keys. Keep this file private and review what you send to a remote provider.
- **Process access** — Use memory features only with programs you have permission to debug. Windows may deny access. Writes change the running program’s state.

## Project layout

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

| Module | Responsibility |
| --- | --- |
| [main](src/main.rs) · [shell](src/shell.rs) | Create windows and handle workspace switching and shutdown |
| [editor](src/editor.rs) · [canvas_core](src/canvas_core.rs) | Edit nodes and wires, transform coordinates and calculate visible bounds |
| [model](src/model.rs) · [runtime](src/runtime.rs) | Define nodes, ports and graph structure, and execute workflows |
| [editor/automation](src/editor/automation.rs) · [kmauto](src/kmauto/) | Edit automation settings, preview images, run input actions and match images |
| [overlay](src/overlay.rs) | Render shapes, text and images in a transparent window |
| `hack.rs` · `*_scan.rs` | Windows process access and memory scanning |
| [ai](src/ai.rs) · [ai_http](src/ai_http.rs) | Handle model settings, graph commands and HTTP requests |

The [archived Chinese manual and benchmarks](https://github.com/LRolinx/HackStudio/blob/dfaefeb20b2f846bb7b45a4b383276dd6b4c667b/README.md) describe the interface and measurements at commit `dfaefeb`.
