# Rust Todo

轻量、离线的 Windows 桌面待办工具，使用 Rust + egui，界面为简洁双栏布局。

## 功能

- 任务名称（必填）、描述（支持 Markdown 基础预览）、状态、优先级、截止时间。
- 四种状态：待办、进行中、阻塞、已完成。高、中、低优先级。
- 状态多选筛选、今天到期、已逾期、高优先级、标题与描述搜索、排序。
- 点击列表行在右栏编辑；点击左侧复选框可完成或重新打开任务。
- Ctrl+N 新建，Ctrl+S 保存。截止时间可留空，精确到日期或分钟。
- 自动记录创建、修改和完成时间。任务文件使用原子写入，不依赖联网或数据库服务。
- 在 Windows 上优先使用系统自带的微软雅黑或宋体显示中文。

## 安装与数据

从 Releases 下载 `RustTodo-Setup-x64.exe`，支持 Windows 10 / 11 x64。安装到当前用户目录，无需管理员权限。安装包未使用商业代码签名证书；若 Windows 显示未知发布者，可核对 Releases 的 SHA-256 后再决定是否安装。

本地数据位于 `%LOCALAPPDATA%\RustTodo\tasks.json`，普通覆盖升级和卸载都不会删除该文件。可在关闭应用后复制该文件作为备份。建议同一时间只打开一个实例。

## v1.0.2

- 界面采用 Notion 风格的暖白配色、低饱和状态标签、克制的按钮和更清晰的字体层级。
- 保留上一版本字段、筛选功能和数据格式。

## v1.0.1

- 状态筛选支持多选。
- 应用程序、窗口和安装程序使用统一的高清图标。
- 修复中文安装脚本编码，并清理旧版本乱码的卸载快捷方式。正常卸载仍可通过 Windows 设置完成。

## 开发

需要 Rust stable，Windows 上还需 Visual Studio C++ Build Tools（MSVC）和 Windows SDK。

```powershell
cargo test --locked
cargo run --locked
cargo build --locked --release
```

使用 NSIS 构建安装包：

```powershell
New-Item -ItemType Directory -Force dist | Out-Null
makensis /INPUTCHARSET UTF8 installer/todo.nsi
```

GitHub Actions 在 Windows runner 上运行 Rust 测试、构建 x64 程序、生成安装包并验证静默安装和卸载。

## v1.0.3

- 双栏布局，默认显示待办、进行中、阻塞任务；状态按钮支持多选，「全部」显示所有任务。
- 详情状态、优先级改为直接选择，截止时间支持日历选择及手动输入时间。
- 原任务数据、快捷筛选、优先级筛选、排序与搜索继续保留。

## v1.0.4

- 修复 Windows 筛选栏勾选符号、控件垂直对齐及日历图标与文字重叠。
- 统一浅色主题、搜索框与描述框边界，并验证不同 DPI 布局。

## v1.0.5

- 启动时在后台检查公开 GitHub Release；版本较新时自动下载，校验 GitHub SHA-256，再静默覆盖安装并重新启动。
- 有未保存的任务时等保存或取消后更新。出错时不影响当前版本，底部提供重试入口。
- 首次需要手动覆盖安装 v1.0.5；以后版本无需再手动下载安装。更新需要能够访问 GitHub。

## v1.0.6

- 任务列表与详情默认宽度 60:40，拖动中间分隔线可改变左右宽度。
- v1.0.5 可通过内置自动升级功能更新到此版本。
