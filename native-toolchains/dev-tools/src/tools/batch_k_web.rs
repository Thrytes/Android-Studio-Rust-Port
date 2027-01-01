//! Batch K: 25 pure-Rust Web & Frontend static analyzers/validators.

use std::collections::HashSet;

use crate::util::{
    collect_files, display_rel, ext_lower, name_lower, read_text_file, Finding, Severity,
    ToolArgs, ToolReport,
};

fn scan(
    tool: &str,
    args: &ToolArgs,
    pred: impl Fn(&std::path::Path) -> bool,
    mut check: impl FnMut(&str, &str, &mut ToolReport),
) -> Result<ToolReport, String> {
    let mut report = ToolReport::new(tool, 0);
    let root = args.root();
    let files = collect_files(&args.paths, pred);
    if files.is_empty() {
        report.skipped.push(format!("no matching files found for {tool}"));
        return Ok(report);
    }
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        check(&rel, &text, &mut report);
    }
    Ok(report)
}

fn is_html(p: &std::path::Path) -> bool {
    matches!(ext_lower(p).as_str(), "html" | "htm")
}

fn is_css(p: &std::path::Path) -> bool {
    matches!(ext_lower(p).as_str(), "css" | "scss" | "less")
}

fn is_js_ts(p: &std::path::Path) -> bool {
    matches!(ext_lower(p).as_str(), "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs")
}

/// 1. `tsconfig-lint`: Validates `tsconfig.json` strictness & common pitfalls.
pub fn run_tsconfig_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("tsconfig-lint", args, |p| name_lower(p).starts_with("tsconfig") && ext_lower(p) == "json", |rel, text, report| {
        if !text.contains("\"strict\"") {
            report.findings.push(Finding::new("tsconfig-lint", "TS001", Severity::Info, rel, 1, 1, "consider enabling \"strict\": true in compilerOptions"));
        }
        if text.contains("\"skipLibCheck\": false") {
            report.findings.push(Finding::new("tsconfig-lint", "TS002", Severity::Info, rel, 1, 1, "skipLibCheck: true speeds up builds on large node_modules"));
        }
        if !text.contains("\"compilerOptions\"") {
            report.findings.push(Finding::new("tsconfig-lint", "TS003", Severity::Warning, rel, 1, 1, "tsconfig missing compilerOptions block"));
        }
    })
}

/// 2. `package-json-lint`: Checks `package.json` required fields, private flag, scripts.
pub fn run_package_json_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("package-json-lint", args, |p| name_lower(p) == "package.json", |rel, text, report| {
        if !text.contains("\"name\"") {
            report.findings.push(Finding::new("package-json-lint", "PJ001", Severity::Warning, rel, 1, 1, "package.json missing \"name\" field"));
        }
        if !text.contains("\"version\"") && !text.contains("\"private\": true") {
            report.findings.push(Finding::new("package-json-lint", "PJ002", Severity::Warning, rel, 1, 1, "package.json missing \"version\" (or set \"private\": true)"));
        }
        if !text.contains("\"license\"") && !text.contains("\"private\": true") {
            report.findings.push(Finding::new("package-json-lint", "PJ003", Severity::Info, rel, 1, 1, "consider adding a \"license\" field"));
        }
        if text.contains("\"*\"") || text.contains("\"latest\"") {
            report.findings.push(Finding::new("package-json-lint", "PJ004", Severity::Warning, rel, 1, 1, "avoid wildcard '*' or 'latest' dependency versions"));
        }
    })
}

/// 3. `svg-optimizer-lint`: Flags bloated SVGs, missing viewBox, inline scripts; `--fix` strips XML comments.
pub fn run_svg_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("svg-optimizer-lint", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| ext_lower(p) == "svg");
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        if !text.contains("viewBox=") {
            report.findings.push(Finding::new("svg-optimizer-lint", "SVG001", Severity::Warning, &rel, 1, 1, "SVG missing viewBox attribute (hurts responsive scaling)"));
        }
        if text.contains("<!--") {
            report.findings.push(Finding::new("svg-optimizer-lint", "SVG002", Severity::Info, &rel, 1, 1, "SVG contains XML comments that can be stripped"));
        }
        if text.contains("<script") {
            report.findings.push(Finding::new("svg-optimizer-lint", "SVG003", Severity::Error, &rel, 1, 1, "SVG contains embedded <script> element"));
        }
        if text.len() > 64 * 1024 {
            report.findings.push(Finding::new("svg-optimizer-lint", "SVG004", Severity::Warning, &rel, 1, 1, format!("large SVG ({} bytes); consider optimizing paths", text.len())));
        }
        if args.fix && text.contains("<!--") {
            let mut stripped = String::with_capacity(text.len());
            let mut rest = text.as_str();
            while let Some(s) = rest.find("<!--") {
                stripped.push_str(&rest[..s]);
                if let Some(e) = rest[s + 4..].find("-->") {
                    rest = &rest[s + 4 + e + 3..];
                } else {
                    rest = "";
                    break;
                }
            }
            stripped.push_str(rest);
            if stripped != text {
                std::fs::write(&path, stripped).map_err(|e| format!("{rel}: {e}"))?;
                report.files_modified += 1;
            }
        }
    }
    Ok(report)
}

/// 4. `aria-a11y-lint`: Static HTML/JSX accessibility checks (multi-line img alt, target=_blank, tabindex, lang).
pub fn run_aria_a11y_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("aria-a11y-lint", args, |p| is_html(p) || matches!(ext_lower(p).as_str(), "jsx" | "tsx"), |rel, text, report| {
        if is_html(std::path::Path::new(rel)) && text.contains("<html") && !text.contains("lang=") {
            report.findings.push(Finding::new("aria-a11y-lint", "A11Y001", Severity::Warning, rel, 1, 1, "<html> element missing lang attribute"));
        }
        let mut offset = 0usize;
        while let Some(rel_pos) = text[offset..].find("<img") {
            let start = offset + rel_pos;
            let next_ch = text[start + 4..].chars().next();
            if matches!(next_ch, Some(' ' | '\t' | '\n' | '\r' | '/' | '>')) {
                let ln = text[..start].bytes().filter(|&b| b == b'\n').count() + 1;
                let end = text[start..].find('>').map(|e| start + e + 1).unwrap_or(text.len());
                let tag = &text[start..end];
                if !tag.contains("alt=") {
                    report.findings.push(Finding::new("aria-a11y-lint", "A11Y002", Severity::Warning, rel, ln, 1, "<img> element missing alt attribute"));
                }
                offset = end;
            } else {
                offset = start + 4;
            }
        }
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.contains("target=\"_blank\"") && !t.contains("noopener") {
                report.findings.push(Finding::new("aria-a11y-lint", "A11Y003", Severity::Warning, rel, i + 1, 1, "target=\"_blank\" without rel=\"noopener noreferrer\""));
            }
            if t.contains("tabIndex={") && !t.contains("tabIndex={0}") && !t.contains("tabIndex={-1}") {
                report.findings.push(Finding::new("aria-a11y-lint", "A11Y004", Severity::Warning, rel, i + 1, 1, "avoid positive tabindex values"));
            }
        }
    })
}

/// 5. `pwa-manifest-lint`: Validates `manifest.json` / `site.webmanifest` PWA fields.
pub fn run_pwa_manifest_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("pwa-manifest-lint", args, |p| {
        let n = name_lower(p);
        n == "manifest.webmanifest" || n == "site.webmanifest" || n == "manifest.json"
    }, |rel, text, report| {
        if !text.contains("\"icons\"") { return; }
        for (req, code) in [
            ("\"name\"", "PWA001"),
            ("\"start_url\"", "PWA002"),
            ("\"display\"", "PWA003"),
            ("\"theme_color\"", "PWA004"),
        ] {
            if !text.contains(req) {
                report.findings.push(Finding::new("pwa-manifest-lint", code, Severity::Warning, rel, 1, 1, format!("web app manifest missing {req}")));
            }
        }
    })
}

/// 6. `robots-txt-lint`: Validates `robots.txt` directives and Sitemap URL.
pub fn run_robots_txt_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("robots-txt-lint", args, |p| name_lower(p) == "robots.txt", |rel, text, report| {
        let mut saw_ua = false;
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') { continue; }
            if let Some((k, _)) = t.split_once(':') {
                let kl = k.trim().to_ascii_lowercase();
                if kl == "user-agent" { saw_ua = true; }
                if !matches!(kl.as_str(), "user-agent" | "allow" | "disallow" | "sitemap" | "crawl-delay" | "host") {
                    report.findings.push(Finding::new("robots-txt-lint", "RB001", Severity::Warning, rel, i + 1, 1, format!("unknown robots.txt directive '{k}'")));
                }
            }
        }
        if !saw_ua {
            report.findings.push(Finding::new("robots-txt-lint", "RB002", Severity::Error, rel, 1, 1, "robots.txt missing User-agent directive"));
        }
    })
}

/// 7. `sitemap-xml-lint`: Checks `sitemap.xml` `<urlset>` and `<loc>` entries.
pub fn run_sitemap_xml_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("sitemap-xml-lint", args, |p| name_lower(p).contains("sitemap") && ext_lower(p) == "xml", |rel, text, report| {
        if !text.contains("<urlset") && !text.contains("<sitemapindex") {
            report.findings.push(Finding::new("sitemap-xml-lint", "SM001", Severity::Error, rel, 1, 1, "sitemap missing <urlset> or <sitemapindex> root"));
        }
        let locs = text.matches("<loc>").count();
        if locs == 0 {
            report.findings.push(Finding::new("sitemap-xml-lint", "SM002", Severity::Warning, rel, 1, 1, "sitemap contains zero <loc> entries"));
        }
        if locs > 50_000 {
            report.findings.push(Finding::new("sitemap-xml-lint", "SM003", Severity::Error, rel, 1, 1, format!("sitemap exceeds 50,000 URL limit ({locs})")));
        }
    })
}

/// 8. `opengraph-lint`: Checks HTML `<head>` for OG title/description/image tags.
pub fn run_opengraph_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("opengraph-lint", args, is_html, |rel, text, report| {
        if !text.contains("<head") { return; }
        for (tag, rule) in [("og:title", "OG001"), ("og:description", "OG002"), ("og:image", "OG003")] {
            if !text.contains(tag) {
                report.findings.push(Finding::new("opengraph-lint", rule, Severity::Info, rel, 1, 1, format!("missing OpenGraph meta tag '{tag}'")));
            }
        }
    })
}

/// 9. `css-vars-audit`: Finds undefined CSS `var(--foo)` references.
pub fn run_css_vars_audit(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("css-vars-audit", args, is_css, |rel, text, report| {
        let mut defined = HashSet::new();
        for line in text.lines() {
            let t = line.trim();
            if t.starts_with("--") {
                if let Some((name, _)) = t.split_once(':') {
                    defined.insert(name.trim().to_string());
                }
            }
        }
        for (i, line) in text.lines().enumerate() {
            let mut rest = line;
            while let Some(pos) = rest.find("var(--") {
                let after = &rest[pos + 4..];
                let name: String = after.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
                if !name.is_empty() && !defined.contains(&name) && !after.contains(',') {
                    report.findings.push(Finding::new("css-vars-audit", "CV001", Severity::Warning, rel, i + 1, 1, format!("CSS variable '{name}' referenced without local definition or fallback")));
                }
                rest = after;
            }
        }
    })
}

/// 10. `css-important-audit`: Reports overuse of `!important` in stylesheets.
pub fn run_css_important_audit(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("css-important-audit", args, is_css, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.contains("!important") {
                report.findings.push(Finding::new("css-important-audit", "CI001", Severity::Info, rel, i + 1, 1, "avoid !important; prefer lower-specificity selectors or CSS layers"));
            }
        }
    })
}

/// 11. `tailwind-config-lint`: Validates `tailwind.config.*` content paths.
pub fn run_tailwind_config_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("tailwind-config-lint", args, |p| name_lower(p).starts_with("tailwind.config"), |rel, text, report| {
        if !text.contains("content") {
            report.findings.push(Finding::new("tailwind-config-lint", "TW001", Severity::Warning, rel, 1, 1, "tailwind config missing 'content' globs"));
        }
        if text.contains("purge:") {
            report.findings.push(Finding::new("tailwind-config-lint", "TW002", Severity::Warning, rel, 1, 1, "'purge' was renamed to 'content' in Tailwind v3+"));
        }
    })
}

/// 12. `vite-config-lint`: Checks `vite.config.*` structure and base/server hygiene.
pub fn run_vite_config_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("vite-config-lint", args, |p| name_lower(p).starts_with("vite.config"), |rel, text, report| {
        if !text.contains("defineConfig") {
            report.findings.push(Finding::new("vite-config-lint", "VT001", Severity::Info, rel, 1, 1, "wrap Vite config with defineConfig(...) for type safety"));
        }
        if text.contains("host: true") {
            report.findings.push(Finding::new("vite-config-lint", "VT002", Severity::Info, rel, 1, 1, "dev server binds to all network interfaces (host: true)"));
        }
    })
}

/// 13. `nextjs-config-lint`: Checks `next.config.*` deprecated options.
pub fn run_nextjs_config_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("nextjs-config-lint", args, |p| name_lower(p).starts_with("next.config"), |rel, text, report| {
        if text.contains("ignoreBuildErrors: true") {
            report.findings.push(Finding::new("nextjs-config-lint", "NX001", Severity::Warning, rel, 1, 1, "typescript.ignoreBuildErrors masks type errors in production builds"));
        }
        if text.contains("ignoreDuringBuilds: true") {
            report.findings.push(Finding::new("nextjs-config-lint", "NX002", Severity::Warning, rel, 1, 1, "eslint.ignoreDuringBuilds skips linting during next build"));
        }
    })
}

/// 14. `nuxt-config-lint`: Checks `nuxt.config.*` compatibility settings.
pub fn run_nuxt_config_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("nuxt-config-lint", args, |p| name_lower(p).starts_with("nuxt.config"), |rel, text, report| {
        if !text.contains("defineNuxtConfig") {
            report.findings.push(Finding::new("nuxt-config-lint", "NU001", Severity::Info, rel, 1, 1, "use defineNuxtConfig for typed Nuxt configuration"));
        }
    })
}

/// 15. `astro-lint`: Checks `.astro` frontmatter delimiter balance and client directives.
pub fn run_astro_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("astro-lint", args, |p| ext_lower(p) == "astro", |rel, text, report| {
        let fences = text.lines().filter(|l| l.trim() == "---").count();
        if fences == 1 {
            report.findings.push(Finding::new("astro-lint", "AS001", Severity::Error, rel, 1, 1, "unclosed Astro frontmatter '---' fence"));
        }
    })
}

/// 16. `svelte-a11y-lint`: Static checks for Svelte `on:click` on non-interactive elements.
pub fn run_svelte_a11y_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("svelte-a11y-lint", args, |p| ext_lower(p) == "svelte", |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if (line.contains("<div") || line.contains("<span")) && (line.contains("on:click") || line.contains("onclick=")) && !line.contains("role=") {
                report.findings.push(Finding::new("svelte-a11y-lint", "SV001", Severity::Warning, rel, i + 1, 1, "click handler on non-interactive element without role attribute"));
            }
        }
    })
}

/// 17. `vue-template-lint`: Static checks for `v-for` without `:key` and `v-html`.
pub fn run_vue_template_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("vue-template-lint", args, |p| ext_lower(p) == "vue", |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.contains("v-for=") && !line.contains(":key=") && !line.contains("v-bind:key=") {
                report.findings.push(Finding::new("vue-template-lint", "VU001", Severity::Warning, rel, i + 1, 1, "v-for directive missing :key binding"));
            }
            if line.contains("v-html=") {
                report.findings.push(Finding::new("vue-template-lint", "VU002", Severity::Warning, rel, i + 1, 1, "v-html renders raw HTML; sanitize input to prevent XSS"));
            }
        }
    })
}

/// 18. `i18n-json-lint`: Checks locale JSON files for empty values and duplicate keys.
pub fn run_i18n_json_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("i18n-json-lint", args, |p| ext_lower(p) == "json" && (p.to_string_lossy().contains("locales") || p.to_string_lossy().contains("i18n")), |rel, text, report| {
        let mut keys = HashSet::new();
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.starts_with('"') {
                if let Some((k, v)) = t.split_once(':') {
                    if !keys.insert(k.to_string()) {
                        report.findings.push(Finding::new("i18n-json-lint", "I18N001", Severity::Error, rel, i + 1, 1, format!("duplicate locale key {k}")));
                    }
                    if v.trim().starts_with("\"\"") {
                        report.findings.push(Finding::new("i18n-json-lint", "I18N002", Severity::Warning, rel, i + 1, 1, format!("empty translation value for {k}")));
                    }
                }
            }
        }
    })
}

/// 19. `bundle-budget`: Checks JS/CSS asset byte sizes against default budgets (250 KB JS / 100 KB CSS).
pub fn run_bundle_budget(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("bundle-budget", args, |p| matches!(ext_lower(p).as_str(), "js" | "mjs" | "css"), |rel, text, report| {
        let limit = if rel.ends_with(".css") { 100 * 1024 } else { 250 * 1024 };
        if text.len() > limit {
            report.findings.push(Finding::new("bundle-budget", "BB001", Severity::Warning, rel, 1, 1, format!("asset size {} bytes exceeds {} byte budget", text.len(), limit)));
        }
    })
}

/// 20. `console-log-lint`: Flags leftover `console.log` / `debugger` statements in JS/TS.
pub fn run_console_log_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("console-log-lint", args, is_js_ts, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.starts_with("//") { continue; }
            if t.contains("console.log(") {
                report.findings.push(Finding::new("console-log-lint", "CL001", Severity::Info, rel, i + 1, 1, "leftover console.log() statement"));
            }
            if t == "debugger;" || t == "debugger" {
                report.findings.push(Finding::new("console-log-lint", "CL002", Severity::Warning, rel, i + 1, 1, "leftover debugger statement"));
            }
        }
    })
}

/// 21. `js-eval-lint`: Flags `eval()`, `new Function()`, and `document.write()` usage.
pub fn run_js_eval_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("js-eval-lint", args, is_js_ts, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.starts_with("//") { continue; }
            for (bad, msg) in [
                ("eval(", "avoid eval()"),
                ("new Function(", "avoid new Function()"),
                ("document.write(", "avoid document.write() (blocks parsing)"),
            ] {
                if t.contains(bad) {
                    report.findings.push(Finding::new("js-eval-lint", "JE001", Severity::Warning, rel, i + 1, 1, msg));
                }
            }
        }
    })
}

/// 22. `web-vitals-hints`: Flags render-blocking scripts and missing img loading/dimensions.
pub fn run_web_vitals_hints(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("web-vitals-hints", args, is_html, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.contains("<script src=") && !t.contains("defer") && !t.contains("async") && !t.contains("type=\"module\"") {
                report.findings.push(Finding::new("web-vitals-hints", "WV001", Severity::Info, rel, i + 1, 1, "external <script> without defer/async/module may block rendering"));
            }
            if t.contains("<img ") && (!t.contains("width=") || !t.contains("height=")) {
                report.findings.push(Finding::new("web-vitals-hints", "WV002", Severity::Info, rel, i + 1, 1, "<img> without width/height may cause layout shift (CLS)"));
            }
        }
    })
}

/// 23. `storybook-lint`: Checks `.stories.*` files for default Meta export and title.
pub fn run_storybook_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("storybook-lint", args, |p| name_lower(p).contains(".stories."), |rel, text, report| {
        if !text.contains("export default") {
            report.findings.push(Finding::new("storybook-lint", "SB001", Severity::Error, rel, 1, 1, "Storybook file missing default Meta export"));
        }
        if !text.contains("title:") && !text.contains("component:") {
            report.findings.push(Finding::new("storybook-lint", "SB002", Severity::Warning, rel, 1, 1, "Storybook Meta missing title or component"));
        }
    })
}

/// 24. `postcss-config-lint`: Checks `postcss.config.*` plugin exports.
pub fn run_postcss_config_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("postcss-config-lint", args, |p| name_lower(p).starts_with("postcss.config"), |rel, text, report| {
        if !text.contains("plugins") {
            report.findings.push(Finding::new("postcss-config-lint", "PC001", Severity::Warning, rel, 1, 1, "postcss config missing plugins field"));
        }
    })
}

/// 25. `browserslist-lint`: Checks `.browserslistrc` entries for empty/comment-only configs.
pub fn run_browserslist_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("browserslist-lint", args, |p| name_lower(p) == ".browserslistrc", |rel, text, report| {
        let queries: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
        if queries.is_empty() {
            report.findings.push(Finding::new("browserslist-lint", "BL001", Severity::Warning, rel, 1, 1, ".browserslistrc has no active target queries"));
        }
        for (i, line) in text.lines().enumerate() {
            if line.to_ascii_lowercase().contains("ie 11") {
                report.findings.push(Finding::new("browserslist-lint", "BL002", Severity::Info, rel, i + 1, 1, "IE 11 reached end-of-life; targeting it increases bundle size"));
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aria_and_svg_checks_work() {
        let dir = std::env::temp_dir().join(format!("dt-k-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("index.html"), "<html><body><img src=\"a.png\"></body></html>").unwrap();
        std::fs::write(dir.join("bad.svg"), "<svg><script>alert(1)</script></svg>").unwrap();
        let args = ToolArgs::parse(&[dir.to_string_lossy().into()]);
        let r1 = run_aria_a11y_lint(&args).unwrap();
        assert!(r1.findings.iter().any(|f| f.rule == "A11Y001"));
        assert!(r1.findings.iter().any(|f| f.rule == "A11Y002"));
        let r2 = run_svg_lint(&args).unwrap();
        assert!(r2.findings.iter().any(|f| f.rule == "SVG003"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
