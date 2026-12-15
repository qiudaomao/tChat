# tChat

基于 **Rust + Ratatui** 的终端 AI 对话工具，采用类 ChatGPT 的「左侧 Topics + 右侧聊天记录」双栏布局，支持接入任意 **OpenAI-compatible** 接口（OpenAI / DeepSeek / OpenRouter / Ollama / vLLM / NewAPI 等）。

完整迭代计划（包含 Kitty Graphics 嵌图、借鉴 `presenterm` 的 Markdown 富媒体管线、以及工具调用）见 [docs/plan.md](docs/plan.md)。

## 安装与更新

### 一键安装预编译二进制（macOS / Linux）

```bash
curl -fsSL https://raw.githubusercontent.com/qiudaomao/tChat/main/install.sh | bash
```

### 从 GitHub 自动更新

```bash
# 命令行直接检查并就地更新到最新 GitHub Release
tchat update

# 仅检查是否有新版本
tchat check-update
```

> 在 TUI 对话中也可输入 `/update` 或直接点击顶部出现的 **`[ ⬆ vX.Y.Z ]`** 按钮完成更新。

### 从源码运行

```bash
cargo run
```

### 配置方式（任选其一）

1. **应用内配置（推荐）**：启动后直接点击右上角或底部的 **`[ ⚙ Config ]`** 按钮（或按 `Ctrl+P` / 输入 `/config`），填写 `base_url`、`api_key`，然后点击 **`[ ▾ Fetch & Pick ]`**（或顶部 **`[ ▾ Select Model ]`** / `/model`）自动从 `/models` 拉取并筛选选择模型，最后保存至 `~/.config/tchat/config.toml`。
2. **配置文件**：参考 [config.example.toml](config.example.toml)，复制到 `~/.config/tchat/config.toml` 或当前目录 `./config.toml`。
3. **环境变量**：
   ```bash
   export OPENAI_BASE_URL="https://api.openai.com/v1"
   export OPENAI_API_KEY="sk-..."
   export OPENAI_MODEL="gpt-4o-mini"
   # 或使用 TCHAT_BASE_URL / TCHAT_API_KEY / TCHAT_MODEL 覆盖
   ```

## 快捷键

| 快捷键 | 说明 |
| :--- | :--- |
| `Enter` | 发送消息（输入区） / 切回输入区（Sidebar / Chat） |
| `Alt+Enter` / `Ctrl+J` | 输入区换行 |
| `Esc` / `Ctrl+C` | 中断当前流式输出 |
| 点击 `[ ☾ / ☀ ]` / `/theme auto\|light\|dark` | 切换明暗主题（默认 `auto`，启动时自动探测终端背景明暗） |
| 点击 `[ 🛠 Tools ]` / `/tools` | 开关工具调用（内置 `web_search`、`fetch_url`、`current_time`） |
| `/approval` / `t`（Chat 焦点） | 开关工具审批弹窗 / 展开或折叠工具输出卡片 |
| 鼠标拖选聊天区 | 实时高亮选中并自动复制到剪贴板（`pbcopy` + `OSC 52`，软折行不断行） |
| 点击 `[ ⧉ Copy ]` / `y` / `/copy` | 复制当前选区或最新一条回复 |
| 点击 `[ ▾ Model ]` / `/model` | 从 `/models` 自动拉取、搜索并选择模型 |
| 点击 `[ ⚙ Config ]` / `Ctrl+P` / `/config` | 打开 API 设置弹窗 |
| 点击 `[ 📎 Paste Img ]` / `Ctrl+V` / `/paste` | 读取剪贴板图片作为多模态附件发送 |
| 拖入图片文件 / `/attach <path>` | 附加本地 PNG/JPEG/GIF/WebP 图片（Kitty Graphics 内嵌渲染） |
| `/images` | 开关内嵌 Kitty Graphics 图片渲染 |
| `Shift+Enter` / `Alt+Enter` / `Ctrl+J` / `\`+`Enter` | 输入区换行 |
| 点击 `[ + New Chat ]` / `Ctrl+N` / `/new` | 新建 Topic 对话 |
| 点击 `[ ◧ Sidebar ]` / `Ctrl+B` | 折叠 / 展开左侧 Topics 栏 |
| `Tab` / `Shift+Tab` | 切换焦点（输入区 ↔ 左侧栏 ↔ 聊天区） |
| `j` / `k`、`r`、`d` | Sidebar 内切换、重命名、删除 Topic |
| `j` / `k`、`PgUp` / `PgDn`、`g` / `G` | 滚动聊天记录 / 回顶 / 回底 |
| 点击 `[ ? ]` / `/help` | 帮助弹窗 |
| 点击 `[ ✕ Quit ]` / `Ctrl+Q` | 退出 |

> 同时也支持鼠标点击切换焦点/Topic 以及滚轮滚动。
