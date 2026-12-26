# Rust Todo 架构

本次重构保持 v1.5.0 的行为、JSON 数据格式和 AI 工具接口不变。每个功能拥有自己的状态、业务操作和持久化边界；应用壳只负责组合和协调。无需引入额外运行时、数据库或 UI 框架。

## 源码目录及职责

| 目录 | 职责 |
| --- | --- |
| src/main.rs | Windows/egui 启动、单实例锁、窗口选项、升级助手入口 |
| src/app/ | 应用组合、模块导航、主循环和跨模块 AI 工具路由 |
| src/todo/ | Task 与状态模型、编辑草稿、任务业务服务、JSON 存储、任务工具适配器、列表/详情/日期选择 UI |
| src/notes/ | 笔记模型、选区、文件存储、工作区控制器、标签与正文 UI |
| src/project/ | 多级项目注册表模型、继承/复制/粘贴、文件及恢复存储、AI 上下文及工具、树/属性/对话框 UI |
| src/chat/ | Codex CLI 客户端、原生 thread/turn 事件、业务动态工具、会话索引和草稿、聊天 UI 与 Markdown |
| src/chat/agent/codex/ | Codex app-server JSON-RPC 适配、独立 stdio 转发进程、进程树清理 |
| src/terminal/ | Shell 查找与命令编码、原生 PTY/ConPTY、控制器、Bash UI |
| src/workspace/ | 右侧 AI/Bash 工作区与主窗口设置、通用配置存储 |
| src/updater/ | 版本状态机、GitHub 下载与 SHA-256 校验、Windows 安装/回滚/重启助手 |
| src/storage.rs | 本地路径、单实例文件锁、通用原子草稿存储设施 |
| src/theme.rs | 共享字体、颜色、控件、Markdown 样式 |

各模块的 mod.rs 是受控入口，内部的数据与实现细节默认不跨模块暴露。测试与相应功能放在一起；实际跨模块回归通过应用壳和功能接口验证。

## 依赖方向

- App 是协调者：TodoApp 持有 TodoWorkspace、NoteWorkspace、ProjectPanel、ChatPanel、RightWorkspace 和 UpdateUi，应用层不再直接拥有 Todo 的任务数据库、草稿和筛选字段。
- 领域模型与数据校验不依赖 egui、网络或 AI 服务。存储实现负责文件读取、校验、原子写入。
- UI 根据功能控制器状态显示，通过业务操作修改模型；不绕开存储和校验直接写文件。
- AI 工具经 app/agent.rs 路由至对应功能的工具适配器；Chat 管理本地索引，Codex CLI 负责模型、会话、MCP/Skill 和 Agent 执行；Bash 标签始终独立。
- 自动升级由 app/lifecycle.rs 协调各模块保存及中断会话，再调用 updater；Updater 不读取任务/笔记/项目内容。

## 兼容与验证

- 保留原有 tasks.json、notes.json、projects.json、ai-chat.json、ai-settings.json、settings.json。新配置 codex-settings.json；旧模型配置原文件不覆盖，旧历史保留为查看记录。
- 已有测试保留，包括界面实际渲染、项目复制继承、笔记选区、AI 工具及历史、MCP 权限、Bash 与自动升级。
- 使用 cargo fmt --all -- --check 检查统一格式、cargo test --locked 执行回归；GitHub Windows CI 额外构建安装包、运行 Windows 平台测试，并验证从 v1.5.0 覆盖升级和数据保留。

## v1.6.1 功能演进

- Note 的定时保存由自身控制器维护首个未保存修改的 5 秒截止时间；应用壳仍负责退出与更新时的立即保存。
- Chat 内部负责历史消息编辑、对话前缀恢复、输入框历史浏览和 Agent 生命周期。
- Project 公共配置使用每个节点显式选择的键引用（旧数据默认空引用），不会隐式继承全部公共配置；全局值与局部属性原样保留。

## v1.6.2 功能演进

- Chat 的控制器与运行时管理追加指令、安全停止、活动会话快照与恢复；界面不直接运行网络或工具。
- `src/diagnostics.rs` 负责本地错误日志边界、内容脱敏和进程 panic 诊断。工具路由边界捕获可恢复的 Rust panic，不自动重试可能有副作用的调用。

## v1.6.3 功能演进

- Project 导航只取消未提交的无效键值草稿，真正的存储错误继续阻止离开；AI 写入不隐式丢弃用户的编辑。Note 标签重命名与正文存储分别维护。
- 继承显示默认关闭，但 Project 领域模型与 AI 上下文仍使用完整有效属性。
- Chat 布局随可用面板宽度调整。重启沿用应用层统一保存、草稿恢复和停止任务流程，由 updater 内部助手等待旧进程结束后重新启动。
- `src/diagnostics/native.rs` 及其 Windows 实现独立负责本地异常捕获、堆栈转储和应用专属系统事件摘要；保留匹配的发布符号，便于根据实际版本定位调用栈。详细限制见 [原生崩溃诊断](native-crash-diagnostics.md)。

## v1.6.4 功能演进

- Chat 首次打开时优先显示可编辑的空白新对话；历史数据加载和会话恢复与主窗口绘制解耦。旧会话以及草稿仍按原规则保留，不再自动渲染旧会话长内容。
- MCP 工具运行移到独立的本地工作进程。主进程保留权限决策及会话状态，通过受限本地 IPC 获取工具结果；工作进程故障不应直接终止主 GUI。异常调用状态不明时返回错误而不是自动重放。

## v1.7.0 Codex 执行边界

Rust Todo 不包含 AgentAI 或模型 SDK，也不管理 MCP/Skill。每个运行回合由本机 Codex app-server 执行，客户端发出 initialize、thread/start 或 thread/resume（修订使用 thread/fork）、turn/start、turn/steer、turn/interrupt；读取 item/agentMessage/delta、item/started/completed、turn/completed 等原生事件。动态业务工具仅通过应用现有服务读写数据，应用不会自行驱动模型迭代。

IPC 代理独立于 GUI 进程，使用随机认证令牌、仅本机 TCP、有界 JSON 行、Windows Job Object 和隐藏启动。Native thread ID 在发送提示词前持久化，失败不重放操作。


## v1.7.1 常驻连接与独立会话存储

- chat/agent/codex/service.rs：惰性启动的常驻服务线程，独立 CLI 进程、连接复用、设置变更时重启、空闲事件排空、故障清理。只在 native turn/start 尚未发送时允许重连；实际模型迭代仍全部由 Codex 执行。
- chat/history.rs：v2 索引与不可变代次会话文件，先原子写正文、再提交索引，提交成功后清理被取代文件。首次迁移保留 v1 原文件，后续启动仅读取索引。异步打开单个历史会话，旧协议数据只判断是否存在，不再构造旧 AgentAI 消息。
- chat/metrics.rs：解析原生线程元数据和通知，按 thread/turn 隔离，Token 与上下文使用原生报告值，区分 Skill 引用、已观察读取及未报告；不参与 Agent 决策。


## v1.8.0 运行与历史进阶

- chat/parallel.rs：每个运行会话独立的 GUI 状态、Codex 服务、取消句柄、权限快照、工具队列与草稿。后台事件只写入所属会话，持久化时保证索引 active_id 始终是实际显示的会话。后台工具写入仍经主 GUI 调度。并发上限 4 防止无界客户端进程。
- chat/history.rs：v3 索引 + 每个会话快照/增量日志；先同步增量日志再原子提交有效字节边界，读取仅重放已提交的本地显示数据，绝不重放 Codex 工具调用。定期快照合并。
- chat/native_interaction.rs 与 chat/run_diagnostics.rs：原生 JSON-RPC 模型目录/推理参数/手工问题回答、命令输出有界刷新、只读计时与错误分类，不实现 Agent。
- backup.rs：业务模块数据校验、完整本地备份和恢复前备份；通过事务文件让中断恢复在下次启动后安全完成。AI 配置与会话完全独立。

## v1.9.0 统一工作台界面
- App 统一导航和全局状态栏，右侧工作区保留正常宽度并可最大化；各模块布局自适应，不改变模型、存储及工具权限。
- Todo 使用按可用宽度计算的列布局，窄空间退化为名称/状态紧凑行；Note 使用全宽编辑、逻辑行号和换行切换；Project 树及表格列独立调宽。
- AI Chat 使用本地纯 UI 标签切换已有 native thread，不删除 Codex 会话或替代原生执行。诊断仍来自实际事件。
