# Tako Switch

跨平台（macOS + Windows）AI 桌面客户端一键配置器与内置 **Tako 超级 MCP** 宿主（基于 Tauri v2 + Rust + React 构建）。

[官网与一键下载](https://tako.shiroha.tech/tako-switch) · [详细配置指南](https://tako.shiroha.tech/docs/desktop/tako-switch) · [GitHub Releases](https://github.com/tako-dev/tako-switch/releases/latest) · [反馈 Bug / 功能建议](https://github.com/tako-dev/tako-switch/issues) · Agent 开发规范见 [`AGENTS.md`](./AGENTS.md)

---

## 下载与安装（Download & Install）

| 平台 | 安装包 | 系统要求 | 签名与安装说明 |
|---|---|---|---|
| **macOS (Apple Silicon)** | `Tako-Switch_<version>_darwin-arm64.dmg` | macOS 14 或更高，M1–M4 | Apple Developer ID 签名与 Apple 公证；打开 `.dmg` 拖入「应用程序」即可 |
| **macOS (Intel)** | `Tako-Switch_<version>_darwin-x64.dmg` | macOS 14 或更高，x86_64 | Apple Developer ID 签名与 Apple 公证；打开 `.dmg` 拖入「应用程序」即可 |
| **Windows (x64)** | `Tako-Switch_<version>_windows-x64-setup.exe` | Windows 10/11 64 位 | 首次启动若遇 Windows SmartScreen 提示，点「更多信息 → 仍要运行」 |

- **自更新加速**：客户端内置 `tauri-plugin-updater`（Ed25519 minisign 签名校验），优先从阿里云上海 OSS 镜像检查并拉取更新，异常时自动无感回退 GitHub Releases。
- **单版本保留策略**：为控制分发与存储成本，上海 OSS 与 GitHub Releases 的 `v2.*` 版本仅保留最新一版发布包。

---

## 三步快速开始（Quick Start）

1. **登录账号**：打开 Tako Switch，点击右上角 **「登录」** 拉起浏览器完成 OAuth PKCE 一键授权（也支持在设置中直接粘贴 `cr_` 开头的 Tako API Key）。
2. **安装或接管客户端**：在客户端列表中点击 **「一键安装」**（直接从官方无墙源下载并安装缺失的桌面客户端，带实时进度），或将已安装的客户端从 **「官方」** 一键切换到 **「Tako」**。
3. **按需筛选模型与随时切回**：点击客户端行右侧的 **「模型」** 按钮，可按 **7 日实付均价** 与 **平均吞吐 / 延迟** 挑选展示模型；随时点回 **「官方」** 即可一键无损还原原厂直连状态。

---

## 按模型设置最大上下文长度

在「通用设置 → 最大上下文长度」中展开「按模型单独配置」。可为 Codex、Claude 或其他模型批量设置，也可搜索模型单独指定。单模型设置优先于系列，系列优先于全局；全局选择自动时使用服务端推荐值。移除单模型覆盖或选择「跟随全局」即可恢复继承。

设置同步至 Claude、Codex 和 WorkBuddy，并按模型和平台上限自动适配。Claude 的自动压缩阈值最低为 100K，低于此值的上下文设置仍会用于模型目录。超过 400K 可能显著增加用量与响应时间。

## 四大托管客户端与无损隔离机制（Managed Clients）

Tako Switch 在每次写入前都会自动备份原配置至 `~/.tako/switch/backups/`，并针对每个客户端采用最稳妥的无损隔离策略：

| 客户端 | 托管内容 | 隔离与安全保障 | 切回「官方 / 独立」行为 |
|---|---|---|---|
| **DSH Tako** (`tech.shiroha.dsh-tako`) | 一键从上海 OSS / GitHub 安装升级，并同步当前 Tako API Key 至 `~/.dsh-tako/.credentials.yaml`（严格保持 `0600` 权限，装完即用） | 原生内置完整 Tako 模型与联网工具，无需占用本地网关端口；保留原有 `records` 与其他密钥条目 | 恢复备份或清理同步写入的 `TAKO_API_KEY`，改回在 DSH Tako 内独立登录 |
| **Claude Desktop** (`com.anthropic.claudefordesktop`) | 启用官方原生 `Claude-3p` 隔离配置槽、本地 `/claude` 网关与受管 `stdio` MCP 工具策略 | 与 `1p` 官方个人登录槽完全物理隔离，零重登、不触碰官方对话历史 | 关闭 3p 网关接管并原样恢复备份 |
| **Codex Desktop** (`com.openai.codex` / `OpenAI.Codex`) | 无损编辑 `~/.codex/config.toml`、本地 `/codex` 网关、动态模型目录与预授权 MCP | 保留用户其他 TOML 配置段；自动暂存官方 `auth.json` 实现免登录直进（设置中可选保留官方登录） | 从 `~/.tako/switch/backups/` 原样还原配置与官方登录态 |
| **Google Antigravity** (`com.google.antigravity`) | 用户态环境变量注入（macOS LaunchAgent / Windows `HKCU\Environment`，固定 `WIRE_PROTOCOL=genai`）、推理档位展开与 `~/.gemini/config/mcp_config.json` | 零 root 权限修改系统；支持在设置中单独指定 Antigravity 专用 Key 覆盖主 Key | 清理用户态网关环境变量并还原备份配置 |

- **三端无损简体中文增强（`preferChineseUi`）**：在「设置」中默认开启，按客户端无损注入中文界面与中文回复偏好——支持 **Codex Desktop** 跨平台界面本地化（`localeOverride`）与受管 `AGENTS.md` 规则块、**Claude Desktop** 系统菜单（macOS `AppleLanguages`）与中文交互指令、**Google Antigravity** 界面语言与受管规则块；关闭该开关或切回「官方」模式时，自动按备份原样清理还原，不触碰任何第三方客户端二进制包。

---

## 与 CC Switch 等第三方配置切换器共存（Coexistence）

Tako Switch 与 **CC Switch** 等切换器会读写同一批 Claude Code / Codex 配置文件（`~/.claude/settings.json`、`~/.codex/config.toml`、`~/.codex/auth.json`），但 Tako Switch 采用**按键快照 + 只还原自有字段**的非破坏性策略：

- **接管前按 key 快照**：写入 `ANTHROPIC_BASE_URL` / `ANTHROPIC_AUTH_TOKEN` / `ANTHROPIC_MODEL`，以及 Codex 的 `model_provider` / `model` / `openai_base_url` / `model_catalog_json` 之前，先把原值（含“原本不存在”）记录到 `~/.tako/switch/backups/` 的独立快照；每次重新接管都会刷新为最新的第三方配置，不会停留在首次备份。
- **切回「官方」只还 Tako 自己的账**：仅当磁盘上的值仍是 Tako 写入的值时才还原/移除；如果 CC Switch 或你本人已经改写了这些字段，Tako 绝不覆盖。CC Switch 写入的 provider、成品号 Key 与官方登录态都会保留。
- **不碰 CC Switch 自己的数据目录**：Tako Switch 不读写 `~/.cc-switch/`，也不会覆盖 CC Switch 的 provider 数据库或备份。
- **检测到共存会提示**：客户端「诊断」会额外提示已检测到 CC Switch；建议同一时刻只让一方处于接管状态，切换前可先在 Tako Switch 点「官方」再操作 CC Switch，或直接在 CC Switch 切换（Tako Switch 会把配置识别为官方并停止托管）。
- **已经冲突怎么恢复**：在 Tako Switch 将对应客户端切回「官方」即可还原 Tako 接管前的值；CC Switch 自身也会在 `~/.cc-switch/backups/live-first-write/` 保留首次改写前的原始配置。

### 手动接入 Tako 的 Base URL（`/v1` 规则）

在 CC Switch 或任意第三方工具中手动填写 Tako 地址时，请按协议区分是否带 `/v1`：

| 客户端 / 协议 | 填写字段 | Tako 云端直连地址 | Tako Switch 本地网关地址 |
|---|---|---|---|
| **Claude Code**（Anthropic Messages） | `ANTHROPIC_BASE_URL` | `https://tako.shiroha.tech`（**不要带 `/v1`**） | `http://127.0.0.1:18419/claude-code`（**不要带 `/v1`**） |
| **Codex / OpenAI 兼容**（Responses / Chat Completions） | `base_url` / `OPENAI_BASE_URL` | `https://tako.shiroha.tech/v1`（**必须带 `/v1`**） | 全托管 `http://127.0.0.1:18419/codex-managed/v1`；融合 `http://127.0.0.1:18419/codex/v1`（均带 `/v1`） |

> 第三方工具卡片上的「连通性检查」通常只探测域名是否可达，不校验真实路由；Codex / OpenAI 兼容地址漏写 `/v1` 时可能显示“连通成功”，但真正发起对话会返回 404 或报错。Claude Code 的 Anthropic 协议会自动追加 `/v1/messages`，因此 `ANTHROPIC_BASE_URL` 反而不能带 `/v1`。

---

## 内置本地统一网关与 6 合 1 Tako 超级 MCP

- **本地统一网关（`http://127.0.0.1:18419`）**：随应用自动托管运行，为三端桌面客户端提供本地代理路由（`/claude`、`/codex` 及 Gemini 协议适配）、动态模型目录、推理档位展开与用量/额度查询支撑。
- **内置 Rust `stdio` MCP 服务器（`tako-switch mcp-server`）**：每次 `tools/list` 与 `tools/call` 均动态读取 `~/.tako/switch/auth.json` 与 `~/.tako/switch/state.json`，在 Tako Switch 设置中开关工具后立即生效，无需重装 MCP。
- **内联实景剧场（零扣费交互）与现场试跑（Live Playground）**：主界面下方内置 5 合 1 超级 MCP 剧场——「效果演示」模式使用本地内置 WebP / H.264 MP4 / 冰糖 MP3 实景素材，无需登录或扣费即可对比生图效果、首尾帧动态视频、多情绪真声试听、联网溯源引用与外脑会诊；登录或填入 API Key 后可切换至「现场试跑」模式，直接通过 `run_mcp_live_demo` 实时调用多模态工具并内联预览结果（视频轮询超时支持保留 `taskId` 一键断点续查，绝不重复扣费）。

| 工具名 | 能力说明 | 默认后端 / 模型 |
|---|---|---|
| `tako_web_search` | 实时联网搜索，返回结构化摘要与可点击引用来源 | DeepSeek / Grok |
| `tako_generate_image` | 文生图与参考图编辑，支持自动保存生成图片；传入 `models` 可多模型并行出图对比 | `gpt-image-2.6-sunburst` |
| `tako_generate_video` | 文生视频与图生视频，支持异步轮询与 MP4 下载 | `grok-imagine-video-1.5` (480p) |
| `tako_generate_audio` | 多语种高表现力语音合成（TTS，默认「冰糖」音色，支持声音设计与克隆）与音频转写（ASR） | `mimo-v2.5-tts`（冰糖）/ `speech_tts` / `speech_asr` |
| `tako_consult` | 向外部专家模型咨询疑难推理、获取第二意见，或附带截图做视觉核验（`images`：本地图片路径 / https URL / data URL） | `gpt-6.2-sol`（可配置；带图且模型不支持视觉时自动改用视觉模型） |
| `tako_account_status` | 实时查询当前 Tako 账号余额、所属分组与速率限制 | Live quota API |

---

## 本地目录结构与隐私安全

首页提供独立的[通用扩展中心](./docs/extensions-hub.md)，用于管理 Claude、Codex 和 Antigravity 的第三方 MCP、[Skills 技能主副本](./docs/skills-hub.md)、插件与提示词预设。扫描会自动收编历史配置，三端开关全部关闭后仍保留中心记录与技能主副本；提示词预设与汉化托管块独立共存。

Tako Switch 的所有配置均保存在用户主目录的独立子目录下，与 `tako-cli`（`~/.tako/config.json`）**完全隔离，互不覆盖**：

| 路径 | 用途 |
|---|---|
| `~/.tako/switch/auth.json` | 当前登录态与 Tako API Key（支持 OAuth PKCE 或手动导入） |
| `~/.tako/switch/device-id` | 本机唯一设备指纹，保障多机同时登录互不顶号、同机重登幂等更新 |
| `~/.tako/switch/state.json` | 网关地址、客户端切换模式、MCP 工具开关与各客户端模型筛选策略 |
| `~/.tako/switch/backups/<app>/` | 首次写入前的原始配置文件与官方登录态快照，用于无损恢复 |
| `~/.tako/switch/manifest-cache.json` | 托管桌面客户端安装包清单本地缓存 |
| `~/.tako/switch/extensions/mcp.json` | 通用 MCP 中心记录、三端开关与参数差异 |
| `~/.tako/switch/extensions/prompts.json` | 三端提示词预设及启用状态 |

> **上游安装包清单同步**：仓库内 [`manifest/manifest.json`](./manifest/manifest.json) 由 GitHub Actions 每 6 小时自动同步三端官方无墙源链接（仅几十 KB 的文本清单）；用户一键安装客户端时，3–4 GB 的第三方原厂安装包直接从官方 CDN 拉取，不经第三方中转。

---

## 故障排查与反馈 Issue

1. **行内一键诊断**：点击客户端行内的 **「诊断」** 按钮，可自动检查客户端安装路径、配置文件写入状态、MCP 注入与本地网关监听。
2. **检查本地网关健康度**：在终端或浏览器访问 `http://127.0.0.1:18419/__tako_proxy_health`，确认网关进程正常响应。
3. **卸载后自启注册项清理**：开启过「开机自动启动」后卸载应用，旧版本可能在系统中残留登录自启注册项（Windows 新版安装包已内置卸载钩子自动清理，macOS / Linux 及历史版本需手工删除）：
   - **Windows**：用 `regedit` 删除注册表值 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 与 `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run` 下的 `Tako Switch` 值，或在管理员 PowerShell 执行：
     ```powershell
     Remove-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Name "Tako Switch" -ErrorAction SilentlyContinue
     Remove-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" -Name "Tako Switch" -ErrorAction SilentlyContinue
     ```
   - **macOS**：删除 `~/Library/LaunchAgents/Tako Switch.plist`（可先执行 `launchctl unload ~/Library/LaunchAgents/"Tako Switch.plist"` 或直接重新登录生效）。
   - **Linux**：删除 `~/.config/autostart/Tako Switch.desktop`。
4. **提交反馈**：前往 [GitHub Issues](https://github.com/tako-dev/tako-switch/issues) 时请附上系统版本、Tako Switch 版本号、目标客户端与复现步骤。**请勿在 Issue 中粘贴任何真实的 `cr_` API Key、`auth.json` 内容或个人凭据**。

---

## 本地开发构建（Contributing）

环境要求：`Node.js >= 22`、`Rust stable`、`Python >= 3.12`。

```bash
# 安装前端依赖并执行类型检查与生产构建
npm install
npm run typecheck && npm run build

# 运行 Rust 单元测试与 Clippy 严格检查
cargo test --manifest-path src-tauri/Cargo.toml
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings

# 运行清单同步脚本单测
python3 -m unittest -v scripts/test_sync_manifest.py

# 启动 Tauri 桌面热重载开发模式
npx tauri dev
```

面向 AI Coding Agent 的架构细节、适配器不变量、进程边界与发版规范，请参阅 [`AGENTS.md`](./AGENTS.md)（与 [`CLAUDE.md`](./CLAUDE.md) 内容一致）。
