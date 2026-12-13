//! Layout validation grid (RS-124).
//!
//! The design panel renders one device at a time, so layout problems that
//! only appear on a narrower or shorter screen stay hidden. This module holds
//! the configuration matrix, reports which views leave each screen, and folds
//! the per-configuration results into the panel's text summary.
//!
//! Geometry is in dp and everything is std only, so the file compiles as its
//! own crate root.

/// One screen configuration the grid validates against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub name: String,
    pub width: u32,
    pub height: u32,
}

impl Config {
    /// Small constructor so the matrix below stays one line per device.
    fn new(name: &str, width: u32, height: u32) -> Self {
        Config {
            name: name.to_string(),
            width,
            height,
        }
    }
}

/// The configurations the validation grid compares by default.
///
/// The set covers the common extremes a layout must survive: a normal phone
/// in both orientations, the smallest supported phone, and a tablet. Names are
/// stable labels used by the panel and by [`summarize`].
pub fn configs() -> Vec<Config> {
    vec![
        Config::new("phone portrait", 360, 640),
        Config::new("phone landscape", 640, 360),
        Config::new("small phone", 320, 480),
        Config::new("tablet", 800, 1280),
    ]
}

/// Views in `placed` that leave `config`'s screen, one line per view.
///
/// `placed` entries are `(id, x, y, width, height)` in dp. Only the offending
/// edges are listed, so a view that is both too wide and too tall reports
/// both. A rectangle that merely touches the edge is inside: the screen is
/// `[0, width] x [0, height]`. Non-finite or negative sizes cannot describe a
/// real view, so they are reported as invalid instead of silently passing.
pub fn clipping(placed: &[(String, f32, f32, f32, f32)], config: &Config) -> Vec<String> {
    let mut result = Vec::new();
    for (name, x, y, width, height) in placed {
        if !x.is_finite()
            || !y.is_finite()
            || !width.is_finite()
            || !height.is_finite()
            || *width < 0.0
            || *height < 0.0
        {
            result.push(format!("{name}: invalid bounds"));
            continue;
        }

        let right = *x + *width;
        let bottom = *y + *height;
        let mut edges = Vec::new();
        if *x < 0.0 {
            edges.push(format!("left {}", number(*x)));
        }
        if *y < 0.0 {
            edges.push(format!("top {}", number(*y)));
        }
        if right > config.width as f32 {
            edges.push(format!("right {}", number(right)));
        }
        if bottom > config.height as f32 {
            edges.push(format!("bottom {}", number(bottom)));
        }
        if !edges.is_empty() {
            result.push(format!("{name}: {}", edges.join(", ")));
        }
    }
    result
}

/// Multi-line summary of one grid run.
///
/// Each configuration gets a header line; configurations without clipping
/// say `ok`, clipped ones list the views below the header. The result is
/// directly displayable in the validation panel.
pub fn summarize(results: &[(String, Vec<String>)]) -> String {
    let mut lines = Vec::new();
    for (name, clips) in results {
        if clips.is_empty() {
            lines.push(format!("{name}: ok"));
        } else {
            lines.push(format!("{name}: {} clipped", clips.len()));
            for clip in clips {
                lines.push(format!("  {clip}"));
            }
        }
    }
    lines.join("\n")
}

/// Validate `placed` against every default configuration and summarize it.
pub fn compare(placed: &[(String, f32, f32, f32, f32)]) -> String {
    let results: Vec<(String, Vec<String>)> = configs()
        .into_iter()
        .map(|config| {
            let clips = clipping(placed, &config);
            (config.name, clips)
        })
        .collect();
    summarize(&results)
}

/// Format a dp value without a trailing `.0`.
///
/// One decimal is enough for a layout measure; rounding also hides f32 noise
/// such as `0.1 + 0.2 = 0.30000001`.
fn number(value: f32) -> String {
    let rounded = (value * 10.0).round() / 10.0;
    format!("{rounded}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(name: &str, x: f32, y: f32, width: f32, height: f32) -> (String, f32, f32, f32, f32) {
        (name.to_string(), x, y, width, height)
    }

    fn phone() -> Config {
        Config::new("phone portrait", 360, 640)
    }

    #[test]
    fn configs_cover_both_orientations_and_sizes() {
        let configs = configs();
        assert_eq!(configs.len(), 4);
        assert!(configs
            .iter()
            .any(|config| config.width > config.height));
        assert!(configs
            .iter()
            .any(|config| config.width < config.height));
        assert!(configs
            .iter()
            .all(|config| config.width > 0 && config.height > 0));
        let mut names: Vec<&str> = configs.iter().map(|config| config.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), configs.len());
    }

    #[test]
    fn inside_and_touching_the_screen_is_not_clipped() {
        let placed = vec![
            placed("header", 0.0, 0.0, 360.0, 56.0),
            placed("footer", 0.0, 584.0, 360.0, 56.0),
        ];
        assert!(clipping(&placed, &phone()).is_empty());
    }

    #[test]
    fn overflowing_edges_are_reported() {
        let placed = vec![
            placed("header", 0.0, 0.0, 400.0, 56.0),
            placed("footer", 0.0, 600.0, 360.0, 80.0),
        ];
        assert_eq!(
            clipping(&placed, &phone()),
            vec![
                "header: right 400".to_string(),
                "footer: bottom 680".to_string(),
            ]
        );
    }

    #[test]
    fn negative_origin_reports_left_and_top() {
        let placed = vec![placed("badge", -8.0, -4.0, 20.0, 20.0)];
        assert_eq!(
            clipping(&placed, &phone()),
            vec!["badge: left -8, top -4".to_string()]
        );
    }

    #[test]
    fn every_offending_edge_is_listed() {
        let placed = vec![placed("panel", -1.0, -2.0, 400.0, 700.0)];
        assert_eq!(
            clipping(&placed, &phone()),
            vec!["panel: left -1, top -2, right 399, bottom 698".to_string()]
        );
    }

    #[test]
    fn invalid_bounds_are_reported_not_hidden() {
        let placed = vec![
            placed("nan", f32::NAN, 0.0, 10.0, 10.0),
            placed("negative", 0.0, 0.0, -10.0, 10.0),
        ];
        assert_eq!(
            clipping(&placed, &phone()),
            vec![
                "nan: invalid bounds".to_string(),
                "negative: invalid bounds".to_string(),
            ]
        );
    }

    #[test]
    fn summary_marks_clean_and_clipped_configurations() {
        let results = vec![
            ("phone portrait".to_string(), Vec::new()),
            (
                "tablet".to_string(),
                vec!["header: right 900".to_string()],
            ),
        ];
        assert_eq!(
            summarize(&results),
            "phone portrait: ok\ntablet: 1 clipped\n  header: right 900"
        );
    }

    #[test]
    fn compare_runs_the_whole_matrix() {
        let placed = vec![placed("header", 0.0, 0.0, 360.0, 56.0)];
        let summary = compare(&placed);
        assert!(summary.contains("phone portrait: ok"));
        // 360dp only fits the phone-portrait width, not the small phone.
        assert!(summary.contains("small phone: 1 clipped"));
        assert!(summary.contains("header: right 360"));
    }
}
