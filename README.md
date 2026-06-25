# API 用量监控 / LLM Usage Monitor

多厂商大模型 API **用量 / 余额 / 限额**监控的 Windows 桌面应用。系统托盘常驻，后台自动轮询，一键查看各家用量、剩余额度和趋势，API key 经 Windows 凭据管理器加密存储。

> 产品名：`API 用量监控` · 版本：`0.1.0` · 平台：Windows 10/11

---

## ✨ 功能特性

- **多厂商聚合**：一个面板查看 8 家大模型厂商的用量与余额，无需逐个登录后台
- **后台自动刷新**：托盘常驻，按厂商独立间隔轮询（OAuth 类默认 5 分钟 / 余额类默认 10 分钟），可在设置中调整
- **限额可视化**：ECharts 环形进度图展示「5 小时会话 / 周窗口」剩余限额，绿/红阈值直观提示
- **趋势追踪**：磁盘缓存历史快照（JSONL），驱动每日 Token 消耗趋势图
- **安全存储**：API key 通过 Windows 凭据管理器（DPAPI）加密保存，磁盘不留明文
- **OAuth 免填 key**：Claude / Codex 直接复用官方 CLI 登录态，自动刷新 token
- **离线容错**：请求失败时回退最近一次缓存（标记为 Stale），面板始终有数据
- **轻量原生**：Tauri 2 + Rust 后端，安装包小、内存占用低，单实例运行
- **明暗双主题**：跟随系统或手动切换，桌面工具风格

---

## 🖥️ 支持厂商

| 厂商 | 数据来源 | 展示内容 | 凭证方式 |
|---|---|---|---|
| **Claude** (Anthropic) | `api.anthropic.com/api/oauth/usage` | 5 小时会话 / 7 天用量百分比 | 读取 Claude Code CLI 登录态（`~/.claude/.credentials.json`），自动刷新 token |
| **OpenAI Codex** | `chatgpt.com/backend-api/wham/usage` | 5 小时 / 周窗口百分比、credits | 读取 Codex CLI 登录态（`~/.codex/auth.json`） |
| **OpenRouter** | `/api/v1/credits` + `/api/v1/key` | 剩余额度、累计消耗、key 限额 | API key（Bearer） |
| **DeepSeek** | `/user/balance` | 总余额 / 赠送额度 / 充值额度 | API key（Bearer） |
| **智谱 / Z.AI (GLM)** | `open.bigmodel.cn`（国内）/ `api.z.ai`（海外） | 5h / 周剩余限额（实验性） | 对应平台 API Key（两端不通用） |
| **MiniMax** | `/v1/api/openplatform/coding_plan/remains` | 各模型区间 / 周用量百分比 | API key（Bearer），国内/海外域名可配 |
| **Kimi** | `https://api.kimi.com/coding/v1/usages` | 5h / 周剩余限额 | Kimi Coding Plan key（`sk-kimi-...`） |
| **Gemini** (Google) | Generative Language API | 用量 / 限额 | API key（Bearer） |

---

## 📥 下载安装

### 方式一：安装包（推荐）

从 [Releases 页面](../../releases) 下载最新版安装包：

- `API-Usage-Monitor_0.1.0_x64-setup.exe` — NSIS 安装程序，双击安装，自动注册开始菜单快捷方式

安装后从开始菜单搜索「**API 用量监控**」即可启动，应用会驻留系统托盘。

### 方式二：便携版

- `LLM-Usage-Monitor-portable.exe` — 免安装，下载后直接双击运行，适合 U 盘携带 / 临时使用

> 便携版配置与凭据仍写入 `%APPDATA%\LLMUsageMonitor\`，与安装版互不冲突。

### 首次使用

1. 启动后从系统托盘图标右键 → **显示主窗口**
2. 点击右上角 **设置** ⚙️
3. 按厂商填入 API key（OAuth 类需先通过官方 CLI `claude` / `codex` 登录）
4. 关闭设置，面板自动开始轮询并展示数据

---

## 🛠️ 从源码构建

### 环境要求

- [Node.js](https://nodejs.org/) ≥ 18
- [Rust](https://www.rust-lang.org/) stable（≥ 1.77）
- MSVC C++ 构建工具（Visual Studio Build Tools）
- WebView2 Runtime（Windows 10/11 通常预装）

### 开发

```bash
npm install          # 安装前端依赖
npm run tauri dev    # 开发模式（前端热重载 + Rust 增量编译）
```

### 打包

```bash
npm run tauri build  # 生成 NSIS 安装包与可执行文件
```

产物位置：

- 安装包：`src-tauri/target/release/bundle/nsis/*.exe`
- 可执行文件：`src-tauri/target/release/llm-usage-monitor.exe`

---

## 🏗️ 架构

技术栈：**Tauri 2** + **React 18** + **TypeScript** + **Rust**，图表用 ECharts，状态管理用 zustand。

```
src-tauri/src/
  models.rs        # 统一数据结构 UsageSnapshot / Metric / Vendor
  config.rs        # 应用配置（%APPDATA%\LLMUsageMonitor\config.json）
  secrets.rs       # keyring 封装（API key 存 Windows 凭据管理器）
  cache.rs         # 磁盘缓存 + 历史快照（JSONL，驱动趋势图）
  scheduler.rs     # tokio 后台轮询，按厂商独立间隔，emit 事件到前端
  providers/       # 8 家厂商实现，统一 Provider trait
  lib.rs           # Tauri 命令注册 + 系统托盘 + 单实例

src/               # React 前端
  components/      # VendorCard / Charts / SettingsPanel / Logo / SortModal
  store.ts         # zustand 全局状态
  tauri-bridge.ts  # invoke 命令 + 事件监听封装
```

### 数据流

1. 后台调度器按各厂商间隔轮询 → `Provider.fetch()` → 标准化 `UsageSnapshot`
2. 成功快照写磁盘缓存 + 历史快照；失败时回退缓存（标记 Stale）
3. 通过 Tauri 事件 `usage-update` 推送前端
4. 前端 `VendorCard` 渲染 logo + 数字 + ECharts 图表

---

## ⚙️ 配置说明

- **OAuth 类（Claude / Codex）**：需先通过官方 CLI 登录（`claude` / `codex`），应用只读其登录态，仅刷新 token 时回写 credentials 文件（保留未知字段）
- **API key 类**：在设置面板填入，保存到 Windows 凭据管理器，磁盘不留明文
- **MiniMax**：可选国内（`minimaxi.com`）或海外（`minimax.io`）域名
- **智谱 / Z.AI**：可选国内（`open.bigmodel.cn`）或海外（`api.z.ai`）平台；账号与 API Key 不通用
- 刷新间隔默认 5 分钟（OAuth）/ 10 分钟（余额类），可在设置中调整
- 配置文件位置：`%APPDATA%\LLMUsageMonitor\config.json`

---

## 📝 备注

- Anthropic / OpenAI 的 OAuth 端点为 CLI 内部使用，非公开文档，可能随版本变化
- Z.AI 端点为逆向所得，标注为「实验性」
- 应用只读登录态，仅刷新 token 时回写 credentials 文件（保留未知字段）

---

## 📄 许可证

本项目仅供学习与个人使用。各厂商 API 的使用须遵守对应平台的服务条款。
