/**
 * LightSNS GEO Edge Worker (Cloudflare Free Plan)
 *
 * Bridges CSR LightSNS pages (`/`, `/article/{slug}`, `/words/{slug}`) with
 * `usdfan-pc-page-geo-article` machine-readable endpoints (`/llms.txt`, `/md/...`, `/json/...`):
 *
 * 1. `Accept: text/markdown` -> returns clean Markdown directly on the canonical URL.
 * 2. Cloudflare Verified AI Bots (via Transform Rule `cf.verified_bot_category` header)
 *    -> renders full, content-parity semantic HTML5 + complete JSON-LD + public comments.
 * 3. Human browsers, Googlebot, and unverified/spoofed crawlers
 *    -> zero-overhead origin pass-through (adds RFC 8288 `Link` + `Vary: Accept`).
 */

const LOOP_GUARD_HEADER = "x-geo-edge-subrequest";
const DEFAULT_BOT_HEADER = "x-geo-bot-category";
const DEFAULT_BOT_CATEGORIES = ["ai crawler", "ai search", "ai assistant"];
const DEFAULT_CACHE_TTL = 300;
const SLUG_RE = /^[A-Za-z0-9_-]{1,64}$/;

/**
 * Parse canonical public routes handled by this edge worker.
 * @param {string} pathname
 * @returns {{ kind: "home" } | { kind: "article" | "words", slug: string } | null}
 */
export function parseRoute(pathname) {
  const raw = String(pathname || "/").trim();
  if (raw === "/" || raw === "") {
    return { kind: "home" };
  }
  const normalized = raw.replace(/\/+$/, "");
  const parts = normalized.slice(1).split("/");
  if (parts.length !== 2) {
    return null;
  }
  const [kind, rawSlug] = parts;
  if (kind !== "article" && kind !== "words") {
    return null;
  }
  let slug = rawSlug;
  try {
    slug = decodeURIComponent(rawSlug);
  } catch {
    return null;
  }
  if (!SLUG_RE.test(slug)) {
    return null;
  }
  return { kind, slug };
}

/**
 * Returns true only when the client explicitly asks for `text/markdown`
 * with a positive quality weight (ignores wildcard media ranges).
 * @param {string | null} acceptHeader
 * @returns {boolean}
 */
export function wantsMarkdown(acceptHeader) {
  if (!acceptHeader) return false;
  const parts = acceptHeader.split(",");
  let mdQ = -1;
  let htmlQ = -1;

  for (const part of parts) {
    const tokens = part.trim().split(";").map((s) => s.trim());
    const media = (tokens[0] || "").toLowerCase();
    let q = 1.0;
    for (let i = 1; i < tokens.length; i++) {
      const m = /^q\s*=\s*([0-9.]+)$/i.exec(tokens[i]);
      if (m) {
        const parsed = Number.parseFloat(m[1]);
        if (!Number.isNaN(parsed)) q = parsed;
      }
    }
    if (media === "text/markdown" || media === "text/x-markdown") {
      mdQ = Math.max(mdQ, q);
    } else if (media === "text/html" || media === "application/xhtml+xml") {
      htmlQ = Math.max(htmlQ, q);
    }
  }

  if (mdQ <= 0) return false;
  return htmlQ < 0 || mdQ >= htmlQ;
}

/**
 * Resolve verified AI bot category from Cloudflare runtime (`request.cf.verifiedBotCategory`),
 * optional Transform Rule header fallback (`X-Geo-Bot-Category`), or admin debug preview token.
 * @param {Request} request
 * @param {Record<string, string | undefined>} env
 * @returns {string | null}
 */
export function getVerifiedBotCategory(request, env = {}) {
  const previewSecret = (env.DEBUG_PREVIEW_TOKEN || "").trim();
  if (previewSecret) {
    const provided = (request.headers.get("x-geo-preview") || "").trim();
    if (provided && timingSafeEqual(provided, previewSecret)) {
      return "Preview";
    }
  }

  const cfCategory =
    request.cf && typeof request.cf.verifiedBotCategory === "string"
      ? request.cf.verifiedBotCategory.trim()
      : "";
  const headerName = (env.BOT_HEADER_NAME || DEFAULT_BOT_HEADER).trim().toLowerCase();
  const rawCategory = cfCategory || (request.headers.get(headerName) || "").trim();
  if (!rawCategory) return null;

  const allowedList = (env.ALLOWED_BOT_CATEGORIES || "")
    .split(",")
    .map((s) => s.trim().toLowerCase())
    .filter(Boolean);
  const allowed = allowedList.length > 0 ? allowedList : DEFAULT_BOT_CATEGORIES;

  if (allowed.includes(rawCategory.toLowerCase())) {
    return rawCategory;
  }
  return null;
}

function timingSafeEqual(a, b) {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) {
    diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  }
  return diff === 0;
}

/**
 * Rough token estimate (accounts for CJK density vs ASCII).
 * @param {string} text
 * @returns {number}
 */
export function estimateMarkdownTokens(text) {
  if (!text) return 0;
  let cjk = 0;
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i);
    if (code >= 0x2e80 && code <= 0x9fff) cjk++;
  }
  const other = text.length - cjk;
  return Math.max(1, Math.ceil(cjk * 1.1 + other / 4));
}

export function escapeHtml(str) {
  return String(str ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

export function safeUrl(url) {
  const s = String(url ?? "").trim();
  if (!s) return "";
  if (s.startsWith("https://") || s.startsWith("http://") || s.startsWith("/")) {
    return s;
  }
  return "";
}

function safeJsonLd(obj) {
  return JSON.stringify(obj)
    .replace(/</g, "\\u003c")
    .replace(/>/g, "\\u003e")
    .replace(/&/g, "\\u0026")
    .replace(/\u2028/g, "\\u2028")
    .replace(/\u2029/g, "\\u2029");
}

function renderInlineMarkdown(rawLine) {
  const slots = [];
  const stash = (html) => {
    const idx = slots.length;
    slots.push(html);
    return `\u0000SLOT${idx}\u0000`;
  };

  let text = String(rawLine ?? "").replace(/`([^`]+)`/g, (_m, code) =>
    stash(`<code>${escapeHtml(code)}</code>`),
  );

  text = escapeHtml(text);

  // Images: ![alt](url)
  text = text.replace(/!\[([^\]]*)\]\(([^)\s]+)\)/g, (_m, alt, rawHref) => {
    const href = safeUrl(unescapeBasicHtml(rawHref));
    if (!href) return alt;
    return stash(`<img src="${escapeHtml(href)}" alt="${alt}" loading="lazy" />`);
  });

  // Links: [label](url)
  text = text.replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, (_m, label, rawHref) => {
    const href = safeUrl(unescapeBasicHtml(rawHref));
    if (!href) return label;
    return stash(`<a href="${escapeHtml(href)}">${label}</a>`);
  });

  // Bold & italic (safe because URLs and code spans are stashed)
  text = text.replace(/\*\*([^*\n]+)\*\*/g, "<strong>$1</strong>");
  text = text.replace(/(^|[^*])\*([^*\n]+)\*(?!\*)/g, "$1<em>$2</em>");

  // Restore stashed HTML fragments
  text = text.replace(/\u0000SLOT(\d+)\u0000/g, (_m, idx) => slots[Number(idx)] || "");
  return text;
}

function unescapeBasicHtml(s) {
  return s
    .replace(/&amp;/g, "&")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">");
}

/**
 * Clean, zero-dependency, XSS-safe Markdown-to-HTML renderer for LightSNS posts.
 * Shifts `#` headings down by 1 level (`<h2>`..`<h6>`) so the page keeps a single `<h1>`.
 * @param {string} markdown
 * @returns {string}
 */
export function renderMarkdownToHtml(markdown) {
  const lines = String(markdown ?? "").replace(/\r\n/g, "\n").replace(/\r/g, "\n").split("\n");
  const out = [];

  let inCode = false;
  let codeLang = "";
  let codeLines = [];
  let listType = null; // "ul" | "ol"
  let quoteLines = [];
  let paraLines = [];

  const flushParagraph = () => {
    if (paraLines.length === 0) return;
    const html = paraLines.map((l) => renderInlineMarkdown(l)).join("<br />\n");
    out.push(`<p>${html}</p>`);
    paraLines = [];
  };

  const flushQuote = () => {
    if (quoteLines.length === 0) return;
    const html = quoteLines.map((l) => renderInlineMarkdown(l)).join("<br />\n");
    out.push(`<blockquote><p>${html}</p></blockquote>`);
    quoteLines = [];
  };

  const closeList = () => {
    if (!listType) return;
    out.push(`</${listType}>`);
    listType = null;
  };

  for (const rawLine of lines) {
    const trimmed = rawLine.trim();

    if (inCode) {
      if (trimmed.startsWith("```")) {
        const cls = codeLang ? ` class="language-${escapeHtml(codeLang)}"` : "";
        out.push(`<pre><code${cls}>${escapeHtml(codeLines.join("\n"))}</code></pre>`);
        inCode = false;
        codeLang = "";
        codeLines = [];
      } else {
        codeLines.push(rawLine);
      }
      continue;
    }

    if (trimmed.startsWith("```")) {
      flushParagraph();
      flushQuote();
      closeList();
      inCode = true;
      codeLang = trimmed.slice(3).trim().replace(/[^A-Za-z0-9_+#.-]/g, "");
      codeLines = [];
      continue;
    }

    if (trimmed === "") {
      flushParagraph();
      flushQuote();
      closeList();
      continue;
    }

    if (/^(?:---+|\*\*\*+|___+)$/.test(trimmed)) {
      flushParagraph();
      flushQuote();
      closeList();
      out.push("<hr />");
      continue;
    }

    const headingMatch = /^(#{1,6})\s+(.+)$/.exec(trimmed);
    if (headingMatch) {
      flushParagraph();
      flushQuote();
      closeList();
      const level = Math.min(6, headingMatch[1].length + 1);
      out.push(`<h${level}>${renderInlineMarkdown(headingMatch[2].trim())}</h${level}>`);
      continue;
    }

    if (trimmed.startsWith(">")) {
      flushParagraph();
      closeList();
      quoteLines.push(trimmed.replace(/^>\s?/, ""));
      continue;
    }

    const ulMatch = /^[-*+]\s+(.+)$/.exec(trimmed);
    if (ulMatch) {
      flushParagraph();
      flushQuote();
      if (listType !== "ul") {
        closeList();
        out.push("<ul>");
        listType = "ul";
      }
      out.push(`<li>${renderInlineMarkdown(ulMatch[1])}</li>`);
      continue;
    }

    const olMatch = /^\d+\.\s+(.+)$/.exec(trimmed);
    if (olMatch) {
      flushParagraph();
      flushQuote();
      if (listType !== "ol") {
        closeList();
        out.push("<ol>");
        listType = "ol";
      }
      out.push(`<li>${renderInlineMarkdown(olMatch[1])}</li>`);
      continue;
    }

    flushQuote();
    closeList();
    paraLines.push(trimmed);
  }

  if (inCode) {
    const cls = codeLang ? ` class="language-${escapeHtml(codeLang)}"` : "";
    out.push(`<pre><code${cls}>${escapeHtml(codeLines.join("\n"))}</code></pre>`);
  }
  flushParagraph();
  flushQuote();
  closeList();

  return out.join("\n");
}

/**
 * Render complete content-parity semantic HTML5 + JSON-LD from `/json/{kind}/{slug}` data.
 * @param {Record<string, any>} doc
 * @param {string} fallbackSiteName
 * @param {string} origin
 * @returns {string}
 */
export function renderPostHtml(doc, fallbackSiteName, origin) {
  const siteName = (doc.site_name || fallbackSiteName || "").trim();
  const title = (doc.title || `#${doc.id || ""}`).trim();
  const fullTitle = siteName ? `${title}-${siteName}` : title;
  const excerpt = (doc.excerpt || "").trim();
  const canonicalUrl = safeUrl(doc.url) || `${origin}/${doc.type}/${doc.slug}`;
  const mdUrl = safeUrl(doc.markdown_url) || `${origin}/md/${doc.type}/${doc.slug}`;
  const jsonUrl = safeUrl(doc.json_url) || `${origin}/json/${doc.type}/${doc.slug}`;
  const llmsUrl = `${origin}/llms.txt`;
  const authorName = (doc.author && doc.author.name) || "匿名用户";
  const authorUrl = safeUrl(doc.author && doc.author.url);
  const boardName = (doc.board && doc.board.name) || "";
  const boardUrl = safeUrl(doc.board && doc.board.url);
  const tags = Array.isArray(doc.tags) ? doc.tags : [];
  const images = Array.isArray(doc.images) ? doc.images.map(safeUrl).filter(Boolean) : [];
  const coverUrl = safeUrl(doc.cover_url) || images[0] || "";
  const comments = Array.isArray(doc.comments) ? doc.comments : [];
  const stats = doc.stats || {};
  const publishedAt = doc.published_at || "";
  const modifiedAt = doc.modified_at || publishedAt;
  const contentMarkdown = typeof doc.content_markdown === "string" ? doc.content_markdown : "";
  const contentText = typeof doc.content_text === "string" ? doc.content_text : "";

  const bodyHtml = contentMarkdown
    ? renderMarkdownToHtml(contentMarkdown)
    : contentText
      ? contentText
          .split(/\n{2,}/)
          .map((p) => `<p>${escapeHtml(p.trim()).replace(/\n/g, "<br />")}</p>`)
          .join("\n")
      : "";

  // Append images not already embedded inside content_markdown
  const extraImages = images.filter((u) => !contentMarkdown.includes(u));
  const extraImagesHtml =
    extraImages.length > 0
      ? `<section class="post-images" aria-label="配图">\n${extraImages
          .map((u, idx) => `<figure><img src="${escapeHtml(u)}" alt="图片 ${idx + 1}" loading="lazy" /></figure>`)
          .join("\n")}\n</section>`
      : "";

  // Append unlocked public code_block if not already embedded inside content_markdown
  let extraCodeHtml = "";
  if (doc.code_block && typeof doc.code_block.code === "string" && doc.code_block.code.trim()) {
    const codeStr = doc.code_block.code.trim();
    if (!contentMarkdown.includes(codeStr)) {
      const lang = String(doc.code_block.language || "").replace(/[^A-Za-z0-9_+#.-]/g, "");
      const cls = lang ? ` class="language-${escapeHtml(lang)}"` : "";
      extraCodeHtml = `<pre><code${cls}>${escapeHtml(codeStr)}</code></pre>`;
    }
  }

  // Render public approved comments if present
  let commentsHtml = "";
  if (comments.length > 0) {
    const itemsHtml = comments
      .map((c) => {
        const cAuthor = escapeHtml(c.author || "用户");
        const cTime = c.created_at
          ? `<time datetime="${escapeHtml(c.created_at)}">${escapeHtml(c.created_at)}</time>`
          : "";
        const cBody = escapeHtml(c.content || "").replace(/\n/g, "<br />");
        const cImgs = Array.isArray(c.images)
          ? c.images
              .map(safeUrl)
              .filter(Boolean)
              .map((u, i) => `<img src="${escapeHtml(u)}" alt="评论图片 ${i + 1}" loading="lazy" />`)
              .join("")
          : "";
        return `<li><article><header><strong>${cAuthor}</strong> ${cTime}</header><p>${cBody}</p>${cImgs}</article></li>`;
      })
      .join("\n");
    commentsHtml = `\n<section aria-label="公开评论">\n<h2>公开评论（${comments.length}）</h2>\n<ol>\n${itemsHtml}\n</ol>\n</section>`;
  }

  // Structured Data (JSON-LD) with full articleBody & comments
  const schemaType = doc.type === "article" ? "Article" : "DiscussionForumPosting";
  const jsonLd = {
    "@context": "https://schema.org",
    "@type": schemaType,
    headline: title,
    description: excerpt || title,
    url: canonicalUrl,
    mainEntityOfPage: canonicalUrl,
    author: authorUrl
      ? { "@type": "Person", name: authorName, url: authorUrl }
      : { "@type": "Person", name: authorName },
  };
  if (doc.type === "article") {
    jsonLd.articleBody = contentText || contentMarkdown;
  } else {
    jsonLd.text = contentText || contentMarkdown;
  }
  if (publishedAt) jsonLd.datePublished = publishedAt;
  if (modifiedAt) jsonLd.dateModified = modifiedAt;
  if (siteName) jsonLd.publisher = { "@type": "Organization", name: siteName };
  if (coverUrl) jsonLd.image = images.length > 1 ? images : coverUrl;
  if (tags.length > 0) {
    jsonLd.keywords = tags.map((t) => t && t.name).filter(Boolean).join(", ");
  }
  if (boardName) {
    jsonLd.articleSection = boardName;
  }
  const interactionStatistic = [];
  if (Number(stats.views) > 0) {
    interactionStatistic.push({
      "@type": "InteractionCounter",
      interactionType: "https://schema.org/ViewAction",
      userInteractionCount: Number(stats.views),
    });
  }
  if (Number(stats.likes) > 0) {
    interactionStatistic.push({
      "@type": "InteractionCounter",
      interactionType: "https://schema.org/LikeAction",
      userInteractionCount: Number(stats.likes),
    });
  }
  if (Number(stats.comments) > 0) {
    interactionStatistic.push({
      "@type": "InteractionCounter",
      interactionType: "https://schema.org/CommentAction",
      userInteractionCount: Number(stats.comments),
    });
  }
  if (interactionStatistic.length > 0) {
    jsonLd.interactionStatistic = interactionStatistic;
  }
  if (comments.length > 0) {
    jsonLd.comment = comments.map((c) => ({
      "@type": "Comment",
      author: { "@type": "Person", name: c.author || "用户" },
      dateCreated: c.created_at || undefined,
      text: c.content || "",
    }));
  }

  const authorHtml = authorUrl
    ? `<a rel="author" href="${escapeHtml(authorUrl)}">${escapeHtml(authorName)}</a>`
    : `<span>${escapeHtml(authorName)}</span>`;
  const boardHtml = boardName
    ? boardUrl
      ? ` · 板块：<a href="${escapeHtml(boardUrl)}">${escapeHtml(boardName)}</a>`
      : ` · 板块：<span>${escapeHtml(boardName)}</span>`
    : "";
  const timeHtml = publishedAt
    ? ` · 发布于 <time datetime="${escapeHtml(publishedAt)}">${escapeHtml(publishedAt)}</time>`
    : "";
  const tagsHtml =
    tags.length > 0
      ? `<p>标签：${tags
          .map((t) => {
            const name = escapeHtml(t.name || "");
            const tUrl = safeUrl(t.url);
            return tUrl ? `<a href="${escapeHtml(tUrl)}">#${name}</a>` : `<span>#${name}</span>`;
          })
          .join(" ")}</p>`
      : "";

  const keywordsMeta =
    tags.length > 0
      ? `\n<meta name="keywords" content="${escapeHtml(tags.map((t) => t.name).filter(Boolean).join(","))}" />`
      : "";
  const ogImageMeta = coverUrl ? `\n<meta property="og:image" content="${escapeHtml(coverUrl)}" />` : "";

  return `<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<title>${escapeHtml(fullTitle)}</title>
<meta name="description" content="${escapeHtml(excerpt || title)}" />${keywordsMeta}
<link rel="canonical" href="${escapeHtml(canonicalUrl)}" />
<link rel="alternate" type="text/markdown" href="${escapeHtml(mdUrl)}" title="Markdown" />
<link rel="alternate" type="application/json" href="${escapeHtml(jsonUrl)}" title="JSON" />
<meta property="og:type" content="article" />
<meta property="og:title" content="${escapeHtml(fullTitle)}" />
<meta property="og:description" content="${escapeHtml(excerpt || title)}" />
<meta property="og:url" content="${escapeHtml(canonicalUrl)}" />${ogImageMeta}
<script type="application/ld+json">${safeJsonLd(jsonLd)}</script>
</head>
<body>
<main>
<article>
<header>
<h1>${escapeHtml(title)}</h1>
<p>作者：${authorHtml}${boardHtml}${timeHtml}</p>
${tagsHtml}
</header>
<div class="article-body">
${bodyHtml}
${extraImagesHtml}
${extraCodeHtml}
</div>${commentsHtml}
<footer>
<p>
<a href="${escapeHtml(origin)}/">首页</a> ·
<a href="${escapeHtml(canonicalUrl)}">原文链接</a> ·
<a rel="alternate" type="text/markdown" href="${escapeHtml(mdUrl)}">Markdown</a> ·
<a rel="alternate" type="application/json" href="${escapeHtml(jsonUrl)}">JSON</a> ·
<a href="${escapeHtml(llmsUrl)}">站点索引</a>
</p>
</footer>
</article>
</main>
</body>
</html>
`;
}

/**
 * Render semantic homepage HTML from `/llms.txt` so AI crawlers hitting `/`
 * see site overview, public pages, and canonical links to all recent public posts.
 * @param {string} llmsTxt
 * @param {string} fallbackSiteName
 * @param {string} origin
 * @returns {string}
 */
export function renderHomeHtmlFromLlms(llmsTxt, fallbackSiteName, origin) {
  const lines = String(llmsTxt ?? "").replace(/\r\n/g, "\n").split("\n");
  let siteName = fallbackSiteName || origin;
  let seenTitle = false;
  let intro = "";
  let currentSection = "";
  const publicPages = [];
  const sections = [];
  let activePosts = null;

  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (!line) continue;

    if (line.startsWith("# ") && !seenTitle) {
      siteName = line.slice(2).trim() || siteName;
      seenTitle = true;
      continue;
    }
    if (line.startsWith("> ") && !intro) {
      intro = line.slice(2).trim();
      continue;
    }
    if (line.startsWith("## ")) {
      currentSection = line.slice(3).trim();
      if (currentSection.includes("公开页面") || currentSection.includes("AI 阅读")) {
        activePosts = null;
      } else {
        activePosts = { title: currentSection, items: [] };
        sections.push(activePosts);
      }
      continue;
    }

    if (!line.startsWith("- ")) continue;
    const itemBody = line.slice(2).trim();

    if (currentSection.includes("公开页面")) {
      const m = /^\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/.exec(itemBody);
      if (m) {
        const href = safeUrl(m[2]);
        if (href && href !== `${origin}/` && href !== origin) {
          publicPages.push({ label: m[1], url: href });
        }
      }
      continue;
    }

    if (activePosts) {
      // Pattern from llms.txt:
      // [Title](https://.../md/article/slug)：Excerpt（作者：Name · YYYY-MM-DD · 原文：https://.../article/slug）
      const m = /^\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)(?:：(.*))?$/.exec(itemBody);
      if (m) {
        const title = m[1];
        const mdUrl = safeUrl(m[2]);
        const rest = m[3] || "";
        const canonMatch = /原文：(https?:\/\/[^\s）)]+)/.exec(rest);
        const canonicalUrl = safeUrl(canonMatch ? canonMatch[1] : "") || mdUrl;
        const summary = rest.replace(/（作者：[^）]*）\s*$/, "").trim();
        const metaMatch = /（(作者：[^）]+)）\s*$/.exec(rest);
        const meta = metaMatch
          ? metaMatch[1].replace(/\s*·\s*原文：https?:\/\/[^\s）)]+/, "").trim()
          : "";
        if (canonicalUrl) {
          activePosts.items.push({ title, canonicalUrl, mdUrl, summary, meta });
        }
      }
    }
  }

  const navHtml =
    publicPages.length > 0
      ? `<nav aria-label="公开页面"><ul>\n${publicPages
          .map((p) => `<li><a href="${escapeHtml(p.url)}">${escapeHtml(p.label)}</a></li>`)
          .join("\n")}\n</ul></nav>`
      : "";

  const sectionsHtml = sections
    .filter((s) => s.items.length > 0)
    .map((sec) => {
      const listHtml = sec.items
        .map((it) => {
          const summaryHtml = it.summary ? `<p>${escapeHtml(it.summary)}</p>` : "";
          const metaHtml = it.meta ? `<p><small>${escapeHtml(it.meta)}</small></p>` : "";
          return `<li><article><h3><a href="${escapeHtml(it.canonicalUrl)}">${escapeHtml(it.title)}</a></h3>${summaryHtml}${metaHtml}</article></li>`;
        })
        .join("\n");
      return `<section>\n<h2>${escapeHtml(sec.title)}</h2>\n<ul>\n${listHtml}\n</ul>\n</section>`;
    })
    .join("\n");

  const jsonLd = {
    "@context": "https://schema.org",
    "@type": "WebSite",
    name: siteName,
    description: intro || siteName,
    url: `${origin}/`,
  };

  return `<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<title>${escapeHtml(siteName)}</title>
<meta name="description" content="${escapeHtml(intro || siteName)}" />
<link rel="canonical" href="${escapeHtml(origin)}/" />
<link rel="alternate" type="text/markdown" href="${escapeHtml(origin)}/llms.txt" title="LLMs Index" />
<script type="application/ld+json">${safeJsonLd(jsonLd)}</script>
</head>
<body>
<header>
<h1>${escapeHtml(siteName)}</h1>
${intro ? `<p>${escapeHtml(intro)}</p>` : ""}
${navHtml}
</header>
<main>
${sectionsHtml}
</main>
<footer>
<p>
<a href="${escapeHtml(origin)}/llms.txt">llms.txt</a> ·
<a href="${escapeHtml(origin)}/llms-full.txt">llms-full.txt</a> ·
<a href="${escapeHtml(origin)}/sitemap.xml">sitemap.xml</a>
</p>
</footer>
</body>
</html>
`;
}

function buildLinkHeader(origin, route) {
  if (route.kind === "home") {
    return `<${origin}/llms.txt>; rel="alternate"; type="text/markdown", <${origin}/sitemap.xml>; rel="sitemap"; type="application/xml"`;
  }
  return `<${origin}/md/${route.kind}/${route.slug}>; rel="alternate"; type="text/markdown", <${origin}/json/${route.kind}/${route.slug}>; rel="alternate"; type="application/json", <${origin}/llms.txt>; rel="describedby"; type="text/plain"`;
}

function appendVary(headers, ...values) {
  const existing = (headers.get("vary") || "")
    .split(",")
    .map((v) => v.trim())
    .filter(Boolean);
  const lowerSet = new Set(existing.map((v) => v.toLowerCase()));
  for (const val of values) {
    if (!lowerSet.has(val.toLowerCase())) {
      existing.push(val);
      lowerSet.add(val.toLowerCase());
    }
  }
  headers.set("vary", existing.join(", "));
}

/**
 * Fetch an anonymous guest subrequest from the same origin (strips Cookie/Authorization).
 */
async function fetchAnonymousOrigin(targetUrl, fetchImpl) {
  return fetchImpl(targetUrl, {
    method: "GET",
    headers: {
      Accept: "application/json, text/markdown, text/plain;q=0.9",
      "User-Agent": "LightSNS-GEO-Edge-Worker/1.0",
      [LOOP_GUARD_HEADER]: "1",
    },
    redirect: "follow",
  });
}

function getCacheTtl(env) {
  const n = Number.parseInt(env.CACHE_TTL_SECONDS || "", 10);
  if (Number.isNaN(n)) return DEFAULT_CACHE_TTL;
  return Math.max(0, Math.min(3600, n));
}

/**
 * Optional host whitelist for Cloudflare for SaaS zones hosting multiple domains.
 * When `ALLOWED_HOSTS` is unset/empty, all hosts matched by Worker Routes are handled.
 * @param {string} hostname
 * @param {Record<string, string | undefined>} env
 * @returns {boolean}
 */
export function isHostAllowed(hostname, env = {}) {
  const raw = (env.ALLOWED_HOSTS || "").trim();
  if (!raw) return true;
  const host = String(hostname || "").trim().toLowerCase();
  const allowed = raw
    .split(",")
    .map((s) => s.trim().toLowerCase())
    .filter(Boolean);
  return allowed.length === 0 || allowed.includes(host);
}

function getUpstreamOrigin(defaultOrigin, env = {}) {
  const custom = (env.ORIGIN_URL || "").trim().replace(/\/+$/, "");
  if (custom.startsWith("https://") || custom.startsWith("http://")) {
    return custom;
  }
  return defaultOrigin;
}

async function handleRequest(request, env = {}, ctx = {}, deps = {}) {
  const fetchImpl = deps.fetch || fetch;
  const edgeCache =
    deps.cache !== undefined
      ? deps.cache
      : typeof caches !== "undefined" && caches.default
        ? caches.default
        : null;

  const method = request.method.toUpperCase();
  if (method !== "GET" && method !== "HEAD") {
    return fetchImpl(request);
  }

  // Prevent infinite loops if the Worker is ever bound to a broad route
  if (request.headers.get(LOOP_GUARD_HEADER) === "1") {
    return fetchImpl(request);
  }

  const url = new URL(request.url);
  if (!isHostAllowed(url.hostname, env)) {
    return fetchImpl(request);
  }

  const route = parseRoute(url.pathname);
  if (!route) {
    return fetchImpl(request);
  }

  const origin = url.origin;
  const upstreamOrigin = getUpstreamOrigin(origin, env);
  const isHead = method === "HEAD";
  const markdownRequested = wantsMarkdown(request.headers.get("accept"));
  const botCategory = markdownRequested ? null : getVerifiedBotCategory(request, env);

  // Branch 3: Human browsers, Googlebot, and unverified/spoofed crawlers -> pass-through
  if (!markdownRequested && !botCategory) {
    const originResp = await fetchImpl(request);
    if (env.ADD_LINK_HEADER === "0") {
      return originResp;
    }
    const ct = (originResp.headers.get("content-type") || "").toLowerCase();
    if (originResp.status !== 200 || !ct.includes("text/html")) {
      return originResp;
    }
    const headers = new Headers(originResp.headers);
    appendVary(headers, "Accept");
    if (!headers.has("link")) {
      headers.set("link", buildLinkHeader(origin, route));
    }
    return new Response(isHead ? null : originResp.body, {
      status: originResp.status,
      statusText: originResp.statusText,
      headers,
    });
  }

  const includeComments = env.INCLUDE_COMMENTS !== "0";
  const ttl = getCacheTtl(env);
  const skipCache = request.headers.get("x-geo-no-cache") === "1" || ttl <= 0;
  const variant = markdownRequested ? "md" : route.kind === "home" ? "ai_home" : "ai_html";
  const canonicalPath = route.kind === "home" ? "/" : `/${route.kind}/${route.slug}`;
  const cacheKeyUrl = new URL(canonicalPath, origin);
  cacheKeyUrl.searchParams.set("__cf_geo_variant", variant);
  if (includeComments && route.kind !== "home") {
    cacheKeyUrl.searchParams.set("comments", "1");
  }
  const cacheKey = new Request(cacheKeyUrl.toString(), { method: "GET" });

  // Serve from isolated edge cache when available
  if (edgeCache && !skipCache) {
    const cached = await edgeCache.match(cacheKey);
    if (cached) {
      const headers = new Headers(cached.headers);
      headers.set("cache-control", "public, max-age=60, s-maxage=0");
      headers.set("x-geo-cache", "HIT");
      if (botCategory) headers.set("x-geo-bot-category", botCategory);
      return new Response(isHead ? null : cached.body, {
        status: cached.status,
        headers,
      });
    }
  }

  try {
    // Branch 1: HTTP Content Negotiation (`Accept: text/markdown`)
    if (markdownRequested) {
      const targetPath =
        route.kind === "home"
          ? "/llms.txt"
          : `/md/${route.kind}/${encodeURIComponent(route.slug)}${includeComments ? "?comments=1" : ""}`;
      const subResp = await fetchAnonymousOrigin(`${upstreamOrigin}${targetPath}`, fetchImpl);
      if (subResp.status !== 200) {
        // Paid/gated/private/deleted content -> fail open to normal origin response
        return fetchImpl(request);
      }
      const mdBody = await subResp.text();
      if (!mdBody.trim()) {
        return fetchImpl(request);
      }

      const outHeaders = new Headers({
        "content-type": "text/markdown; charset=utf-8",
        "cache-control": "public, max-age=60, s-maxage=0",
        vary: "Accept, User-Agent",
        link: buildLinkHeader(origin, route),
        "x-markdown-tokens": String(estimateMarkdownTokens(mdBody)),
        "x-geo-edge-mode": "markdown",
        "x-geo-cache": "MISS",
      });

      if (edgeCache && !skipCache) {
        const cacheHeaders = new Headers(outHeaders);
        cacheHeaders.set("cache-control", `public, max-age=${ttl}`);
        const cacheable = new Response(mdBody, { status: 200, headers: cacheHeaders });
        const putPromise = edgeCache.put(cacheKey, cacheable);
        if (typeof ctx.waitUntil === "function") ctx.waitUntil(putPromise);
        else await putPromise;
      }

      return new Response(isHead ? null : mdBody, { status: 200, headers: outHeaders });
    }

    // Branch 2: Cloudflare Verified AI Bot (`AI Crawler` / `AI Search` / `AI Assistant`)
    let htmlBody = "";
    if (route.kind === "home") {
      const subResp = await fetchAnonymousOrigin(`${upstreamOrigin}/llms.txt`, fetchImpl);
      if (subResp.status !== 200) {
        return fetchImpl(request);
      }
      const llmsTxt = await subResp.text();
      if (!llmsTxt.trim()) {
        return fetchImpl(request);
      }
      htmlBody = renderHomeHtmlFromLlms(llmsTxt, env.SITE_NAME || "", origin);
    } else {
      const targetPath = `/json/${route.kind}/${encodeURIComponent(route.slug)}${includeComments ? "?comments=1" : ""}`;
      const subResp = await fetchAnonymousOrigin(`${upstreamOrigin}${targetPath}`, fetchImpl);
      if (subResp.status !== 200) {
        // Paid/gated/private/deleted content -> fail open to normal origin response
        return fetchImpl(request);
      }
      let doc;
      try {
        doc = await subResp.json();
      } catch {
        return fetchImpl(request);
      }
      if (!doc || doc.ok !== true) {
        return fetchImpl(request);
      }
      htmlBody = renderPostHtml(doc, env.SITE_NAME || "", origin);
    }

    const outHeaders = new Headers({
      "content-type": "text/html; charset=utf-8",
      "cache-control": "public, max-age=60, s-maxage=0",
      vary: "Accept, User-Agent",
      link: buildLinkHeader(origin, route),
      "x-geo-edge-mode": "ai-html",
      "x-geo-bot-category": botCategory,
      "x-geo-cache": "MISS",
    });

    if (edgeCache && !skipCache) {
      const cacheHeaders = new Headers(outHeaders);
      cacheHeaders.set("cache-control", `public, max-age=${ttl}`);
      const cacheable = new Response(htmlBody, { status: 200, headers: cacheHeaders });
      const putPromise = edgeCache.put(cacheKey, cacheable);
      if (typeof ctx.waitUntil === "function") ctx.waitUntil(putPromise);
      else await putPromise;
    }

    return new Response(isHead ? null : htmlBody, { status: 200, headers: outHeaders });
  } catch {
    // Always fail open to origin so the site never serves a 5xx due to edge rendering
    return fetchImpl(request);
  }
}

export { handleRequest };

export default {
  async fetch(request, env, ctx) {
    return handleRequest(request, env, ctx);
  },
};
