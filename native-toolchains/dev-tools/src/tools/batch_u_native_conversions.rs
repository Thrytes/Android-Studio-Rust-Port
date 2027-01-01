//! Batch U (Phase 2 deepened): 16 pure-Rust native implementations replacing
//! external-only catalog entries with real parsers, layered/sequence SVG diagram
//! renderers, AsciiDoc -> HTML5 converter, SCSS -> CSS compiler (`@mixin`/`@include`,
//! `@media` wrapping, nesting, `&`, chained `$vars`), regex & template-literal safe
//! JS minifier, structured `.bru`/`.http` validators, static-site config validators,
//! and multi-format coverage analyzers (LCOV per-file, Cobertura, `llvm-cov` JSON, Jest).
//!
//! Original external manifests remain preserved as `plugin.external.toml` on install.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use crate::util::{
    collect_files, display_rel, ext_lower, name_lower, read_text_file, Finding, Severity,
    ToolArgs, ToolReport,
};

fn xml_esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Lightweight zero-dep TOML syntax sanity check (balanced quotes/brackets, valid section headers).
fn validate_toml_basic(text: &str) -> Vec<(usize, String)> {
    let mut errs = Vec::new();
    let mut sections: HashSet<String> = HashSet::new();
    for (i, raw) in text.lines().enumerate() {
        let ln = i + 1;
        let t = raw.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if t.starts_with('[') {
            if !t.ends_with(']') {
                errs.push((ln, format!("unclosed TOML table header '{t}'")));
                continue;
            }
            let is_arr = t.starts_with("[[") && t.ends_with("]]");
            let name = if is_arr { &t[2..t.len() - 2] } else { &t[1..t.len() - 1] }.trim();
            if name.is_empty() {
                errs.push((ln, "empty TOML table header".to_string()));
            } else if !is_arr && !sections.insert(name.to_string()) {
                errs.push((ln, format!("duplicate TOML table '[{name}]'")));
            }
            continue;
        }
        if !t.contains('=') {
            // Allow multiline array elements/braces.
            if !t.starts_with(']') && !t.starts_with('}') && !t.ends_with(',') && !t.starts_with('"') && !t.starts_with('\'') {
                errs.push((ln, format!("expected key = value pair, found '{t}'")));
            }
        } else if let Some((_, v)) = t.split_once('=') {
            let vt = v.trim();
            if vt.starts_with('"') && !vt.starts_with("\"\"\"") {
                let mut escaped = false;
                let mut closed = false;
                for c in vt[1..].chars() {
                    if escaped {
                        escaped = false;
                        continue;
                    }
                    if c == '\\' {
                        escaped = true;
                    } else if c == '"' {
                        closed = true;
                        break;
                    }
                }
                if !closed {
                    errs.push((ln, "unterminated double-quoted TOML string".to_string()));
                }
            }
        }
    }
    errs
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeShape {
    Rect,
    Rounded,
    Diamond,
    Stadium,
    ClassBox,
}

#[derive(Debug, Clone)]
pub struct GraphNode {
    pub id: String,
    pub label: String,
    pub shape: NodeShape,
    pub group: Option<String>,
}

impl GraphNode {
    pub fn simple(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            shape: NodeShape::Rect,
            group: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeStyle {
    SolidArrow,
    DashedArrow,
    ThickArrow,
    Undirected,
    Bidirectional,
}

#[derive(Debug, Clone)]
pub struct GraphEdge {
    pub from: String,
    pub to: String,
    pub label: String,
    pub style: EdgeStyle,
}

fn push_node(nodes: &mut Vec<GraphNode>, id: &str, label: &str, shape: NodeShape, group: Option<&str>) {
    let cid = id.trim().trim_matches(|c| c == '"' || c == '\'' || c == ';');
    if cid.is_empty() {
        return;
    }
    let clabel = label.trim().trim_matches(|c| c == '"' || c == '\'');
    if let Some(existing) = nodes.iter_mut().find(|n| n.id == cid) {
        if !clabel.is_empty() && clabel != cid && existing.label == existing.id {
            existing.label = clabel.to_string();
        }
        if existing.shape == NodeShape::Rect && shape != NodeShape::Rect {
            existing.shape = shape;
        }
        if existing.group.is_none() {
            existing.group = group.map(str::to_string);
        }
        return;
    }
    nodes.push(GraphNode {
        id: cid.to_string(),
        label: if clabel.is_empty() { cid.to_string() } else { clabel.to_string() },
        shape,
        group: group.map(str::to_string),
    });
}

fn parse_mermaid_node(raw: &str) -> (String, String, NodeShape) {
    let t = raw.trim();
    if let Some(idx) = t.find("([") {
        let id = t[..idx].trim().to_string();
        let lbl = t[idx + 2..].trim_end_matches("])").trim_matches('"').to_string();
        return (id, lbl, NodeShape::Stadium);
    }
    if let Some(idx) = t.find('[') {
        let id = t[..idx].trim().to_string();
        let lbl = t[idx + 1..].trim_end_matches(']').trim_matches('"').to_string();
        return (id, lbl, NodeShape::Rect);
    }
    if let Some(idx) = t.find('{') {
        let id = t[..idx].trim().to_string();
        let lbl = t[idx + 1..].trim_end_matches('}').trim_matches('"').to_string();
        return (id, lbl, NodeShape::Diamond);
    }
    if let Some(idx) = t.find('(') {
        let id = t[..idx].trim().to_string();
        let lbl = t[idx + 1..].trim_end_matches(')').trim_matches('"').to_string();
        return (id, lbl, NodeShape::Rounded);
    }
    (t.to_string(), t.to_string(), NodeShape::Rect)
}

fn svg_defs() -> &'static str {
    "  <defs>\
<marker id=\"arrow\" markerWidth=\"8\" markerHeight=\"8\" refX=\"7\" refY=\"4\" orient=\"auto\"><path d=\"M0,0 L8,4 L0,8 Z\" fill=\"#475569\"/></marker>\
<marker id=\"arrow-rev\" markerWidth=\"8\" markerHeight=\"8\" refX=\"1\" refY=\"4\" orient=\"auto\"><path d=\"M8,0 L0,4 L8,8 Z\" fill=\"#475569\"/></marker>\
</defs>\n"
}

fn draw_node_svg(svg: &mut String, n: &GraphNode, x: usize, y: usize, w: usize, h: usize) {
    match n.shape {
        NodeShape::Diamond => {
            let cx = x + w / 2;
            let cy = y + h / 2;
            svg.push_str(&format!(
                "  <polygon points=\"{cx},{y} {},{cy} {cx},{} {x},{cy}\" fill=\"#fef3c7\" stroke=\"#d97706\" stroke-width=\"1.5\"/>\n",
                x + w,
                y + h
            ));
        }
        NodeShape::Stadium => {
            svg.push_str(&format!(
                "  <rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" rx=\"{}\" fill=\"#ecfeff\" stroke=\"#0891b2\" stroke-width=\"1.5\"/>\n",
                h / 2
            ));
        }
        NodeShape::Rounded => {
            svg.push_str(&format!(
                "  <rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" rx=\"14\" fill=\"#eef2ff\" stroke=\"#4f46e5\" stroke-width=\"1.5\"/>\n"
            ));
        }
        NodeShape::ClassBox => {
            svg.push_str(&format!(
                "  <rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" rx=\"4\" fill=\"#f0fdf4\" stroke=\"#16a34a\" stroke-width=\"1.5\"/>\n  <line x1=\"{x}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#16a34a\" stroke-width=\"1\"/>\n",
                y + 20,
                x + w,
                y + 20
            ));
        }
        NodeShape::Rect => {
            svg.push_str(&format!(
                "  <rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" rx=\"8\" fill=\"#ffffff\" stroke=\"#4f46e5\" stroke-width=\"1.5\"/>\n"
            ));
        }
    }
    svg.push_str(&format!(
        "  <text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-family=\"sans-serif\" font-size=\"12\" fill=\"#1e293b\">{}</text>\n",
        x + w / 2,
        y + h / 2 + 4,
        xml_esc(&n.label)
    ));
}

fn edge_attrs(style: EdgeStyle) -> &'static str {
    match style {
        EdgeStyle::SolidArrow => "stroke=\"#475569\" stroke-width=\"1.5\" marker-end=\"url(#arrow)\"",
        EdgeStyle::DashedArrow => "stroke=\"#475569\" stroke-width=\"1.5\" stroke-dasharray=\"5,4\" marker-end=\"url(#arrow)\"",
        EdgeStyle::ThickArrow => "stroke=\"#1e293b\" stroke-width=\"2.6\" marker-end=\"url(#arrow)\"",
        EdgeStyle::Undirected => "stroke=\"#475569\" stroke-width=\"1.5\"",
        EdgeStyle::Bidirectional => "stroke=\"#475569\" stroke-width=\"1.5\" marker-start=\"url(#arrow-rev)\" marker-end=\"url(#arrow)\"",
    }
}

/// Render a BFS/topologically layered directed/undirected graph SVG (LR or TB) with
/// cluster boxes, node shapes, edge styles, and labeled edge pills.
pub fn render_layered_svg(
    title: &str,
    nodes: &[GraphNode],
    edges: &[GraphEdge],
    left_to_right: bool,
) -> String {
    let mut indeg: HashMap<&str, usize> = nodes.iter().map(|n| (n.id.as_str(), 0)).collect();
    let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
    for e in edges {
        if indeg.contains_key(e.from.as_str()) && indeg.contains_key(e.to.as_str()) && e.from != e.to {
            adj.entry(e.from.as_str()).or_default().push(e.to.as_str());
            *indeg.entry(e.to.as_str()).or_default() += 1;
        }
    }
    let mut layer: HashMap<&str, usize> = HashMap::new();
    let mut queue: VecDeque<&str> = indeg
        .iter()
        .filter(|(_, &d)| d == 0)
        .map(|(&id, _)| id)
        .collect();
    for &id in &queue {
        layer.insert(id, 0);
    }
    let mut visited = 0usize;
    while let Some(u) = queue.pop_front() {
        visited += 1;
        let lu = layer.get(u).copied().unwrap_or(0);
        if let Some(nbrs) = adj.get(u) {
            for &v in nbrs {
                let next_l = lu + 1;
                if layer.get(v).copied().unwrap_or(0) < next_l && visited <= nodes.len() * 4 {
                    layer.insert(v, next_l);
                }
                if let Some(d) = indeg.get_mut(v) {
                    if *d > 0 {
                        *d -= 1;
                        if *d == 0 {
                            queue.push_back(v);
                        }
                    }
                }
            }
        }
    }
    let mut fallback = 0usize;
    for n in nodes {
        layer.entry(n.id.as_str()).or_insert_with(|| {
            let l = fallback % 4;
            fallback += 1;
            l
        });
    }

    let mut by_layer: BTreeMap<usize, Vec<&GraphNode>> = BTreeMap::new();
    for n in nodes {
        let l = layer.get(n.id.as_str()).copied().unwrap_or(0);
        by_layer.entry(l).or_default().push(n);
    }

    let box_w = 148usize;
    let box_h = 46usize;
    let gap_x = 56usize;
    let gap_y = 52usize;
    let pad_x = 32usize;
    let pad_top = 60usize;

    let num_layers = by_layer.len().max(1);
    let max_per_layer = by_layer.values().map(Vec::len).max().unwrap_or(1).max(1);
    let (width, height) = if left_to_right {
        (
            (pad_x * 2 + num_layers * (box_w + gap_x) - gap_x).max(420),
            (pad_top + 48 + max_per_layer * (box_h + gap_y) - gap_y).max(200),
        )
    } else {
        (
            (pad_x * 2 + max_per_layer * (box_w + gap_x) - gap_x).max(420),
            (pad_top + 48 + num_layers * (box_h + gap_y) - gap_y).max(200),
        )
    };

    let mut positions: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut group_bounds: BTreeMap<&str, (usize, usize, usize, usize)> = BTreeMap::new();
    for (li, group_nodes) in by_layer.values().enumerate() {
        for (ri, n) in group_nodes.iter().enumerate() {
            let (x, y) = if left_to_right {
                (pad_x + li * (box_w + gap_x), pad_top + ri * (box_h + gap_y))
            } else {
                (pad_x + ri * (box_w + gap_x), pad_top + li * (box_h + gap_y))
            };
            positions.insert(n.id.as_str(), (x, y));
            if let Some(g) = n.group.as_deref() {
                group_bounds
                    .entry(g)
                    .and_modify(|b| {
                        b.0 = b.0.min(x);
                        b.1 = b.1.min(y);
                        b.2 = b.2.max(x + box_w);
                        b.3 = b.3.max(y + box_h);
                    })
                    .or_insert((x, y, x + box_w, y + box_h));
            }
        }
    }

    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">\n  <rect width=\"100%\" height=\"100%\" fill=\"#f8fafc\"/>\n  <text x=\"24\" y=\"32\" font-family=\"sans-serif\" font-size=\"15\" font-weight=\"bold\" fill=\"#0f172a\">{}</text>\n",
        xml_esc(title)
    );
    svg.push_str(svg_defs());

    for (gname, (x0, y0, x1, y1)) in group_bounds {
        svg.push_str(&format!(
            "  <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"10\" fill=\"#f1f5f9\" stroke=\"#94a3b8\" stroke-dasharray=\"4,3\"/>\n  <text x=\"{}\" y=\"{}\" font-family=\"sans-serif\" font-size=\"10\" fill=\"#475569\">{}</text>\n",
            x0.saturating_sub(12),
            y0.saturating_sub(18),
            (x1 - x0) + 24,
            (y1 - y0) + 30,
            x0.saturating_sub(4),
            y0.saturating_sub(5),
            xml_esc(gname)
        ));
    }

    for n in nodes {
        if let Some(&(x, y)) = positions.get(n.id.as_str()) {
            draw_node_svg(&mut svg, n, x, y, box_w, box_h);
        }
    }

    for (idx, e) in edges.iter().enumerate() {
        let (Some(&(fx, fy)), Some(&(tx, ty))) =
            (positions.get(e.from.as_str()), positions.get(e.to.as_str()))
        else {
            continue;
        };
        let attrs = edge_attrs(e.style);
        let (lx, ly) = if fx == tx && fy == ty {
            // Self-loop
            svg.push_str(&format!(
                "  <path d=\"M{} {} C{} {} {} {} {} {}\" fill=\"none\" {attrs}/>\n",
                fx + box_w,
                fy + 12,
                fx + box_w + 32,
                fy - 8,
                fx + box_w + 32,
                fy + box_h + 8,
                fx + box_w,
                fy + box_h - 12
            ));
            (fx + box_w + 26, fy + box_h / 2)
        } else if left_to_right && tx > fx {
            let x1 = fx + box_w;
            let y1 = fy + box_h / 2;
            let x2 = tx;
            let y2 = ty + box_h / 2;
            svg.push_str(&format!("  <line x1=\"{x1}\" y1=\"{y1}\" x2=\"{x2}\" y2=\"{y2}\" {attrs}/>\n"));
            ((x1 + x2) / 2, (y1 + y2) / 2 - 6)
        } else if !left_to_right && ty > fy {
            let x1 = fx + box_w / 2;
            let y1 = fy + box_h;
            let x2 = tx + box_w / 2;
            let y2 = ty;
            svg.push_str(&format!("  <line x1=\"{x1}\" y1=\"{y1}\" x2=\"{x2}\" y2=\"{y2}\" {attrs}/>\n"));
            ((x1 + x2) / 2, (y1 + y2) / 2 - 4)
        } else {
            let cx = (fx + tx + box_w) / 2;
            let cy = fy.max(ty) + box_h + 20 + (idx % 3) * 14;
            svg.push_str(&format!(
                "  <path d=\"M{} {} Q{cx} {cy} {} {}\" fill=\"none\" {attrs}/>\n",
                fx + box_w / 2,
                fy + box_h,
                tx + box_w / 2,
                ty + box_h
            ));
            (cx, cy - 4)
        };
        if !e.label.is_empty() {
            let pw = (e.label.chars().count() * 6 + 10).max(28);
            svg.push_str(&format!(
                "  <rect x=\"{}\" y=\"{}\" width=\"{pw}\" height=\"15\" rx=\"4\" fill=\"#f8fafc\" opacity=\"0.9\"/>\n  <text x=\"{lx}\" y=\"{}\" text-anchor=\"middle\" font-family=\"sans-serif\" font-size=\"10\" fill=\"#334155\">{}</text>\n",
                lx.saturating_sub(pw / 2),
                ly.saturating_sub(11),
                ly,
                xml_esc(&e.label)
            ));
        }
    }
    svg.push_str("</svg>\n");
    svg
}

/// Render a true sequence diagram SVG with top participant headers, vertical lifelines, and message arrows.
pub fn render_sequence_svg(title: &str, participants: &[GraphNode], messages: &[GraphEdge]) -> String {
    let col_w = 180usize;
    let box_w = 132usize;
    let box_h = 38usize;
    let pad_x = 36usize;
    let header_y = 52usize;
    let msg_start_y = 114usize;
    let msg_gap = 42usize;
    let count = participants.len().max(1);
    let width = (pad_x * 2 + count * col_w).max(420);
    let lifeline_bottom = msg_start_y + messages.len().max(1) * msg_gap + 20;
    let height = lifeline_bottom + 28;

    let mut xs: HashMap<&str, usize> = HashMap::new();
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">\n  <rect width=\"100%\" height=\"100%\" fill=\"#f8fafc\"/>\n  <text x=\"24\" y=\"30\" font-family=\"sans-serif\" font-size=\"15\" font-weight=\"bold\" fill=\"#0f172a\">{}</text>\n",
        xml_esc(title)
    );
    svg.push_str(svg_defs());

    for (i, p) in participants.iter().enumerate() {
        let bx = pad_x + i * col_w;
        let cx = bx + box_w / 2;
        xs.insert(p.id.as_str(), cx);
        svg.push_str(&format!(
            "  <line x1=\"{cx}\" y1=\"{}\" x2=\"{cx}\" y2=\"{lifeline_bottom}\" stroke=\"#94a3b8\" stroke-width=\"1.2\" stroke-dasharray=\"4,4\"/>\n",
            header_y + box_h
        ));
        draw_node_svg(&mut svg, p, bx, header_y, box_w, box_h);
    }

    for (i, m) in messages.iter().enumerate() {
        let (Some(&x1), Some(&x2)) = (xs.get(m.from.as_str()), xs.get(m.to.as_str())) else {
            continue;
        };
        let y = msg_start_y + i * msg_gap;
        let attrs = edge_attrs(m.style);
        if x1 == x2 {
            svg.push_str(&format!(
                "  <path d=\"M{x1} {y} L{} {y} L{} {} L{x1} {}\" fill=\"none\" {attrs}/>\n",
                x1 + 38,
                x1 + 38,
                y + 18,
                y + 18
            ));
            if !m.label.is_empty() {
                svg.push_str(&format!(
                    "  <text x=\"{}\" y=\"{}\" font-family=\"sans-serif\" font-size=\"11\" fill=\"#1e293b\">{}</text>\n",
                    x1 + 44,
                    y + 12,
                    xml_esc(&m.label)
                ));
            }
        } else {
            svg.push_str(&format!("  <line x1=\"{x1}\" y1=\"{y}\" x2=\"{x2}\" y2=\"{y}\" {attrs}/>\n"));
            if !m.label.is_empty() {
                svg.push_str(&format!(
                    "  <text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-family=\"sans-serif\" font-size=\"11\" fill=\"#1e293b\">{}</text>\n",
                    (x1 + x2) / 2,
                    y - 6,
                    xml_esc(&m.label)
                ));
            }
        }
    }
    svg.push_str("</svg>\n");
    svg
}

/// Backward-compatible helper retained for callers/tests.
pub fn render_graph_svg(title: &str, nodes: &[GraphNode], edges: &[(String, String, String)]) -> String {
    let g_edges: Vec<GraphEdge> = edges
        .iter()
        .map(|(f, t, l)| GraphEdge {
            from: f.clone(),
            to: t.clone(),
            label: l.clone(),
            style: EdgeStyle::SolidArrow,
        })
        .collect();
    render_layered_svg(title, nodes, &g_edges, true)
}

/// 1. `mermaid-cli` — Mermaid flowchart (LR/TD, shapes, dashed/thick arrows, subgraphs),
/// `sequenceDiagram` (lifelines), and `classDiagram` parser + standalone SVG renderer.
pub fn run_mermaid_cli(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("mermaid-cli", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| matches!(ext_lower(p).as_str(), "mmd" | "mermaid"));
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let first = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("%%")).unwrap_or("");
        if !["flowchart", "graph", "sequenceDiagram", "stateDiagram", "classDiagram", "erDiagram", "gantt", "pie", "mindmap", "xychart-beta"]
            .iter()
            .any(|k| first.starts_with(k))
        {
            report.findings.push(Finding::new("mermaid-cli", "MM001", Severity::Error, &rel, 1, 1, format!("unrecognized Mermaid diagram header '{first}'")));
            continue;
        }
        let is_seq = first.starts_with("sequenceDiagram");
        let is_class = first.starts_with("classDiagram");
        let lr = first.contains(" LR") || first.contains(" RL") || !first.contains(" TD") && !first.contains(" TB");
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let mut cur_group: Option<String> = None;

        for line in text.lines() {
            let t = line.trim();
            if t.is_empty() || t.starts_with("%%") { continue; }
            if let Some(sub) = t.strip_prefix("subgraph ") {
                cur_group = Some(sub.trim().to_string());
                continue;
            }
            if t == "end" {
                cur_group = None;
                continue;
            }
            if is_seq {
                if let Some(rest) = t.strip_prefix("participant ").or_else(|| t.strip_prefix("actor ")) {
                    let (id, lbl) = match rest.split_once(" as ") {
                        Some((a, b)) => (a.trim(), b.trim()),
                        None => (rest.trim(), rest.trim()),
                    };
                    push_node(&mut nodes, id, lbl, NodeShape::Rect, None);
                    continue;
                }
            }
            if is_class {
                if let Some(rest) = t.strip_prefix("class ") {
                    let name = rest.split([' ', '{']).next().unwrap_or("");
                    push_node(&mut nodes, name, name, NodeShape::ClassBox, cur_group.as_deref());
                    continue;
                }
            }
            for (arrow, style) in [
                ("-->>", EdgeStyle::DashedArrow),
                ("-.->", EdgeStyle::DashedArrow),
                ("==>", EdgeStyle::ThickArrow),
                ("<-->", EdgeStyle::Bidirectional),
                ("-->", EdgeStyle::SolidArrow),
                ("->>", EdgeStyle::SolidArrow),
                ("->", EdgeStyle::SolidArrow),
                ("---", EdgeStyle::Undirected),
            ] {
                if let Some((a, b)) = t.split_once(arrow) {
                    let (raw_dst, lbl) = if let Some(rest) = b.trim().strip_prefix('|') {
                        if let Some((el, d)) = rest.split_once('|') { (d.trim(), el.trim()) } else { (b.trim(), "") }
                    } else if let Some((d, l)) = b.split_once(':') {
                        (d.trim(), l.trim())
                    } else {
                        (b.trim(), "")
                    };
                    let (sid, slbl, sshape) = parse_mermaid_node(a);
                    let (did, dlbl, dshape) = parse_mermaid_node(raw_dst);
                    push_node(&mut nodes, &sid, &slbl, sshape, cur_group.as_deref());
                    push_node(&mut nodes, &did, &dlbl, dshape, cur_group.as_deref());
                    edges.push(GraphEdge {
                        from: sid,
                        to: did,
                        label: lbl.to_string(),
                        style,
                    });
                    break;
                }
            }
        }
        let svg = if is_seq {
            render_sequence_svg("Mermaid Sequence Diagram", &nodes, &edges)
        } else {
            render_layered_svg("Mermaid Diagram", &nodes, &edges, lr)
        };
        if args.fix {
            std::fs::write(path.with_extension("svg"), svg).map_err(|e| format!("{rel}: {e}"))?;
            report.files_modified += 1;
        } else {
            report.findings.push(Finding::new("mermaid-cli", "MM_OK", Severity::Info, &rel, 1, 1, format!("parsed {} node(s), {} edge(s); SVG ready ({} bytes)", nodes.len(), edges.len(), svg.len())));
        }
    }
    Ok(report)
}

/// 2. `plantuml` — PlantUML sequence/class/component parser (`title`, dashed arrows,
/// participants/actors/classes) + standalone SVG renderer.
pub fn run_plantuml(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("plantuml", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| matches!(ext_lower(p).as_str(), "puml" | "plantuml" | "pu"));
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let starts = text.matches("@startuml").count();
        let ends = text.matches("@enduml").count();
        if starts == 0 || starts != ends {
            report.findings.push(Finding::new("plantuml", "PU001", Severity::Error, &rel, 1, 1, format!("mismatched @startuml ({starts}) / @enduml ({ends}) delimiters")));
            continue;
        }
        let mut title = String::from("PlantUML Diagram");
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let mut is_seq = false;
        for line in text.lines() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('\'') || t.starts_with('@') { continue; }
            if let Some(ttl) = t.strip_prefix("title ") {
                title = ttl.trim().to_string();
                continue;
            }
            for (kw, shape) in [
                ("participant ", NodeShape::Rect),
                ("actor ", NodeShape::Stadium),
                ("class ", NodeShape::ClassBox),
                ("interface ", NodeShape::ClassBox),
            ] {
                if let Some(rest) = t.strip_prefix(kw) {
                    if kw == "participant " || kw == "actor " {
                        is_seq = true;
                    }
                    let (name, lbl) = match rest.split_once(" as ") {
                        Some((a, b)) => (b.trim().trim_matches('"'), a.trim().trim_matches('"')),
                        None => (rest.split_whitespace().next().unwrap_or(""), rest.split_whitespace().next().unwrap_or("")),
                    };
                    push_node(&mut nodes, name, lbl, shape, None);
                }
            }
            for (op, style) in [
                ("-->", EdgeStyle::DashedArrow),
                ("-->>", EdgeStyle::DashedArrow),
                ("->>", EdgeStyle::SolidArrow),
                ("->", EdgeStyle::SolidArrow),
            ] {
                if let Some((a, b)) = t.split_once(op) {
                    let (dst, lbl) = if let Some((d, l)) = b.split_once(':') { (d.trim(), l.trim()) } else { (b.trim(), "") };
                    let src = a.trim().trim_end_matches('-').trim();
                    push_node(&mut nodes, src, src, NodeShape::Rect, None);
                    push_node(&mut nodes, dst, dst, NodeShape::Rect, None);
                    edges.push(GraphEdge {
                        from: src.to_string(),
                        to: dst.to_string(),
                        label: lbl.to_string(),
                        style,
                    });
                    break;
                }
            }
        }
        let svg = if is_seq {
            render_sequence_svg(&title, &nodes, &edges)
        } else {
            render_layered_svg(&title, &nodes, &edges, false)
        };
        if args.fix {
            std::fs::write(path.with_extension("svg"), svg).map_err(|e| format!("{rel}: {e}"))?;
            report.files_modified += 1;
        } else {
            report.findings.push(Finding::new("plantuml", "PU_OK", Severity::Info, &rel, 1, 1, format!("parsed {} participant(s), {} edge(s); SVG ready ({} bytes)", nodes.len(), edges.len(), svg.len())));
        }
    }
    Ok(report)
}

fn dot_attr(attr: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=");
    let pos = attr.find(&needle)?;
    let rest = attr[pos + needle.len()..].trim();
    if let Some(q) = rest.strip_prefix('"') {
        Some(q.split('"').next().unwrap_or("").to_string())
    } else {
        Some(rest.split([',', ']', ' ', ';']).next().unwrap_or("").to_string())
    }
}

/// 3. `graphviz` — DOT parser supporting `digraph` vs `graph`, `rankdir=LR/TB`,
/// `subgraph cluster_*`, chained edges `A -> B -> C`, node shapes & attributes + SVG renderer.
pub fn run_graphviz(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("graphviz", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| matches!(ext_lower(p).as_str(), "dot" | "gv"));
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let (mut opens, mut closes, mut in_q) = (0usize, 0usize, false);
        for c in text.chars() {
            if c == '"' { in_q = !in_q; continue; }
            if !in_q {
                if c == '{' { opens += 1; } else if c == '}' { closes += 1; }
            }
        }
        if opens != closes {
            report.findings.push(Finding::new("graphviz", "GV001", Severity::Error, &rel, 1, 1, format!("unbalanced braces ({opens} open, {closes} close)")));
            continue;
        }
        let undirected_graph = text.lines().any(|l| {
            let t = l.trim();
            t.starts_with("graph ") || t.starts_with("strict graph ")
        });
        let lr = text.contains("rankdir=LR") || text.contains("rankdir=\"LR\"");
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let mut group_stack: Vec<String> = Vec::new();

        for raw in text.lines() {
            let t = raw.split("//").next().unwrap_or("").trim().trim_end_matches(';');
            if t.is_empty() || t.starts_with('#') { continue; }
            if let Some(sub) = t.strip_prefix("subgraph ") {
                let gname = sub.split('{').next().unwrap_or("").trim().trim_start_matches("cluster_");
                group_stack.push(gname.to_string());
                continue;
            }
            if t == "}" {
                group_stack.pop();
                continue;
            }
            let cur_g = group_stack.last().map(String::as_str);
            let op = if t.contains("->") {
                Some(("->", EdgeStyle::SolidArrow))
            } else if t.contains("--") {
                Some(("--", EdgeStyle::Undirected))
            } else {
                None
            };
            if let Some((sep, default_style)) = op {
                let (chain, attrs) = match t.split_once('[') {
                    Some((c, a)) => (c.trim(), a),
                    None => (t, ""),
                };
                let style = if undirected_graph { EdgeStyle::Undirected } else { default_style };
                let lbl = dot_attr(attrs, "label").unwrap_or_default();
                let parts: Vec<&str> = chain.split(sep).map(|s| s.trim().trim_matches('"')).collect();
                for pair in parts.windows(2) {
                    push_node(&mut nodes, pair[0], pair[0], NodeShape::Rect, cur_g);
                    push_node(&mut nodes, pair[1], pair[1], NodeShape::Rect, cur_g);
                    edges.push(GraphEdge {
                        from: pair[0].to_string(),
                        to: pair[1].to_string(),
                        label: lbl.clone(),
                        style,
                    });
                }
            } else if let Some((id_raw, attrs)) = t.split_once('[') {
                let id = id_raw.trim().trim_matches('"');
                if !matches!(id, "node" | "edge" | "graph") && !id.is_empty() {
                    let lbl = dot_attr(attrs, "label").unwrap_or_else(|| id.to_string());
                    let shape = match dot_attr(attrs, "shape").as_deref() {
                        Some("diamond") => NodeShape::Diamond,
                        Some("oval") | Some("ellipse") | Some("pill") => NodeShape::Stadium,
                        Some("record") => NodeShape::ClassBox,
                        Some("box") => NodeShape::Rect,
                        _ => NodeShape::Rounded,
                    };
                    push_node(&mut nodes, id, &lbl, shape, cur_g);
                }
            }
        }
        let svg = render_layered_svg("Graphviz DOT", &nodes, &edges, lr);
        if args.fix {
            std::fs::write(path.with_extension("svg"), svg).map_err(|e| format!("{rel}: {e}"))?;
            report.files_modified += 1;
        } else {
            report.findings.push(Finding::new("graphviz", "GV_OK", Severity::Info, &rel, 1, 1, format!("rendered {} node(s), {} edge(s) ({} bytes SVG)", nodes.len(), edges.len(), svg.len())));
        }
    }
    Ok(report)
}

/// 4. `d2` — D2 diagram parser (nested containers `grp: { ... }`, `<->`/`--`/`->`,
/// `shape:`/`label:` properties) + layered SVG renderer.
pub fn run_d2(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("d2", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| ext_lower(p) == "d2");
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let mut group_stack: Vec<String> = Vec::new();
        for line in text.lines() {
            let t = line.split('#').next().unwrap_or("").trim();
            if t.is_empty() { continue; }
            if t.ends_with('{') && t.contains(':') {
                let g = t.split(':').next().unwrap_or("").trim();
                group_stack.push(g.to_string());
                continue;
            }
            if t == "}" {
                group_stack.pop();
                continue;
            }
            let cur_g = group_stack.last().map(String::as_str);
            let mut matched_edge = false;
            for (op, style) in [
                ("<->", EdgeStyle::Bidirectional),
                ("->", EdgeStyle::SolidArrow),
                ("--", EdgeStyle::Undirected),
            ] {
                if let Some((a, b)) = t.split_once(op) {
                    let (dst, lbl) = if let Some((d, l)) = b.split_once(':') { (d.trim(), l.trim()) } else { (b.trim(), "") };
                    let src = a.trim();
                    push_node(&mut nodes, src, src, NodeShape::Rect, cur_g);
                    push_node(&mut nodes, dst, dst, NodeShape::Rect, cur_g);
                    edges.push(GraphEdge {
                        from: src.to_string(),
                        to: dst.to_string(),
                        label: lbl.to_string(),
                        style,
                    });
                    matched_edge = true;
                    break;
                }
            }
            if !matched_edge {
                if let Some((lhs, rhs)) = t.split_once(':') {
                    let lhs = lhs.trim();
                    let rhs = rhs.trim();
                    if let Some((id, prop)) = lhs.split_once('.') {
                        if prop == "shape" {
                            let s = match rhs {
                                "diamond" => NodeShape::Diamond,
                                "oval" | "circle" => NodeShape::Stadium,
                                "class" | "sql_table" => NodeShape::ClassBox,
                                _ => NodeShape::Rounded,
                            };
                            push_node(&mut nodes, id.trim(), id.trim(), s, cur_g);
                        } else if prop == "label" {
                            push_node(&mut nodes, id.trim(), rhs, NodeShape::Rect, cur_g);
                        }
                    } else if !rhs.is_empty() {
                        push_node(&mut nodes, lhs, rhs, NodeShape::Rect, cur_g);
                    }
                }
            }
        }
        let svg = render_layered_svg("D2 Diagram", &nodes, &edges, true);
        if args.fix {
            std::fs::write(path.with_extension("svg"), svg).map_err(|e| format!("{rel}: {e}"))?;
            report.files_modified += 1;
        } else {
            report.findings.push(Finding::new("d2", "D2_OK", Severity::Info, &rel, 1, 1, format!("rendered {} node(s), {} edge(s) ({} bytes SVG)", nodes.len(), edges.len(), svg.len())));
        }
    }
    Ok(report)
}

fn format_asciidoc_inline(raw: &str) -> String {
    let mut esc = xml_esc(raw);
    // Simple `https://...[Label]` / `link:target[Label]` conversion.
    for prefix in ["https://", "http://", "link:"] {
        let mut cursor = 0usize;
        while let Some(rel) = esc[cursor..].find(prefix) {
            let start = cursor + rel;
            let Some(br_open) = esc[start..].find('[') else { break };
            let Some(br_close) = esc[start + br_open..].find(']') else { break };
            let url_raw = &esc[start..start + br_open];
            if url_raw.contains(' ') {
                cursor = start + prefix.len();
                continue;
            }
            let href = url_raw.strip_prefix("link:").unwrap_or(url_raw);
            let label = &esc[start + br_open + 1..start + br_open + br_close];
            let link_html = format!("<a href=\"{href}\">{label}</a>");
            let end = start + br_open + br_close + 1;
            esc.replace_range(start..end, &link_html);
            cursor = start + link_html.len();
        }
    }
    let mut out = String::with_capacity(esc.len());
    let chars: Vec<char> = esc.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if (c == '*' || c == '_' || c == '`') && i + 1 < chars.len() {
            if let Some(rel) = chars[i + 1..].iter().position(|&ch| ch == c) {
                let inner: String = chars[i + 1..i + 1 + rel].iter().collect();
                if !inner.is_empty() && !inner.starts_with(' ') {
                    let tag = match c {
                        '*' => "strong",
                        '_' => "em",
                        _ => "code",
                    };
                    out.push_str(&format!("<{tag}>{inner}</{tag}>"));
                    i += rel + 2;
                    continue;
                }
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Convert AsciiDoc document markup into standalone HTML5 (headings h1–h4, lists,
/// tables `|===`, blockquotes `____`, listing blocks, links, inline styles, admonitions,
/// document header attributes `:author:`/`:toc:`).
pub fn asciidoc_to_html(input: &str) -> String {
    let mut body = String::new();
    let mut author: Option<String> = None;
    let mut want_toc = false;
    let mut toc_entries: Vec<(u8, String)> = Vec::new();
    let mut in_listing = false;
    let mut in_table = false;
    let mut in_quote = false;
    let mut in_ul = false;
    let mut in_ol = false;
    let close_lists = |o: &mut String, ul: &mut bool, ol: &mut bool| {
        if *ul { o.push_str("</ul>\n"); *ul = false; }
        if *ol { o.push_str("</ol>\n"); *ol = false; }
    };
    for raw in input.lines() {
        let t = raw.trim_end();
        if t == "----" {
            close_lists(&mut body, &mut in_ul, &mut in_ol);
            body.push_str(if in_listing { "</code></pre>\n" } else { "<pre><code>" });
            in_listing = !in_listing;
            continue;
        }
        if in_listing {
            body.push_str(&xml_esc(t));
            body.push('\n');
            continue;
        }
        if t == "|===" {
            close_lists(&mut body, &mut in_ul, &mut in_ol);
            body.push_str(if in_table { "</table>\n" } else { "<table>\n" });
            in_table = !in_table;
            continue;
        }
        if in_table {
            if t.starts_with('|') {
                body.push_str("<tr>");
                for cell in t[1..].split('|') {
                    body.push_str(&format!("<td>{}</td>", format_asciidoc_inline(cell.trim())));
                }
                body.push_str("</tr>\n");
            }
            continue;
        }
        if t == "____" {
            close_lists(&mut body, &mut in_ul, &mut in_ol);
            body.push_str(if in_quote { "</blockquote>\n" } else { "<blockquote>\n" });
            in_quote = !in_quote;
            continue;
        }
        if let Some(a) = t.strip_prefix(":author:") {
            author = Some(a.trim().to_string());
            continue;
        }
        if t.starts_with(":toc:") || t == ":toc:" {
            want_toc = true;
            continue;
        }
        if t.starts_with(':') && t.contains(": ") { continue; }
        if t.starts_with('[') && t.ends_with(']') { continue; }

        if let Some(h) = t.strip_prefix("==== ") {
            close_lists(&mut body, &mut in_ul, &mut in_ol);
            toc_entries.push((4, h.to_string()));
            body.push_str(&format!("<h4>{}</h4>\n", format_asciidoc_inline(h)));
        } else if let Some(h) = t.strip_prefix("=== ") {
            close_lists(&mut body, &mut in_ul, &mut in_ol);
            toc_entries.push((3, h.to_string()));
            body.push_str(&format!("<h3>{}</h3>\n", format_asciidoc_inline(h)));
        } else if let Some(h) = t.strip_prefix("== ") {
            close_lists(&mut body, &mut in_ul, &mut in_ol);
            toc_entries.push((2, h.to_string()));
            body.push_str(&format!("<h2>{}</h2>\n", format_asciidoc_inline(h)));
        } else if let Some(h) = t.strip_prefix("= ") {
            close_lists(&mut body, &mut in_ul, &mut in_ol);
            body.push_str(&format!("<h1>{}</h1>\n", format_asciidoc_inline(h)));
        } else if let Some(item) = t.strip_prefix("* ").or_else(|| t.strip_prefix("- ")) {
            if in_ol { body.push_str("</ol>\n"); in_ol = false; }
            if !in_ul { body.push_str("<ul>\n"); in_ul = true; }
            body.push_str(&format!("<li>{}</li>\n", format_asciidoc_inline(item)));
        } else if let Some(item) = t.strip_prefix(". ") {
            if in_ul { body.push_str("</ul>\n"); in_ul = false; }
            if !in_ol { body.push_str("<ol>\n"); in_ol = true; }
            body.push_str(&format!("<li>{}</li>\n", format_asciidoc_inline(item)));
        } else if let Some(ad) = ["NOTE: ", "TIP: ", "WARNING: ", "IMPORTANT: ", "CAUTION: "]
            .iter()
            .find_map(|p| t.strip_prefix(p).map(|b| (*p, b)))
        {
            close_lists(&mut body, &mut in_ul, &mut in_ol);
            let kind = ad.0.trim_end_matches(": ").to_ascii_lowercase();
            body.push_str(&format!("<aside class=\"admonition {kind}\">{}</aside>\n", format_asciidoc_inline(ad.1)));
        } else if t.is_empty() {
            close_lists(&mut body, &mut in_ul, &mut in_ol);
        } else {
            close_lists(&mut body, &mut in_ul, &mut in_ol);
            body.push_str(&format!("<p>{}</p>\n", format_asciidoc_inline(t)));
        }
    }
    if in_listing { body.push_str("</code></pre>\n"); }
    if in_table { body.push_str("</table>\n"); }
    if in_quote { body.push_str("</blockquote>\n"); }
    close_lists(&mut body, &mut in_ul, &mut in_ol);

    let mut out = String::from("<!DOCTYPE html><html><head><meta charset=\"utf-8\">");
    if let Some(a) = author {
        out.push_str(&format!("<meta name=\"author\" content=\"{}\">", xml_esc(&a)));
    }
    out.push_str("</head><body>\n");
    if want_toc && !toc_entries.is_empty() {
        out.push_str("<nav class=\"toc\"><ul>\n");
        for (_, h) in toc_entries {
            out.push_str(&format!("<li>{}</li>\n", xml_esc(&h)));
        }
        out.push_str("</ul></nav>\n");
    }
    out.push_str(&body);
    out.push_str("</body></html>\n");
    out
}

/// 5. `asciidoctor` — AsciiDoc -> HTML5 converter and block delimiter validator.
pub fn run_asciidoctor(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("asciidoctor", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| matches!(ext_lower(p).as_str(), "adoc" | "asciidoc"));
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let html = asciidoc_to_html(&text);
        let mut errs = 0;
        if text.lines().filter(|l| l.trim() == "----").count() % 2 != 0 {
            report.findings.push(Finding::new("asciidoctor", "AD001", Severity::Error, &rel, 1, 1, "unclosed AsciiDoc listing block '----'"));
            errs += 1;
        }
        if text.lines().filter(|l| l.trim() == "|===").count() % 2 != 0 {
            report.findings.push(Finding::new("asciidoctor", "AD002", Severity::Error, &rel, 1, 1, "unclosed AsciiDoc table '|==='"));
            errs += 1;
        }
        if text.lines().filter(|l| l.trim() == "____").count() % 2 != 0 {
            report.findings.push(Finding::new("asciidoctor", "AD003", Severity::Error, &rel, 1, 1, "unclosed AsciiDoc blockquote '____'"));
            errs += 1;
        }
        if errs == 0 {
            if args.fix {
                std::fs::write(path.with_extension("html"), html).map_err(|e| format!("{rel}: {e}"))?;
                report.files_modified += 1;
            } else {
                report.findings.push(Finding::new("asciidoctor", "AD_OK", Severity::Info, &rel, 1, 1, format!("converted to HTML5 ({} bytes)", html.len())));
            }
        }
    }
    Ok(report)
}

/// 6. `mdbook` — `book.toml` TOML validator (custom `src` dir, `title`) + `SUMMARY.md` chapter/link checker.
pub fn run_mdbook(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("mdbook", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| matches!(name_lower(p).as_str(), "book.toml" | "summary.md"));
    let mut custom_src = "src".to_string();
    for path in &files {
        if name_lower(path) == "book.toml" {
            if let Ok(Some(text)) = read_text_file(path) {
                for line in text.lines() {
                    if let Some((k, v)) = line.split_once('=') {
                        if k.trim() == "src" {
                            custom_src = v.trim().trim_matches('"').to_string();
                        }
                    }
                }
            }
        }
    }
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        if name_lower(&path) == "book.toml" {
            for (ln, msg) in validate_toml_basic(&text) {
                report.findings.push(Finding::new("mdbook", "MB003", Severity::Error, &rel, ln, 1, msg));
            }
            if !text.contains("[book]") {
                report.findings.push(Finding::new("mdbook", "MB001", Severity::Error, &rel, 1, 1, "book.toml missing [book] section"));
            } else if !text.contains("title") {
                report.findings.push(Finding::new("mdbook", "MB004", Severity::Warning, &rel, 1, 1, "book.toml [book] missing title"));
            }
        }
        if name_lower(&path) == "summary.md" {
            let base = path.parent().unwrap_or(root);
            let alt_base = root.join(&custom_src);
            for (i, line) in text.lines().enumerate() {
                if let Some(pos) = line.find("](") {
                    let rest = &line[pos + 2..];
                    if let Some(end) = rest.find(')') {
                        let target = rest[..end].trim().split('#').next().unwrap_or("");
                        if !target.is_empty() && !target.starts_with("http") && !base.join(target).exists() && !alt_base.join(target).exists() {
                            report.findings.push(Finding::new("mdbook", "MB002", Severity::Error, &rel, i + 1, 1, format!("SUMMARY.md chapter missing: '{target}'")));
                        }
                    }
                }
            }
        }
    }
    Ok(report)
}

/// 7. `mkdocs` — `mkdocs.yml` validator (`site_name`, `theme`, duplicate nav entries, recursive nav checks).
pub fn run_mkdocs(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("mkdocs", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| matches!(name_lower(p).as_str(), "mkdocs.yml" | "mkdocs.yaml"));
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        if !text.contains("site_name:") {
            report.findings.push(Finding::new("mkdocs", "MK001", Severity::Error, &rel, 1, 1, "mkdocs.yml missing required 'site_name'"));
        }
        let docs_dir = path.parent().unwrap_or(root).join("docs");
        let mut seen_pages = HashSet::new();
        for (i, line) in text.lines().enumerate() {
            let raw_code = line.split('#').next().unwrap_or("");
            let code = raw_code.trim();
            if code.is_empty() { continue; }
            if raw_code.contains('\t') {
                report.findings.push(Finding::new("mkdocs", "MK003", Severity::Error, &rel, i + 1, 1, "YAML forbids tab characters for indentation"));
            }
            if code.ends_with(".md") || code.ends_with(".md\"") || code.ends_with(".md'") {
                let raw = code.split_once(':').map(|(_, r)| r).unwrap_or(code.trim_start_matches('-'));
                let md_rel = raw.trim().trim_matches(|c| c == '"' || c == '\'');
                if !md_rel.starts_with("http") {
                    if !seen_pages.insert(md_rel.to_string()) {
                        report.findings.push(Finding::new("mkdocs", "MK004", Severity::Info, &rel, i + 1, 1, format!("duplicate nav entry '{md_rel}'")));
                    }
                    if !docs_dir.join(md_rel).exists() && !path.parent().unwrap_or(root).join(md_rel).exists() {
                        report.findings.push(Finding::new("mkdocs", "MK002", Severity::Warning, &rel, i + 1, 1, format!("nav page missing: '{md_rel}'")));
                    }
                }
            }
        }
    }
    Ok(report)
}

/// 8. `hugo` — Hugo config & content frontmatter validator (checks closing delimiter, `title`, `date`, `draft`).
pub fn run_hugo(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("hugo", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| {
        let n = name_lower(p);
        n == "hugo.toml" || n == "hugo.yaml" || n == "config.toml" || (ext_lower(p) == "md" && p.to_string_lossy().replace('\\', "/").contains("/content/"))
    });
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let n = name_lower(&path);
        if n == "hugo.toml" || n == "config.toml" {
            for (ln, msg) in validate_toml_basic(&text) {
                report.findings.push(Finding::new("hugo", "HG004", Severity::Error, &rel, ln, 1, msg));
            }
        }
        if n.starts_with("hugo.") || n == "config.toml" {
            if !text.contains("baseURL") && !text.contains("title") {
                report.findings.push(Finding::new("hugo", "HG001", Severity::Warning, &rel, 1, 1, "Hugo config missing baseURL or title"));
            }
        } else {
            let delim = if text.starts_with("---") {
                Some("---")
            } else if text.starts_with("+++") {
                Some("+++")
            } else {
                None
            };
            let Some(d) = delim else {
                report.findings.push(Finding::new("hugo", "HG002", Severity::Warning, &rel, 1, 1, "Hugo content file missing YAML/TOML frontmatter"));
                continue;
            };
            let rest = &text[3..];
            let Some(end) = rest.find(d) else {
                report.findings.push(Finding::new("hugo", "HG005", Severity::Error, &rel, 1, 1, format!("unclosed Hugo frontmatter delimiter '{d}'")));
                continue;
            };
            let fm = &rest[..end];
            if !fm.contains("title") {
                report.findings.push(Finding::new("hugo", "HG006", Severity::Warning, &rel, 1, 1, "frontmatter missing 'title'"));
            }
            if d == "+++" {
                for (ln, msg) in validate_toml_basic(fm) {
                    report.findings.push(Finding::new("hugo", "HG004", Severity::Error, &rel, ln + 1, 1, msg));
                }
            }
            if fm.contains("draft: true") || fm.contains("draft = true") {
                report.findings.push(Finding::new("hugo", "HG003", Severity::Info, &rel, 1, 1, "content page is marked draft=true"));
            }
        }
    }
    Ok(report)
}

/// 9. `sphinx-build` — Sphinx `conf.py` syntax/config + RST `.. toctree::` & `:doc:` reference checker.
pub fn run_sphinx_build(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("sphinx-build", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| name_lower(p) == "conf.py" || ext_lower(p) == "rst");
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        if name_lower(&path) == "conf.py" {
            if !text.contains("project") {
                report.findings.push(Finding::new("sphinx-build", "SP001", Severity::Warning, &rel, 1, 1, "conf.py missing 'project' variable"));
            }
            let (mut sq, mut pr) = (0i32, 0i32);
            for ch in text.chars() {
                match ch { '[' => sq += 1, ']' => sq -= 1, '(' => pr += 1, ')' => pr -= 1, _ => {} }
            }
            if sq != 0 || pr != 0 {
                report.findings.push(Finding::new("sphinx-build", "SP003", Severity::Error, &rel, 1, 1, "conf.py has unbalanced brackets/parentheses"));
            }
        }
        if ext_lower(&path) == "rst" {
            let base = path.parent().unwrap_or(root);
            let mut in_toc = false;
            for (i, line) in text.lines().enumerate() {
                if line.trim() == ".. toctree::" { in_toc = true; continue; }
                if in_toc {
                    let t = line.trim();
                    if t.is_empty() || t.starts_with(':') { continue; }
                    if !line.starts_with(' ') && !line.starts_with('\t') { in_toc = false; }
                    else if !base.join(format!("{t}.rst")).exists() && !base.join(t).exists() {
                        report.findings.push(Finding::new("sphinx-build", "SP002", Severity::Warning, &rel, i + 1, 1, format!("toctree entry missing: '{t}.rst'")));
                    }
                }
                let mut rest = line;
                while let Some(pos) = rest.find(":doc:`") {
                    let after = &rest[pos + 6..];
                    let Some(end) = after.find('`') else { break };
                    let raw = &after[..end];
                    let target = raw.split('<').nth(1).map(|s| s.trim_end_matches('>')).unwrap_or(raw).trim_start_matches('/');
                    if !target.is_empty() && !base.join(format!("{target}.rst")).exists() && !root.join(format!("{target}.rst")).exists() {
                        report.findings.push(Finding::new("sphinx-build", "SP004", Severity::Warning, &rel, i + 1, 1, format!(":doc: target missing: '{target}.rst'")));
                    }
                    rest = &after[end + 1..];
                }
            }
        }
    }
    Ok(report)
}

/// 10. `bruno-cli` — structured `.bru` block parser (`meta`, HTTP method, `body:json` validated
/// with `serde_json`, brace balance, hardcoded Bearer token guard).
pub fn run_bruno_cli(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("bruno-cli", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| ext_lower(p) == "bru");
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let opens = text.matches('{').count();
        let closes = text.matches('}').count();
        if opens != closes {
            report.findings.push(Finding::new("bruno-cli", "BR001", Severity::Error, &rel, 1, 1, format!("unbalanced braces in .bru file ({opens} vs {closes})")));
        }
        if !text.contains("url:") {
            report.findings.push(Finding::new("bruno-cli", "BR002", Severity::Error, &rel, 1, 1, ".bru request missing url field"));
        }
        if !text.contains("meta {") {
            report.findings.push(Finding::new("bruno-cli", "BR004", Severity::Warning, &rel, 1, 1, ".bru request missing meta {} block"));
        }
        // Validate body:json block with serde_json!
        let mut lines = text.lines().enumerate();
        while let Some((idx, line)) = lines.next() {
            let t = line.trim();
            if t.contains("Bearer ") && !t.contains("{{") {
                report.findings.push(Finding::new("bruno-cli", "BR003", Severity::Warning, &rel, idx + 1, 1, "hardcoded Bearer token; use {{env}} variable"));
            }
            if t == "meta {" {
                let mut has_name = false;
                let mut has_type = false;
                for (mi, ml) in lines.by_ref() {
                    let mt = ml.trim();
                    if mt == "}" { break; }
                    if mt.starts_with("name:") { has_name = true; }
                    if mt.starts_with("type:") { has_type = true; }
                    if let Some(seq) = mt.strip_prefix("seq:") {
                        if seq.trim().parse::<u32>().is_err() {
                            report.findings.push(Finding::new("bruno-cli", "BR006", Severity::Warning, &rel, mi + 1, 1, "meta.seq should be a positive integer"));
                        }
                    }
                }
                if !has_name || !has_type {
                    report.findings.push(Finding::new("bruno-cli", "BR005", Severity::Warning, &rel, idx + 1, 1, "meta {} block should define both 'name' and 'type'"));
                }
            } else if t == "body:json {" {
                let mut depth = 1i32;
                let mut json_buf = String::new();
                for (_, jl) in lines.by_ref() {
                    for c in jl.chars() {
                        if c == '{' { depth += 1; } else if c == '}' { depth -= 1; }
                    }
                    if depth == 0 { break; }
                    json_buf.push_str(jl);
                    json_buf.push('\n');
                }
                if let Err(e) = serde_json::from_str::<serde_json::Value>(json_buf.trim()) {
                    report.findings.push(Finding::new("bruno-cli", "BR007", Severity::Error, &rel, idx + 1 + e.line().saturating_sub(1), e.column(), format!("invalid body:json payload: {e}")));
                }
            }
        }
    }
    Ok(report)
}

/// 11. `httpie-cli` — `.http`/`.rest` parser supporting `@var = value`, URL scheme checks,
/// header `Key: Value` validation, JSON body validation (`serde_json`), and exact line numbers.
pub fn run_httpie_cli(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("httpie-cli", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| matches!(ext_lower(p).as_str(), "http" | "rest"));
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let mut defined_vars: HashSet<String> = HashSet::new();
        for line in text.lines() {
            let t = line.trim();
            if let Some(rest) = t.strip_prefix('@') {
                if let Some((k, _)) = rest.split_once('=') {
                    defined_vars.insert(k.trim().to_string());
                }
            }
        }
        let mut line_offset = 1usize;
        for block in text.split("###") {
            let block_lines: Vec<&str> = block.lines().collect();
            let mut body_mode = false;
            let mut saw_req = false;
            let mut body_start_line = line_offset;
            let mut body_buf = String::new();
            let mut is_json_ct = false;

            for (bi, &raw) in block_lines.iter().enumerate() {
                let ln = line_offset + bi;
                let t = raw.trim();
                if !saw_req {
                    if t.is_empty() || t.starts_with('#') || t.starts_with("//") || t.starts_with('@') {
                        continue;
                    }
                    saw_req = true;
                    let valid_verb = ["GET ", "POST ", "PUT ", "PATCH ", "DELETE ", "HEAD ", "OPTIONS "]
                        .iter()
                        .any(|v| t.starts_with(v));
                    if !valid_verb {
                        report.findings.push(Finding::new("httpie-cli", "HT001", Severity::Error, &rel, ln, 1, format!("invalid HTTP request line '{t}'")));
                    } else if let Some(url) = t.split_whitespace().nth(1) {
                        if !url.starts_with("http://") && !url.starts_with("https://") && !url.starts_with("{{") {
                            report.findings.push(Finding::new("httpie-cli", "HT004", Severity::Warning, &rel, ln, 1, format!("URL '{url}' missing http(s):// scheme or {{{{var}}}}")));
                        }
                    }
                    continue;
                }
                if !body_mode {
                    if t.is_empty() {
                        body_mode = true;
                        body_start_line = ln + 1;
                    } else if t.contains(':') {
                        let lower = t.to_ascii_lowercase();
                        if lower.starts_with("content-type:") && lower.contains("application/json") {
                            is_json_ct = true;
                        }
                        if t.contains("Authorization: Bearer ") && !t.contains("{{") {
                            report.findings.push(Finding::new("httpie-cli", "HT003", Severity::Warning, &rel, ln, 1, "hardcoded Bearer token in HTTP request"));
                        }
                    } else if !t.starts_with('#') && !t.starts_with("//") {
                        report.findings.push(Finding::new("httpie-cli", "HT005", Severity::Warning, &rel, ln, 1, format!("malformed HTTP header line '{t}' (expected Key: Value)")));
                    }
                } else {
                    body_buf.push_str(raw);
                    body_buf.push('\n');
                }
            }
            let bt = body_buf.trim();
            if !bt.is_empty() && (is_json_ct || bt.starts_with('{') || bt.starts_with('[')) {
                if let Err(e) = serde_json::from_str::<serde_json::Value>(bt) {
                    report.findings.push(Finding::new("httpie-cli", "HT002", Severity::Error, &rel, body_start_line + e.line().saturating_sub(1), e.column(), format!("invalid JSON request body: {e}")));
                }
            }
            let _ = &defined_vars;
            line_offset += block_lines.len().max(1);
        }
    }
    Ok(report)
}

#[derive(Debug, Clone)]
struct ScssMixin {
    params: Vec<(String, String)>,
    body: String,
}

fn strip_scss_comments(input: &str) -> String {
    let mut cleaned = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut idx = 0usize;
    let mut quote: Option<char> = None;
    while idx < chars.len() {
        let c = chars[idx];
        if let Some(q) = quote {
            cleaned.push(c);
            if c == '\\' && idx + 1 < chars.len() {
                idx += 1;
                cleaned.push(chars[idx]);
            } else if c == q {
                quote = None;
            }
            idx += 1;
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(c);
            cleaned.push(c);
            idx += 1;
            continue;
        }
        if c == '/' && chars.get(idx + 1) == Some(&'*') {
            idx += 2;
            while idx + 1 < chars.len() && !(chars[idx] == '*' && chars[idx + 1] == '/') {
                if chars[idx] == '\n' { cleaned.push('\n'); }
                idx += 1;
            }
            idx += 2;
            continue;
        }
        if c == '/' && chars.get(idx + 1) == Some(&'/') && (idx == 0 || chars[idx - 1] != ':') {
            while idx < chars.len() && chars[idx] != '\n' { idx += 1; }
            continue;
        }
        cleaned.push(c);
        idx += 1;
    }
    cleaned
}

fn expand_scss_mixins(input: &str) -> String {
    let mut mixins: HashMap<String, ScssMixin> = HashMap::new();
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let rest: String = chars[i..].iter().collect();
        if let Some(after) = rest.strip_prefix("@mixin ") {
            let head_end = after.find('{').unwrap_or(after.len());
            let head = after[..head_end].trim();
            let (name, params_raw) = match head.split_once('(') {
                Some((n, p)) => (n.trim().to_string(), p.trim_end_matches(')')),
                None => (head.to_string(), ""),
            };
            let params: Vec<(String, String)> = params_raw
                .split(',')
                .filter_map(|p| {
                    let pt = p.trim();
                    if pt.is_empty() { return None; }
                    match pt.split_once(':') {
                        Some((k, d)) => Some((k.trim().to_string(), d.trim().to_string())),
                        None => Some((pt.to_string(), String::new())),
                    }
                })
                .collect();
            let body_start = i + 7 + head_end + 1;
            let mut depth = 1i32;
            let mut j = body_start;
            while j < chars.len() && depth > 0 {
                if chars[j] == '{' { depth += 1; } else if chars[j] == '}' { depth -= 1; }
                j += 1;
            }
            let body: String = chars[body_start..j.saturating_sub(1).max(body_start)].iter().collect();
            mixins.insert(name, ScssMixin { params, body });
            i = j;
            continue;
        }
        if let Some(after) = rest.strip_prefix("@include ") {
            let stmt_end = after.find(';').unwrap_or(after.len());
            let call = after[..stmt_end].trim();
            let (name, args_raw) = match call.split_once('(') {
                Some((n, a)) => (n.trim(), a.trim_end_matches(')')),
                None => (call, ""),
            };
            if let Some(m) = mixins.get(name) {
                let passed: Vec<&str> = args_raw.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
                let mut body = m.body.clone();
                for (pi, (pname, pdef)) in m.params.iter().enumerate() {
                    let val = passed.get(pi).copied().unwrap_or(pdef.as_str());
                    body = body.replace(pname, val);
                }
                out.push_str(&body);
                out.push('\n');
                i += 9 + stmt_end + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Multi-level SCSS compiler supporting `$vars` (chained), quote-safe `//` & `/* */` comments,
/// `@mixin`/`@include` with default arguments, `@media` rule wrapping, nested selector stacks,
/// `&` parent substitution, comma selectors, and single-line or multi-line blocks.
pub fn compile_scss(input: &str) -> String {
    let expanded = expand_scss_mixins(&strip_scss_comments(input));

    let mut vars: BTreeMap<String, String> = BTreeMap::new();
    let mut stack: Vec<Vec<String>> = Vec::new();
    let mut media_stack: Vec<String> = Vec::new();
    let mut frame_is_media: Vec<bool> = Vec::new();
    let mut rules: Vec<(Option<String>, String, Vec<String>)> = Vec::new();
    let mut cur_decls: Vec<String> = Vec::new();
    let mut buf = String::new();
    let mut in_quote: Option<char> = None;

    let flush_decl = |raw: &str, vars: &mut BTreeMap<String, String>, cur_decls: &mut Vec<String>| {
        let line = raw.trim();
        if line.is_empty() { return; }
        if line.starts_with('$') && line.contains(':') {
            if let Some((k, v)) = line.split_once(':') {
                let mut val = v.trim().trim_end_matches(';').trim().to_string();
                for (vk, vv) in vars.iter() {
                    val = val.replace(vk, vv);
                }
                vars.insert(k.trim().to_string(), val);
                return;
            }
        }
        let mut resolved = line.to_string();
        for (k, v) in vars.iter() {
            resolved = resolved.replace(k, v);
        }
        if !resolved.ends_with(';') {
            resolved.push(';');
        }
        cur_decls.push(resolved);
    };

    for ch in expanded.chars() {
        if let Some(q) = in_quote {
            buf.push(ch);
            if ch == q { in_quote = None; }
            continue;
        }
        if ch == '"' || ch == '\'' {
            in_quote = Some(ch);
            buf.push(ch);
            continue;
        }
        match ch {
            '{' => {
                if !cur_decls.is_empty() && !stack.is_empty() {
                    rules.push((media_stack.last().cloned(), stack.last().unwrap().join(", "), std::mem::take(&mut cur_decls)));
                }
                let sel_raw = buf.trim().to_string();
                buf.clear();
                if sel_raw.starts_with('@') {
                    media_stack.push(sel_raw);
                    frame_is_media.push(true);
                } else {
                    let parts: Vec<String> = sel_raw
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    let resolved_sels = if let Some(parents) = stack.last() {
                        let mut combined = Vec::new();
                        for p in parents {
                            for c in &parts {
                                if c.contains('&') {
                                    combined.push(c.replace('&', p));
                                } else {
                                    combined.push(format!("{p} {c}"));
                                }
                            }
                        }
                        combined
                    } else {
                        parts
                    };
                    stack.push(resolved_sels);
                    frame_is_media.push(false);
                }
            }
            ';' => {
                flush_decl(&buf, &mut vars, &mut cur_decls);
                buf.clear();
            }
            '}' => {
                flush_decl(&buf, &mut vars, &mut cur_decls);
                buf.clear();
                if !cur_decls.is_empty() && !stack.is_empty() {
                    rules.push((media_stack.last().cloned(), stack.last().unwrap().join(", "), std::mem::take(&mut cur_decls)));
                }
                if frame_is_media.pop() == Some(true) {
                    media_stack.pop();
                } else {
                    stack.pop();
                }
            }
            '\n' => buf.push(' '),
            _ => buf.push(ch),
        }
    }

    let mut out = String::new();
    for (media, sel, decls) in rules {
        if let Some(m) = media {
            out.push_str(&format!("{m} {{\n  {sel} {{\n"));
            for d in decls { out.push_str(&format!("    {d}\n")); }
            out.push_str("  }\n}\n");
        } else {
            out.push_str(&format!("{sel} {{\n"));
            for d in decls { out.push_str(&format!("  {d}\n")); }
            out.push_str("}\n");
        }
    }
    out
}

/// 12. `sass-compiler` — SCSS -> CSS compiler with unbalanced-brace diagnostics.
pub fn run_sass_compiler(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("sass-compiler", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| ext_lower(p) == "scss");
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let stripped = strip_scss_comments(&text);
        let opens = stripped.matches('{').count();
        let closes = stripped.matches('}').count();
        if opens != closes {
            report.findings.push(Finding::new("sass-compiler", "SASS001", Severity::Error, &rel, 1, 1, format!("unbalanced SCSS braces ({opens} open vs {closes} close)")));
            continue;
        }
        let css = compile_scss(&text);
        if args.fix {
            std::fs::write(path.with_extension("css"), css).map_err(|e| format!("{rel}: {e}"))?;
            report.files_modified += 1;
        } else {
            report.findings.push(Finding::new("sass-compiler", "SASS_OK", Severity::Info, &rel, 1, 1, format!("compiled SCSS -> CSS ({} bytes)", css.len())));
        }
    }
    Ok(report)
}

fn can_precede_regex(prev_non_ws: Option<char>, last_word: &str) -> bool {
    if matches!(last_word, "return" | "throw" | "case" | "in" | "of" | "typeof" | "void" | "delete" | "new" | "await" | "yield" | "else" | "do") {
        return true;
    }
    prev_non_ws.is_none_or(|p| matches!(p, '=' | '(' | ',' | ':' | '[' | '!' | '&' | '|' | '?' | ';' | '{' | '}' | '+' | '-' | '*' | '%'))
}

/// Strip JS comments and collapse whitespace conservatively while preserving strings,
/// nested template literals `` `${...}` ``, division `a / b`, and regex literals `/re/flags`.
pub fn minify_js(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut quote: Option<char> = None;
    let mut template_brace_depth: Vec<i32> = Vec::new();
    let mut last_ws = false;
    let mut prev_non_ws: Option<char> = None;
    let mut cur_word = String::new();
    let mut last_word = String::new();

    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                i += 1;
                out.push(chars[i]);
            } else if q == '`' && c == '$' && chars.get(i + 1) == Some(&'{') {
                i += 1;
                out.push('{');
                template_brace_depth.push(1);
                quote = None;
                prev_non_ws = Some('{');
                last_word.clear();
            } else if c == q {
                quote = None;
                prev_non_ws = Some(c);
                last_word.clear();
            }
            i += 1;
            continue;
        }
        if !template_brace_depth.is_empty() {
            if c == '{' {
                *template_brace_depth.last_mut().unwrap() += 1;
            } else if c == '}' {
                let d = template_brace_depth.last_mut().unwrap();
                *d -= 1;
                if *d == 0 {
                    template_brace_depth.pop();
                    out.push('}');
                    quote = Some('`');
                    i += 1;
                    continue;
                }
            }
        }
        if c == '\'' || c == '"' || c == '`' {
            quote = Some(c);
            out.push(c);
            last_ws = false;
            cur_word.clear();
            i += 1;
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' { i += 1; }
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') { i += 1; }
            i += 2;
            continue;
        }
        if c == '/' && can_precede_regex(prev_non_ws, &last_word) {
            out.push(c);
            i += 1;
            let mut in_class = false;
            while i < chars.len() {
                let rc = chars[i];
                out.push(rc);
                if rc == '\\' && i + 1 < chars.len() {
                    i += 1;
                    out.push(chars[i]);
                } else if rc == '[' {
                    in_class = true;
                } else if rc == ']' {
                    in_class = false;
                } else if rc == '/' && !in_class {
                    i += 1;
                    while i < chars.len() && chars[i].is_ascii_alphabetic() {
                        out.push(chars[i]);
                        i += 1;
                    }
                    prev_non_ws = Some('/');
                    last_word.clear();
                    break;
                }
                i += 1;
            }
            last_ws = false;
            continue;
        }
        if c.is_ascii_alphanumeric() || c == '_' || c == '$' {
            cur_word.push(c);
            out.push(c);
            last_ws = false;
            prev_non_ws = Some(c);
        } else if c.is_whitespace() {
            if !cur_word.is_empty() {
                last_word = std::mem::take(&mut cur_word);
            }
            if !last_ws && !out.is_empty() {
                out.push(' ');
                last_ws = true;
            }
        } else {
            if !cur_word.is_empty() {
                last_word = std::mem::take(&mut cur_word);
            } else if !c.is_whitespace() {
                last_word.clear();
            }
            out.push(c);
            last_ws = false;
            prev_non_ws = Some(c);
        }
        i += 1;
    }
    out.trim().to_string()
}

/// 13. `esbuild-cli` — conservative JS/MJS comment stripper & regex/template-literal-safe minifier.
pub fn run_esbuild_cli(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("esbuild-cli", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| matches!(ext_lower(p).as_str(), "js" | "mjs"));
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let min = minify_js(&text);
        let saved = text.len().saturating_sub(min.len());
        if args.fix && !path.to_string_lossy().ends_with(".min.js") {
            std::fs::write(path.with_extension("min.js"), min).map_err(|e| format!("{rel}: {e}"))?;
            report.files_modified += 1;
        } else {
            report.findings.push(Finding::new("esbuild-cli", "ESB_OK", Severity::Info, &rel, 1, 1, format!("minified {} -> {} bytes (saved {saved} bytes)", text.len(), min.len())));
        }
    }
    Ok(report)
}

fn read_coverage_threshold(root: &std::path::Path) -> f64 {
    if let Ok(Some(cfg)) = read_text_file(&root.join(".coveragerc")) {
        for line in cfg.lines() {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim() == "fail_under" {
                    if let Ok(t) = v.trim().parse::<f64>() {
                        return t;
                    }
                }
            }
        }
    }
    if let Ok(env) = std::env::var("MIN_COVERAGE") {
        if let Ok(t) = env.trim().parse::<f64>() {
            return t;
        }
    }
    80.0
}

fn check_coverage_report(tool: &str, args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new(tool, 0);
    let root = args.root();
    let threshold = read_coverage_threshold(root);
    let files = collect_files(&args.paths, |p| {
        let n = name_lower(p);
        n.ends_with("lcov.info") || n.contains("cobertura") || (n.contains("coverage") && matches!(ext_lower(p).as_str(), "xml" | "json" | "info"))
    });
    let mut seen_any = HashSet::new();
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        if !seen_any.insert(path.clone()) { continue; }
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        if ext_lower(&path) == "json" {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(pct) = val["data"][0]["totals"]["lines"]["percent"]
                    .as_f64()
                    .or_else(|| val["total"]["lines"]["pct"].as_f64())
                {
                    let sev = if pct < threshold { Severity::Warning } else { Severity::Info };
                    report.findings.push(Finding::new(tool, "COV_JSON", sev, &rel, 1, 1, format!("line coverage {pct:.1}% (threshold {threshold:.0}%)")));
                    if let Some(arr) = val["data"][0]["files"].as_array() {
                        for f in arr {
                            let fname = f["filename"].as_str().unwrap_or("");
                            let fpct = f["summary"]["lines"]["percent"].as_f64().unwrap_or(100.0);
                            if !fname.is_empty() && fpct < threshold {
                                report.findings.push(Finding::new(tool, "COV_FILE", Severity::Warning, fname, 1, 1, format!("file coverage {fpct:.1}% < {threshold:.0}%")));
                            }
                        }
                    }
                    continue;
                }
            }
        }
        // Per-file LCOV parsing
        let mut lf = 0u64;
        let mut lh = 0u64;
        let mut cur_sf: Option<String> = None;
        let mut cur_lf = 0u64;
        let mut cur_lh = 0u64;
        for line in text.lines() {
            if let Some(sf) = line.strip_prefix("SF:") {
                cur_sf = Some(sf.trim().to_string());
                cur_lf = 0;
                cur_lh = 0;
            } else if let Some(v) = line.strip_prefix("LF:") {
                let n = v.trim().parse::<u64>().unwrap_or(0);
                lf += n;
                cur_lf += n;
            } else if let Some(v) = line.strip_prefix("LH:") {
                let n = v.trim().parse::<u64>().unwrap_or(0);
                lh += n;
                cur_lh += n;
            } else if line == "end_of_record" {
                if let Some(sf) = cur_sf.take() {
                    if cur_lf > 0 {
                        let pct = (cur_lh as f64 / cur_lf as f64) * 100.0;
                        if pct < threshold {
                            report.findings.push(Finding::new(tool, "COV_FILE", Severity::Warning, sf, 1, 1, format!("file coverage {pct:.1}% ({cur_lh}/{cur_lf}) < {threshold:.0}%")));
                        }
                    }
                }
            }
        }
        if lf > 0 {
            let pct = (lh as f64 / lf as f64) * 100.0;
            let sev = if pct < threshold { Severity::Warning } else { Severity::Info };
            report.findings.push(Finding::new(tool, "COV001", sev, &rel, 1, 1, format!("line coverage {pct:.1}% ({lh}/{lf}, threshold {threshold:.0}%)")));
        } else if let Some(pos) = text.find("line-rate=\"") {
            let v = text[pos + 11..].split('"').next().unwrap_or("0");
            if let Ok(rate) = v.parse::<f64>() {
                let sev = if rate * 100.0 < threshold { Severity::Warning } else { Severity::Info };
                let branch = text
                    .find("branch-rate=\"")
                    .and_then(|bp| text[bp + 13..].split('"').next())
                    .and_then(|bv| bv.parse::<f64>().ok())
                    .map(|br| format!(", branch-rate {:.1}%", br * 100.0))
                    .unwrap_or_default();
                report.findings.push(Finding::new(tool, "COV002", sev, &rel, 1, 1, format!("line-rate {:.1}%{branch} (threshold {threshold:.0}%)", rate * 100.0)));
            }
        }
    }
    Ok(report)
}

pub fn run_cargo_tarpaulin(args: &ToolArgs) -> Result<ToolReport, String> {
    check_coverage_report("cargo-tarpaulin", args)
}
pub fn run_cargo_llvm_cov(args: &ToolArgs) -> Result<ToolReport, String> {
    check_coverage_report("cargo-llvm-cov", args)
}
pub fn run_coverage_py(args: &ToolArgs) -> Result<ToolReport, String> {
    check_coverage_report("coverage-py", args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layered_and_sequence_svg_work() {
        let nodes = vec![
            GraphNode { id: "A".into(), label: "Start".into(), shape: NodeShape::Stadium, group: Some("Edge".into()) },
            GraphNode { id: "B".into(), label: "Check?".into(), shape: NodeShape::Diamond, group: None },
            GraphNode { id: "C".into(), label: "Done".into(), shape: NodeShape::Rounded, group: None },
        ];
        let edges = vec![
            GraphEdge { from: "A".into(), to: "B".into(), label: "req".into(), style: EdgeStyle::SolidArrow },
            GraphEdge { from: "B".into(), to: "C".into(), label: "ok".into(), style: EdgeStyle::DashedArrow },
        ];
        let svg = render_layered_svg("Flow", &nodes, &edges, true);
        assert!(svg.contains("<polygon") && svg.contains("stroke-dasharray") && svg.contains("Edge"));

        let seq = render_sequence_svg("Seq", &nodes[..2], &edges[..1]);
        assert!(seq.contains("stroke-dasharray=\"4,4\"") && seq.contains("req"));
    }

    #[test]
    fn asciidoc_scss_mixins_media_and_js_minify_work() {
        let html = asciidoc_to_html("= Title\n:author: Dev\n:toc:\n\n== Section\n\nSee https://example.com[Docs] *bold* _ital_ `code`\n\n|===\n|A |B\n|===\n\n____\nQuoted\n____\n\nCAUTION: Care\n");
        assert!(html.contains("meta name=\"author\" content=\"Dev\""));
        assert!(html.contains("<nav class=\"toc\">"));
        assert!(html.contains("<h2>Section</h2>"));
        assert!(html.contains("<a href=\"https://example.com\">Docs</a>"));
        assert!(html.contains("<table>") && html.contains("<td>A</td>"));
        assert!(html.contains("<blockquote>") && html.contains("admonition caution"));

        let scss = "@mixin pad($v: 8px) { padding: $v; }\n$c: #0ea5e9;\n$accent: $c;\n.card {\n  @include pad(12px);\n  color: $accent;\n  &:hover { color: #fff; }\n}\n@media (min-width: 768px) {\n  .card { color: #000; }\n}\n";
        let css = compile_scss(scss);
        assert!(css.contains("padding: 12px;") && css.contains("color: #0ea5e9;") && css.contains(".card:hover") && css.contains("@media (min-width: 768px) {"));

        let min = minify_js("function f(a, b) { const x = a / b; const t = `hi ${x ? \"ok\" : \"no\"}`; return /foo\\/bar/gi.test(t) ? x : 0; }");
        assert!(min.contains("a / b") && min.contains("/foo\\/bar/gi") && min.contains("`hi ${x ? \"ok\" : \"no\"}`"), "unexpected min: {min}");
    }

    #[test]
    fn bruno_http_and_coverage_thresholds_work() {
        let dir = std::env::temp_dir().join(format!("dt-u-p2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(dir.join("bad.bru"), "meta {\n  name: Test\n}\npost {\n  url: https://x.dev\n}\nbody:json {\n  {bad}\n}\n").unwrap();
        let br = run_bruno_cli(&ToolArgs::parse(&[dir.join("bad.bru").to_string_lossy().into()])).unwrap();
        assert!(br.findings.iter().any(|f| f.rule == "BR005") && br.findings.iter().any(|f| f.rule == "BR007"));

        std::fs::write(dir.join("api.http"), "@host = https://x.dev\nPOST {{host}}/items\nContent-Type: application/json\n\n{bad}\n").unwrap();
        let hr = run_httpie_cli(&ToolArgs::parse(&[dir.join("api.http").to_string_lossy().into()])).unwrap();
        assert!(hr.findings.iter().any(|f| f.rule == "HT002"));

        std::fs::write(dir.join(".coveragerc"), "[report]\nfail_under = 90\n").unwrap();
        std::fs::write(dir.join("lcov.info"), "SF:src/a.rs\nLF:10\nLH:7\nend_of_record\n").unwrap();
        let cr = run_coverage_py(&ToolArgs::parse(&[dir.to_string_lossy().into()])).unwrap();
        assert!(cr.findings.iter().any(|f| f.rule == "COV_FILE" && f.message.contains("90%")));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
