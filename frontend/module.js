(function () {
    'use strict';

    var MOD_ID = 'usdfan-pc-page-geo-article';

    function esc(s) {
        return String(s == null ? '' : s)
            .replace(/&/g, '&amp;')
            .replace(/</g, '&lt;')
            .replace(/>/g, '&gt;')
            .replace(/"/g, '&quot;')
            .replace(/'/g, '&#39;');
    }

    function safeUrl(url) {
        var s = String(url || '').trim();
        if (!s) return '';
        if (s.charAt(0) === '/' || s.indexOf('https://') === 0 || s.indexOf('http://') === 0) {
            return s;
        }
        return '';
    }

    function toast(msg, type) {
        if (window.LS && LS.ui && LS.ui.toast) {
            var fn = LS.ui.toast[type || 'success'] || LS.ui.toast.info;
            if (typeof fn === 'function') {
                fn(msg);
                return;
            }
        }
        alert(msg);
    }

    function copyText(text) {
        var val = String(text || '').trim();
        if (!val) return;
        if (navigator.clipboard && navigator.clipboard.writeText) {
            navigator.clipboard.writeText(val).then(function () {
                toast('已复制链接：' + val, 'success');
            }).catch(function () {
                fallbackCopy(val);
            });
            return;
        }
        fallbackCopy(val);
    }

    function fallbackCopy(val) {
        var ta = document.createElement('textarea');
        ta.value = val;
        ta.style.position = 'fixed';
        ta.style.opacity = '0';
        document.body.appendChild(ta);
        ta.select();
        try {
            document.execCommand('copy');
            toast('已复制链接：' + val, 'success');
        } catch (_e) {
            toast('复制失败，请手动复制', 'error');
        }
        document.body.removeChild(ta);
    }

    function epIcon(key) {
        if (key === 'md') return 'ri-markdown-line';
        if (key === 'json' || key === 'words_api') return 'ri-braces-line';
        if (key === 'sitemap' || key === 'sitemap_txt') return 'ri-node-tree';
        if (key === 'robots') return 'ri-robot-2-line';
        return 'ri-file-code-line';
    }

    function renderPostList(items, filterKind) {
        var list = (items || []).filter(function (it) {
            return !filterKind || filterKind === 'all' || it.kind === filterKind;
        });
        if (!list.length) {
            return '<div class="geo-empty">暂无符合条件的公开内容</div>';
        }
        var html = '';
        for (var i = 0; i < list.length; i++) {
            var item = list[i];
            var kindCls = item.kind === 'article' ? 'is-article' : 'is-words';
            var metaParts = [];
            if (item.bbs_name) metaParts.push('<span>' + esc(item.bbs_name) + '</span>');
            if (item.author_name) metaParts.push('<span>' + esc(item.author_name) + '</span>');
            if (item.published_text) metaParts.push('<span>' + esc(item.published_text) + '</span>');
            metaParts.push('<span>浏览 ' + Number(item.views || 0) + '</span>');

            html += '<div class="geo-post-row">' +
                '<div class="geo-post-info">' +
                    '<div class="geo-post-top">' +
                        '<span class="geo-kind-tag ' + kindCls + '">' + esc(item.kind_label || item.kind) + '</span>' +
                        '<a class="geo-post-title" dir="auto" href="' + esc(safeUrl(item.url || item.path)) + '" target="_blank" rel="noopener">' +
                            esc(item.title || ('#' + item.id)) +
                        '</a>' +
                    '</div>' +
                    '<div class="geo-post-meta">' + metaParts.join('<span>·</span>') + '</div>' +
                '</div>' +
                '<div class="geo-post-ops">' +
                    '<a class="geo-btn-ghost" href="' + esc(safeUrl(item.md_url || item.md_path)) + '" target="_blank" rel="noopener"><i class="ri-external-link-line"></i>MD</a>' +
                    '<a class="geo-btn-ghost" href="' + esc(safeUrl(item.json_url || item.json_path)) + '" target="_blank" rel="noopener"><i class="ri-braces-line"></i>JSON</a>' +
                    '<button type="button" class="geo-btn-ghost geo-btn-icon" title="复制 Markdown 地址" data-copy="' + esc(item.md_url || item.md_path) + '"><i class="ri-file-copy-line"></i></button>' +
                '</div>' +
            '</div>';
        }
        return html;
    }

    function renderDashboard(data, state) {
        var m = (data && data.metrics) || {};
        var labels = (data && data.labels) || { article: '文章', words: '动态' };
        var endpoints = (data && data.endpoints) || [];
        var routes = (data && data.public_routes) || [];
        var items = (data && data.recent_items) || [];

        var settingsHref = '';
        if (window.ls && ls.admin_path) {
            settingsHref = ls.admin_path + '#page=module-settings&platform=pc&type=page&module=' + MOD_ID;
        }

        var epHtml = '';
        for (var i = 0; i < endpoints.length; i++) {
            var ep = endpoints[i];
            var openUrl = safeUrl(ep.open_url);
            epHtml += '<div class="geo-ep-row">' +
                '<div class="geo-ep-main">' +
                    '<i class="geo-ep-icon ' + epIcon(ep.key) + '"></i>' +
                    '<span class="geo-ep-name">' + esc(ep.name) + '</span>' +
                    '<span class="geo-ep-badge">' + esc(ep.badge) + '</span>' +
                    '<code class="geo-ep-path">' + esc(ep.display_path) + '</code>' +
                    '<span class="geo-ep-desc">' + esc(ep.desc) + '</span>' +
                '</div>' +
                '<div class="geo-ep-actions">' +
                    (openUrl
                        ? '<a class="geo-btn-ghost" href="' + esc(openUrl) + '" target="_blank" rel="noopener"><i class="ri-external-link-line"></i>打开</a>'
                        : '') +
                    '<button type="button" class="geo-btn-ghost geo-btn-icon" title="复制地址" data-copy="' + esc(ep.copy_url || '') + '">' +
                        '<i class="ri-file-copy-line"></i>' +
                    '</button>' +
                '</div>' +
            '</div>';
        }

        var routeChips = '';
        if (routes.length) {
            for (var r = 0; r < routes.length; r++) {
                var rt = routes[r];
                var label = rt.title ? rt.title : rt.path;
                var cls = rt.title ? 'geo-route-chip' : 'geo-route-chip is-mono';
                routeChips += '<a class="' + cls + '" href="' + esc(safeUrl(rt.path)) + '" target="_blank" rel="noopener" title="' + esc(rt.path) + '">' +
                    esc(label) +
                '</a>';
            }
        } else {
            routeChips = '<div class="geo-empty">暂无公开路由</div>';
        }

        var filterKind = state.filterKind || 'all';
        var wrapCls = 'usdfan-geo-wrap' + (state.mobile ? ' is-mobile' : '');

        return '<div class="' + wrapCls + '">' +
            '<section class="geo-card geo-hero">' +
                '<div class="geo-hero-title"><i class="ri-global-line"></i><span>GEO 内容索引</span></div>' +
                '<div class="geo-hero-sub">给搜索引擎与生成式 AI 的公开内容索引：Sitemap、llms.txt 目录、全文与单篇 Markdown / JSON。</div>' +
            '</section>' +

            '<section class="geo-card">' +
                '<div class="geo-sec-head">' +
                    '<div class="geo-sec-title"><i class="ri-tools-line"></i><span>构建状态</span><span class="geo-sec-note">· 每日 03:10 自动预构建 &amp; 变更后 30 秒后台预热</span></div>' +
                    '<div class="geo-head-actions">' +
                        (settingsHref
                            ? '<a class="geo-btn-ghost" href="' + esc(settingsHref) + '"><i class="ri-settings-3-line"></i>设置</a>'
                            : '') +
                        '<button type="button" class="geo-btn-rebuild' + (state.rebuilding ? ' is-busy' : '') + '" data-action="rebuild"' + (state.rebuilding ? ' disabled' : '') + '>' +
                            '<i class="ri-refresh-line"></i><span>' + (state.rebuilding ? '正在重建...' : '重建缓存') + '</span>' +
                        '</button>' +
                    '</div>' +
                '</div>' +

                '<div class="geo-metrics-grid">' +
                    '<div class="geo-tile">' +
                        '<span class="geo-tile-label">目录构建</span>' +
                        '<span class="geo-tile-val">' + esc(m.built_at_text || '—') + '</span>' +
                    '</div>' +
                    '<div class="geo-tile">' +
                        '<span class="geo-tile-label">公开内容</span>' +
                        '<span class="geo-tile-val">' + Number(m.public_count || 0) + '</span>' +
                        '<span class="geo-tile-sub">' + esc(labels.article) + ' ' + Number(m.article_count || 0) + ' · ' + esc(labels.words) + ' ' + Number(m.words_count || 0) + '</span>' +
                    '</div>' +
                    '<div class="geo-tile">' +
                        '<span class="geo-tile-label">全文导出</span>' +
                        '<span class="geo-tile-val">' + Number(m.full_export_count || 0) + '</span>' +
                    '</div>' +
                    '<div class="geo-tile">' +
                        '<span class="geo-tile-label">公开页面</span>' +
                        '<span class="geo-tile-val">' + Number(m.public_routes_count || 0) + '</span>' +
                    '</div>' +
                    '<div class="geo-tile">' +
                        '<span class="geo-tile-label">目录 / 全文</span>' +
                        '<span class="geo-tile-val">' + esc(m.size_text || '0.0 KB / 0.0 KB') + '</span>' +
                    '</div>' +
                    '<div class="geo-tile">' +
                        '<span class="geo-tile-label">扫描 / 跳过</span>' +
                        '<span class="geo-tile-val">' + esc(m.scan_skip_text || '0 / 0') + '</span>' +
                    '</div>' +
                    '<div class="geo-tile">' +
                        '<span class="geo-tile-label">板块二次校验</span>' +
                        '<span class="geo-tile-val">' + esc(m.bbs_check_text || '0 / 0') + '</span>' +
                    '</div>' +
                    '<div class="geo-tile">' +
                        '<span class="geo-tile-label">最近失效</span>' +
                        '<span class="geo-tile-val">' + esc(m.last_invalidated_text || '—') + '</span>' +
                    '</div>' +
                '</div>' +

                '<div class="geo-endpoints">' + epHtml + '</div>' +

                '<div class="geo-skip-foot">' +
                    '<span>跳过原因：权限限制 × ' + Number(m.skipped_perm || 0) + '</span>' +
                    '<span>正文过短 × ' + Number(m.skipped_short || 0) + '</span>' +
                    '<span>状态不符 × ' + Number(m.skipped_status || 0) + '</span>' +
                '</div>' +
            '</section>' +

            '<section class="geo-card">' +
                '<div class="geo-sec-head">' +
                    '<div class="geo-sec-title">' +
                        '<i class="ri-window-line"></i>' +
                        '<span>公开页面</span>' +
                        '<span class="geo-count-pill">' + Number(m.public_routes_count || 0) + '</span>' +
                    '</div>' +
                    '<span class="geo-sec-note">宿主公开路由里能直接打开、不带参数的页面。</span>' +
                '</div>' +
                '<div class="geo-routes-chips">' + routeChips + '</div>' +
            '</section>' +

            '<section class="geo-card">' +
                '<div class="geo-sec-head">' +
                    '<div class="geo-sec-title">' +
                        '<i class="ri-file-list-3-line"></i>' +
                        '<span>公开内容</span>' +
                        '<span class="geo-count-pill">' + Number(m.public_count || 0) + '</span>' +
                        '<span class="geo-sec-note">· 列出最近 100 篇</span>' +
                    '</div>' +
                    '<div class="geo-filter-bar">' +
                        '<span>内容类型</span>' +
                        '<select class="geo-select" data-role="kind-filter">' +
                            '<option value="all"' + (filterKind === 'all' ? ' selected' : '') + '>全部</option>' +
                            '<option value="article"' + (filterKind === 'article' ? ' selected' : '') + '>' + esc(labels.article) + '</option>' +
                            '<option value="words"' + (filterKind === 'words' ? ' selected' : '') + '>' + esc(labels.words) + '</option>' +
                        '</select>' +
                    '</div>' +
                '</div>' +
                '<div class="geo-post-list" data-role="post-list">' +
                    renderPostList(items, filterKind) +
                '</div>' +
            '</section>' +
        '</div>';
    }

    function launch(env) {
        var state = {
            mobile: !!env.mobile,
            filterKind: 'all',
            rebuilding: false,
            data: null,
            disposed: false
        };

        var hostEl = env.container;

        function callAction(actionName) {
            return LS.request(env.action + actionName, {}, { api_type: 'full', timeout: 60000 });
        }

        function paint() {
            if (state.disposed) return;
            hostEl.innerHTML = renderDashboard(state.data, state);
        }

        function onClick(e) {
            var copyBtn = e.target.closest('[data-copy]');
            if (copyBtn) {
                e.preventDefault();
                copyText(copyBtn.getAttribute('data-copy'));
                return;
            }
            var rebuildBtn = e.target.closest('[data-action="rebuild"]');
            if (rebuildBtn && !state.rebuilding) {
                e.preventDefault();
                state.rebuilding = true;
                paint();
                callAction('rebuild').then(function (res) {
                    state.rebuilding = false;
                    if (!res || res.code !== 1) {
                        toast((res && res.msg) || '重建失败', 'error');
                        paint();
                        return;
                    }
                    state.data = res.data;
                    paint();
                    toast(res.msg || '缓存已重建', 'success');
                }).catch(function () {
                    state.rebuilding = false;
                    paint();
                    toast('重建请求失败', 'error');
                });
            }
        }

        function onChange(e) {
            var sel = e.target.closest('[data-role="kind-filter"]');
            if (!sel) return;
            state.filterKind = sel.value || 'all';
            var listEl = hostEl.querySelector('[data-role="post-list"]');
            if (listEl && state.data) {
                listEl.innerHTML = renderPostList(state.data.recent_items || [], state.filterKind);
            }
        }

        hostEl.addEventListener('click', onClick);
        hostEl.addEventListener('change', onChange);

        if (window.LS && LS.ui && typeof LS.ui.loadingHtml === 'function') {
            hostEl.innerHTML = LS.ui.loadingHtml();
        }

        var readyPromise = callAction('dashboard').then(function (res) {
            if (state.disposed) return;
            if (!res || res.code !== 1) {
                var emptyHtml = (window.LS && LS.ui && typeof LS.ui.empty === 'function')
                    ? LS.ui.empty((res && res.msg) || '暂无权限查看此页面')
                    : '<div class="geo-empty">' + esc((res && res.msg) || '暂无权限查看此页面') + '</div>';
                hostEl.innerHTML = emptyHtml;
                return;
            }
            state.data = res.data;
            paint();
        });

        return {
            ready: readyPromise,
            leave: function () {
                state.disposed = true;
                hostEl.removeEventListener('click', onClick);
                hostEl.removeEventListener('change', onChange);
            }
        };
    }

    window.UsdfanGeoArticle = {
        launch: launch
    };

    // 仅在当前页面路由归属本模块时启动整页渲染，防止 slot.html 注入页面误触发
    if (!window.module || window.module.id !== MOD_ID || !window.module.action_base) {
        return;
    }

    LS.header();
    var root = document.createElement('div');
    root.className = 'ls-page-content';
    document.body.appendChild(root);

    var instance = launch({
        action: window.module.action_base,
        asset: window.module.asset_base,
        version: String(window.module.version || '1.0.0'),
        container: root,
        mobile: false
    });

    instance.ready.finally(function () {
        LS.footer();
    });
}());
