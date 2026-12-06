# Cloudflare Free 边缘 AI 渲染方案（零无头浏览器、零爬虫库维护）

本目录提供一套专为 **Cloudflare Free 免费套餐** 设计的边缘适配方案，将 LightSNS 原生 CSR 路由（`/`、`/article/{slug}`、`/words/{slug}`）与 `geo-article` 插件的 `/llms.txt`、`/md/...`、`/json/...` 桥接起来：

- **真人浏览器 & Googlebot / Bingbot**：零改动透传原站 CSR 页面（杜绝 Google Cloaking 风险，不增加真人 HTML 体积）。
- **带 `Accept: text/markdown` 的 AI Agent（Claude Code / Codex / Cursor 等）**：直接在原帖 URL 返回完整 Markdown + `X-Markdown-Tokens`。
- **Cloudflare 官方验真 AI 爬虫（`AI Crawler` / `AI Search` / `AI Assistant`）**：自动复用 Cloudflare 官方 `cf.verified_bot_category`（免自己维护爬虫 UA 特征库、防 UA 伪造），在边缘拉取 `/json/{type}/{slug}?comments=1` 渲染出**内容等价的完整语义 HTML5 + 完整 JSON-LD（含 `articleBody`）+ 公开评论**，并在边缘缓存 5 分钟。
- **伪装 Chrome UA 且不跑 JS 的无授权采集器**：无特殊头且非官方验真爬虫，直接透传撞在 CSR 空壳上。
- **付费 / 登录可见 / 评论解锁 / 私密帖**：插件实时 7 层校验返回 `404`，Worker 自动回退原站 HTML，**绝对零泄露**。

---

## ⚠️ 重要前置：先看你是不是「Cloudflare for SaaS 优选 IP」

- **如果你的论坛域名（如 `forum.example.com`）在 DNS 里是橙云（已代理）**：直接按下面「方式一：普通小黄云代理」配在论坛域名所在 Zone 即可。
- **如果你的论坛域名（如 `forum.example.com`）是灰云（仅 DNS）且 CNAME 指向了 SaaS 优选域名（例如 `forum.example.com CNAME saas.example.net 仅 DNS`）**：
  - **`forum.example.com` 这个 Zone 下配的任何 Transform Rules、WAF、AI Crawl Control、Workers Routes 都不会生效！**
  - 流量进入优选 IP 后，是由 **在 `SSL/TLS → Custom Hostnames` 里添加了自定义主机名 `forum.example.com` 的那个「SaaS 主域名 Zone」** 接管的！
  - 请直接按下面 **「方式二：Cloudflare for SaaS 优选专用步骤」**，全部配置在 **SaaS 主域名所在的 Zone** 里！

---

## 方式一：普通小黄云代理部署步骤（约 5 分钟）

> 以下以 `forum.example.com` 为例，部署时替换为你的论坛域名。

### 第 1 步：确认 AI Crawl Control 未误拦截

进入 Cloudflare 后台 → 选择 `forum.example.com` → **Security → Bots / AI Crawl Control**：
- 确保没有把 `AI Search`（`OAI-SearchBot`、`PerplexityBot` 等）和 `AI Assistant`（`ChatGPT-User`、`Claude-User`、`Perplexity-User` 等）设为 Block；
- 如果也允许大模型训练收录，一并放行 `AI Crawler`（`GPTBot`、`ClaudeBot` 等）。

### 第 2 步（可选双保险）：配置 2 条 Transform Rules（Worker 已原生直读 `request.cf.verifiedBotCategory`）

> 💡 Worker 默认直接读取 Cloudflare 运行时自带的 `request.cf.verifiedBotCategory`（Free 套餐实测已可用），**不配 Transform Rules 也能正常工作**。如需双保险（或兼容特殊环境），可在 **Rules → Transform Rules → Modify Request Header** 按顺序创建 2 条规则：

1. **规则 1：`Strip External Bot Category Header`**（必须排第 1，防止外部伪造该请求头）
   - **When incoming requests match**：`All incoming requests`
   - **Action**：`Remove` → Header name：`X-Geo-Bot-Category`
2. **规则 2：`Tag Verified AI Bots`**
   - **When incoming requests match** → **Edit expression**：
     ```text
     (cf.verified_bot_category in {"AI Crawler" "AI Search" "AI Assistant"})
     ```
   - **Action**：`Set dynamic` → Header name：`X-Geo-Bot-Category` → Value：`cf.verified_bot_category`

> `Search Engine Crawler`（含 Googlebot / Bingbot）刻意不放进来，确保 Googlebot 与真人收到字节级一致响应，零 Cloaking 风险。

### 第 3 步：部署 Worker 脚本

1. 进入 Cloudflare 左侧 **Workers & Pages → Create → Create Worker**，命名为 `lightsns-geo-edge`；
2. 点击 **Edit code**，将 [`worker.js`](./worker.js) 全部粘贴进去并 **Deploy**；
3. 进入该 Worker 的 **Settings → Variables and Secrets**，按需配置：
   - `SITE_NAME`（Plaintext，可选）：站点名称兜底值（升级插件至 `v1.2.1` 后会自动从 `/json/...` 读取）
   - `INCLUDE_COMMENTS`（Plaintext，默认 `1`）：`1` 附带公开已过审评论，`0` 不附带
   - `CACHE_TTL_SECONDS`（Plaintext，默认 `300`）：边缘缓存秒数（仅对 AI 变体生效）
   - `DEBUG_PREVIEW_TOKEN`（**Secret**，建议设随机字符串）：用于本地 `curl` 预览 AI 爬虫看到的完整 HTML

### 第 4 步：精准绑定 3 条 Workers Routes（保护 Free 版 10 万次/天额度）

进入 `forum.example.com` → **Workers Routes → Add route**，**千万不要绑 `forum.example.com/*`**，只绑这 3 条（静态图、JS/CSS、`/api/*`、`/md/*`、`/json/*` 全绕过 Worker，0 额度消耗）：

| Route | Worker |
| :--- | :--- |
| `forum.example.com/` | `lightsns-geo-edge` |
| `forum.example.com/article/*` | `lightsns-geo-edge` |
| `forum.example.com/words/*` | `lightsns-geo-edge` |

---

## 方式二：Cloudflare for SaaS 优选 IP 专用步骤（重点！）

适用架构：`forum.example.com`（**灰云 · 仅 DNS**）`CNAME` → 优选域名（如 `saas.example.net`）→ 你的 **SaaS 主域 Zone**（在其 `SSL/TLS → Custom Hostnames` 中绑定了 `forum.example.com` 与回退源）。

**核心原则：论坛域名 Zone 保持灰云 CNAME 不动，以下所有操作全部做在「SaaS 主域 Zone」里！**

### 第 1 步：在「SaaS 主域 Zone」检查 AI Crawl Control
进入 **SaaS 主域 Zone** → **Security → Bots / AI Crawl Control**，确认放行 `AI Search`、`AI Assistant`（以及按需放行 `AI Crawler`）。

### 第 2 步（可选双保险）：在「SaaS 主域 Zone」配置 2 条 Transform Rules
> 💡 Worker 已原生直读 `request.cf.verifiedBotCategory`，此步为可选双保险；如配置，请进入 **SaaS 主域 Zone** → **Rules → Transform Rules → Modify Request Header**，**按顺序**创建：

1. **规则 1：`Strip External Bot Category Header`**（排第 1）
   - **When incoming requests match**：`All incoming requests`
   - **Action**：`Remove` → Header name：`X-Geo-Bot-Category`
2. **规则 2：`Tag Verified AI Bots`**（加上 `http.host eq "forum.example.com"`，不影响同 SaaS Zone 下其他域名）
   - **When incoming requests match** → **Edit expression**：
     ```text
     (http.host eq "forum.example.com" and cf.verified_bot_category in {"AI Crawler" "AI Search" "AI Assistant"})
     ```
   - **Action**：`Set dynamic` → Header name：`X-Geo-Bot-Category` → Value：`cf.verified_bot_category`

### 第 3 步：部署 Worker 并加配 `ALLOWED_HOSTS`
与方式一第 3 步相同，把 [`worker.js`](./worker.js) 部署为 `lightsns-geo-edge`，但在 **Variables and Secrets** 里**务必多加一个变量**：
- `ALLOWED_HOSTS`（Plaintext）：填你的论坛域名，如 `forum.example.com`（多个域名用英文逗号分隔）
  - 作用：因为 SaaS Zone 的路由要用通配主机名 `*/...`，加上 `ALLOWED_HOSTS` 后，同 Zone 下其他域名就算命中路径也会在 1 微秒内直接原样透传，互不干扰。
- `DEBUG_PREVIEW_TOKEN`（**Secret**）：设一个随机字符串，方便下面本地 `curl` 验收。
- *(可选兜底)* `ORIGIN_URL`（Plaintext，**默认留空不用填**）：仅当你实测发现 Worker 子请求出现 Cloudflare `Error 1000` 时，才把它设为你的直接回源地址（例如 `https://origin.saas-zone.example.net`，注意确保源站 Nginx/LightSNS 接收该域名或已指向同一站点）。

### 第 4 步：在「SaaS 主域 Zone」绑定通配主机名 Workers Routes
进入 **SaaS 主域 Zone** → **Workers Routes → Add route**。

因为自定义主机名不属于 SaaS 主域后缀，CF 后台不允许直接填 `forum.example.com/article/*`，**必须改用 `*` 通配主机名 + 精准路径**（切勿填 `*/*`，否则静态资源和 API 会快速耗尽 10 万次/天额度）：

| Route | Worker | 说明 |
| :--- | :--- | :--- |
| `*/` | `lightsns-geo-edge` | 仅拦截首页 `/` |
| `*/article/*` | `lightsns-geo-edge` | 仅拦截长文详情页 |
| `*/words/*` | `lightsns-geo-edge` | 仅拦截动态详情页 |

> ✅ **不会影响 SaaS 证书续签**：因为只绑定了 `/`、`/article/*`、`/words/*`，Cloudflare Custom Hostname 的 HTTP-01 验证路径 `/.well-known/pki-validation/*` 完全不经过 Worker，SSL 证书自动续签 100% 不受影响。
>
> 💡 **如果同 SaaS Zone 上还有主域或别的子域流量很大**：可以额外增加几条更具体的空路由把它们排除在 Worker 之外（更具体的路由优先级高于 `*/...`，连 Worker 次数都不消耗）：
> - `saas-zone.example.net/*` → Worker 选择 **`None`**
> - `other.saas-zone.example.net/*` → Worker 选择 **`None`**

---

## 可选优化：替源站减负

Worker 验收通过后，可以进入 LightSNS 后台 → `GEO 内容索引` 设置，关闭 **「详情页静默注入 AI 发现标记」**：
- Worker 已经在 HTTP 响应头自动附带了更规范的 RFC 8288 `Link` 发现头；
- 关闭后，真人浏览器访问详情页时，LightSNS 后端 `slot.html` 彻底零查库开销。

---

## 上线验收命令（`curl` 逐项验证）

把下面命令中的 `forum.example.com`、`demoSlug01` 与 `YOUR_PREVIEW_TOKEN` 替换为你的真实域名、公开文章 Slug 和设置的 `DEBUG_PREVIEW_TOKEN`：

```bash
# 1. 验证 Accept: text/markdown（原帖 URL 直接返回纯 Markdown + X-Markdown-Tokens）
curl -sS -D - -H "Accept: text/markdown" https://forum.example.com/article/demoSlug01 | head -n 45

# 2. 验证 AI 爬虫完整语义 HTML + JSON-LD + 评论（预览模式）
curl -sS -D - -H "X-Geo-Preview: YOUR_PREVIEW_TOKEN" https://forum.example.com/article/demoSlug01 | head -n 80

# 3. 验证第二次请求命中 CF 边缘缓存（应看到 x-geo-cache: HIT）
curl -sS -I -H "X-Geo-Preview: YOUR_PREVIEW_TOKEN" https://forum.example.com/article/demoSlug01 | grep -iE 'x-geo-|vary|link|content-type'

# 4. 验证首页 AI HTML 目录（链接应指向原帖 canonical URL）
curl -sS -H "X-Geo-Preview: YOUR_PREVIEW_TOKEN" https://forum.example.com/ | head -n 60

# 5. 验证外部伪造 X-Geo-Bot-Category 请求头会被 Transform Rule 剥离（必须返回原站 CSR 壳，无 x-geo-edge-mode）
curl -sS -I -H "X-Geo-Bot-Category: AI Search" https://forum.example.com/article/demoSlug01 | grep -iE 'x-geo-|vary|link|content-type'

# 6. 验证 Googlebot 与真人浏览器收到原样 CSR HTML（无 x-geo-edge-mode，且带 Link 头）
curl -sS -I -A "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)" https://forum.example.com/article/demoSlug01 | grep -iE 'x-geo-|vary|link|content-type'
```

> **SaaS 特别排查提示**：如果第 1 / 2 条命令返回原站 CSR 壳（看不到 `x-geo-edge-mode`），99% 是因为路由或 Transform Rule 误配在了灰云论坛域名 Zone 而不是 **SaaS 主域 Zone**；如果看到 `x-geo-edge-mode` 缺失且后台 Worker 日志出现子请求报错（如 Error 1000），请配置 `ORIGIN_URL` 环境变量指向你的回退源基址。

---

## 本地运行 Worker 单元测试

```bash
node --check cloudflare/worker.js
node --test cloudflare/worker.test.mjs
```
