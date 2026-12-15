# tChat 开发计划与架构设计

> 目标：打造一个运行在终端内的高性能 AI 对话工具（Rust + Ratatui），采用类似 ChatGPT 的「左侧 Topics + 右侧聊天记录与输入区」布局，原生流畅处理大量流式 Markdown 文本，并逐步演进至 **Kitty Graphics 富媒体嵌图** 与 **工具调用（搜索 / 抓取 / MCP）**。

---

## 一、总体架构

```text
+-----------------------------------------------------------------------+
|  tChat TUI (ratatui + crossterm + tokio)                              |
|  +------------------+  +-------------------------------------------+  |
|  | Topics Sidebar   |  | Header (Topic Title / Model / Status)     |  |
|  |  + New Chat      |  +-------------------------------------------+  |
|  |  > Topic 1       |  | Chat Viewport (Markdown + Scrollbar)      |  |
|  |    Topic 2       |  |   [User / Assistant / Future Media/Tools] |  |
|  |    Topic 3       |  +-------------------------------------------+  |
|  |                  |  | Multi-line Composer (Input / Shortcuts)   |  |
|  +------------------+  +-------------------------------------------+  |
+-----------------------------------------------------------------------+
         |                         |                          |
         v                         v                          v
  +--------------+        +------------------+       +-----------------+
  | storage.rs   |        | llm.rs           |       | markdown.rs     |
  | JSON / Disk  |        | OpenAI SSE Client|       | pulldown-cmark  |
  +--------------+        +------------------+       +-----------------+
                                   |
                        (Roadmap: V2 / V3 扩展层)
                  +----------------+-----------------+
                  v                                  v
         +-----------------+                +------------------+
         | media/kitty.rs  |                | tools/           |
         | Kitty Graphics  |                | Search / Fetch / |
         | & Typst 公式图   |                | MCP / Approval   |
         +-----------------+                +------------------+
```

### 核心设计原则
1. **混合渲染策略**：正文、代码、大量历史文本坚持使用终端原生字符网格，保证极低延迟、超高清晰度与大文本性能；图片、数学公式、图表再通过 Kitty Graphics Protocol 嵌入。
2. **异步非阻塞主循环**：`tokio::select!` 统一驱动终端键鼠事件、LLM SSE 流式 chunk 与渲染 tick，网络请求和未来图片解码/工具执行绝不阻塞 UI。
3. **数据结构提前预留扩展位**：`Message`、`Topic` 与事件协议设计保留向后兼容的 `serde(default)` 字段，后续接入图片附件和 `tool_calls` 不破坏旧对话文件。

---

## 二、分阶段迭代计划

### Phase 1（当前初版 · V0.1）：基础 ChatGPT 风格终端对话
- [x] **整体布局**：左侧 Topics 列表（支持折叠 `Ctrl+B`）+ 右侧顶部状态栏、聊天历史区、底部多行输入框
- [x] **Topics 管理**：新建对话（`Ctrl+N`）、切换对话、重命名（`r`）、删除确认（`d`）、自动根据首条消息生成标题
- [x] **OpenAI-Compatible 接口接入**：
  - 支持配置 `base_url`、`api_key`、`model`、`system_prompt`、`temperature`
  - 兼容 OpenAI、DeepSeek、OpenRouter、Ollama、vLLM、OneAPI/NewAPI 等 `/chat/completions` 接口
  - 支持 SSE 流式输出（`stream: true`）、推理模型 `reasoning_content` 展示与随时中断生成（`Esc`）
  - 支持 TOML 配置文件 + 环境变量覆盖 + 应用内点击 `[⚙ Config]`（或 `Ctrl+P` / `/config`）弹窗即时修改并持久化
- [x] **Markdown 渲染**：支持标题、粗体/斜体、行内代码、代码块（带语言标签与边框背景）、列表、引用块、分割线、链接与 CJK 宽字符自动换行
- [x] **本地持久化**：每个 Topic 保存为本地 JSON 文件，重启自动恢复
- [x] **基础交互**：键盘焦点切换、聊天区滚动与自动跟随底部、鼠标点击与滚轮滚动、括号粘贴（Bracketed Paste）

---

### Phase 2（当前已完成核心 · V0.2）：Kitty Graphics 嵌图、多模态与文本选中复制
- [x] **目标终端策略**：面向完整支持 Kitty Graphics Protocol 的现代终端（如 **Kitty / Ghostty / Retty** 等），不背负 Sixel / iTerm2 / Halfblocks 历史兼容包袱。
- [x] **自研轻量 Kitty Graphics 渲染层（`src/kitty.rs`）**：
  - 使用标准 Kitty `a=t`（单次传输 PNG 缓存）+ `a=p`（基于视口坐标与像素裁剪 `x,y,w,h` + `C=1`），天然支持平滑滚动与上下半截裁切，弹窗打开时自动隐藏不遮挡
  - 自动探测终端单格像素尺寸（`TIOCGWINSZ`）保持图片真实宽高比
  - 图像显存 LRU 回收（超过缓存上限自动发送 `a=d,d=I` 清理）
- [x] **多模态输入与内嵌展示（`src/media.rs` + `src/llm.rs`）**：
  - 支持点击 `[📎 Paste Img]` / `Ctrl+V` / `/paste` 读取系统剪贴板图片，或直接拖入本地图片文件 / `/attach <path>`，以 OpenAI `image_url`（base64）发送给多模态模型
  - 自动解析并异步加载/缓存渲染 Markdown 中的 `![alt](url_or_path)` 与用户附件图片（支持本地路径、HTTP/HTTPS、Data URI）
- [x] **文本换行与选中复制体验修复**：
  - 修复 Markdown `SoftBreak` 合并行问题，完整保留流式换行并支持中英文混排词边界折行
  - 开启 Kitty Keyboard Protocol，原生支持 `Shift+Enter` 输入换行（同时支持 `Alt+Enter` / `Ctrl+J` / `\`+`Enter`）
  - 聊天区支持鼠标拖选高亮与松手自动复制（`pbcopy` + `OSC 52` 双通道，软折行自动拼接不插假换行）+ `[⧉ Copy]` 一键复制
- [ ] **Phase 2.5（可选进阶，借鉴 `presenterm` BSD-2-Clause 管线）**：
  - 将 Markdown 代码块中的 `mermaid` / `latex` / `typst` 异步光栅化为高 DPI 位图嵌入消息流
  - 结合 **Kitty Text Sizing Protocol（`OSC 66`）** 增强 H1/H2 标题字号层级

---

### Phase 3（当前已完成核心 · V0.3）：基础工具调用（Tool Calling）
- [x] **OpenAI Tools 协议与多轮 Agent Loop（`src/llm.rs` + `src/app.rs`）**：
  - 扩展 `llm.rs` 解析流式 `delta.tool_calls` 分片并按 `index` 拼接参数 JSON（同时兼容非流式返回，以及不支持 `tools` 参数的接口自动回退重试）
  - 扩展 `Message` 结构向后兼容持久化 `tool_calls` 与 `role: "tool"` 结果消息（含耗时与错误状态）
  - 实现多轮 Agent Loop（最多 6 轮防护，支持 `Esc` / 点击 `[Stop]` 随时中断流或工具执行）
- [x] **工具执行 UI 反馈与审批（`src/markdown.rs` + `src/ui.rs`）**：
  - 顶部栏新增一键点击开关 `[🛠 Tools]`（或 `/tools`）
  - 聊天流中展示工具调用卡片（调用名、参数摘要）与结果卡片（成功/失败标识、耗时、默认折叠预览，按 `t` 或 `/tools-expand` 展开全文）
  - 支持工具执行审批弹窗（`/approval` 开启，点击 `[✓ Allow]` / `[✕ Deny]` 或 `Y`/`N`）
- [x] **首批内置工具（`src/tools.rs`）**：
  - `web_search`：默认开箱即用 **DuckDuckGo**（零 API Key），并支持在设置中切换 **Tavily / Brave / SearXNG**（亦自动读取 `TAVILY_API_KEY` / `BRAVE_API_KEY`）
  - `fetch_url`：抓取 `http/https` 网页并清洗 HTML 为干净可读文本
  - `current_time`：获取本地时间、星期与 UTC 时间
- [ ] **Phase 3.5（后续扩展）**：
  - 接入本地文件读取/检索工具与 **MCP（Model Context Protocol）** Client 支持

---

### Phase 4（V0.4）：大文本性能与极致体验打磨
- [ ] **虚拟滚动与增量渲染缓存**：
  - 按消息块缓存按当前视口宽度折行后的 `Vec<Line>`，仅增量重算流式中的最后一条消息，支撑上万行超长对话零卡顿
- [ ] **代码语法高亮增强**：接入 `syntect` 或 `tree-sitter-highlight`，提供一键复制代码块（`OSC 52` 剪贴板）
- [ ] **检索与管理**：全局/单对话搜索（`/`）、Topic 置顶/分组、导出为 Markdown
- [ ] **模型与成本管理**：多 Profile 切换（如 OpenAI / DeepSeek / 本地 Ollama 一键切换）、Token 用量统计

---

## 三、目录结构规划（V0.1）

```text
tChat/
├── Cargo.toml
├── config.example.toml
├── README.md
├── docs/
│   └── plan.md
└── src/
    ├── main.rs        # 终端初始化、panic hook、tokio 主事件循环
    ├── config.rs      # 配置文件读写与环境变量覆盖
    ├── model.rs       # Topic / Message / Role 数据结构
    ├── storage.rs     # 本地 JSON 持久化
    ├── llm.rs         # OpenAI-compatible 流式 SSE 客户端
    ├── markdown.rs    # Markdown 解析 + CJK 宽字符折行渲染
    ├── app.rs         # 应用状态机、快捷键、鼠标、弹窗、输入编辑
    └── ui.rs          # Ratatui 界面绘制（ChatGPT 风格双栏布局）
```
