# Kine

**Kine** 是一款面向个人与家庭影音库自用的轻量级 **Rust** 私人 PT 影视自动化工具。采用 **Rust（Axum / Tokio / SQLx / SQLite）+ React（Vite / Tailwind CSS / TanStack）** 构建为单一轻量 Docker 容器，常驻内存低于 50 MB，无运行时 Node 依赖，无外部索引中间件。

---

## 核心特性

* **原生多站 PT 引擎与风控保护**
  * 内置 `M-Team API v2` 与声明式 `NexusPHP TOML` 通用引擎（支持热重载自定义模板），完整保留中文副标题、官组、促销（`2xFree` / `Free` / `50%`）与 `H&R` 标记。
  * 「本地 SQLite FTS5 RSS 缓存 + 按需单站限速 IMDb 实查」双层检索策略，降低站方风控。
  * 支持双 HTTP 客户端（直连 / HTTP·SOCKS5 代理）按站点与 TMDB 独立分流，保存即热切换。
* **可解释的硬过滤与加权选种模型**
  * Stage 1 硬过滤（排 H&R、仅限 Free、中字要求、做种下限、体积范围、屏蔽关键词）。
  * Stage 2 多维度打分（分辨率、片源介质、HDR、音轨、偏好官组、促销、做种数、站点权重），完整展示 `ScoreBreakdown` 得分拆解与 VU 刻度条。
* **电影与剧集订阅追更**
  * 基于 TMDB 元数据逐集追踪状态（`Emby 已有` / `已硬链` / `下载中` / `缺失`），Emby 查库防重。
* **Transmission 联动与零拷贝同盘硬链**
  * 支持多台 Transmission JSON-RPC 实例；自动接管带 `kine` 标签或监控目录前缀的手动下载任务。
  * 自动同盘硬链接重命名（带 `[tmdbid=xxx]`）、外挂字幕跟随、Emby 局部刷新；低置信度片名进入待人工确认队列。
* **内置 CookieCloud 服务端 & 静态加密**
  * 内置 `/cookiecloud/*` 路由，支持浏览器 CookieCloud 插件直推（加密算法选 `aes-128-cbc-fixed`，支持 gzip 压缩）或对接外部服务，自动同步 NexusPHP Cookie 并提取 Passkey。
  * 所有站点凭据、API Key 与下载器密码均以 `AES-256-GCM` 加密落盘，管理员密码使用 `Argon2id`。
* **双主题影音控制台**
  * 内置 **暗房精密台（Noir Precision）** 与 **纸墨精密台（Daylight Archive）** 浅/深双主题，支持全局 `⌘K` 快捷搜片与在追片单海报轨。

---

## 内置站点模板

除原生支持的 **M-Team（API v2）** 外，`sites/` 目录内置以下 NexusPHP 声明式模板（也可在 `{KINE_DATA_DIR}/sites/*.toml` 覆盖或扩展，页面一键热重载）：

`audiences` · `chdbits` · `hdchina` · `hdhome` · `hdsky` · `ourbits` · `pterclub` · `springsunday`

---

## 快速部署（Docker / Unraid）

预构建 `linux/amd64` 镜像发布在 GHCR：

```text
ghcr.io/ngtrio/kine:latest
```

### Docker Compose 示例（适用于 Unraid / NAS）

> **同盘硬链接提示**：下载目录与媒体库必须位于**同一文件系统与同一个 Docker 挂载根**下（例如两者同在 `/mnt/user/data` 并统一挂到容器 `/data`），且 Kine 与 Transmission 容器内的路径映射保持字面一致。

```yaml
services:
  kine:
    image: ghcr.io/ngtrio/kine:latest
    container_name: kine
    restart: unless-stopped
    user: "99:100"                         # Unraid 标准 nobody:users；其他 Linux 可按需调整
    ports:
      - "17620:17620"
    environment:
      TZ: Asia/Shanghai
      KINE_DATA_DIR: /config               # SQLite 与加密凭据建议放在 SSD / 缓存盘
      KINE_COOKIE_SECURE: "false"          # 仅通过 HTTPS 反代访问时设为 true
      # KINE_ADMIN_USER: admin
      # KINE_ADMIN_PASSWORD: ""            # 留空则首次打开 Web UI 走初始化向导
    volumes:
      - /mnt/user/appdata/kine:/config     # kine.db、.secret、自定义 sites/*.toml
      - /mnt/user/data:/data               # 与 Transmission 保持一致的下载 + 媒体共享根目录
```

启动后访问 `http://<你的主机IP>:17620` 创建管理员账号，在「系统设置」中配置 TMDB API Key、代理（可选）、Transmission 实例、硬链目录及 Emby 地址即可使用。

---

## 配置参考

支持 `kine.toml` 启动配置与 `KINE_*` 环境变量（优先级：`KINE_*` 环境变量 > `kine.toml` > 内置默认值），完整示例见 [`kine.toml.example`](kine.toml.example)。

| 环境变量 | 说明 | 容器默认值 |
| :--- | :--- | :--- |
| `KINE_LISTEN_ADDR` | HTTP 监听地址 | `0.0.0.0:17620`（裸机默认 `127.0.0.1:17620`） |
| `KINE_DATA_DIR` | SQLite、`.secret` 及自定义站点模板目录 | `/data` |
| `KINE_CONFIG` | 显式指定 `kine.toml` 路径（未设时自动发现） | 自动发现 |
| `KINE_SECRET` | 32 字节十六进制静态加密主密钥（留空自动生成） | 自动生成至 `{data_dir}/.secret` |
| `KINE_COOKIE_SECURE` | 登录 Cookie `Secure` 属性（HTTPS 反代时设为 `true`） | `false` |
| `KINE_ADMIN_USER` | 首次启动自动创建的管理员用户名 | `admin` |
| `KINE_ADMIN_PASSWORD` | 首次启动自动创建的管理员密码（留空走网页向导） | 空 |

---

## 本地开发

环境要求：Rust `1.85+`（Edition 2024）、Node.js `22+`、`pnpm 10+`。

```bash
# 1. 启动后端（默认监听 127.0.0.1:17620）
cargo run

# 2. 启动前端开发服务器（代理 /api 与 /cookiecloud 到 127.0.0.1:17620）
cd web
pnpm install
pnpm dev

# 运行后端测试 / 构建前端生产产物
cargo test
pnpm --dir web build
```

---

## License

本项目基于 [Apache License 2.0](LICENSE) 开源。
