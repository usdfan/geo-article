use std::collections::{HashMap, HashSet};
use serde_json::{json, Value};

pub const MODULE_ID: &str = "usdfan-pc-page-geo-article";

#[cfg(target_arch = "wasm32")]
mod wasm_entry {
    wit_bindgen::generate!({ path: "wit", world: "runtime" });

    struct Module;

    impl exports::lightsns::module::guest::Guest for Module {
        fn handle(event: String, input: String) -> Result<String, String> {
            super::handle_event(&event, &input)
        }
    }

    export!(Module);

    pub fn raw_host_call(operation: &str, input: &str) -> Result<String, String> {
        lightsns::module::host::call(operation, input)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn host_call(operation: &str, _input: &Value) -> Result<Value, String> {
    Err(format!("Host unavailable on native test target: {}", operation))
}

#[cfg(target_arch = "wasm32")]
fn host_call(operation: &str, input: &Value) -> Result<Value, String> {
    let raw = wasm_entry::raw_host_call(operation, &input.to_string())?;
    let env: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    if env["ok"].as_bool() == Some(true) {
        Ok(env.get("data").cloned().unwrap_or(Value::Null))
    } else {
        let code = env["code"].as_str().unwrap_or("INTERNAL");
        let msg = env["message"].as_str().unwrap_or("操作失败");
        Err(format!("{}: {}", code, msg))
    }
}

const HOOK_NAMES: &[&str] = &[
    "post.published",
    "post.updated",
    "post.deleted",
    "post.status_changed",
    "post.moved_bbs",
    "user.updated",
    "user.deleted",
];

const SLOT_DETAIL_DISCOVERY: &str = "pc.global.body_end_html";

const SETTING_KEYS: &[&str] = &[
    "usdfan_geo_route",
    "usdfan_geo_platform",
    "usdfan_geo_intro",
    "usdfan_geo_scan_limit",
    "usdfan_geo_full_limit",
    "usdfan_geo_min_chars",
    "usdfan_geo_exclude_bbs",
    "usdfan_geo_include_comments",
    "usdfan_geo_comments_limit",
    "usdfan_geo_inject_discovery",
    "usdfan_geo_sitemap_include_bbs",
    "usdfan_geo_sitemap_include_tags",
    "usdfan_geo_sitemap_include_users",
    "usdfan_geo_sitemap_include_gated",
    "usdfan_geo_sitemap_custom_urls",
    "usdfan_geo_sitemap_exclude_paths",
    "usdfan_geo_robots_txt",
];

const SCHEDULED_TASK_NAME: &str = "scheduled_rebuild";

pub fn handle_event(event: &str, raw_input: &str) -> Result<String, String> {
    let input: Value = if raw_input.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(raw_input).map_err(|e| format!("入参 JSON 解析失败：{}", e))?
    };
    let out = dispatch(event, &input)?;
    serde_json::to_string(&out).map_err(|e| format!("出参 JSON 序列化失败：{}", e))
}

fn dispatch(event: &str, input: &Value) -> Result<Value, String> {
    match event {
        "install" | "update" | "enable" => on_activate(),
        "disable" => Ok(Value::Null),
        "uninstall" => on_uninstall(),
        "page.request" => handle_page_request(input),
        "dashboard" => action_dashboard(input, false),
        "rebuild" => action_dashboard(input, true),
        "scheduled_rebuild" => handle_scheduled_rebuild(input),
        "slot.html" => handle_slot_html(input),
        "post.published"
        | "post.updated"
        | "post.deleted"
        | "post.status_changed"
        | "post.moved_bbs"
        | "user.updated"
        | "user.deleted" => handle_invalidation_hook(event, input),
        other => Err(format!("模块事件不存在：{}", other)),
    }
}

// ============================================================================
// Value & Setting Helpers
// ============================================================================

pub fn text_of(value: &Value, default: &str) -> String {
    match value.as_str().map(str::trim) {
        Some(text) if !text.is_empty() => text.to_owned(),
        _ => default.to_owned(),
    }
}

pub fn flag_of(value: &Value, default: bool) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_i64() != Some(0),
        Value::String(text) => {
            let t = text.trim();
            if t.is_empty() {
                default
            } else {
                matches!(t.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes")
            }
        }
        _ => default,
    }
}

pub fn val_u64(v: &Value) -> u64 {
    v.as_u64()
        .or_else(|| v.as_i64().and_then(|n| u64::try_from(n).ok()))
        .or_else(|| v.as_f64().and_then(|f| if f >= 0.0 { Some(f as u64) } else { None }))
        .or_else(|| {
            v.as_str().and_then(|s| {
                let t = s.trim();
                t.parse::<u64>()
                    .ok()
                    .or_else(|| t.split('.').next().and_then(|p| p.parse::<u64>().ok()))
            })
        })
        .unwrap_or(0)
}

pub fn val_i64(v: &Value) -> i64 {
    v.as_i64()
        .or_else(|| v.as_u64().and_then(|n| i64::try_from(n).ok()))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
        .unwrap_or(0)
}

pub fn clamp_u64(v: &Value, default: u64, min: u64, max: u64) -> u64 {
    if v.is_null() {
        return default;
    }
    if let Some(s) = v.as_str() {
        if s.trim().is_empty() {
            return default;
        }
    }
    let parsed = v
        .as_u64()
        .or_else(|| v.as_i64().map(|n| if n < 0 { 0 } else { n as u64 }))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
        .unwrap_or(default);
    parsed.clamp(min, max)
}

pub fn id_list_of(value: &Value) -> Vec<u64> {
    let mut ids = Vec::new();
    match value {
        Value::String(text) => {
            for piece in text.split(|c: char| c == ',' || c == '，' || c.is_whitespace()) {
                if let Ok(id) = piece.trim().parse::<u64>() {
                    if id > 0 && !ids.contains(&id) {
                        ids.push(id);
                    }
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                let parsed = item
                    .as_u64()
                    .or_else(|| item.as_str().and_then(|s| s.trim().parse::<u64>().ok()));
                if let Some(id) = parsed {
                    if id > 0 && !ids.contains(&id) {
                        ids.push(id);
                    }
                }
            }
        }
        Value::Number(n) => {
            if let Some(id) = n.as_u64() {
                if id > 0 {
                    ids.push(id);
                }
            }
        }
        _ => {}
    }
    ids
}

#[derive(Debug, Clone)]
pub struct GeoConfig {
    pub route: String,
    pub intro: String,
    pub scan_limit: usize,
    pub full_limit: usize,
    pub min_chars: usize,
    pub exclude_bbs: HashSet<u64>,
    pub include_comments: bool,
    pub comments_limit: u32,
    pub inject_discovery: bool,
    pub sitemap_include_bbs: bool,
    pub sitemap_include_tags: bool,
    pub sitemap_include_users: bool,
    pub sitemap_include_gated: bool,
    pub sitemap_custom_urls: Vec<String>,
    pub sitemap_exclude_paths: Vec<String>,
    pub robots_txt: String,
}

pub fn parse_line_list(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in raw.replace("\r\n", "\n").lines() {
        let t = line.trim();
        if !t.is_empty() && !t.starts_with('#') && !out.iter().any(|x| x == t) {
            out.push(t.to_string());
        }
    }
    out
}

impl GeoConfig {
    pub fn from_settings(settings: &Value) -> Self {
        let mut route = text_of(&settings["usdfan_geo_route"], "/geo");
        if !route.starts_with('/') {
            route = format!("/{}", route);
        }
        Self {
            route,
            intro: settings["usdfan_geo_intro"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_string(),
            scan_limit: clamp_u64(&settings["usdfan_geo_scan_limit"], 1000, 100, 3000) as usize,
            full_limit: clamp_u64(&settings["usdfan_geo_full_limit"], 30, 5, 200) as usize,
            min_chars: clamp_u64(&settings["usdfan_geo_min_chars"], 10, 0, 500) as usize,
            exclude_bbs: id_list_of(&settings["usdfan_geo_exclude_bbs"])
                .into_iter()
                .collect(),
            include_comments: flag_of(&settings["usdfan_geo_include_comments"], false),
            comments_limit: clamp_u64(&settings["usdfan_geo_comments_limit"], 20, 1, 100) as u32,
            inject_discovery: flag_of(&settings["usdfan_geo_inject_discovery"], true),
            sitemap_include_bbs: flag_of(&settings["usdfan_geo_sitemap_include_bbs"], true),
            sitemap_include_tags: flag_of(&settings["usdfan_geo_sitemap_include_tags"], true),
            sitemap_include_users: flag_of(&settings["usdfan_geo_sitemap_include_users"], false),
            sitemap_include_gated: flag_of(&settings["usdfan_geo_sitemap_include_gated"], false),
            sitemap_custom_urls: parse_line_list(
                settings["usdfan_geo_sitemap_custom_urls"]
                    .as_str()
                    .unwrap_or(""),
            ),
            sitemap_exclude_paths: parse_line_list(
                settings["usdfan_geo_sitemap_exclude_paths"]
                    .as_str()
                    .unwrap_or(""),
            ),
            robots_txt: settings["usdfan_geo_robots_txt"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_string(),
        }
    }
}

fn load_config() -> GeoConfig {
    let settings = host_call("options.module.get", &json!({ "keys": SETTING_KEYS }))
        .unwrap_or_else(|_| json!({}));
    GeoConfig::from_settings(&settings)
}

// ============================================================================
// Pure Timezone, URL, Query & HTML/Markdown Helpers
// ============================================================================

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y as i32, m as u32, d as u32)
}

pub fn zone_offset_at(zone: &Value, utc_ts: i64) -> i64 {
    let mut offset = zone["offset"].as_i64().unwrap_or(28800);
    if let Some(transitions) = zone["transitions"].as_array() {
        for tr in transitions {
            if let Some(arr) = tr.as_array() {
                if arr.len() >= 2 {
                    let at = val_i64(&arr[0]);
                    let next_off = val_i64(&arr[1]);
                    if utc_ts >= at {
                        offset = next_off;
                    } else {
                        break;
                    }
                }
            }
        }
    }
    offset
}

pub fn format_iso8601_utc(unix_secs: i64) -> String {
    if unix_secs <= 0 {
        return String::new();
    }
    let days = unix_secs.div_euclid(86400);
    let rem = unix_secs.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", y, m, d, hh, mm, ss)
}

pub fn format_site_wall_minute(unix_secs: i64, zone: &Value) -> String {
    if unix_secs <= 0 {
        return "—".to_string();
    }
    let local = unix_secs + zone_offset_at(zone, unix_secs);
    let days = local.div_euclid(86400);
    let rem = local.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    format!("{:04}-{:02}-{:02} {:02}:{:02}", y, m, d, hh, mm)
}

pub fn format_site_date(unix_secs: i64, zone: &Value) -> String {
    if unix_secs <= 0 {
        return String::new();
    }
    let local = unix_secs + zone_offset_at(zone, unix_secs);
    let days = local.div_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    format!("{:04}-{:02}-{:02}", y, m, d)
}

pub fn format_bytes_kb(bytes: usize) -> String {
    if bytes == 0 {
        return "0.0 KB".to_string();
    }
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB", (bytes as f64) / (1024.0 * 1024.0))
    } else {
        format!("{:.1} KB", (bytes as f64) / 1024.0)
    }
}

pub fn percent_decode(input: &str, plus_as_space: bool) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if plus_as_space && b == b'+' {
            out.push(b' ');
            i += 1;
        } else if b == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
            out.push(b);
            i += 1;
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_query_map(query: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let q = query.trim().trim_start_matches('?');
    if q.is_empty() {
        return map;
    }
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = match pair.split_once('=') {
            Some((k, v)) => (k, v),
            None => (pair, ""),
        };
        let key = percent_decode(k, true).trim().to_string();
        if !key.is_empty() {
            map.insert(key, percent_decode(v, true));
        }
    }
    map
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocFormat {
    Markdown,
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeoRoute {
    LlmsTxt,
    LlmsFullTxt,
    SitemapXml,
    SitemapTxt,
    RobotsTxt,
    WordsListJson,
    SingleDoc {
        format: DocFormat,
        kind: String,
        identifier: String,
    },
    NotFoundRaw {
        is_json: bool,
    },
    AdminPage,
}

pub fn parse_geo_request_path(raw_path: &str) -> GeoRoute {
    let trimmed = raw_path.trim();
    let path = if trimmed.len() > 1 {
        trimmed.trim_end_matches('/')
    } else {
        trimmed
    };

    if path == "/llms.txt" {
        return GeoRoute::LlmsTxt;
    }
    if path == "/llms-full.txt" {
        return GeoRoute::LlmsFullTxt;
    }
    if path == "/sitemap.xml" {
        return GeoRoute::SitemapXml;
    }
    if path == "/sitemap.txt" {
        return GeoRoute::SitemapTxt;
    }
    if path == "/robots.txt" {
        return GeoRoute::RobotsTxt;
    }
    if path == "/json/words" {
        return GeoRoute::WordsListJson;
    }

    let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    if let Some(&first) = segments.first() {
        if first == "md" || first == "json" {
            let is_json = first == "json";
            if segments.len() == 3 {
                let kind = percent_decode(segments[1], false).trim().to_ascii_lowercase();
                if kind == "article" || kind == "words" {
                    let mut ident = percent_decode(segments[2], false).trim().to_string();
                    if let Some(stripped) = ident.strip_suffix(".md") {
                        ident = stripped.to_string();
                    } else if let Some(stripped) = ident.strip_suffix(".json") {
                        ident = stripped.to_string();
                    }
                    if !ident.is_empty()
                        && ident.len() <= 64
                        && ident.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                    {
                        return GeoRoute::SingleDoc {
                            format: if is_json {
                                DocFormat::Json
                            } else {
                                DocFormat::Markdown
                            },
                            kind,
                            identifier: ident,
                        };
                    }
                }
            }
            return GeoRoute::NotFoundRaw { is_json };
        }
    }

    GeoRoute::AdminPage
}

pub fn extract_slug_from_path(post_path: &str, fallback_id: u64) -> String {
    let clean = post_path.trim().trim_end_matches('/');
    if let Some(last) = clean.rsplit('/').next() {
        let s = last.trim();
        if !s.is_empty() && s.len() <= 64 {
            return s.to_string();
        }
    }
    fallback_id.to_string()
}

pub fn full_url(home_url: &str, path_or_url: &str) -> String {
    let p = path_or_url.trim();
    if p.is_empty() {
        return String::new();
    }
    if p.starts_with("https://") || p.starts_with("http://") {
        return p.to_string();
    }
    let base = home_url.trim().trim_end_matches('/');
    if base.is_empty() {
        if p.starts_with('/') {
            p.to_string()
        } else {
            format!("/{}", p)
        }
    } else if p.starts_with('/') {
        format!("{}{}", base, p)
    } else {
        format!("{}/{}", base, p)
    }
}

pub fn is_strictly_open_power(power_raw: &str, price_val: &Value) -> bool {
    let p = power_raw.trim();
    if !p.is_empty() {
        for token in p.split(|c: char| c == ',' || c == '，' || c.is_whitespace()) {
            let tok = token.trim().to_ascii_lowercase();
            if !tok.is_empty() && tok != "open" {
                return false;
            }
        }
    }
    match price_val {
        Value::Null => {}
        Value::Number(n) => {
            if n.as_f64().unwrap_or(0.0) > 0.0 {
                return false;
            }
        }
        Value::String(s) => {
            let t = s.trim();
            if !t.is_empty() {
                if let Ok(v) = t.parse::<f64>() {
                    if v > 0.0 {
                        return false;
                    }
                } else {
                    return false;
                }
            }
        }
        _ => return false,
    }
    true
}

pub fn is_meta_unrestricted(meta: &Value) -> bool {
    if meta["post_code_locked"].as_bool() == Some(true) {
        return false;
    }
    if !text_of(&meta["locked_imgs"], "").is_empty() {
        return false;
    }
    if !text_of(&meta["power_password"], "").is_empty() {
        return false;
    }
    true
}

pub fn preclean_article_html(html: &str, home_url: &str) -> String {
    if html.trim().is_empty() {
        return String::new();
    }
    let base = home_url.trim().trim_end_matches('/');
    let mut out = html.replace("<p><br/></p>", "\n").replace("<p><br></p>", "\n");
    if !base.is_empty() {
        out = out
            .replace("src=\"/", &format!("src=\"{}/", base))
            .replace("src='/", &format!("src='{}/", base))
            .replace("href=\"/", &format!("href=\"{}/", base))
            .replace("href='/", &format!("href='{}/", base));
    }
    out
}

pub fn normalize_markdown_spacing(md: &str) -> String {
    let normalized = md.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines_out: Vec<&str> = Vec::new();
    let mut blank_run = 0usize;
    for line in normalized.lines() {
        if line.trim().is_empty() {
            blank_run += 1;
            if blank_run <= 1 {
                lines_out.push("");
            }
        } else {
            blank_run = 0;
            lines_out.push(line.trim_end());
        }
    }
    lines_out.join("\n").trim().to_string()
}

pub fn yaml_quote(s: &str) -> String {
    let mut escaped = String::with_capacity(s.len() + 2);
    escaped.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => {}
            '\t' => escaped.push(' '),
            c if c.is_control() => {}
            c => escaped.push(c),
        }
    }
    escaped.push('"');
    escaped
}

pub fn html_attr_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SitemapEntry {
    pub loc: String,
    pub lastmod: String,
    pub changefreq: &'static str,
    pub priority: &'static str,
}

pub fn is_sitemap_worthy_route(path: &str, kind: &str) -> bool {
    let p = path.trim();
    if p.is_empty() || p == "/" || p.contains('{') {
        return false;
    }
    // Exclude interactive/auth/utility/search/sub-console endpoints from GSC XML Sitemap
    let excluded_exact = [
        "/chat",
        "/notice-center",
        "/level",
        "/city",
        "/sns",
        "/search",
        "/mall/search",
        "/mall/coupons",
        "/login",
        "/scan",
        "/scan-login",
        "/pay/return",
        "/Oauth",
        "/CreateUser",
        "/llms.txt",
        "/llms-full.txt",
        "/sitemap.xml",
        "/sitemap.txt",
        "/robots.txt",
        "/json/words",
        "/sample-page",
    ];
    if excluded_exact.contains(&p) {
        return false;
    }
    let excluded_sub = ["/mine", "/manage", "/logs", "/blacklist", "/statistics", "/slots"];
    if excluded_sub.iter().any(|suf| p.ends_with(suf)) {
        return false;
    }
    if kind == "page" || p == "/bbs" || p == "/mall" || p == "/video-feed" || p == "/ad-center" {
        return true;
    }
    // Allow top-level single-segment public module landing pages
    p.starts_with('/') && !p[1..].contains('/')
}

pub fn is_sitemap_gated_previewable(power_raw: &str) -> bool {
    let p = power_raw.trim();
    if p.is_empty() {
        return true;
    }
    for token in p.split(|c: char| c == ',' || c == '，' || c.is_whitespace()) {
        let tok = token.trim().to_ascii_lowercase();
        if tok == "private" || tok == "password" {
            return false;
        }
    }
    true
}

pub fn url_matches_exclude(loc: &str, home_url: &str, exclude_rules: &[String]) -> bool {
    if exclude_rules.is_empty() {
        return false;
    }
    let base = home_url.trim().trim_end_matches('/');
    let rel_path = if !base.is_empty() {
        loc.strip_prefix(base).unwrap_or(loc)
    } else {
        loc
    };
    let clean_rel = if rel_path.len() > 1 {
        rel_path.trim_end_matches('/')
    } else {
        rel_path
    };

    for raw_rule in exclude_rules {
        let rule = raw_rule.trim();
        if rule.is_empty() {
            continue;
        }
        if rule.starts_with("http://") || rule.starts_with("https://") {
            let r = rule.trim_end_matches('/');
            if loc.trim_end_matches('/') == r || loc.starts_with(&format!("{}/", r)) {
                return true;
            }
        } else {
            let r = if rule.starts_with('/') {
                rule.trim_end_matches('/').to_string()
            } else {
                format!("/{}", rule.trim_end_matches('/'))
            };
            if r == "/" {
                if clean_rel == "/" {
                    return true;
                }
            } else if clean_rel == r || clean_rel.starts_with(&format!("{}/", r)) {
                return true;
            }
        }
    }
    false
}

pub fn render_sitemap_outputs(
    entries: &[SitemapEntry],
    home_url: &str,
    exclude_rules: &[String],
) -> (String, String, usize) {
    let mut xml = String::with_capacity(entries.len().saturating_mul(140).max(512));
    let mut txt = String::with_capacity(entries.len().saturating_mul(48).max(256));
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n");

    let mut seen: HashSet<&str> = HashSet::with_capacity(entries.len());
    let mut count = 0usize;
    for entry in entries {
        let loc = entry.loc.trim();
        if loc.is_empty() || !(loc.starts_with("https://") || loc.starts_with("http://")) {
            continue;
        }
        if url_matches_exclude(loc, home_url, exclude_rules) {
            continue;
        }
        if !seen.insert(loc) {
            continue;
        }
        xml.push_str("  <url>\n");
        xml.push_str(&format!("    <loc>{}</loc>\n", xml_escape(loc)));
        if !entry.lastmod.is_empty() {
            xml.push_str(&format!("    <lastmod>{}</lastmod>\n", xml_escape(&entry.lastmod)));
        }
        if !entry.changefreq.is_empty() {
            xml.push_str(&format!("    <changefreq>{}</changefreq>\n", entry.changefreq));
        }
        if !entry.priority.is_empty() {
            xml.push_str(&format!("    <priority>{}</priority>\n", entry.priority));
        }
        xml.push_str("  </url>\n");
        txt.push_str(loc);
        txt.push('\n');
        count += 1;
        if count >= 50_000 {
            break;
        }
    }

    xml.push_str("</urlset>\n");
    (xml, txt, count)
}

pub fn build_robots_txt(home_url: &str, geo_route: &str, custom_robots: &str) -> String {
    let sitemap_url = full_url(home_url, "/sitemap.xml");
    let custom = custom_robots.replace("\r\n", "\n").trim().to_string();
    if !custom.is_empty() {
        let has_sitemap = custom
            .lines()
            .any(|line| line.trim().to_ascii_lowercase().starts_with("sitemap:"));
        if has_sitemap || sitemap_url.is_empty() {
            return format!("{}\n", custom);
        }
        return format!("{}\n\nSitemap: {}\n", custom, sitemap_url);
    }

    let mut lines = vec![
        "User-agent: *".to_string(),
        "Allow: /".to_string(),
        "Disallow: /admin".to_string(),
        "Disallow: /api/".to_string(),
        "Disallow: /editor/".to_string(),
        "Disallow: /chat".to_string(),
        "Disallow: /pay/".to_string(),
        "Disallow: /Oauth".to_string(),
        "Disallow: /CreateUser".to_string(),
    ];
    let gr = geo_route.trim();
    if !gr.is_empty() && gr != "/" {
        lines.push(format!("Disallow: {}", gr));
    }
    if !sitemap_url.is_empty() {
        lines.push(String::new());
        lines.push(format!("Sitemap: {}", sitemap_url));
    }
    format!("{}\n", lines.join("\n"))
}

pub fn single_line_summary(text: &str, max_chars: usize) -> String {
    let collapsed: String = text
        .split_whitespace()
        .collect::<Vec<&str>>()
        .join(" ");
    let chars: Vec<char> = collapsed.chars().collect();
    if chars.len() <= max_chars {
        collapsed
    } else {
        let s: String = chars.into_iter().take(max_chars).collect();
        format!("{}...", s.trim_end())
    }
}

// ============================================================================
// Database Schema & Lifecycle Management
// ============================================================================

fn db_prefix() -> Result<String, String> {
    let raw = host_call("db.prefix", &json!({}))?;
    let p = raw.as_str().unwrap_or("ls_").trim().to_string();
    if !p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("非法的数据表前缀".to_string());
    }
    Ok(p)
}

fn ensure_tables(prefix: &str) -> Result<(), String> {
    let sql_items = format!(
        "CREATE TABLE IF NOT EXISTS `{prefix}usdfan_geo_items` (
            `post_id` BIGINT UNSIGNED NOT NULL,
            `slug` VARCHAR(64) NOT NULL,
            `post_type` VARCHAR(20) NOT NULL,
            `path` VARCHAR(191) NOT NULL,
            `bbs_id` BIGINT UNSIGNED NOT NULL DEFAULT 0,
            `bbs_name` VARCHAR(191) NOT NULL DEFAULT '',
            `bbs_path` VARCHAR(191) NOT NULL DEFAULT '',
            `author_id` BIGINT UNSIGNED NOT NULL DEFAULT 0,
            `author_name` VARCHAR(191) NOT NULL DEFAULT '',
            `author_path` VARCHAR(191) NOT NULL DEFAULT '',
            `title` TEXT NOT NULL,
            `excerpt` TEXT NOT NULL,
            `markdown` MEDIUMTEXT NOT NULL,
            `published_at` BIGINT NOT NULL DEFAULT 0,
            `modified_at` BIGINT NOT NULL DEFAULT 0,
            `view_count` BIGINT UNSIGNED NOT NULL DEFAULT 0,
            `like_count` BIGINT UNSIGNED NOT NULL DEFAULT 0,
            `comment_count` BIGINT UNSIGNED NOT NULL DEFAULT 0,
            PRIMARY KEY (`post_id`),
            UNIQUE KEY `uk_type_slug` (`post_type`, `slug`),
            KEY `idx_path` (`path`),
            KEY `idx_pub` (`published_at`, `post_id`)
        ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"
    );
    host_call("db.execute", &json!({ "sql": sql_items }))?;

    let sql_state = format!(
        "CREATE TABLE IF NOT EXISTS `{prefix}usdfan_geo_state` (
            `id` TINYINT UNSIGNED NOT NULL,
            `llms_txt` LONGTEXT NOT NULL,
            `llms_full_txt` LONGTEXT NOT NULL,
            `sitemap_xml` LONGTEXT NOT NULL,
            `sitemap_txt` LONGTEXT NOT NULL,
            `stats_json` MEDIUMTEXT NOT NULL,
            `is_dirty` TINYINT UNSIGNED NOT NULL DEFAULT 1,
            `built_at` BIGINT NOT NULL DEFAULT 0,
            `last_invalidated_at` BIGINT NOT NULL DEFAULT 0,
            PRIMARY KEY (`id`)
        ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"
    );
    host_call("db.execute", &json!({ "sql": sql_state }))?;

    // Idempotent schema migrations for upgrades (adds sitemap_xml / sitemap_txt columns if absent)
    let state_table = format!("{prefix}usdfan_geo_state");
    for (col_name, after_col) in [
        ("sitemap_xml", "llms_full_txt"),
        ("sitemap_txt", "sitemap_xml"),
    ] {
        let has_col = host_call(
            "db.query",
            &json!({
                "sql": "SELECT `COLUMN_NAME` FROM `INFORMATION_SCHEMA`.`COLUMNS`
                        WHERE `TABLE_SCHEMA` = DATABASE() AND `TABLE_NAME` = ? AND `COLUMN_NAME` = ?
                        LIMIT 1",
                "params": [&state_table, col_name]
            }),
        )
        .ok()
        .and_then(|v| v.as_array().map(|a| !a.is_empty()))
        .unwrap_or(false);
        if !has_col {
            host_call(
                "db.execute",
                &json!({
                    "sql": format!(
                        "ALTER TABLE `{prefix}usdfan_geo_state`
                         ADD COLUMN `{col_name}` LONGTEXT NOT NULL AFTER `{after_col}`"
                    )
                }),
            )?;
        }
    }

    let sql_seed = format!(
        "INSERT IGNORE INTO `{prefix}usdfan_geo_state`
         (`id`, `llms_txt`, `llms_full_txt`, `sitemap_xml`, `sitemap_txt`, `stats_json`, `is_dirty`, `built_at`, `last_invalidated_at`)
         VALUES (1, '', '', '', '', '{{}}', 1, 0, 0)"
    );
    host_call("db.execute", &json!({ "sql": sql_seed }))?;
    Ok(())
}

fn on_activate() -> Result<Value, String> {
    let prefix = db_prefix()?;
    ensure_tables(&prefix)?;

    for hook in HOOK_NAMES {
        let _ = host_call("hook.on", &json!({ "hook": hook }));
    }
    let _ = host_call("slot.on", &json!({ "slot": SLOT_DETAIL_DISCOVERY }));

    // Register daily 03:10 scheduled prebuild task (idempotent)
    let _ = host_call(
        "task.define",
        &json!({
            "name": SCHEDULED_TASK_NAME,
            "schedule": { "kind": "daily", "at": "03:10" },
            "title": "GEO 与 Sitemap 每日预构建",
            "description": "每天 03:10 自动重扫公开内容并预构建 sitemap.xml、sitemap.txt、llms.txt 与 llms-full.txt 缓存。"
        }),
    );

    let mark_dirty = format!(
        "UPDATE `{prefix}usdfan_geo_state` SET `is_dirty` = 1 WHERE `id` = 1"
    );
    let _ = host_call("db.execute", &json!({ "sql": mark_dirty }));
    Ok(Value::Null)
}

fn on_uninstall() -> Result<Value, String> {
    for hook in HOOK_NAMES {
        let _ = host_call("hook.off", &json!({ "hook": hook }));
    }
    let _ = host_call("slot.off", &json!({ "slot": SLOT_DETAIL_DISCOVERY }));
    let _ = host_call("task.delete", &json!({ "name": SCHEDULED_TASK_NAME }));

    if let Ok(prefix) = db_prefix() {
        let _ = host_call(
            "db.execute",
            &json!({ "sql": format!("DROP TABLE IF EXISTS `{prefix}usdfan_geo_items`") }),
        );
        let _ = host_call(
            "db.execute",
            &json!({ "sql": format!("DROP TABLE IF EXISTS `{prefix}usdfan_geo_state`") }),
        );
    }
    Ok(Value::Null)
}

fn handle_scheduled_rebuild(input: &Value) -> Result<Value, String> {
    let from_scheduler = input
        .pointer("/scheduler/authenticated")
        .and_then(Value::as_bool)
        == Some(true);
    let is_admin = input["is_admin"].as_bool() == Some(true);
    if !from_scheduler && !is_admin {
        return Err("仅调度器或管理员可触发预构建任务".to_string());
    }
    let prefix = db_prefix()?;
    ensure_tables(&prefix)?;
    let snap = rebuild_index(&prefix)?;
    Ok(json!({
        "ok": true,
        "built_at": snap.built_at,
        "public_count": snap.stats["public_count"],
        "sitemap_urls": snap.stats["sitemap_urls"],
    }))
}

fn handle_invalidation_hook(event: &str, input: &Value) -> Result<Value, String> {
    let prefix = db_prefix()?;
    ensure_tables(&prefix)?;

    let now_unix = host_call("site.info", &json!({}))
        .ok()
        .map(|s| val_i64(&s["now_unix"]))
        .unwrap_or(0);

    let post_id = val_u64(input.pointer("/payload/post_id").unwrap_or(&Value::Null));
    if post_id > 0 {
        if event == "post.deleted" {
            let _ = host_call(
                "db.execute",
                &json!({
                    "sql": format!("DELETE FROM `{prefix}usdfan_geo_items` WHERE `post_id` = ?"),
                    "params": [post_id]
                }),
            );
        } else if matches!(
            event,
            "post.updated" | "post.status_changed" | "post.moved_bbs" | "post.published"
        ) {
            let cfg = load_config();
            if verify_single_post_public(post_id, &cfg).is_none() {
                let _ = host_call(
                    "db.execute",
                    &json!({
                        "sql": format!("DELETE FROM `{prefix}usdfan_geo_items` WHERE `post_id` = ?"),
                        "params": [post_id]
                    }),
                );
            }
        }
    }

    if event == "user.deleted" || event == "user.updated" {
        let uid = val_u64(
            input
                .pointer("/payload/user_id")
                .or_else(|| input.pointer("/payload/id"))
                .unwrap_or(&Value::Null),
        );
        if uid > 0 {
            let banned_or_gone = match host_call("user.get", &json!({ "user_id": uid })) {
                Ok(u) => u["is_banned"].as_bool() == Some(true),
                Err(_) => true,
            };
            if banned_or_gone {
                let _ = host_call(
                    "db.execute",
                    &json!({
                        "sql": format!("DELETE FROM `{prefix}usdfan_geo_items` WHERE `author_id` = ?"),
                        "params": [uid]
                    }),
                );
            }
        }
    }

    let _ = host_call(
        "db.execute",
        &json!({
            "sql": format!(
                "UPDATE `{prefix}usdfan_geo_state`
                 SET `is_dirty` = 1, `last_invalidated_at` = ?
                 WHERE `id` = 1"
            ),
            "params": [now_unix]
        }),
    );

    // Debounced background pre-warm 30s after content changes so crawlers hit warm cache
    let _ = host_call(
        "task.run_after",
        &json!({
            "name": SCHEDULED_TASK_NAME,
            "delay_ms": 30_000_u64,
            "unique_key": "geo_debounced_rebuild",
            "title": "GEO 内容变更异步预热",
            "description": "内容发布、编辑或权限变动后延迟 30 秒在后台静默重建索引与 Sitemap 缓存。"
        }),
    );

    Ok(Value::Null)
}

// ============================================================================
// Live 7-Layer Public Security Verification & Content Builders
// ============================================================================

#[derive(Debug, Clone)]
struct VerifiedPost {
    post: Value,
    post_id: u64,
    slug: String,
    kind: String,
    path: String,
    author_id: u64,
    author_name: String,
    author_avatar: String,
    author_path: String,
    bbs_id: u64,
    bbs_name: String,
    bbs_path: String,
}

fn check_host_post_guest_access(post_id: u64) -> bool {
    match host_call(
        "post.access.check",
        &json!({ "post_id": post_id, "user_id": 0 }),
    ) {
        Ok(res) => {
            let allowed = res["allowed"].as_bool() == Some(true);
            let no_powers = res["powers"]
                .as_array()
                .map(|arr| arr.is_empty())
                .unwrap_or(false);
            allowed && no_powers
        }
        Err(_) => false,
    }
}

fn verify_single_post_public(post_id: u64, cfg: &GeoConfig) -> Option<VerifiedPost> {
    if post_id == 0 {
        return None;
    }
    let post = host_call("post.get", &json!({ "post_id": post_id })).ok()?;

    // Gate 1: Status must be publish
    if post["status"].as_str() != Some("publish") {
        return None;
    }

    // Gate 2: Supported content type
    let kind = post["kind"].as_str().unwrap_or("").trim().to_string();
    if kind != "article" && kind != "words" {
        return None;
    }

    // Gate 3 & 4: Board exclusion + guest board access
    let bbs_id = val_u64(&post["bbs_id"]);
    if bbs_id > 0 && cfg.exclude_bbs.contains(&bbs_id) {
        return None;
    }
    let mut bbs_name = String::new();
    let mut bbs_path = String::new();
    if bbs_id > 0 {
        let bbs = host_call("bbs.get", &json!({ "bbs_id": bbs_id })).ok()?;
        let access = host_call(
            "bbs.access.check",
            &json!({ "bbs_id": bbs_id, "user_id": 0, "action": "visit" }),
        )
        .ok()?;
        if access["allowed"].as_bool() != Some(true) {
            return None;
        }
        bbs_name = text_of(&bbs["name"], "");
        bbs_path = text_of(&bbs["path"], "");
    }

    // Gate 5 & 6: Strictly open power, zero price, unrestricted meta, host guest check
    let power_raw = post["power"].as_str().unwrap_or("");
    if !is_strictly_open_power(power_raw, &post["price"]) {
        return None;
    }
    if !is_meta_unrestricted(&post["meta"]) {
        return None;
    }
    if !check_host_post_guest_access(post_id) {
        return None;
    }

    // Gate 7 (Author): exists and not banned
    let author_id = val_u64(&post["author_id"]);
    if author_id == 0 {
        return None;
    }
    let author = host_call("user.get", &json!({ "user_id": author_id })).ok()?;
    if author["is_banned"].as_bool() == Some(true) {
        return None;
    }

    let path = text_of(&post["path"], "");
    if path.is_empty() {
        return None;
    }
    let slug = extract_slug_from_path(&path, post_id);

    Some(VerifiedPost {
        post_id,
        slug,
        kind,
        path,
        author_id,
        author_name: text_of(&author["nickname"], "匿名用户"),
        author_avatar: text_of(&author["avatar_url"], ""),
        author_path: text_of(&author["profile_path"], ""),
        bbs_id,
        bbs_name,
        bbs_path,
        post,
    })
}

fn post_clean_title(post: &Value, kind: &str) -> String {
    let raw_title = text_of(&post["title"], "");
    if !raw_title.is_empty() {
        if let Ok(val) = host_call(
            "post.render",
            &json!({ "text": raw_title, "mode": "clean" }),
        ) {
            let cleaned = val.as_str().unwrap_or("").trim().to_string();
            if !cleaned.is_empty() {
                return single_line_summary(&cleaned, 120);
            }
        }
        return single_line_summary(&raw_title, 120);
    }
    let fallback = text_of(
        &post["title_text"],
        &text_of(&post["label_text"], if kind == "article" { "无标题文章" } else { "社区动态" }),
    );
    single_line_summary(&fallback, 80)
}

fn render_post_markdown_and_excerpt(
    post: &Value,
    kind: &str,
    home_url: &str,
) -> (String, String, usize) {
    let raw_content = post["content"].as_str().unwrap_or("");
    let clean_text = host_call(
        "post.render",
        &json!({ "text": raw_content, "mode": "clean" }),
    )
    .ok()
    .and_then(|v| v.as_str().map(|s| s.trim().to_string()))
    .unwrap_or_default();

    let clean_chars = clean_text.chars().count();
    let excerpt = single_line_summary(&clean_text, 140);

    let mut md_parts: Vec<String> = Vec::new();
    if kind == "article" {
        let prepared = preclean_article_html(raw_content, home_url);
        let rendered = host_call(
            "post.render",
            &json!({ "text": prepared, "mode": "markdown" }),
        )
        .ok()
        .and_then(|v| v.as_str().map(|s| normalize_markdown_spacing(s)))
        .unwrap_or_else(|| normalize_markdown_spacing(&clean_text));
        if !rendered.is_empty() {
            md_parts.push(rendered);
        }
    } else {
        let body = normalize_markdown_spacing(&clean_text);
        if !body.is_empty() {
            md_parts.push(body);
        }
        if let Some(imgs) = post["images"].as_array() {
            let mut img_lines = Vec::new();
            for (idx, img) in imgs.iter().enumerate() {
                if let Some(u) = img.as_str() {
                    let abs = full_url(home_url, u);
                    if !abs.is_empty() {
                        img_lines.push(format!("![图片 {}]({})", idx + 1, abs));
                    }
                }
            }
            if !img_lines.is_empty() {
                md_parts.push(img_lines.join("\n"));
            }
        }
    }

    // Append unlocked public code block if present
    let meta = &post["meta"];
    if meta["post_code_locked"].as_bool() != Some(true) {
        let code = meta["post_code"].as_str().unwrap_or("").trim();
        if !code.is_empty() {
            let lang = text_of(&meta["post_code_language"], "");
            md_parts.push(format!("```{}\n{}\n```", lang, code));
        }
    }

    (md_parts.join("\n\n"), excerpt, clean_chars)
}

fn fetch_post_tags(post_id: u64, home_url: &str) -> Vec<Value> {
    let mut out = Vec::new();
    if let Ok(Value::Array(tags)) = host_call("tag.list", &json!({ "post_id": post_id })) {
        for t in tags {
            let tid = val_u64(&t["tag_id"]);
            let name = text_of(&t["name"], "");
            if tid > 0 && !name.is_empty() {
                let path = text_of(&t["path"], "");
                out.push(json!({
                    "id": tid,
                    "name": name,
                    "url": if path.is_empty() { Value::Null } else { Value::String(full_url(home_url, &path)) }
                }));
            }
        }
    }
    out
}

fn fetch_public_comments(post: &Value, post_id: u64, limit: u32, home_url: &str) -> Vec<Value> {
    if post["comment_switch"].as_str() != Some("open") {
        return Vec::new();
    }
    let can_view = host_call(
        "comment.access.check",
        &json!({ "post_id": post_id, "user_id": 0, "action": "view" }),
    )
    .ok()
    .and_then(|v| v["allowed"].as_bool())
    .unwrap_or(false);
    if !can_view {
        return Vec::new();
    }

    let fetch_limit = (limit.saturating_mul(2)).clamp(20, 200);
    let raw = match host_call(
        "comment.list",
        &json!({ "post_id": post_id, "limit": fetch_limit, "offset": 0 }),
    ) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };

    let items = match raw["items"].as_array() {
        Some(a) => a,
        None => return Vec::new(),
    };

    let mut filtered = Vec::new();
    let mut uids = Vec::new();
    let mut uid_seen = HashSet::new();
    for c in items {
        let approval = c["approval"].as_str().unwrap_or("");
        if approval != "1" && !approval.eq_ignore_ascii_case("approved") {
            continue;
        }
        if c["visibility"].as_str().unwrap_or("open") != "open" {
            continue;
        }
        if c["author_visible"].as_bool() == Some(true) {
            continue;
        }
        if c["form"].as_str() == Some("reward") {
            continue;
        }
        let uid = val_u64(&c["author_id"]);
        if uid > 0 && uid_seen.insert(uid) {
            uids.push(uid);
        }
        filtered.push(c.clone());
        if filtered.len() >= limit as usize {
            break;
        }
    }

    if filtered.is_empty() {
        return Vec::new();
    }

    let mut user_map: HashMap<u64, Value> = HashMap::new();
    for chunk in uids.chunks(200) {
        if let Ok(Value::Array(users)) = host_call("user.list", &json!({ "user_ids": chunk })) {
            for u in users {
                let id = val_u64(&u["user_id"]);
                if id > 0 {
                    user_map.insert(id, u);
                }
            }
        }
    }

    let mut result = Vec::new();
    for c in filtered {
        let uid = val_u64(&c["author_id"]);
        if let Some(u) = user_map.get(&uid) {
            if u["is_banned"].as_bool() == Some(true) {
                continue;
            }
        }
        let author_name = user_map
            .get(&uid)
            .map(|u| text_of(&u["nickname"], "用户"))
            .unwrap_or_else(|| "用户".to_string());
        let raw_txt = text_of(&c["content_display"], &text_of(&c["content"], ""));
        let clean = host_call("post.render", &json!({ "text": raw_txt, "mode": "clean" }))
            .ok()
            .and_then(|v| v.as_str().map(|s| s.trim().to_string()))
            .unwrap_or(raw_txt);
        let images: Vec<String> = c["images"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| full_url(home_url, s)))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        if clean.is_empty() && images.is_empty() {
            continue;
        }
        let created_at = val_i64(&c["created_at"]);
        result.push(json!({
            "id": val_u64(&c["comment_id"]),
            "parent_id": val_u64(&c["parent_id"]),
            "author": author_name,
            "content": clean,
            "images": images,
            "likes": val_u64(&c["like_count"]),
            "created_at": format_iso8601_utc(created_at),
            "created_unix": created_at,
        }));
    }
    result
}

// ============================================================================
// Index Builder (llms.txt & llms-full.txt & Cached Item Table)
// ============================================================================

struct SnapshotBundle {
    llms_txt: String,
    llms_full_txt: String,
    sitemap_xml: String,
    sitemap_txt: String,
    stats: Value,
    built_at: i64,
    last_invalidated_at: i64,
}

fn load_or_build_snapshot(force_rebuild: bool) -> Result<SnapshotBundle, String> {
    let prefix = db_prefix()?;
    ensure_tables(&prefix)?;

    if !force_rebuild {
        let rows = host_call(
            "db.query",
            &json!({
                "sql": format!(
                    "SELECT `llms_txt`, `llms_full_txt`, `sitemap_xml`, `sitemap_txt`, `stats_json`, `is_dirty`, `built_at`, `last_invalidated_at`
                     FROM `{prefix}usdfan_geo_state` WHERE `id` = 1 LIMIT 1"
                )
            }),
        )?;
        if let Some(row) = rows.as_array().and_then(|a| a.first()) {
            let is_dirty = val_u64(&row["is_dirty"]) != 0;
            let built_at = val_i64(&row["built_at"]);
            let llms_txt = row["llms_txt"].as_str().unwrap_or("").to_string();
            let sitemap_xml = row["sitemap_xml"].as_str().unwrap_or("").to_string();
            let sitemap_txt = row["sitemap_txt"].as_str().unwrap_or("").to_string();
            if !is_dirty
                && built_at > 0
                && !llms_txt.is_empty()
                && !sitemap_xml.is_empty()
                && !sitemap_txt.is_empty()
            {
                let llms_full_txt = row["llms_full_txt"].as_str().unwrap_or("").to_string();
                let stats: Value = serde_json::from_str(
                    row["stats_json"].as_str().unwrap_or("{}"),
                )
                .unwrap_or_else(|_| json!({}));
                let last_inv = val_i64(&row["last_invalidated_at"]);
                return Ok(SnapshotBundle {
                    llms_txt,
                    llms_full_txt,
                    sitemap_xml,
                    sitemap_txt,
                    stats,
                    built_at,
                    last_invalidated_at: last_inv,
                });
            }
        }
    }

    rebuild_index(&prefix)
}

fn enumerate_public_routes(geo_route: &str) -> Vec<Value> {
    let mut routes = Vec::new();
    let skip_paths: HashSet<&str> = [
        "/llms.txt",
        "/llms-full.txt",
        "/sitemap.xml",
        "/sitemap.txt",
        "/robots.txt",
        "/json/words",
        "/login",
        "/scan",
        "/scan-login",
        "/pay/return",
        "/Oauth",
        "/CreateUser",
    ]
    .into_iter()
    .collect();

    if let Ok(Value::Array(arr)) = host_call("site.route.enumerate", &json!({})) {
        let mut seen = HashSet::new();
        for r in arr {
            let mod_id = r["module_id"].as_str().unwrap_or("");
            let path = r["path"].as_str().unwrap_or("").trim();
            if path.is_empty() || mod_id == MODULE_ID || path == geo_route {
                continue;
            }
            if path.contains('{') || skip_paths.contains(path) {
                continue;
            }
            if seen.insert(path.to_string()) {
                routes.push(json!({
                    "path": path,
                    "title": text_of(&r["title"], ""),
                    "platform": text_of(&r["platform"], ""),
                    "kind": text_of(&r["kind"], ""),
                }));
            }
        }
    }
    routes
}

fn rebuild_index(prefix: &str) -> Result<SnapshotBundle, String> {
    let cfg = load_config();
    let site = host_call("site.info", &json!({}))?;
    let site_name = text_of(&site["name"], "LightSNS 社区");
    let home_url = text_of(&site["home_url"], "").trim_end_matches('/').to_string();
    let now_unix = val_i64(&site["now_unix"]);
    let zone = site.get("zone").cloned().unwrap_or(Value::Null);
    let article_label = text_of(site.pointer("/names/article").unwrap_or(&Value::Null), "文章");
    let words_label = text_of(site.pointer("/names/words").unwrap_or(&Value::Null), "动态");

    // Preserve previous last_invalidated_at
    let prev_last_inv = host_call(
        "db.query",
        &json!({
            "sql": format!("SELECT `last_invalidated_at` FROM `{prefix}usdfan_geo_state` WHERE `id` = 1 LIMIT 1")
        }),
    )
    .ok()
    .and_then(|rows| rows.as_array().and_then(|a| a.first()).cloned())
    .map(|r| val_i64(&r["last_invalidated_at"]))
    .unwrap_or(0);

    // 1. All boards + batch guest access states (板块二次校验)
    let mut bbs_map: HashMap<u64, Value> = HashMap::new();
    let mut bbs_ids: Vec<u64> = Vec::new();
    if let Ok(Value::Array(boards)) = host_call("bbs.list", &json!({ "limit": 200 })) {
        for b in boards {
            let bid = val_u64(&b["bbs_id"]);
            if bid > 0 && !bbs_map.contains_key(&bid) {
                bbs_ids.push(bid);
                bbs_map.insert(bid, b);
            }
        }
    }
    let bbs_total_count = bbs_ids.len();
    let mut bbs_open_map: HashMap<u64, bool> = HashMap::new();
    if !bbs_ids.is_empty() {
        if let Ok(Value::Array(states)) = host_call(
            "bbs.access.states",
            &json!({ "bbs_ids": bbs_ids, "user_id": 0 }),
        ) {
            for st in states {
                let bid = val_u64(&st["bbs_id"]);
                let allowed = st["allowed"].as_bool() == Some(true) && !cfg.exclude_bbs.contains(&bid);
                bbs_open_map.insert(bid, allowed);
            }
        }
    }
    let bbs_open_count = bbs_open_map.values().filter(|&&ok| ok).count();

    // 2. Load existing cached items (post_id -> (modified_at, title, excerpt, markdown))
    let mut cached_map: HashMap<u64, (i64, String, String, String)> = HashMap::new();
    if let Ok(Value::Array(rows)) = host_call(
        "db.query",
        &json!({
            "sql": format!(
                "SELECT `post_id`, `modified_at`, `title`, `excerpt`, `markdown` FROM `{prefix}usdfan_geo_items`"
            )
        }),
    ) {
        for r in rows {
            let pid = val_u64(&r["post_id"]);
            let mod_at = val_i64(&r["modified_at"]);
            if pid > 0 {
                cached_map.insert(
                    pid,
                    (
                        mod_at,
                        r["title"].as_str().unwrap_or("").to_string(),
                        r["excerpt"].as_str().unwrap_or("").to_string(),
                        r["markdown"].as_str().unwrap_or("").to_string(),
                    ),
                );
            }
        }
    }

    // 3. Scan latest `scan_limit` article + words rows from `{prefix}posts`
    let raw_rows = host_call(
        "db.query",
        &json!({
            "sql": format!(
                "SELECT `ID`, `post_author`, `post_status`, `post_type`, `post_power`, `post_price`, `bbs_id`
                 FROM `{prefix}posts`
                 WHERE `post_type` IN ('article', 'words')
                 ORDER BY `ID` DESC
                 LIMIT ?"
            ),
            "params": [cfg.scan_limit as u64]
        }),
    )?;

    let mut scanned_count = 0usize;
    let mut skipped_status = 0usize;
    let mut skipped_perm = 0usize;
    let mut skipped_short = 0usize;

    let mut prelim_ids: Vec<u64> = Vec::new();
    let mut gated_sitemap_ids: Vec<u64> = Vec::new();
    let mut needed_uids: Vec<u64> = Vec::new();
    let mut uid_seen: HashSet<u64> = HashSet::new();

    if let Some(arr) = raw_rows.as_array() {
        scanned_count = arr.len();
        for row in arr {
            let pid = val_u64(&row["ID"]);
            let status = row["post_status"].as_str().unwrap_or("");
            if status != "publish" {
                skipped_status += 1;
                continue;
            }
            let bbs_id = val_u64(&row["bbs_id"]);
            if bbs_id > 0 {
                if cfg.exclude_bbs.contains(&bbs_id)
                    || bbs_open_map.get(&bbs_id).copied() != Some(true)
                {
                    skipped_perm += 1;
                    continue;
                }
            }
            let uid = val_u64(&row["post_author"]);
            let power = row["post_power"].as_str().unwrap_or("");
            if !is_strictly_open_power(power, &row["post_price"]) {
                skipped_perm += 1;
                if cfg.sitemap_include_gated && uid > 0 && is_sitemap_gated_previewable(power) {
                    if uid_seen.insert(uid) {
                        needed_uids.push(uid);
                    }
                    gated_sitemap_ids.push(pid);
                }
                continue;
            }
            if uid == 0 {
                skipped_perm += 1;
                continue;
            }
            if uid_seen.insert(uid) {
                needed_uids.push(uid);
            }
            prelim_ids.push(pid);
        }
    }

    // 4. Batch fetch authors
    let mut user_map: HashMap<u64, Value> = HashMap::new();
    for chunk in needed_uids.chunks(200) {
        if let Ok(Value::Array(users)) = host_call("user.list", &json!({ "user_ids": chunk })) {
            for u in users {
                let uid = val_u64(&u["user_id"]);
                if uid > 0 {
                    user_map.insert(uid, u);
                }
            }
        }
    }

    let mut valid_prelim_ids = Vec::with_capacity(prelim_ids.len());
    for pid in prelim_ids {
        valid_prelim_ids.push(pid);
    }

    // 5. Batch fetch full `#post-listed` in chunks of 200 (preserves order!)
    struct IndexedRecord {
        post_id: u64,
        slug: String,
        kind: String,
        path: String,
        bbs_id: u64,
        bbs_name: String,
        bbs_path: String,
        author_id: u64,
        author_name: String,
        author_path: String,
        title: String,
        excerpt: String,
        markdown: String,
        published_at: i64,
        modified_at: i64,
        view_count: u64,
        like_count: u64,
        comment_count: u64,
    }

    let mut public_items: Vec<IndexedRecord> = Vec::new();
    let mut valid_id_set: HashSet<u64> = HashSet::new();

    for chunk in valid_prelim_ids.chunks(200) {
        let mut fetched_map: HashMap<u64, Value> = HashMap::new();
        if let Ok(res) = host_call(
            "post.list",
            &json!({
                "post_ids": chunk,
                "status": "publish",
                "include_private": false,
                "limit": 200
            }),
        ) {
            if let Some(items) = res["items"].as_array() {
                for item in items {
                    let pid = val_u64(&item["post_id"]);
                    if pid > 0 {
                        fetched_map.insert(pid, item.clone());
                    }
                }
            }
        }

        for &pid in chunk {
            let post = match fetched_map.get(&pid) {
                Some(p) => p,
                None => {
                    skipped_status += 1;
                    continue;
                }
            };

            let uid = val_u64(&post["author_id"]);
            let author = match user_map.get(&uid) {
                Some(u) if u["is_banned"].as_bool() != Some(true) => u,
                _ => {
                    skipped_perm += 1;
                    continue;
                }
            };

            if !is_strictly_open_power(post["power"].as_str().unwrap_or(""), &post["price"])
                || !is_meta_unrestricted(&post["meta"])
            {
                skipped_perm += 1;
                continue;
            }

            let modified_at = val_i64(&post["modified_at"]);
            let is_cached_unchanged = cached_map
                .get(&pid)
                .map(|(m, _, _, md)| *m == modified_at && !md.is_empty())
                .unwrap_or(false);

            // Authoritative host access check on newly discovered or modified posts
            if !is_cached_unchanged && !check_host_post_guest_access(pid) {
                skipped_perm += 1;
                continue;
            }

            let kind = text_of(&post["kind"], "words");
            let path = text_of(&post["path"], "");
            if path.is_empty() {
                skipped_status += 1;
                continue;
            }
            let slug = extract_slug_from_path(&path, pid);

            let (title, excerpt, markdown) = if let Some((_, c_title, c_exc, c_md)) =
                cached_map.get(&pid).filter(|(m, _, _, md)| *m == modified_at && !md.is_empty())
            {
                let has_media = post["images"]
                    .as_array()
                    .map(|a| !a.is_empty())
                    .unwrap_or(false);
                if cfg.min_chars > 0 && c_exc.chars().count() < cfg.min_chars && !has_media {
                    skipped_short += 1;
                    continue;
                }
                (c_title.clone(), c_exc.clone(), c_md.clone())
            } else {
                let (md, exc, clean_chars) =
                    render_post_markdown_and_excerpt(post, &kind, &home_url);
                let has_media = post["images"]
                    .as_array()
                    .map(|a| !a.is_empty())
                    .unwrap_or(false);
                if (cfg.min_chars > 0 && clean_chars < cfg.min_chars && !has_media)
                    || md.trim().is_empty()
                {
                    skipped_short += 1;
                    continue;
                }
                let t = post_clean_title(post, &kind);
                (t, exc, md)
            };

            let bbs_id = val_u64(&post["bbs_id"]);
            let (bbs_name, bbs_path) = if let Some(b) = bbs_map.get(&bbs_id) {
                (text_of(&b["name"], ""), text_of(&b["path"], ""))
            } else {
                (String::new(), String::new())
            };

            let rec = IndexedRecord {
                post_id: pid,
                slug,
                kind,
                path,
                bbs_id,
                bbs_name,
                bbs_path,
                author_id: uid,
                author_name: text_of(&author["nickname"], "匿名用户"),
                author_path: text_of(&author["profile_path"], ""),
                title,
                excerpt,
                markdown,
                published_at: val_i64(&post["published_at"]),
                modified_at,
                view_count: val_u64(&post["view_count"]),
                like_count: val_u64(&post["like_count"]),
                comment_count: val_u64(&post["comment_count"]),
            };

            // Upsert changed/new record into `{prefix}usdfan_geo_items`
            if !is_cached_unchanged {
                let _ = host_call(
                    "db.execute",
                    &json!({
                        "sql": format!(
                            "INSERT INTO `{prefix}usdfan_geo_items`
                             (`post_id`, `slug`, `post_type`, `path`, `bbs_id`, `bbs_name`, `bbs_path`,
                              `author_id`, `author_name`, `author_path`, `title`, `excerpt`, `markdown`,
                              `published_at`, `modified_at`, `view_count`, `like_count`, `comment_count`)
                             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                             ON DUPLICATE KEY UPDATE
                              `slug` = VALUES(`slug`),
                              `post_type` = VALUES(`post_type`),
                              `path` = VALUES(`path`),
                              `bbs_id` = VALUES(`bbs_id`),
                              `bbs_name` = VALUES(`bbs_name`),
                              `bbs_path` = VALUES(`bbs_path`),
                              `author_id` = VALUES(`author_id`),
                              `author_name` = VALUES(`author_name`),
                              `author_path` = VALUES(`author_path`),
                              `title` = VALUES(`title`),
                              `excerpt` = VALUES(`excerpt`),
                              `markdown` = VALUES(`markdown`),
                              `published_at` = VALUES(`published_at`),
                              `modified_at` = VALUES(`modified_at`),
                              `view_count` = VALUES(`view_count`),
                              `like_count` = VALUES(`like_count`),
                              `comment_count` = VALUES(`comment_count`)"
                        ),
                        "params": [
                            rec.post_id,
                            rec.slug,
                            rec.kind,
                            rec.path,
                            rec.bbs_id,
                            rec.bbs_name,
                            rec.bbs_path,
                            rec.author_id,
                            rec.author_name,
                            rec.author_path,
                            rec.title,
                            rec.excerpt,
                            rec.markdown,
                            rec.published_at,
                            rec.modified_at,
                            rec.view_count,
                            rec.like_count,
                            rec.comment_count
                        ]
                    }),
                );
            }

            valid_id_set.insert(pid);
            public_items.push(rec);
        }
    }

    // Prune stale cached items that were deleted or became restricted
    for old_pid in cached_map.keys() {
        if !valid_id_set.contains(old_pid) {
            let _ = host_call(
                "db.execute",
                &json!({
                    "sql": format!("DELETE FROM `{prefix}usdfan_geo_items` WHERE `post_id` = ?"),
                    "params": [*old_pid]
                }),
            );
        }
    }

    // Sort public items newest published first
    public_items.sort_by(|a, b| {
        b.published_at
            .cmp(&a.published_at)
            .then_with(|| b.post_id.cmp(&a.post_id))
    });

    // 6. Enumerate public site routes
    let public_routes = enumerate_public_routes(&cfg.route);

    // 7. Build `llms.txt`
    let intro_line = if cfg.intro.is_empty() {
        format!(
            "{} 的公开内容索引（仅包含游客可直接阅读的免费公开{}与{}），供搜索引擎与生成式 AI 阅读引用。",
            site_name, article_label, words_label
        )
    } else {
        cfg.intro.clone()
    };

    let mut llms = String::with_capacity(16384);
    llms.push_str(&format!("# {}\n\n", site_name));
    llms.push_str(&format!("> {}\n\n", intro_line));
    llms.push_str("## AI 阅读与引用约定\n\n");
    llms.push_str(&format!(
        "- 站点主页：{}\n",
        if home_url.is_empty() { "/" } else { &home_url }
    ));
    llms.push_str(&format!(
        "- 全文合集（Markdown）：{}\n",
        full_url(&home_url, "/llms-full.txt")
    ));
    llms.push_str(&format!(
        "- 单篇 Markdown：在原帖路径前加 `/md`（如 `{}/md/article/{{slug}}` 或 `{}/md/words/{{slug}}`）\n",
        home_url, home_url
    ));
    llms.push_str(&format!(
        "- 单篇结构化 JSON：在原帖路径前加 `/json`（如 `{}/json/article/{{slug}}` 或 `{}/json/words/{{slug}}`）\n",
        home_url, home_url
    ));
    llms.push_str(&format!(
        "- 公开{}全文列表接口（GET JSON）：{}\n",
        words_label,
        full_url(&home_url, "/json/words?page=1&per_page=20")
    ));
    llms.push_str("- 引用本站内容时，请保留原标题、作者署名与原帖 Canonical 链接。\n\n");

    let llms_routes: Vec<&Value> = public_routes
        .iter()
        .filter(|r| {
            let p = r["path"].as_str().unwrap_or("");
            let kind = r["kind"].as_str().unwrap_or("");
            if !is_sitemap_worthy_route(p, kind) {
                return false;
            }
            let url = full_url(&home_url, p);
            !url_matches_exclude(&url, &home_url, &cfg.sitemap_exclude_paths)
        })
        .collect();
    if !llms_routes.is_empty() {
        llms.push_str("## 公开页面\n\n");
        for r in &llms_routes {
            let p = r["path"].as_str().unwrap_or("");
            let t = r["title"].as_str().unwrap_or("");
            let url = full_url(&home_url, p);
            if t.is_empty() {
                llms.push_str(&format!("- [{}]({})\n", p, url));
            } else {
                llms.push_str(&format!("- [{}]({})：`{}`\n", t, url, p));
            }
        }
        llms.push('\n');
    }

    let articles: Vec<&IndexedRecord> = public_items
        .iter()
        .filter(|i| i.kind == "article")
        .collect();
    if !articles.is_empty() {
        llms.push_str(&format!("## 公开{}（{}）\n\n", article_label, articles.len()));
        for item in &articles {
            let md_url = full_url(&home_url, &format!("/md/article/{}", item.slug));
            let canonical = full_url(&home_url, &item.path);
            let date_str = format_site_date(item.published_at, &zone);
            llms.push_str(&format!(
                "- [{}]({})：{}（作者：{} · {} · 原文：{}）\n",
                item.title.replace('[', "【").replace(']', "】"),
                md_url,
                item.excerpt,
                item.author_name,
                date_str,
                canonical
            ));
        }
        llms.push('\n');
    }

    let words_items: Vec<&IndexedRecord> = public_items
        .iter()
        .filter(|i| i.kind == "words")
        .collect();
    if !words_items.is_empty() {
        llms.push_str(&format!("## 公开{}（{}）\n\n", words_label, words_items.len()));
        for item in &words_items {
            let md_url = full_url(&home_url, &format!("/md/words/{}", item.slug));
            let canonical = full_url(&home_url, &item.path);
            let date_str = format_site_date(item.published_at, &zone);
            llms.push_str(&format!(
                "- [{}]({})：{}（作者：{} · {} · 原文：{}）\n",
                item.title.replace('[', "【").replace(']', "】"),
                md_url,
                item.excerpt,
                item.author_name,
                date_str,
                canonical
            ));
        }
        llms.push('\n');
    }

    // 8. Build `llms-full.txt`
    let full_slice: Vec<&IndexedRecord> = public_items.iter().take(cfg.full_limit).collect();
    let mut llms_full = String::with_capacity(32768);
    llms_full.push_str(&format!("# {} · 公开内容全文合集\n\n", site_name));
    llms_full.push_str(&format!(
        "> 生成时间：{} · 收录最近 {} 篇公开内容（全站共 {} 篇公开内容，目录见 {}）\n\n",
        format_iso8601_utc(now_unix),
        full_slice.len(),
        public_items.len(),
        full_url(&home_url, "/llms.txt")
    ));

    for (idx, item) in full_slice.iter().enumerate() {
        if idx > 0 {
            llms_full.push_str("\n\n---\n\n");
        }
        let canonical = full_url(&home_url, &item.path);
        let md_url = full_url(&home_url, &format!("/md/{}/{}", item.kind, item.slug));
        llms_full.push_str(&format!("## {}\n\n", item.title));
        llms_full.push_str(&format!(
            "- 类型：{}\n- 作者：{}\n",
            if item.kind == "article" {
                &article_label
            } else {
                &words_label
            },
            item.author_name
        ));
        if !item.bbs_name.is_empty() {
            llms_full.push_str(&format!("- 板块：{}\n", item.bbs_name));
        }
        llms_full.push_str(&format!(
            "- 发布时间：{}\n- 原文链接：{}\n- Markdown：{}\n\n",
            format_iso8601_utc(item.published_at),
            canonical,
            md_url
        ));
        llms_full.push_str(&item.markdown);
    }
    llms_full.push('\n');

    let skipped_total = skipped_perm + skipped_short + skipped_status;
    let sample_article = articles
        .first()
        .map(|a| format!("/md/article/{}", a.slug))
        .unwrap_or_default();
    let sample_json = articles
        .first()
        .map(|a| format!("/json/article/{}", a.slug))
        .or_else(|| words_items.first().map(|w| format!("/json/words/{}", w.slug)))
        .unwrap_or_default();
    let sample_md = if !sample_article.is_empty() {
        sample_article
    } else {
        words_items
            .first()
            .map(|w| format!("/md/words/{}", w.slug))
            .unwrap_or_default()
    };

    // 9. Build `sitemap.xml` (Sitemaps.org 0.9 for Google Search Console)
    let mut sitemap_entries: Vec<SitemapEntry> = Vec::with_capacity(public_items.len() + 64);
    let latest_ts = public_items
        .first()
        .map(|i| i.modified_at.max(i.published_at))
        .unwrap_or(now_unix);
    let home_loc = if home_url.is_empty() {
        String::new()
    } else {
        format!("{}/", home_url)
    };
    if !home_loc.is_empty() {
        sitemap_entries.push(SitemapEntry {
            loc: home_loc,
            lastmod: format_iso8601_utc(latest_ts),
            changefreq: "daily",
            priority: "1.0",
        });
    }

    for r in &public_routes {
        let p = r["path"].as_str().unwrap_or("");
        let kind = r["kind"].as_str().unwrap_or("");
        if is_sitemap_worthy_route(p, kind) {
            sitemap_entries.push(SitemapEntry {
                loc: full_url(&home_url, p),
                lastmod: String::new(),
                changefreq: "weekly",
                priority: "0.7",
            });
        }
    }

    if cfg.sitemap_include_bbs {
        for &bid in &bbs_ids {
            if bbs_open_map.get(&bid).copied() == Some(true) {
                if let Some(b) = bbs_map.get(&bid) {
                    let bpath = text_of(&b["path"], "");
                    if !bpath.is_empty() {
                        sitemap_entries.push(SitemapEntry {
                            loc: full_url(&home_url, &bpath),
                            lastmod: String::new(),
                            changefreq: "daily",
                            priority: "0.8",
                        });
                    }
                }
            }
        }
    }

    if cfg.sitemap_include_tags {
        if let Ok(Value::Array(tags)) = host_call("tag.list", &json!({ "limit": 200 })) {
            for t in tags {
                let pcount = val_u64(&t["post_count"]);
                let tpath = text_of(&t["path"], "");
                if pcount > 0 && !tpath.is_empty() {
                    sitemap_entries.push(SitemapEntry {
                        loc: full_url(&home_url, &tpath),
                        lastmod: String::new(),
                        changefreq: "weekly",
                        priority: "0.6",
                    });
                }
            }
        }
    }

    for item in &public_items {
        let lm = item.modified_at.max(item.published_at);
        sitemap_entries.push(SitemapEntry {
            loc: full_url(&home_url, &item.path),
            lastmod: format_iso8601_utc(lm),
            changefreq: if item.kind == "article" {
                "weekly"
            } else {
                "monthly"
            },
            priority: if item.kind == "article" { "0.8" } else { "0.7" },
        });
    }

    if cfg.sitemap_include_gated && !gated_sitemap_ids.is_empty() {
        for chunk in gated_sitemap_ids.chunks(200) {
            if let Ok(res) = host_call(
                "post.list",
                &json!({
                    "post_ids": chunk,
                    "status": "publish",
                    "include_private": false,
                    "limit": 200
                }),
            ) {
                if let Some(items) = res["items"].as_array() {
                    for post in items {
                        let uid = val_u64(&post["author_id"]);
                        let author_ok = user_map
                            .get(&uid)
                            .map(|u| u["is_banned"].as_bool() != Some(true))
                            .unwrap_or(false);
                        if !author_ok {
                            continue;
                        }
                        let path = text_of(&post["path"], "");
                        if path.is_empty() {
                            continue;
                        }
                        let kind = text_of(&post["kind"], "words");
                        let lm = val_i64(&post["modified_at"]).max(val_i64(&post["published_at"]));
                        sitemap_entries.push(SitemapEntry {
                            loc: full_url(&home_url, &path),
                            lastmod: format_iso8601_utc(lm),
                            changefreq: if kind == "article" {
                                "weekly"
                            } else {
                                "monthly"
                            },
                            priority: "0.6",
                        });
                    }
                }
            }
        }
    }

    if cfg.sitemap_include_users {
        let mut author_seen = HashSet::new();
        for item in &public_items {
            if !item.author_path.is_empty() && author_seen.insert(item.author_id) {
                sitemap_entries.push(SitemapEntry {
                    loc: full_url(&home_url, &item.author_path),
                    lastmod: String::new(),
                    changefreq: "weekly",
                    priority: "0.5",
                });
            }
        }
    }

    for custom in &cfg.sitemap_custom_urls {
        let abs = full_url(&home_url, custom);
        if !abs.is_empty() {
            sitemap_entries.push(SitemapEntry {
                loc: abs,
                lastmod: String::new(),
                changefreq: "weekly",
                priority: "0.7",
            });
        }
    }

    let (sitemap_xml, sitemap_txt, sitemap_urls) =
        render_sitemap_outputs(&sitemap_entries, &home_url, &cfg.sitemap_exclude_paths);

    let stats = json!({
        "public_count": public_items.len(),
        "article_count": articles.len(),
        "words_count": words_items.len(),
        "full_export_count": full_slice.len(),
        "full_limit": cfg.full_limit,
        "public_routes_count": public_routes.len(),
        "llms_bytes": llms.len(),
        "llms_full_bytes": llms_full.len(),
        "sitemap_urls": sitemap_urls,
        "sitemap_bytes": sitemap_xml.len(),
        "sitemap_txt_bytes": sitemap_txt.len(),
        "scanned_count": scanned_count,
        "skipped_count": skipped_total,
        "skipped_perm": skipped_perm,
        "skipped_short": skipped_short,
        "skipped_status": skipped_status,
        "bbs_open_count": bbs_open_count,
        "bbs_total_count": bbs_total_count,
        "sample_md_path": sample_md,
        "sample_json_path": sample_json,
    });

    let stats_str = serde_json::to_string(&stats).unwrap_or_else(|_| "{}".to_string());
    host_call(
        "db.execute",
        &json!({
            "sql": format!(
                "INSERT INTO `{prefix}usdfan_geo_state`
                 (`id`, `llms_txt`, `llms_full_txt`, `sitemap_xml`, `sitemap_txt`, `stats_json`, `is_dirty`, `built_at`, `last_invalidated_at`)
                 VALUES (1, ?, ?, ?, ?, ?, 0, ?, ?)
                 ON DUPLICATE KEY UPDATE
                  `llms_txt` = VALUES(`llms_txt`),
                  `llms_full_txt` = VALUES(`llms_full_txt`),
                  `sitemap_xml` = VALUES(`sitemap_xml`),
                  `sitemap_txt` = VALUES(`sitemap_txt`),
                  `stats_json` = VALUES(`stats_json`),
                  `is_dirty` = 0,
                  `built_at` = VALUES(`built_at`)"
            ),
            "params": [&llms, &llms_full, &sitemap_xml, &sitemap_txt, &stats_str, now_unix, prev_last_inv]
        }),
    )?;

    Ok(SnapshotBundle {
        llms_txt: llms,
        llms_full_txt: llms_full,
        sitemap_xml,
        sitemap_txt,
        stats,
        built_at: now_unix,
        last_invalidated_at: prev_last_inv,
    })
}

// ============================================================================
// Route Handlers: page.request, Single Doc (/md & /json), /json/words, Admin UI
// ============================================================================

fn raw_response(content_type: &str, body: String, status: u16) -> Value {
    if status == 200 {
        json!({
            "raw": {
                "content_type": content_type,
                "body": body,
            }
        })
    } else {
        json!({
            "raw": {
                "content_type": content_type,
                "body": body,
                "status": status,
            }
        })
    }
}

fn raw_not_found(is_json: bool) -> Value {
    if is_json {
        raw_response(
            "application/json",
            json!({
                "ok": false,
                "error": "not_found",
                "message": "内容不存在或非公开免费内容"
            })
            .to_string(),
            404,
        )
    } else {
        raw_response(
            "text/plain",
            "404 Not Found: 内容不存在或非公开免费内容\n".to_string(),
            404,
        )
    }
}

fn resolve_identifier_to_post_id(prefix: &str, kind: &str, ident: &str) -> Option<u64> {
    if ident.chars().all(|c| c.is_ascii_digit()) {
        if let Ok(pid) = ident.parse::<u64>() {
            if pid > 0 {
                return Some(pid);
            }
        }
    }

    // 1. Fast indexed lookup in `{prefix}usdfan_geo_items`
    if let Ok(Value::Array(rows)) = host_call(
        "db.query",
        &json!({
            "sql": format!(
                "SELECT `post_id` FROM `{prefix}usdfan_geo_items`
                 WHERE `post_type` = ? AND `slug` = ? LIMIT 1"
            ),
            "params": [kind, ident]
        }),
    ) {
        if let Some(first) = rows.first() {
            let pid = val_u64(&first["post_id"]);
            if pid > 0 {
                return Some(pid);
            }
        }
    }

    // 2. Fallback scan of published posts via `post.list` (handles unindexed brand-new or deep posts)
    let target_suffix = format!("/{}", ident);
    for page_idx in 0..15u32 {
        let res = host_call(
            "post.list",
            &json!({
                "post_type": kind,
                "status": "publish",
                "include_private": false,
                "order": "id",
                "direction": "desc",
                "limit": 200,
                "offset": page_idx * 200
            }),
        )
        .ok()?;
        let items = res["items"].as_array()?;
        for item in items {
            let p = item["path"].as_str().unwrap_or("");
            if p.ends_with(&target_suffix) && extract_slug_from_path(p, 0) == ident {
                return Some(val_u64(&item["post_id"]));
            }
        }
        if res["has_more"].as_bool() != Some(true) || items.is_empty() {
            break;
        }
    }
    None
}

fn serve_single_doc(
    format: DocFormat,
    kind: &str,
    identifier: &str,
    query: &str,
) -> Result<Value, String> {
    let is_json = format == DocFormat::Json;
    let prefix = db_prefix()?;
    ensure_tables(&prefix)?;
    let cfg = load_config();

    let post_id = match resolve_identifier_to_post_id(&prefix, kind, identifier) {
        Some(id) => id,
        None => return Ok(raw_not_found(is_json)),
    };

    // Real-time 7-layer security check before serving
    let vp = match verify_single_post_public(post_id, &cfg) {
        Some(v) if v.kind == kind => v,
        _ => {
            let _ = host_call(
                "db.execute",
                &json!({
                    "sql": format!("DELETE FROM `{prefix}usdfan_geo_items` WHERE `post_id` = ?"),
                    "params": [post_id]
                }),
            );
            return Ok(raw_not_found(is_json));
        }
    };

    let site = host_call("site.info", &json!({}))?;
    let site_name = text_of(&site["name"], "");
    let home_url = text_of(&site["home_url"], "").trim_end_matches('/').to_string();

    let title = post_clean_title(&vp.post, &vp.kind);
    let (markdown_body, excerpt, _chars) =
        render_post_markdown_and_excerpt(&vp.post, &vp.kind, &home_url);
    let clean_text = host_call(
        "post.render",
        &json!({
            "text": vp.post["content"].as_str().unwrap_or(""),
            "mode": "clean"
        }),
    )
    .ok()
    .and_then(|v| v.as_str().map(|s| s.trim().to_string()))
    .unwrap_or_default();

    let tags = fetch_post_tags(vp.post_id, &home_url);
    let qmap = parse_query_map(query);
    let want_comments = match qmap.get("comments").map(|s| s.trim()) {
        Some("1") | Some("true") => true,
        Some("0") | Some("false") => false,
        _ => cfg.include_comments,
    };
    let comments = if want_comments {
        fetch_public_comments(&vp.post, vp.post_id, cfg.comments_limit, &home_url)
    } else {
        Vec::new()
    };

    let canonical_url = full_url(&home_url, &vp.path);
    let md_url = full_url(&home_url, &format!("/md/{}/{}", vp.kind, vp.slug));
    let json_url = full_url(&home_url, &format!("/json/{}/{}", vp.kind, vp.slug));
    let pub_unix = val_i64(&vp.post["published_at"]);
    let mod_unix = val_i64(&vp.post["modified_at"]);
    let pub_iso = format_iso8601_utc(pub_unix);
    let mod_iso = format_iso8601_utc(mod_unix);

    // View count from cached table if available
    let cached_views = host_call(
        "db.query",
        &json!({
            "sql": format!("SELECT `view_count` FROM `{prefix}usdfan_geo_items` WHERE `post_id` = ? LIMIT 1"),
            "params": [vp.post_id]
        }),
    )
    .ok()
    .and_then(|r| r.as_array().and_then(|a| a.first()).map(|x| val_u64(&x["view_count"])))
    .unwrap_or(0);

    match format {
        DocFormat::Markdown => {
            let mut out = String::with_capacity(markdown_body.len() + 1024);
            out.push_str("---\n");
            out.push_str(&format!("id: {}\n", vp.post_id));
            out.push_str(&format!("slug: {}\n", yaml_quote(&vp.slug)));
            out.push_str(&format!("type: {}\n", yaml_quote(&vp.kind)));
            out.push_str(&format!("title: {}\n", yaml_quote(&title)));
            out.push_str(&format!("author: {}\n", yaml_quote(&vp.author_name)));
            if !vp.bbs_name.is_empty() {
                out.push_str(&format!("board: {}\n", yaml_quote(&vp.bbs_name)));
            }
            if !tags.is_empty() {
                let tag_list: Vec<String> = tags
                    .iter()
                    .filter_map(|t| t["name"].as_str().map(yaml_quote))
                    .collect();
                out.push_str(&format!("tags: [{}]\n", tag_list.join(", ")));
            }
            if !pub_iso.is_empty() {
                out.push_str(&format!("published_at: {}\n", yaml_quote(&pub_iso)));
            }
            if !mod_iso.is_empty() {
                out.push_str(&format!("updated_at: {}\n", yaml_quote(&mod_iso)));
            }
            out.push_str(&format!("canonical_url: {}\n", yaml_quote(&canonical_url)));
            out.push_str(&format!("json_url: {}\n", yaml_quote(&json_url)));
            out.push_str("---\n\n");

            out.push_str(&format!("# {}\n\n", title));
            out.push_str(&markdown_body);
            out.push('\n');

            if !comments.is_empty() {
                out.push_str(&format!("\n## 公开评论（{}）\n\n", comments.len()));
                for c in &comments {
                    let c_author = c["author"].as_str().unwrap_or("用户");
                    let c_time = c["created_at"].as_str().unwrap_or("");
                    let c_body = c["content"].as_str().unwrap_or("");
                    out.push_str(&format!("- **{}**（{}）：{}\n", c_author, c_time, c_body));
                }
            }

            Ok(raw_response("text/markdown", out, 200))
        }
        DocFormat::Json => {
            let mut images: Vec<String> = vp.post["images"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(|s| full_url(&home_url, s)))
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            if images.is_empty() {
                if let Some(thumbs) = vp.post.pointer("/meta/article_thumbs").and_then(Value::as_array) {
                    for u in thumbs {
                        if let Some(s) = u.as_str() {
                            let abs = full_url(&home_url, s);
                            if !abs.is_empty() {
                                images.push(abs);
                            }
                        }
                    }
                }
            }

            let cover_url = vp.post["cover_url"]
                .as_str()
                .map(|s| full_url(&home_url, s))
                .filter(|s| !s.is_empty());

            let code_block = {
                let code = vp.post["meta"]["post_code"].as_str().unwrap_or("").trim();
                if !code.is_empty() && vp.post["meta"]["post_code_locked"].as_bool() != Some(true) {
                    Some(json!({
                        "language": text_of(&vp.post["meta"]["post_code_language"], ""),
                        "code": code,
                    }))
                } else {
                    None
                }
            };

            let mut doc = json!({
                "ok": true,
                "site_name": site_name,
                "id": vp.post_id,
                "slug": vp.slug,
                "type": vp.kind,
                "title": title,
                "url": canonical_url,
                "markdown_url": md_url,
                "json_url": json_url,
                "excerpt": excerpt,
                "content_markdown": markdown_body,
                "content_text": clean_text,
                "cover_url": cover_url,
                "images": images,
                "code_block": code_block,
                "author": {
                    "id": vp.author_id,
                    "name": vp.author_name,
                    "avatar": if vp.author_avatar.is_empty() { Value::Null } else { Value::String(full_url(&home_url, &vp.author_avatar)) },
                    "url": if vp.author_path.is_empty() { Value::Null } else { Value::String(full_url(&home_url, &vp.author_path)) },
                },
                "board": if vp.bbs_id > 0 {
                    json!({
                        "id": vp.bbs_id,
                        "name": vp.bbs_name,
                        "url": if vp.bbs_path.is_empty() { Value::Null } else { Value::String(full_url(&home_url, &vp.bbs_path)) },
                    })
                } else {
                    Value::Null
                },
                "tags": tags,
                "stats": {
                    "views": cached_views,
                    "likes": val_u64(&vp.post["like_count"]),
                    "comments": val_u64(&vp.post["comment_count"]),
                    "hot": val_u64(&vp.post["hot_score"]),
                },
                "published_at": pub_iso,
                "published_unix": pub_unix,
                "modified_at": mod_iso,
                "modified_unix": mod_unix,
            });

            if want_comments {
                doc["comments"] = json!(comments);
            }

            let body = serde_json::to_string_pretty(&doc).unwrap_or_else(|_| doc.to_string());
            Ok(raw_response("application/json", body, 200))
        }
    }
}

fn serve_words_list_json(query: &str) -> Result<Value, String> {
    let cfg = load_config();
    let qmap = parse_query_map(query);

    let page = qmap
        .get("page")
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(1)
        .max(1);
    let per_page = qmap
        .get("per_page")
        .or_else(|| qmap.get("limit"))
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(20)
        .clamp(1, 100);
    let filter_bbs_id = qmap
        .get("bbs_id")
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let filter_tag_id = qmap
        .get("tag_id")
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let filter_author_id = qmap
        .get("author_id")
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let keyword = qmap
        .get("keyword")
        .or_else(|| qmap.get("search"))
        .or_else(|| qmap.get("s"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let order = match qmap
        .get("order")
        .or_else(|| qmap.get("orderby"))
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("modified") | Some("post_modified") => "post_modified",
        Some("id") => "id",
        Some("likes") | Some("like_number") => "like_number",
        Some("hot") | Some("hot_number") => "hot_number",
        Some("comments") | Some("comment_count") => "comment_count",
        Some("last_comment") => "last_comment",
        _ => "post_date",
    };
    let direction = match qmap
        .get("direction")
        .or_else(|| qmap.get("sort"))
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("asc") => "asc",
        _ => "desc",
    };

    let site = host_call("site.info", &json!({}))?;
    let home_url = text_of(&site["home_url"], "").trim_end_matches('/').to_string();

    // Load boards & guest access states once
    let mut bbs_map: HashMap<u64, Value> = HashMap::new();
    let mut bbs_ids: Vec<u64> = Vec::new();
    if let Ok(Value::Array(boards)) = host_call("bbs.list", &json!({ "limit": 200 })) {
        for b in boards {
            let bid = val_u64(&b["bbs_id"]);
            if bid > 0 && !bbs_map.contains_key(&bid) {
                bbs_ids.push(bid);
                bbs_map.insert(bid, b);
            }
        }
    }
    let mut bbs_open_map: HashMap<u64, bool> = HashMap::new();
    if !bbs_ids.is_empty() {
        if let Ok(Value::Array(states)) = host_call(
            "bbs.access.states",
            &json!({ "bbs_ids": bbs_ids, "user_id": 0 }),
        ) {
            for st in states {
                let bid = val_u64(&st["bbs_id"]);
                let open = st["allowed"].as_bool() == Some(true) && !cfg.exclude_bbs.contains(&bid);
                bbs_open_map.insert(bid, open);
            }
        }
    }

    // If caller explicitly asked for a restricted or excluded board, return empty immediately
    if filter_bbs_id > 0 && bbs_open_map.get(&filter_bbs_id).copied() != Some(true) {
        let empty = json!({
            "ok": true,
            "page": page,
            "per_page": per_page,
            "count": 0,
            "has_more": false,
            "items": [],
        });
        return Ok(raw_response(
            "application/json",
            serde_json::to_string_pretty(&empty).unwrap_or_else(|_| empty.to_string()),
            200,
        ));
    }

    let skip_needed = (page - 1).saturating_mul(per_page);
    let target_valid = skip_needed.saturating_add(per_page).saturating_add(1);

    let mut valid_posts: Vec<Value> = Vec::new();
    let mut user_cache: HashMap<u64, Value> = HashMap::new();
    let batch_size: u32 = 100;

    for batch_idx in 0..12u32 {
        let mut req = json!({
            "post_type": "words",
            "status": "publish",
            "include_private": false,
            "order": order,
            "direction": direction,
            "limit": batch_size,
            "offset": batch_idx * batch_size,
        });
        if filter_bbs_id > 0 {
            req["bbs_id"] = json!(filter_bbs_id);
        }
        if filter_tag_id > 0 {
            req["tag_id"] = json!(filter_tag_id);
        }
        if filter_author_id > 0 {
            req["author_id"] = json!(filter_author_id);
        }
        if !keyword.is_empty() {
            req["keyword"] = json!(keyword);
        }

        let res = match host_call("post.list", &req) {
            Ok(v) => v,
            Err(_) => break,
        };
        let batch_items = match res["items"].as_array() {
            Some(a) if !a.is_empty() => a,
            _ => break,
        };

        // Batch fetch uncached authors in this batch
        let mut missing_uids = Vec::new();
        let mut missing_seen = HashSet::new();
        for p in batch_items {
            let uid = val_u64(&p["author_id"]);
            if uid > 0 && !user_cache.contains_key(&uid) && missing_seen.insert(uid) {
                missing_uids.push(uid);
            }
        }
        if !missing_uids.is_empty() {
            if let Ok(Value::Array(users)) =
                host_call("user.list", &json!({ "user_ids": missing_uids }))
            {
                for u in users {
                    let uid = val_u64(&u["user_id"]);
                    if uid > 0 {
                        user_cache.insert(uid, u);
                    }
                }
            }
        }

        for p in batch_items {
            if p["status"].as_str() != Some("publish") || p["kind"].as_str() != Some("words") {
                continue;
            }
            let bid = val_u64(&p["bbs_id"]);
            if bid > 0 && bbs_open_map.get(&bid).copied() != Some(true) {
                continue;
            }
            if !is_strictly_open_power(p["power"].as_str().unwrap_or(""), &p["price"])
                || !is_meta_unrestricted(&p["meta"])
            {
                continue;
            }
            let uid = val_u64(&p["author_id"]);
            match user_cache.get(&uid) {
                Some(u) if u["is_banned"].as_bool() != Some(true) => {}
                _ => continue,
            }
            let pid = val_u64(&p["post_id"]);
            if pid == 0 || text_of(&p["path"], "").is_empty() {
                continue;
            }
            // Authoritative guest check for items inside or right after our page window
            if valid_posts.len() >= skip_needed && !check_host_post_guest_access(pid) {
                continue;
            }

            valid_posts.push(p.clone());
            if valid_posts.len() >= target_valid {
                break;
            }
        }

        if valid_posts.len() >= target_valid || res["has_more"].as_bool() != Some(true) {
            break;
        }
    }

    let has_more = valid_posts.len() > skip_needed.saturating_add(per_page);
    let page_slice: Vec<Value> = valid_posts
        .into_iter()
        .skip(skip_needed)
        .take(per_page)
        .collect();

    let mut out_items = Vec::with_capacity(page_slice.len());
    for p in &page_slice {
        let pid = val_u64(&p["post_id"]);
        let path = text_of(&p["path"], "");
        let slug = extract_slug_from_path(&path, pid);
        let uid = val_u64(&p["author_id"]);
        let author = user_cache.get(&uid);
        let bid = val_u64(&p["bbs_id"]);
        let bbs = bbs_map.get(&bid);

        // Full raw/clean plain-text content (no Markdown conversion, no truncation)
        let raw_content = p["content"].as_str().unwrap_or("");
        let full_text = host_call(
            "post.render",
            &json!({ "text": raw_content, "mode": "clean" }),
        )
        .ok()
        .and_then(|v| v.as_str().map(|s| s.trim().to_string()))
        .unwrap_or_else(|| raw_content.trim().to_string());

        let images: Vec<String> = p["images"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| full_url(&home_url, s)))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        let code_block = {
            let code = p["meta"]["post_code"].as_str().unwrap_or("").trim();
            if !code.is_empty() && p["meta"]["post_code_locked"].as_bool() != Some(true) {
                Some(json!({
                    "language": text_of(&p["meta"]["post_code_language"], ""),
                    "code": code,
                }))
            } else {
                None
            }
        };

        let pub_unix = val_i64(&p["published_at"]);
        let mod_unix = val_i64(&p["modified_at"]);

        out_items.push(json!({
            "id": pid,
            "slug": slug,
            "type": "words",
            "url": full_url(&home_url, &path),
            "json_url": full_url(&home_url, &format!("/json/words/{}", slug)),
            "markdown_url": full_url(&home_url, &format!("/md/words/{}", slug)),
            "title": post_clean_title(p, "words"),
            "content": full_text,
            "images": images,
            "code_block": code_block,
            "city": text_of(&p["meta"]["city"], ""),
            "author": {
                "id": uid,
                "name": author.map(|u| text_of(&u["nickname"], "匿名用户")).unwrap_or_else(|| "匿名用户".to_string()),
                "avatar": author.and_then(|u| {
                    let av = text_of(&u["avatar_url"], "");
                    if av.is_empty() { None } else { Some(full_url(&home_url, &av)) }
                }),
                "url": author.and_then(|u| {
                    let ap = text_of(&u["profile_path"], "");
                    if ap.is_empty() { None } else { Some(full_url(&home_url, &ap)) }
                }),
            },
            "board": if bid > 0 {
                json!({
                    "id": bid,
                    "name": bbs.map(|b| text_of(&b["name"], "")).unwrap_or_default(),
                    "url": bbs.and_then(|b| {
                        let bp = text_of(&b["path"], "");
                        if bp.is_empty() { None } else { Some(full_url(&home_url, &bp)) }
                    }),
                })
            } else {
                Value::Null
            },
            "tags": fetch_post_tags(pid, &home_url),
            "stats": {
                "views": val_u64(&p["view_count"]),
                "likes": val_u64(&p["like_count"]),
                "comments": val_u64(&p["comment_count"]),
                "hot": val_u64(&p["hot_score"]),
            },
            "published_at": format_iso8601_utc(pub_unix),
            "published_unix": pub_unix,
            "modified_at": format_iso8601_utc(mod_unix),
            "modified_unix": mod_unix,
        }));
    }

    let payload = json!({
        "ok": true,
        "page": page,
        "per_page": per_page,
        "count": out_items.len(),
        "has_more": has_more,
        "items": out_items,
    });
    let body = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
    Ok(raw_response("application/json", body, 200))
}

fn handle_page_request(input: &Value) -> Result<Value, String> {
    let path = input["path"].as_str().unwrap_or("/");
    let query = input["query"].as_str().unwrap_or("");
    let is_admin = input["is_admin"].as_bool() == Some(true);

    match parse_geo_request_path(path) {
        GeoRoute::LlmsTxt => {
            let snap = load_or_build_snapshot(false)?;
            Ok(raw_response("text/plain", snap.llms_txt, 200))
        }
        GeoRoute::LlmsFullTxt => {
            let snap = load_or_build_snapshot(false)?;
            Ok(raw_response("text/plain", snap.llms_full_txt, 200))
        }
        GeoRoute::SitemapXml => {
            let snap = load_or_build_snapshot(false)?;
            Ok(raw_response("application/xml", snap.sitemap_xml, 200))
        }
        GeoRoute::SitemapTxt => {
            let snap = load_or_build_snapshot(false)?;
            Ok(raw_response("text/plain", snap.sitemap_txt, 200))
        }
        GeoRoute::RobotsTxt => {
            let cfg = load_config();
            let site = host_call("site.info", &json!({}))?;
            let home_url = text_of(&site["home_url"], "");
            let body = build_robots_txt(&home_url, &cfg.route, &cfg.robots_txt);
            Ok(raw_response("text/plain", body, 200))
        }
        GeoRoute::WordsListJson => serve_words_list_json(query),
        GeoRoute::SingleDoc {
            format,
            kind,
            identifier,
        } => serve_single_doc(format, &kind, &identifier, query),
        GeoRoute::NotFoundRaw { is_json } => Ok(raw_not_found(is_json)),
        GeoRoute::AdminPage => {
            if !is_admin {
                return Ok(json!({ "status": 404 }));
            }
            Ok(json!({
                "title": "GEO 内容索引",
                "description": "给搜索引擎与生成式 AI 的公开内容索引：机器可读目录、全文与单篇 Markdown。"
            }))
        }
    }
}

fn action_dashboard(input: &Value, force_rebuild: bool) -> Result<Value, String> {
    if input["is_admin"].as_bool() != Some(true) {
        return Err("仅站点管理员可访问 GEO 内容索引控制台".to_string());
    }

    let prefix = db_prefix()?;
    ensure_tables(&prefix)?;
    let cfg = load_config();
    let site = host_call("site.info", &json!({}))?;
    let home_url = text_of(&site["home_url"], "").trim_end_matches('/').to_string();
    let zone = site.get("zone").cloned().unwrap_or(Value::Null);
    let article_label = text_of(site.pointer("/names/article").unwrap_or(&Value::Null), "长文");
    let words_label = text_of(site.pointer("/names/words").unwrap_or(&Value::Null), "动态");

    let snap = load_or_build_snapshot(force_rebuild)?;
    let public_routes = enumerate_public_routes(&cfg.route);

    // Fetch latest 100 public indexed items
    let rows = host_call(
        "db.query",
        &json!({
            "sql": format!(
                "SELECT `post_id`, `slug`, `post_type`, `path`, `bbs_id`, `bbs_name`, `bbs_path`,
                        `author_id`, `author_name`, `author_path`, `title`, `excerpt`,
                        `published_at`, `view_count`, `like_count`, `comment_count`
                 FROM `{prefix}usdfan_geo_items`
                 ORDER BY `published_at` DESC, `post_id` DESC
                 LIMIT 100"
            )
        }),
    )?;

    let mut recent_items = Vec::new();
    if let Some(arr) = rows.as_array() {
        for r in arr {
            let pid = val_u64(&r["post_id"]);
            let kind = text_of(&r["post_type"], "words");
            let slug = text_of(&r["slug"], &pid.to_string());
            let path = text_of(&r["path"], "");
            let pub_at = val_i64(&r["published_at"]);
            recent_items.push(json!({
                "id": pid,
                "slug": slug,
                "kind": kind,
                "kind_label": if kind == "article" { &article_label } else { &words_label },
                "title": text_of(&r["title"], ""),
                "excerpt": text_of(&r["excerpt"], ""),
                "path": path,
                "url": full_url(&home_url, &path),
                "md_path": format!("/md/{}/{}", kind, slug),
                "md_url": full_url(&home_url, &format!("/md/{}/{}", kind, slug)),
                "json_path": format!("/json/{}/{}", kind, slug),
                "json_url": full_url(&home_url, &format!("/json/{}/{}", kind, slug)),
                "bbs_name": text_of(&r["bbs_name"], ""),
                "bbs_path": text_of(&r["bbs_path"], ""),
                "author_name": text_of(&r["author_name"], ""),
                "author_path": text_of(&r["author_path"], ""),
                "published_text": format_site_wall_minute(pub_at, &zone),
                "views": val_u64(&r["view_count"]),
                "likes": val_u64(&r["like_count"]),
                "comments": val_u64(&r["comment_count"]),
            }));
        }
    }

    let llms_bytes = val_u64(&snap.stats["llms_bytes"]) as usize;
    let llms_full_bytes = val_u64(&snap.stats["llms_full_bytes"]) as usize;
    let sample_md_path = text_of(&snap.stats["sample_md_path"], "/md/article/{slug}");
    let sample_json_path = text_of(&snap.stats["sample_json_path"], "/json/article/{slug}");

    let mut out = json!({
        "site_name": text_of(&site["name"], ""),
        "home_url": home_url,
        "labels": {
            "article": article_label,
            "words": words_label,
        },
        "metrics": {
            "built_at_text": format_site_wall_minute(snap.built_at, &zone),
            "public_count": val_u64(&snap.stats["public_count"]),
            "article_count": val_u64(&snap.stats["article_count"]),
            "words_count": val_u64(&snap.stats["words_count"]),
            "full_export_count": val_u64(&snap.stats["full_export_count"]),
            "full_limit": val_u64(&snap.stats["full_limit"]),
            "public_routes_count": public_routes.len(),
            "size_text": format!("{} / {}", format_bytes_kb(llms_bytes), format_bytes_kb(llms_full_bytes)),
            "scan_skip_text": format!(
                "{} / {}",
                val_u64(&snap.stats["scanned_count"]),
                val_u64(&snap.stats["skipped_count"])
            ),
            "bbs_check_text": format!(
                "{} / {}",
                val_u64(&snap.stats["bbs_open_count"]),
                val_u64(&snap.stats["bbs_total_count"])
            ),
            "last_invalidated_text": format_site_wall_minute(snap.last_invalidated_at, &zone),
            "skipped_perm": val_u64(&snap.stats["skipped_perm"]),
            "skipped_short": val_u64(&snap.stats["skipped_short"]),
            "skipped_status": val_u64(&snap.stats["skipped_status"]),
        },
        "endpoints": [
            {
                "key": "llms",
                "name": "llms.txt",
                "badge": "内容目录",
                "display_path": "/llms.txt",
                "open_url": full_url(&home_url, "/llms.txt"),
                "copy_url": full_url(&home_url, "/llms.txt"),
                "desc": "站点简介、公开内容摘要、公开页面与引用说明。"
            },
            {
                "key": "llms_full",
                "name": "llms-full.txt",
                "badge": "公开全文",
                "display_path": "/llms-full.txt",
                "open_url": full_url(&home_url, "/llms-full.txt"),
                "copy_url": full_url(&home_url, "/llms-full.txt"),
                "desc": format!("最近 {} 篇公开内容的完整 Markdown", val_u64(&snap.stats["full_export_count"]))
            },
            {
                "key": "sitemap",
                "name": "sitemap.xml",
                "badge": "SEO 地图",
                "display_path": "/sitemap.xml",
                "open_url": full_url(&home_url, "/sitemap.xml"),
                "copy_url": full_url(&home_url, "/sitemap.xml"),
                "desc": format!(
                    "共 {} 条 URL（{}），含首页、公开板块、标签与公开内容，可直接提交至 Google Search Console。",
                    val_u64(&snap.stats["sitemap_urls"]),
                    format_bytes_kb(val_u64(&snap.stats["sitemap_bytes"]) as usize)
                )
            },
            {
                "key": "sitemap_txt",
                "name": "sitemap.txt",
                "badge": "纯文本清单",
                "display_path": "/sitemap.txt",
                "open_url": full_url(&home_url, "/sitemap.txt"),
                "copy_url": full_url(&home_url, "/sitemap.txt"),
                "desc": format!(
                    "每行一条公开 URL（{}），便于批量提交或外部工具读取。",
                    format_bytes_kb(val_u64(&snap.stats["sitemap_txt_bytes"]) as usize)
                )
            },
            {
                "key": "robots",
                "name": "robots.txt",
                "badge": "爬虫协议",
                "display_path": "/robots.txt",
                "open_url": full_url(&home_url, "/robots.txt"),
                "copy_url": full_url(&home_url, "/robots.txt"),
                "desc": "声明搜索引擎抓取规则并自动指向 /sitemap.xml，支持后台自定义覆盖。"
            },
            {
                "key": "md",
                "name": "Markdown",
                "badge": "单篇内容",
                "display_path": "/md/{article|words}/{id}",
                "open_url": if sample_md_path.contains('{') { String::new() } else { full_url(&home_url, &sample_md_path) },
                "copy_url": full_url(&home_url, &sample_md_path),
                "desc": "原帖路径前加 /md 即返独立 Markdown，文首含标题、作者、时间与 canonical。"
            },
            {
                "key": "json",
                "name": "JSON",
                "badge": "单篇数据",
                "display_path": "/json/{article|words}/{id}",
                "open_url": if sample_json_path.contains('{') { String::new() } else { full_url(&home_url, &sample_json_path) },
                "copy_url": full_url(&home_url, &sample_json_path),
                "desc": "原帖路径前加 /json 即返结构化 AI 阅读数据（含 Markdown、纯文本、图片、标签）。"
            },
            {
                "key": "words_api",
                "name": "Words API",
                "badge": "动态列表",
                "display_path": "/json/words?page=1&per_page=20",
                "open_url": full_url(&home_url, "/json/words?page=1&per_page=20"),
                "copy_url": full_url(&home_url, "/json/words?page=1&per_page=20"),
                "desc": format!("类似 REST API 的 GET 列表接口，仅输出公开免费的{}完整全文。", words_label)
            }
        ],
        "public_routes": public_routes,
        "recent_items": recent_items,
    });

    if force_rebuild {
        out["$msg"] = json!("GEO 内容索引缓存已重建");
    }
    Ok(out)
}

// ============================================================================
// Silent Crawler Discovery Slot (pc.global.body_end_html)
// ============================================================================

fn handle_slot_html(input: &Value) -> Result<Value, String> {
    let slots = match input["slots"].as_array() {
        Some(a) => a,
        None => return Ok(json!({})),
    };
    let wants_slot = slots
        .iter()
        .any(|s| s.as_str() == Some(SLOT_DETAIL_DISCOVERY));
    if !wants_slot {
        return Ok(json!({}));
    }

    if input.pointer("/context/platform").and_then(Value::as_str) != Some("pc") {
        return Ok(json!({}));
    }
    let route_key = input
        .pointer("/context/route_key")
        .and_then(Value::as_str)
        .unwrap_or("");
    if route_key != "article" && route_key != "words" {
        return Ok(json!({}));
    }
    let page_path = input
        .pointer("/context/path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if page_path.is_empty() {
        return Ok(json!({}));
    }

    let cfg = load_config();
    if !cfg.inject_discovery {
        return Ok(json!({}));
    }

    let prefix = match db_prefix() {
        Ok(p) => p,
        Err(_) => return Ok(json!({})),
    };
    let rows = match host_call(
        "db.query",
        &json!({
            "sql": format!(
                "SELECT `post_id`, `slug`, `post_type`
                 FROM `{prefix}usdfan_geo_items`
                 WHERE `path` = ? LIMIT 1"
            ),
            "params": [page_path]
        }),
    ) {
        Ok(v) => v,
        Err(_) => return Ok(json!({})),
    };

    let row = match rows.as_array().and_then(|a| a.first()) {
        Some(r) => r,
        None => return Ok(json!({})),
    };
    let kind = text_of(&row["post_type"], route_key);
    let slug = text_of(&row["slug"], "");
    if slug.is_empty() {
        return Ok(json!({}));
    }

    let home_url = host_call("site.info", &json!({}))
        .ok()
        .map(|s| text_of(&s["home_url"], ""))
        .unwrap_or_default();

    let md_href = html_attr_escape(&full_url(&home_url, &format!("/md/{}/{}", kind, slug)));
    let json_href = html_attr_escape(&full_url(&home_url, &format!("/json/{}/{}", kind, slug)));
    let llms_href = html_attr_escape(&full_url(&home_url, "/llms.txt"));

    let html = format!(
        "<link rel=\"alternate\" type=\"text/markdown\" href=\"{}\" title=\"AI Markdown\" /><link rel=\"alternate\" type=\"application/json\" href=\"{}\" title=\"AI JSON\" /><link rel=\"llms-txt\" href=\"{}\" />",
        md_href, json_href, llms_href
    );

    Ok(json!({
        SLOT_DETAIL_DISCOVERY: html
    }))
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_geo_request_path() {
        assert_eq!(parse_geo_request_path("/llms.txt"), GeoRoute::LlmsTxt);
        assert_eq!(parse_geo_request_path("/llms-full.txt"), GeoRoute::LlmsFullTxt);
        assert_eq!(parse_geo_request_path("/sitemap.xml"), GeoRoute::SitemapXml);
        assert_eq!(parse_geo_request_path("/sitemap.txt"), GeoRoute::SitemapTxt);
        assert_eq!(parse_geo_request_path("/robots.txt"), GeoRoute::RobotsTxt);
        assert_eq!(parse_geo_request_path("/json/words"), GeoRoute::WordsListJson);
        assert_eq!(parse_geo_request_path("/json/words/"), GeoRoute::WordsListJson);

        assert_eq!(
            parse_geo_request_path("/md/article/04AeXFFNZC1"),
            GeoRoute::SingleDoc {
                format: DocFormat::Markdown,
                kind: "article".to_string(),
                identifier: "04AeXFFNZC1".to_string(),
            }
        );
        assert_eq!(
            parse_geo_request_path("/md/article/04AeXFFNZC1.md"),
            GeoRoute::SingleDoc {
                format: DocFormat::Markdown,
                kind: "article".to_string(),
                identifier: "04AeXFFNZC1".to_string(),
            }
        );
        assert_eq!(
            parse_geo_request_path("/json/words/I7NZ6ppKb2Q.json"),
            GeoRoute::SingleDoc {
                format: DocFormat::Json,
                kind: "words".to_string(),
                identifier: "I7NZ6ppKb2Q".to_string(),
            }
        );
        assert_eq!(
            parse_geo_request_path("/md/video/123"),
            GeoRoute::NotFoundRaw { is_json: false }
        );
        assert_eq!(
            parse_geo_request_path("/json/unknown/123"),
            GeoRoute::NotFoundRaw { is_json: true }
        );
        assert_eq!(parse_geo_request_path("/geo"), GeoRoute::AdminPage);
        assert_eq!(parse_geo_request_path("/custom-geo"), GeoRoute::AdminPage);
    }

    #[test]
    fn test_strictly_open_power_and_meta() {
        assert!(is_strictly_open_power("open", &Value::Null));
        assert!(is_strictly_open_power("", &json!("0.00")));
        assert!(is_strictly_open_power("open, open", &json!(0)));

        assert!(!is_strictly_open_power("pay", &json!("1000.00")));
        assert!(!is_strictly_open_power("open,pay", &Value::Null));
        assert!(!is_strictly_open_power("comment", &Value::Null));
        assert!(!is_strictly_open_power("vip", &Value::Null));
        assert!(!is_strictly_open_power("login", &Value::Null));
        assert!(!is_strictly_open_power("password", &Value::Null));
        assert!(!is_strictly_open_power("private", &Value::Null));
        assert!(!is_strictly_open_power("open", &json!("9.90")));

        assert!(is_meta_unrestricted(&json!({
            "post_code_locked": false,
            "locked_imgs": "",
            "power_password": ""
        })));
        assert!(!is_meta_unrestricted(&json!({ "post_code_locked": true })));
        assert!(!is_meta_unrestricted(&json!({ "locked_imgs": "0,1" })));
        assert!(!is_meta_unrestricted(&json!({ "power_password": "secret" })));
    }

    #[test]
    fn test_query_and_percent_decode() {
        let q = parse_query_map("page=2&per_page=15&keyword=%E5%87%BA%E6%B5%B7+GEO&comments=1");
        assert_eq!(q.get("page").map(String::as_str), Some("2"));
        assert_eq!(q.get("per_page").map(String::as_str), Some("15"));
        assert_eq!(q.get("keyword").map(String::as_str), Some("出海 GEO"));
        assert_eq!(q.get("comments").map(String::as_str), Some("1"));
    }

    #[test]
    fn test_html_preclean_and_markdown_spacing() {
        let html = "<p><img src=\"/uploads/a.png\"/></p><p><br/></p><p><a href=\"/article/abc\">Link</a></p>";
        let cleaned = preclean_article_html(html, "https://usd.fan/");
        assert!(cleaned.contains("src=\"https://usd.fan/uploads/a.png\""));
        assert!(cleaned.contains("href=\"https://usd.fan/article/abc\""));

        let md = "Line 1\r\n\r\n\r\n\r\nLine 2   \n";
        assert_eq!(normalize_markdown_spacing(md), "Line 1\n\nLine 2");
    }

    #[test]
    fn test_time_and_yaml_formatting() {
        let zone = json!({ "offset": 28800, "transitions": [] });
        assert_eq!(format_iso8601_utc(1700000000), "2023-11-14T22:13:20Z");
        assert_eq!(
            format_site_wall_minute(1700000000, &zone),
            "2023-11-15 06:13"
        );
        assert_eq!(yaml_quote("Hello \"GEO\"\nWorld"), "\"Hello \\\"GEO\\\"\\nWorld\"");
    }

    #[test]
    fn test_sitemap_xml_generation_and_route_filter() {
        assert!(is_sitemap_worthy_route("/bbs", "module"));
        assert!(is_sitemap_worthy_route("/privacy-policy", "page"));
        assert!(!is_sitemap_worthy_route("/chat", "chat"));
        assert!(!is_sitemap_worthy_route("/ad-center/mine", "module"));
        assert!(!is_sitemap_worthy_route("/sitemap.xml", "module"));

        assert!(is_sitemap_gated_previewable("pay"));
        assert!(is_sitemap_gated_previewable("comment"));
        assert!(!is_sitemap_gated_previewable("private"));
        assert!(!is_sitemap_gated_previewable("open,password"));

        let entries = vec![
            SitemapEntry {
                loc: "https://usd.fan/".to_string(),
                lastmod: "2026-12-05T18:00:00Z".to_string(),
                changefreq: "daily",
                priority: "1.0",
            },
            SitemapEntry {
                loc: "https://usd.fan/article/abc&1".to_string(),
                lastmod: "2026-12-05T18:00:00Z".to_string(),
                changefreq: "weekly",
                priority: "0.8",
            },
            // Duplicate URL must be deduplicated
            SitemapEntry {
                loc: "https://usd.fan/article/abc&1".to_string(),
                lastmod: "2026-12-05T18:00:00Z".to_string(),
                changefreq: "weekly",
                priority: "0.8",
            },
            SitemapEntry {
                loc: "https://usd.fan/ad-center".to_string(),
                lastmod: String::new(),
                changefreq: "weekly",
                priority: "0.7",
            },
        ];
        let excludes = vec!["/ad-center".to_string()];
        let (xml, txt, count) = render_sitemap_outputs(&entries, "https://usd.fan", &excludes);
        assert_eq!(count, 2);
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        assert!(xml.contains("<loc>https://usd.fan/article/abc&amp;1</loc>"));
        assert!(xml.contains("<lastmod>2026-12-05T18:00:00Z</lastmod>"));
        assert!(!xml.contains("/ad-center"));
        assert!(xml.ends_with("</urlset>\n"));
        assert_eq!(
            txt,
            "https://usd.fan/\nhttps://usd.fan/article/abc&1\n"
        );
    }

    #[test]
    fn test_robots_txt_generation() {
        let def = build_robots_txt("https://usd.fan", "/geo", "");
        assert!(def.contains("User-agent: *\nAllow: /"));
        assert!(def.contains("Disallow: /admin"));
        assert!(def.contains("Disallow: /geo"));
        assert!(def.contains("Sitemap: https://usd.fan/sitemap.xml"));

        let custom_no_sm = build_robots_txt("https://usd.fan", "/geo", "User-agent: *\nAllow: /");
        assert!(custom_no_sm.ends_with("Sitemap: https://usd.fan/sitemap.xml\n"));

        let custom_with_sm = build_robots_txt(
            "https://usd.fan",
            "/geo",
            "User-agent: *\nAllow: /\nSitemap: https://usd.fan/custom.xml",
        );
        assert!(!custom_with_sm.contains("https://usd.fan/sitemap.xml"));
        assert!(custom_with_sm.contains("https://usd.fan/custom.xml"));
    }
}
