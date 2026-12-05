# LightSNS GEO 内容索引与 AI 接口 (`usdfan-pc-page-geo-article`)

基于 LightSNS WebAssembly（`wasm32-wasip2`）模块规范构建的 **生成式引擎优化（GEO）内容索引与 AI 阅读接口模块**，原生对接 [`usdfan/plugin-updater`](https://github.com/usdfan/plugin-updater) 支持站点后台一键在线热更新。

## 核心特性

1. **机器可读站点索引（`sitemap.xml` & `llms.txt` & `llms-full.txt`）**
   - `/sitemap.xml`：符合 Sitemaps.org 0.9 规范的 XML 站点地图（`application/xml; charset=utf-8`），自动收录首页、核心公开页面、公开板块页、活跃标签页及公开内容原帖 Canonical URL 与精确 `<lastmod>`，可直接提交至 Google Search Console（GSC）；
   - `/llms.txt`：自动汇总站点简介、公开路由（`site.route.enumerate`）、全部公开免费的 **长文（`article`）+ 动态（`words`）** 目录摘要与原帖 Canonical 链接；
   - `/llms-full.txt`：导出最近 N 篇（默认 `30` 篇，后台可调）公开内容的完整 Markdown 合集；
   - **增量渲染缓存 + 钩子实时失效**：监听 `post.published` / `post.updated` / `post.deleted` / `post.status_changed` / `post.moved_bbs` / `user.updated` / `user.deleted`，内容编辑、删除、移动板块或收紧权限后立即标记失效并剔除受限缓存。

2. **原帖路径直达单篇 `.md` / `.json`（无需 `geo` 前缀，免改 Nginx）**
   - 原帖地址 `/article/{slug}` 或 `/words/{slug}` 前直接加 `/md` 或 `/json` 即可获取适合 AI 阅读的数据（同时兼容数字 `post_id` 与末尾 `.md` / `.json` 后缀）：
     - Markdown：`/md/article/{id}`、`/md/words/{id}`（含 YAML Frontmatter 元数据头 + 宿主原生 `post.render(mode="markdown")` 清洗转换正文）；
     - JSON：`/json/article/{id}`、`/json/words/{id}`（结构化返回标题、摘要、Markdown 正文、纯文本、图片、公开代码块、作者、板块、标签、统计与 ISO-8601 时间戳）；
   - 默认不导出评论，后台可开启「单篇接口默认附带公开评论」或通过 `?comments=1` 按需附带公开已过审评论；
   - 支持在公开内容详情页静默注入不可见的 `<link rel="alternate">` 标记，零 UI 改动辅助 AI 爬虫自动发现。

3. **公开动态全文列表 GET 接口（`/json/words`）**
   - 纯 GET 查询参数调用：`/json/words?page=1&per_page=20&bbs_id=&tag_id=&author_id=&keyword=&order=post_date&direction=desc`；
   - 严格仅输出游客可直接阅读的公开免费 `words`（动态）**完整纯文本全文**（不截断、不转 Markdown）及配图、作者、板块、标签与互动计数。

4. **7 层公开权限安全闸门**
   - 任一接口均强制校验：`status == "publish"`、作者未封禁、未命后台排除板块、所属板块游客可达（`bbs.access.states` 二次校验）、`power` 严格为 `open` 且无付费价格、`post.access.check(user_id=0)` 放行且无附加门槛、无加密图或锁定代码块，且物理隔离不读取 `meta.hidden_content` 与 `meta.power_password`。

5. **管理员专属控制台（默认 `/geo`）**
   - 仅站点管理员可打开（非管理员访问返回 `404`），支持查看构建状态 8 项核心指标、一键重建缓存、各接口快捷打开与复制、公开页面路由与最近 100 篇公开内容分类筛选。

## 本地测试、编译与打包

```bash
# 1. 运行单元测试
cargo test --lib

# 2. 编译 WebAssembly 组件
cargo build --release --target wasm32-wasip2
mkdir -p backend
cp target/wasm32-wasip2/release/usdfan_pc_page_geo_article.wasm backend/module.wasm

# 3. 校验前端脚本与 JSON
node --check frontend/module.js
node --check frontend/controller.js

# 4. 打包 LSMOD3 安装包
python3 scripts/pack.py
```

## 在线安装与热更新（`usdfan/plugin-updater`）

- **首次安装**：在站点后台 **「模块更新器」** 点击 **「从 GitHub 安装新模块」**，填入 `usdfan/geo-article` 一键导入并启用；
- **日常发版**：同步递增 `Cargo.toml` 与 `manifest.json` 中的 `version`，推送至 GitHub `main` 分支，等待 GitHub Actions 自动发布 Release 后在后台点击 **「一键更新」** 即可热升级。
