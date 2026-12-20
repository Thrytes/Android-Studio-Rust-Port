//! 3D layout snapshots: inspect overlapping layers of a captured view hierarchy.
//!
//! A snapshot is plain text, one view per line:
//! `View#title x=0 y=0 w=100 h=50 z=2 elevation=4dp`.
//! Fields may arrive in any order because different capture tools print them
//! differently. Parsing is line-by-line and forgiving: one malformed line is
//! skipped instead of discarding the rest of the hierarchy.
//!
//! Layers are rectangles in screen pixels. `z` is the draw order inside an
//! elevation, and `elevation` lifts a view above its neighbours. Hit testing and
//! stacking therefore sort by elevation first, then by `z`.

/// One view layer from a captured hierarchy.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    /// View name from the `View#...` token.
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Draw order within the same elevation.
    pub z: u32,
    /// Height above the surface, in dp.
    pub elevation: f32,
}

/// Parse a captured hierarchy, skipping malformed lines.
pub fn parse(text: &str) -> Vec<Layer> {
    text.lines().filter_map(parse_line).collect()
}

/// Parse one `View#name key=value ...` line.
///
/// Every documented field is required. Unknown `key=value` pairs are ignored
/// because captures often carry extra attributes that this view does not use.
fn parse_line(line: &str) -> Option<Layer> {
    let mut name = None;
    let mut x = None;
    let mut y = None;
    let mut width = None;
    let mut height = None;
    let mut z = None;
    let mut elevation = None;

    for token in line.split_whitespace() {
        if let Some(rest) = token.strip_prefix("View#") {
            // The token is the view identity; keep the readable part only.
            if rest.is_empty() {
                return None;
            }
            name = Some(rest.to_string());
            continue;
        }
        let (key, value) = token.split_once('=')?;
        match key {
            "x" => x = Some(parse_f32(value)?),
            "y" => y = Some(parse_f32(value)?),
            "w" => width = Some(parse_f32(value)?),
            "h" => height = Some(parse_f32(value)?),
            "z" => z = Some(value.parse().ok()?),
            "elevation" => elevation = Some(parse_dp(value)?),
            _ => {}
        }
    }

    let layer = Layer {
        name: name?,
        x: x?,
        y: y?,
        width: width?,
        height: height?,
        z: z?,
        elevation: elevation?,
    };
    // A negative size is not a rectangle; reject it now so overlap and hit
    // testing never have to reason about inverted bounds.
    if layer.width < 0.0 || layer.height < 0.0 {
        return None;
    }
    Some(layer)
}

/// Parse a finite `f32`, or `None` for junk and infinities.
fn parse_f32(value: &str) -> Option<f32> {
    let parsed: f32 = value.parse().ok()?;
    parsed.is_finite().then_some(parsed)
}

/// Parse a dp value; the unit suffix is optional.
fn parse_dp(value: &str) -> Option<f32> {
    let raw = value
        .strip_suffix("dp")
        .or_else(|| value.strip_suffix("DP"))
        .unwrap_or(value);
    parse_f32(raw)
}

/// Whether two layers share a region with positive area.
///
/// Edge-touching rectangles do not overlap: a shared border has zero area.
pub fn overlap(a: &Layer, b: &Layer) -> bool {
    let left = a.x.max(b.x);
    let right = (a.x + a.width).min(b.x + b.width);
    let top = a.y.max(b.y);
    let bottom = (a.y + a.height).min(b.y + b.height);
    right > left && bottom > top
}

/// All layers in top-down order: highest elevation first, then highest `z`.
pub fn stacked(layers: &[Layer]) -> Vec<&Layer> {
    let mut ordered: Vec<&Layer> = layers.iter().collect();
    ordered.sort_by(|a, b| {
        b.elevation
            .total_cmp(&a.elevation)
            .then_with(|| b.z.cmp(&a.z))
    });
    ordered
}

/// Layers under a point, in top-down order.
///
/// Bounds are half-open on the right and bottom, matching how a pixel grid
/// assigns a point to exactly one cell at a shared edge.
pub fn overlapping_at(layers: &[Layer], x: f32, y: f32) -> Vec<&Layer> {
    stacked(layers)
        .into_iter()
        .filter(|layer| contains(layer, x, y))
        .collect()
}

/// Whether `layer` contains the point. Half-open bounds avoid counting a
/// point twice when two views share an edge.
fn contains(layer: &Layer, x: f32, y: f32) -> bool {
    x >= layer.x
        && x < layer.x + layer.width
        && y >= layer.y
        && y < layer.y + layer.height
}

/// How many other layers overlap `layers[index]`.
///
/// Returns 0 for an out-of-range index; a snapshot may change between a list
/// selection and the detail query.
pub fn depth(layers: &[Layer], index: usize) -> usize {
    let Some(layer) = layers.get(index) else {
        return 0;
    };
    layers
        .iter()
        .enumerate()
        .filter(|&(other, candidate)| other != index && overlap(layer, candidate))
        .count()
}

/// One-line overview: layer count and the deepest overlap in the snapshot.
pub fn summary(layers: &[Layer]) -> String {
    let deepest = (0..layers.len())
        .map(|index| depth(layers, index))
        .max()
        .unwrap_or(0);
    format!("{} layer(s), deepest overlap {}", layers.len(), deepest)
}

/// Area of one layer in square pixels, never negative.
pub fn area(layer: &Layer) -> f32 {
    (layer.width * layer.height).max(0.0)
}

/// Bounding box of every layer as `(min x, min y, max x, max y)`.
///
/// `None` for an empty snapshot; the 3D view uses it to frame the capture.
pub fn extent(layers: &[Layer]) -> Option<(f32, f32, f32, f32)> {
    let mut iter = layers.iter();
    let first = iter.next()?;
    let mut rect = (
        first.x,
        first.y,
        first.x + first.width,
        first.y + first.height,
    );
    for layer in iter {
        rect.0 = rect.0.min(layer.x);
        rect.1 = rect.1.min(layer.y);
        rect.2 = rect.2.max(layer.x + layer.width);
        rect.3 = rect.3.max(layer.y + layer.height);
    }
    Some(rect)
}

/// Topmost other layer completely covering `layer`, if any.
///
/// A fully covered view is invisible and cannot receive touches, so the
/// inspector should name the view hiding it. Candidates are compared by name
/// (the snapshot's identity) and must be above the target in stacking order;
/// an equal rectangle at a higher elevation or `z` counts.
pub fn occluder<'a>(layers: &'a [Layer], layer: &Layer) -> Option<&'a Layer> {
    stacked(layers).into_iter().find(|candidate| {
        candidate.name != layer.name
            && above(candidate, layer)
            && candidate.x <= layer.x
            && candidate.y <= layer.y
            && candidate.x + candidate.width >= layer.x + layer.width
            && candidate.y + candidate.height >= layer.y + layer.height
    })
}

/// Whether `a` is drawn above `b`.
fn above(a: &Layer, b: &Layer) -> bool {
    a.elevation > b.elevation || (a.elevation == b.elevation && a.z > b.z)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(
        name: &str,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        z: u32,
        elevation: f32,
    ) -> Layer {
        Layer {
            name: name.to_string(),
            x,
            y,
            width,
            height,
            z,
            elevation,
        }
    }

    #[test]
    fn parses_two_layers() {
        let layers = parse(
            "View#root x=0 y=0 w=100 h=50 z=2 elevation=4dp\n\
             View#child x=10 y=5 w=20 h=20 z=3 elevation=8dp",
        );
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0], layer("root", 0.0, 0.0, 100.0, 50.0, 2, 4.0));
        assert_eq!(layers[1], layer("child", 10.0, 5.0, 20.0, 20.0, 3, 8.0));
    }

    #[test]
    fn field_order_does_not_matter() {
        let layers = parse("View#child elevation=8dp h=20 z=3 w=20 y=5 x=10");
        assert_eq!(
            layers,
            vec![layer("child", 10.0, 5.0, 20.0, 20.0, 3, 8.0)]
        );
    }

    #[test]
    fn skips_malformed_lines() {
        let text = "\
View#ok x=0 y=0 w=10 h=10 z=1 elevation=0dp
View#missing x=0 y=0 w=10 h=10 z=1
View#bad-number x=oops y=0 w=10 h=10 z=1 elevation=0dp
View#negative x=0 y=0 w=-1 h=10 z=1 elevation=0dp
View#bad-z x=0 y=0 w=10 h=10 z=-1 elevation=0dp
not a layer";
        let layers = parse(text);
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].name, "ok");
    }

    #[test]
    fn overlap_needs_positive_area() {
        let a = layer("a", 0.0, 0.0, 10.0, 10.0, 0, 0.0);
        let inside = layer("inside", 5.0, 5.0, 10.0, 10.0, 0, 0.0);
        let edge = layer("edge", 10.0, 0.0, 10.0, 10.0, 0, 0.0);
        let corner = layer("corner", 10.0, 10.0, 10.0, 10.0, 0, 0.0);
        let zero = layer("zero", 5.0, 5.0, 0.0, 10.0, 0, 0.0);
        assert!(overlap(&a, &inside));
        assert!(!overlap(&a, &edge));
        assert!(!overlap(&a, &corner));
        assert!(!overlap(&a, &zero));
    }

    #[test]
    fn stacks_by_elevation_then_z() {
        let layers = vec![
            layer("low", 0.0, 0.0, 1.0, 1.0, 1, 4.0),
            layer("high", 0.0, 0.0, 1.0, 1.0, 0, 8.0),
            layer("same-elevation", 0.0, 0.0, 1.0, 1.0, 2, 4.0),
        ];
        let names: Vec<&str> = stacked(&layers)
            .into_iter()
            .map(|layer| layer.name.as_str())
            .collect();
        assert_eq!(names, vec!["high", "same-elevation", "low"]);
    }

    #[test]
    fn hit_tests_top_down() {
        let layers = vec![
            layer("bottom", 0.0, 0.0, 100.0, 100.0, 1, 0.0),
            layer("middle", 0.0, 0.0, 50.0, 50.0, 2, 5.0),
            layer("top", 0.0, 0.0, 25.0, 25.0, 0, 10.0),
            layer("away", 200.0, 200.0, 10.0, 10.0, 9, 20.0),
        ];
        let names: Vec<&str> = overlapping_at(&layers, 10.0, 10.0)
            .into_iter()
            .map(|layer| layer.name.as_str())
            .collect();
        assert_eq!(names, vec!["top", "middle", "bottom"]);
    }

    #[test]
    fn counts_overlapping_neighbours() {
        let layers = vec![
            layer("a", 0.0, 0.0, 10.0, 10.0, 0, 0.0),
            layer("b", 5.0, 5.0, 5.0, 10.0, 0, 0.0),
            layer("c", 6.0, 6.0, 2.0, 2.0, 0, 0.0),
            layer("edge", 10.0, 0.0, 10.0, 10.0, 0, 0.0),
        ];
        assert_eq!(depth(&layers, 0), 2); // b and c overlap a; edge only touches
        assert_eq!(depth(&layers, 1), 2); // a and c
        assert_eq!(depth(&layers, 2), 2); // a and b
        assert_eq!(depth(&layers, 3), 0);
        assert_eq!(depth(&layers, 99), 0);
    }

    #[test]
    fn summarises_count_and_deepest_overlap() {
        let layers = vec![
            layer("a", 0.0, 0.0, 10.0, 10.0, 0, 0.0),
            layer("b", 5.0, 5.0, 10.0, 10.0, 0, 0.0),
            layer("c", 6.0, 6.0, 2.0, 2.0, 0, 0.0),
            layer("away", 100.0, 100.0, 1.0, 1.0, 0, 0.0),
        ];
        assert_eq!(summary(&layers), "4 layer(s), deepest overlap 2");
    }

    #[test]
    fn empty_snapshot_is_quiet() {
        let layers = parse("");
        assert!(layers.is_empty());
        assert!(stacked(&layers).is_empty());
        assert!(overlapping_at(&layers, 0.0, 0.0).is_empty());
        assert_eq!(depth(&layers, 0), 0);
        assert_eq!(summary(&layers), "0 layer(s), deepest overlap 0");
        assert_eq!(extent(&layers), None);
    }

    #[test]
    fn extent_frames_every_layer() {
        let layers = vec![
            layer("a", 10.0, 20.0, 30.0, 40.0, 0, 0.0),
            layer("b", -5.0, 25.0, 10.0, 10.0, 0, 0.0),
        ];
        assert_eq!(extent(&layers), Some((-5.0, 20.0, 40.0, 60.0)));
        assert_eq!(area(&layers[0]), 1200.0);
    }

    #[test]
    fn occluder_names_the_covering_layer() {
        let layers = vec![
            layer("hidden", 10.0, 10.0, 20.0, 20.0, 1, 0.0),
            layer("cover", 0.0, 0.0, 100.0, 100.0, 0, 4.0),
            layer("partial", 25.0, 25.0, 50.0, 50.0, 2, 8.0),
        ];
        // The full cover hides `hidden` even though `partial` has higher z.
        assert_eq!(occluder(&layers, &layers[0]).unwrap().name, "cover");
        // Nothing above `cover` covers it completely.
        assert_eq!(occluder(&layers, &layers[1]), None);

        // A lower layer never hides a higher one.
        let below = layer("below", -10.0, -10.0, 200.0, 200.0, 0, 0.0);
        let mut with_below = layers.clone();
        with_below.push(below.clone());
        assert_eq!(occluder(&with_below, &layers[1]), None);
        // The same view does not occlude itself.
        assert_eq!(occluder(&layers, &layers[1].clone()), None);
    }
}
