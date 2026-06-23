# LLM Usage Monitor

多厂商大模型 API 用量 / 余额 / 限额监控的 Windows 桌面应用。系统托盘常驻，一键查看各家用量。

## 支持厂商

| 厂商 | 数据来源 | 展示内容 | 凭证方式 |
|---|---|---|---|
| **Claude** (Anthropic) | OAuth 用量端点 `api.anthropic.com/api/oauth/usage` | 5小时会话 / 7天用量百分比 | 读取 Claude Code CLI 登录态（`~/.claude/.credentials.json`），自动刷新 token |
| **OpenAI Codex** | `chatgpt.com/backend-api/wham/usage` | 5小时 / 周窗口百分比、credits | 读取 Codex CLI 登录态（`~/.codex/auth.json`） |
| **OpenRouter** | `/api/v1/credits` + `/api/v1/key` | 剩余额度、累计消耗、key 限额 | API key（Bearer） |
| **DeepSeek** | `/user/balance` | 总余额 / 赠送额度 / 充值额度 | API key（Bearer） |
| **Z.AI (GLM)** | `api.z.ai/api/monitor/usage/quota/limit` | 5小时会话 / 周用量百分比（实验性） | API key（Bearer） |
| **MiniMax** | `/v1/api/openplatform/coding_plan/remains` | 各模型区间 / 周用量百分比 | API key（Bearer），国内/海外域名可配 |
| **Kimi (Moonshot)** | `/v1/users/me/balance` | 账户余额 | API key（Bearer） |

## 技术栈

- **Tauri 2** + **React 18** + **TypeScript** + **Rust**
- 图表：ECharts（环形进度 + 面积趋势线）
- API key 存储：Windows 凭据管理器（DPAPI 加密，经 `keyring` crate）
- 系统托盘 + 单实例 + 无边框窗口

## 开发

```bash
npm install          # 安装前端依赖
npm run tauri dev    # 开发模式（热重载）
```

环境要求：Node.js、Rust（stable）、MSVC C++ 构建工具、WebView2（Win10/11 预装）。

## 打包

```bash
npm run tauri build  # 生成 NSIS 安装包
```

产物位于 `src-tauri/target/release/bundle/nsis/`。

## 架构

```
src-tauri/src/
  models.rs        # 统一数据结构 UsageSnapshot / Metric / Vendor
  config.rs        # 应用配置（%APPDATA%\LLMUsageMonitor\config.json）
  secrets.rs       # keyring 封装（API key 存 Windows 凭据管理器）
  cache.rs         # 磁盘缓存 + 历史快照（JSONL，驱动趋势图）
  scheduler.rs     # tokio 后台轮询，按厂商独立间隔，emit 事件到前端
  providers/       # 7 家厂商实现，统一 Provider trait
  lib.rs           # Tauri 命令注册 + 系统托盘 + 单实例

src/               # React 前端
  components/      # VendorCard / Charts / SettingsPanel / Logo
  store.ts         # zustand 全局状态
  tauri-bridge.ts  # invoke 命令 + 事件监听封装
```

### 数据流

1. 后台调度器按各厂商间隔轮询 → Provider.fetch() → 标准化 `UsageSnapshot`
2. 成功快照写磁盘缓存 + 历史快照；失败时回退缓存（标记 Stale）
3. 通过 Tauri 事件 `usage-update` 推送前端
4. 前端 VendorCard 渲染 logo + 数字 + ECharts 图表

## 配置说明

- **OAuth 类（Claude / Codex）**：需先通过官方 CLI 登录（`claude` / `codex`），应用只读其登录态
- **API key 类**：在设置面板填入，保存到 Windows 凭据管理器，磁盘不留明文
- **MiniMax**：可选国内（minimaxi.com）或海外（minimax.io）域名
- 刷新间隔默认 5 分钟（OAuth）/ 10 分钟（余额类），可在设置中调整

## 备注

- Anthropic / OpenAI 的 OAuth 端点为 CLI 内部使用，非公开文档，可能随版本变化
- Z.AI 端点为逆向所得，标注为"实验性"
- 应用只读登录态，仅刷新 token 时回写 credentials 文件（保留未知字段）
