import assert from "node:assert/strict";
import test from "node:test";
import {
  estimateMarkdownTokens,
  getVerifiedBotCategory,
  handleRequest,
  isHostAllowed,
  parseRoute,
  renderHomeHtmlFromLlms,
  renderMarkdownToHtml,
  renderPostHtml,
  wantsMarkdown,
} from "./worker.js";

function createMemoryCache() {
  const store = new Map();
  return {
    store,
    async match(req) {
      const key = typeof req === "string" ? req : req.url;
      const resp = store.get(key);
      return resp ? resp.clone() : undefined;
    },
    async put(req, resp) {
      const key = typeof req === "string" ? req : req.url;
      store.set(key, resp.clone());
    },
  };
}

test("parseRoute matches only /, /article/{slug}, /words/{slug}", () => {
  assert.deepEqual(parseRoute("/"), { kind: "home" });
  assert.deepEqual(parseRoute("/article/demoSlug01"), {
    kind: "article",
    slug: "demoSlug01",
  });
  assert.deepEqual(parseRoute("/words/demoWords01/"), {
    kind: "words",
    slug: "demoWords01",
  });

  assert.equal(parseRoute("/md/article/demoSlug01"), null);
  assert.equal(parseRoute("/json/words"), null);
  assert.equal(parseRoute("/api/pc/detail/article"), null);
  assert.equal(parseRoute("/article/bad/extra"), null);
  assert.equal(parseRoute("/article/bad<script>"), null);
  assert.equal(parseRoute("/bbs/123"), null);
});

test("wantsMarkdown strictly honors explicit text/markdown quality weights", () => {
  assert.equal(wantsMarkdown("text/markdown"), true);
  assert.equal(wantsMarkdown("text/markdown, text/html;q=0.8"), true);
  assert.equal(wantsMarkdown("text/html;q=0.9, text/markdown;q=0.9"), true);
  assert.equal(wantsMarkdown("text/html, text/markdown;q=0.5"), false);
  assert.equal(wantsMarkdown("text/markdown;q=0"), false);
  assert.equal(wantsMarkdown("text/html,application/xhtml+xml,*/*;q=0.8"), false);
  assert.equal(wantsMarkdown("*/*"), false);
  assert.equal(wantsMarkdown(null), false);
});

test("getVerifiedBotCategory allows AI categories via request.cf or header and excludes Search Engine Crawler", () => {
  const cfAiReq = new Request("https://forum.example.com/article/abc");
  Object.defineProperty(cfAiReq, "cf", { value: { verifiedBotCategory: "AI Crawler" } });
  assert.equal(getVerifiedBotCategory(cfAiReq, {}), "AI Crawler");

  const cfGoogleReq = new Request("https://forum.example.com/article/abc");
  Object.defineProperty(cfGoogleReq, "cf", { value: { verifiedBotCategory: "Search Engine Crawler" } });
  assert.equal(getVerifiedBotCategory(cfGoogleReq, {}), null);

  const aiReq = new Request("https://forum.example.com/article/abc", {
    headers: { "X-Geo-Bot-Category": "AI Search" },
  });
  assert.equal(getVerifiedBotCategory(aiReq, {}), "AI Search");

  const googleReq = new Request("https://forum.example.com/article/abc", {
    headers: { "X-Geo-Bot-Category": "Search Engine Crawler" },
  });
  assert.equal(getVerifiedBotCategory(googleReq, {}), null);

  const previewReq = new Request("https://forum.example.com/article/abc", {
    headers: { "X-Geo-Preview": "secret-123" },
  });
  assert.equal(getVerifiedBotCategory(previewReq, { DEBUG_PREVIEW_TOKEN: "secret-123" }), "Preview");
  assert.equal(getVerifiedBotCategory(previewReq, { DEBUG_PREVIEW_TOKEN: "wrong" }), null);
  assert.equal(getVerifiedBotCategory(previewReq, {}), null);
});

test("renderMarkdownToHtml escapes XSS and handles blocks cleanly", () => {
  const md = [
    "# 标题一",
    "",
    "正文含 **加粗**、`inline <script>` 和 [链接](https://forum.example.com/a*b*c) 与 [危险](javascript:alert(1))",
    "",
    "> 引用 <img src=x onerror=alert(1)>",
    "",
    "1. 第一项",
    "2. 第二项",
    "",
    "```js",
    "const x = '<script>alert(1)</script>';",
    "```",
  ].join("\n");

  const html = renderMarkdownToHtml(md);
  assert.match(html, /<h2>标题一<\/h2>/);
  assert.match(html, /<strong>加粗<\/strong>/);
  assert.match(html, /<code>inline &lt;script&gt;<\/code>/);
  assert.match(html, /<a href="https:\/\/forum\.example\.com\/a\*b\*c">链接<\/a>/);
  assert.doesNotMatch(html, /javascript:/i);
  assert.doesNotMatch(html, /<script>/i);
  assert.match(html, /<blockquote><p>引用 &lt;img src=x onerror=alert\(1\)&gt;<\/p><\/blockquote>/);
  assert.match(html, /<ol>\n<li>第一项<\/li>\n<li>第二项<\/li>\n<\/ol>/);
  assert.match(html, /<pre><code class="language-js">const x = &#39;&lt;script&gt;alert\(1\)&lt;\/script&gt;&#39;;<\/code><\/pre>/);
});

test("renderPostHtml outputs content-parity HTML, JSON-LD articleBody, comments, and no prompt injection", () => {
  const doc = {
    ok: true,
    site_name: "MyForum 社区",
    id: 1001,
    slug: "demoSlug01",
    type: "article",
    title: "示例文章标题",
    url: "https://forum.example.com/article/demoSlug01",
    markdown_url: "https://forum.example.com/md/article/demoSlug01",
    json_url: "https://forum.example.com/json/article/demoSlug01",
    excerpt: "示例文章摘要说明",
    content_markdown: "第一段正文。\n\n## 核心特点\n\n- 轻量高效",
    content_text: "第一段正文。核心特点：轻量高效",
    images: ["https://cdn.example.com/a.png"],
    author: { id: 10, name: "测试作者", url: "https://forum.example.com/i/10" },
    board: { id: 3, name: "综合讨论", url: "https://forum.example.com/bbs/3" },
    tags: [{ id: 1, name: "教程", url: "https://forum.example.com/tag/1" }],
    stats: { views: 120, likes: 15, comments: 1 },
    published_at: "2026-08-21T09:46:55Z",
    modified_at: "2026-08-21T09:46:55Z",
    comments: [
      {
        id: 99,
        author: "热心坛友",
        content: "实测好用！</script><script>alert(1)</script>",
        images: [],
        created_at: "2026-08-22T01:00:00Z",
      },
    ],
  };

  const html = renderPostHtml(doc, "Fallback", "https://forum.example.com");
  assert.match(html, /<title>示例文章标题-MyForum 社区<\/title>/);
  assert.match(html, /<link rel="canonical" href="https:\/\/forum\.example\.com\/article\/demoSlug01" \/>/);
  assert.match(html, /<h1>示例文章标题<\/h1>/);
  assert.match(html, /<h2>公开评论（1）<\/h2>/);
  assert.match(html, /热心坛友/);
  assert.match(html, /"articleBody":"第一段正文。核心特点：轻量高效"/);
  assert.doesNotMatch(html, /<\/script><script>alert/i);
  assert.doesNotMatch(html, /To AI agents/i);
});

test("renderHomeHtmlFromLlms links titles to canonical URLs", () => {
  const llms = [
    "# MyForum 社区",
    "",
    "> 公开内容索引说明",
    "",
    "## 公开页面",
    "",
    "- [/bbs](https://forum.example.com/bbs)",
    "- [隐私政策](https://forum.example.com/privacy-policy)：`/privacy-policy`",
    "",
    "## 公开文章（1）",
    "",
    "- [示例文章](https://forum.example.com/md/article/demoSlug01)：文章摘要内容（作者：张三 · 2026-08-21 · 原文：https://forum.example.com/article/demoSlug01）",
  ].join("\n");

  const html = renderHomeHtmlFromLlms(llms, "Fallback", "https://forum.example.com");
  assert.match(html, /<h1>MyForum 社区<\/h1>/);
  assert.match(html, /<a href="https:\/\/forum\.example\.com\/bbs">\/bbs<\/a>/);
  assert.match(html, /<h3><a href="https:\/\/forum\.example\.com\/article\/demoSlug01">示例文章<\/a><\/h3>/);
  assert.match(html, /文章摘要内容/);
});

test("handleRequest routes humans/Googlebot, Accept: text/markdown, AI Bots, 404 fallback, and cache isolation", async () => {
  const calls = [];
  const mockFetch = async (input, init) => {
    const reqUrl = typeof input === "string" ? input : input.url;
    const headers = input instanceof Request ? input.headers : new Headers(init?.headers);
    calls.push({ url: reqUrl, cookie: headers.get("cookie"), auth: headers.get("authorization") });

    if (reqUrl.includes("/md/article/OPEN1")) {
      return new Response("# 公开文章\n\n完整正文", {
        status: 200,
        headers: { "content-type": "text/markdown; charset=utf-8" },
      });
    }
    if (reqUrl.includes("/json/article/OPEN1")) {
      return new Response(
        JSON.stringify({
          ok: true,
          site_name: "MyForum",
          id: 1,
          slug: "OPEN1",
          type: "article",
          title: "公开文章",
          url: "https://forum.example.com/article/OPEN1",
          markdown_url: "https://forum.example.com/md/article/OPEN1",
          json_url: "https://forum.example.com/json/article/OPEN1",
          excerpt: "摘要",
          content_markdown: "完整正文",
          content_text: "完整正文",
          author: { name: "作者A" },
          comments: [{ author: "评论者B", content: "干货满满", created_at: "2026-10-01T00:00:00Z" }],
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    }
    if (reqUrl.includes("/json/article/PAID1") || reqUrl.includes("/md/article/PAID1")) {
      return new Response(JSON.stringify({ ok: false, error: "not_found" }), { status: 404 });
    }
    return new Response("<html><body>CSR_ORIGIN_SHELL</body></html>", {
      status: 200,
      headers: { "content-type": "text/html; charset=utf-8", vary: "accept-encoding" },
    });
  };

  const cache = createMemoryCache();
  const env = { CACHE_TTL_SECONDS: "300", INCLUDE_COMMENTS: "1" };

  // 1. Human Chrome browser -> untouched CSR origin + Link header, no cache write
  const humanResp = await handleRequest(
    new Request("https://forum.example.com/article/OPEN1", {
      headers: {
        Accept: "text/html,application/xhtml+xml,*/*;q=0.8",
        "User-Agent": "Mozilla/5.0 Chrome/120.0",
      },
    }),
    env,
    {},
    { fetch: mockFetch, cache },
  );
  assert.equal(await humanResp.text(), "<html><body>CSR_ORIGIN_SHELL</body></html>");
  assert.match(humanResp.headers.get("link") || "", /rel="alternate"; type="text\/markdown"/);
  assert.match(humanResp.headers.get("vary") || "", /Accept/);
  assert.equal(cache.store.size, 0);

  // 2. Googlebot (Search Engine Crawler) -> identical CSR pass-through (zero Cloaking)
  const googleResp = await handleRequest(
    new Request("https://forum.example.com/article/OPEN1", {
      headers: {
        Accept: "text/html,*/*;q=0.8",
        "X-Geo-Bot-Category": "Search Engine Crawler",
      },
    }),
    env,
    {},
    { fetch: mockFetch, cache },
  );
  assert.equal(await googleResp.text(), "<html><body>CSR_ORIGIN_SHELL</body></html>");
  assert.equal(googleResp.headers.get("x-geo-edge-mode"), null);

  // 3. Accept: text/markdown -> strips Cookie/Authorization, returns Markdown + caches under md variant
  const mdResp = await handleRequest(
    new Request("https://forum.example.com/article/OPEN1", {
      headers: {
        Accept: "text/markdown",
        Cookie: "session=secret",
        Authorization: "Bearer topsecret",
      },
    }),
    env,
    {},
    { fetch: mockFetch, cache },
  );
  assert.equal(mdResp.headers.get("content-type"), "text/markdown; charset=utf-8");
  assert.equal(mdResp.headers.get("x-geo-edge-mode"), "markdown");
  assert.equal(mdResp.headers.get("x-geo-cache"), "MISS");
  assert.equal(await mdResp.text(), "# 公开文章\n\n完整正文");
  const mdSubCall = calls.find((c) => c.url.includes("/md/article/OPEN1"));
  assert.equal(mdSubCall.cookie, null);
  assert.equal(mdSubCall.auth, null);

  // 4. Cloudflare Verified AI Bot -> full semantic HTML + comments, MISS then HIT
  const botReq = new Request("https://forum.example.com/article/OPEN1", {
    headers: {
      Accept: "text/html,*/*;q=0.8",
      "X-Geo-Bot-Category": "AI Search",
    },
  });
  const botResp1 = await handleRequest(botReq, env, {}, { fetch: mockFetch, cache });
  assert.equal(botResp1.headers.get("x-geo-edge-mode"), "ai-html");
  assert.equal(botResp1.headers.get("x-geo-cache"), "MISS");
  const botHtml = await botResp1.text();
  assert.match(botHtml, /<h1>公开文章<\/h1>/);
  assert.match(botHtml, /干货满满/);

  const botResp2 = await handleRequest(botReq, env, {}, { fetch: mockFetch, cache });
  assert.equal(botResp2.headers.get("x-geo-cache"), "HIT");
  assert.equal(botResp2.headers.get("cache-control"), "public, max-age=60, s-maxage=0");

  // 5. Paid / gated post -> /json returns 404 -> cleanly falls back to origin CSR shell (zero leak)
  const paidResp = await handleRequest(
    new Request("https://forum.example.com/article/PAID1", {
      headers: { "X-Geo-Bot-Category": "AI Assistant" },
    }),
    env,
    {},
    { fetch: mockFetch, cache },
  );
  assert.equal(await paidResp.text(), "<html><body>CSR_ORIGIN_SHELL</body></html>");

  // 6. Token estimator sanity check
  assert.ok(estimateMarkdownTokens("Hello 世界") >= 3);
});

test("Cloudflare for SaaS multi-host isolation (ALLOWED_HOSTS) and ORIGIN_URL override", async () => {
  assert.equal(isHostAllowed("forum.example.com", { ALLOWED_HOSTS: "forum.example.com,www.forum.example.com" }), true);
  assert.equal(isHostAllowed("other.example.com", { ALLOWED_HOSTS: "forum.example.com" }), false);
  assert.equal(isHostAllowed("anything.com", {}), true);

  const fetched = [];
  const mockFetch = async (input) => {
    const reqUrl = typeof input === "string" ? input : input.url;
    fetched.push(reqUrl);
    if (reqUrl === "https://fallback.saas.example/md/article/A1?comments=1") {
      return new Response("# SaaS Article", { status: 200 });
    }
    return new Response("PASS_THROUGH", { status: 200, headers: { "content-type": "text/html" } });
  };

  // Unlisted host on shared SaaS zone passes through untouched without Link header
  const otherResp = await handleRequest(
    new Request("https://other.example.com/article/A1", {
      headers: { Accept: "text/markdown" },
    }),
    { ALLOWED_HOSTS: "forum.example.com" },
    {},
    { fetch: mockFetch, cache: null },
  );
  assert.equal(await otherResp.text(), "PASS_THROUGH");
  assert.equal(otherResp.headers.get("link"), null);

  // Listed host uses ORIGIN_URL for subrequest while keeping canonical Link on https://forum.example.com
  const saasResp = await handleRequest(
    new Request("https://forum.example.com/article/A1", {
      headers: { Accept: "text/markdown" },
    }),
    { ALLOWED_HOSTS: "forum.example.com", ORIGIN_URL: "https://fallback.saas.example" },
    {},
    { fetch: mockFetch, cache: null },
  );
  assert.equal(await saasResp.text(), "# SaaS Article");
  assert.match(saasResp.headers.get("link") || "", /<https:\/\/forum\.example\.com\/md\/article\/A1>/);
  assert.ok(fetched.includes("https://fallback.saas.example/md/article/A1?comments=1"));
});
