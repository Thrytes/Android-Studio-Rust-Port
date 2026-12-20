//! Zoomable viewport over a trace timeline.
//!
//! Selecting an event in the trace view widens it by some context, then the
//! user zooms, pans and clamps around neighbouring work. All times are
//! microseconds in a `u64`, matching trace timestamps elsewhere in the port.
//! Arithmetic saturates instead of wrapping: a viewport at the edge of a long
//! trace must stay usable, not flip to zero.

/// A visible span on the trace timeline, in microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewport {
    pub start_us: u64,
    pub end_us: u64,
}

/// Width in microseconds, saturating for an inverted viewport.
fn span_width(viewport: &Viewport) -> u64 {
    viewport.end_us.saturating_sub(viewport.start_us)
}

/// Build a viewport that is never empty.
///
/// An empty span has no pixels to draw and no meaningful zoom centre, so a
/// degenerate input grows by 1 us. At the `u64` ceiling there is no room to
/// grow upward, so the span is widened downward instead.
fn span(start: u64, end: u64) -> Viewport {
    if end > start {
        Viewport {
            start_us: start,
            end_us: end,
        }
    } else if start == u64::MAX {
        Viewport {
            start_us: start - 1,
            end_us: start,
        }
    } else {
        Viewport {
            start_us: start,
            end_us: start + 1,
        }
    }
}

/// Widen an event by `context` times its own duration on each side.
///
/// This is the double-click zoom: the event stays in the middle and enough
/// neighbouring work is pulled in to give it context. A negative or NaN
/// context widens by nothing because the float-to-int cast saturates.
pub fn zoom_to(event_start: u64, event_end: u64, context: f32) -> Viewport {
    // Callers can hand the edges over in either order; normalise first so the
    // duration is never a wrapped negative number.
    let (start, end) = if event_start <= event_end {
        (event_start, event_end)
    } else {
        (event_end, event_start)
    };
    let pad = ((end - start) as f64 * context as f64).round() as u64;
    span(start.saturating_sub(pad), end.saturating_add(pad))
}

/// Scale the viewport around `center`: `factor < 1` zooms in, `> 1` zooms out.
///
/// The anchor keeps its proportional position in the span, so zooming feels
/// like it grows or shrinks out of the point under the cursor. The result is
/// at least 1 us wide; a fractional factor can never collapse it to nothing.
pub fn zoom(viewport: &Viewport, factor: f32, center: u64) -> Viewport {
    let old_width = span_width(viewport);
    // `as u64` saturates, so NaN, negative and tiny factors all land on the
    // 1 us floor instead of wrapping around.
    let new_width = ((old_width as f64) * (factor as f64)).round() as u64;
    let new_width = new_width.max(1);
    // Where the anchor sits in the old span; anchors outside it clamp to an
    // edge, which reads as "zoom from the boundary".
    let offset = center.saturating_sub(viewport.start_us).min(old_width);
    let ratio = if old_width == 0 {
        0.5
    } else {
        offset as f64 / old_width as f64
    };
    let before = (ratio * new_width as f64).round() as u64;
    let start = center.saturating_sub(before);
    span(start, start.saturating_add(new_width))
}

/// Slide the viewport by `delta_us`, keeping its width.
///
/// Deltas saturate at both ends of the timeline: a pan past zero stops at
/// zero, and a pan past the `u64` ceiling stops there with the width intact.
pub fn pan(viewport: &Viewport, delta_us: i64) -> Viewport {
    let width = span_width(viewport);
    if delta_us >= 0 {
        // Move the end first so hitting the ceiling shortens nothing: the
        // start is derived back from the clamped end.
        let end = viewport.end_us.saturating_add(delta_us as u64);
        Viewport {
            start_us: end.saturating_sub(width),
            end_us: end,
        }
    } else {
        let start = viewport.start_us.saturating_sub(delta_us.unsigned_abs());
        Viewport {
            start_us: start,
            end_us: start.saturating_add(width),
        }
    }
}

/// Keep the viewport inside `[0, total]`, preserving its width when possible.
///
/// Only a viewport wider than the trace loses width: it becomes the whole
/// trace. A zero-length trace can only show the single point at zero.
pub fn clamp(viewport: &Viewport, total: u64) -> Viewport {
    if total == 0 {
        return Viewport {
            start_us: 0,
            end_us: 0,
        };
    }
    let width = span_width(viewport);
    if width >= total {
        return Viewport {
            start_us: 0,
            end_us: total,
        };
    }
    let start = viewport.start_us.min(total - width);
    Viewport {
        start_us: start,
        end_us: start + width,
    }
}

/// Fraction of the trace currently on screen, rounded to 2 decimals.
///
/// The UI shows this as a percentage, so more precision is noise. An empty
/// trace has nothing visible, and an unclamped viewport can overhang the
/// trace, so the result is capped at 1.
pub fn visible_ratio(viewport: &Viewport, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    let ratio = (span_width(viewport) as f32 / total as f32).clamp(0.0, 1.0);
    (ratio * 100.0).round() / 100.0
}

/// `12.5 ms - 30.0 ms`, one decimal in the largest unit that fits.
pub fn display(viewport: &Viewport) -> String {
    format!(
        "{} - {}",
        format_time(viewport.start_us),
        format_time(viewport.end_us)
    )
}

/// Format one timestamp with a single decimal and the largest fitting unit.
fn format_time(us: u64) -> String {
    if us < 1_000 {
        format!("{:.1} µs", us as f64)
    } else if us < 1_000_000 {
        format!("{:.1} ms", us as f64 / 1_000.0)
    } else {
        format!("{:.1} s", us as f64 / 1_000_000.0)
    }
}

/// Whether `timestamp` is inside the viewport, edges included.
///
/// Both edges count: a marker exactly on the boundary is still drawn on
/// screen, so selection should agree with what the user sees.
pub fn contains(viewport: &Viewport, timestamp: u64) -> bool {
    timestamp >= viewport.start_us && timestamp <= viewport.end_us
}

/// One named event on the trace timeline, in microseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub start_us: u64,
    pub end_us: u64,
    pub name: String,
}

/// Parse `start end name` lines (decimal microseconds) into events.
///
/// Rows are sorted by `(start, end, name)` so neighbours are in timeline
/// order, and malformed rows (headers, missing fields, reversed spans) are
/// skipped instead of dropping the rest of the capture.
pub fn parse_events(text: &str) -> Vec<Event> {
    let mut events: Vec<Event> = text
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let start_us = parts.next()?.parse().ok()?;
            let end_us = parts.next()?.parse().ok()?;
            let name = parts.collect::<Vec<_>>().join(" ");
            if name.is_empty() || end_us < start_us {
                return None;
            }
            Some(Event {
                start_us,
                end_us,
                name,
            })
        })
        .collect();
    events.sort_by(|left, right| {
        left.start_us
            .cmp(&right.start_us)
            .then_with(|| left.end_us.cmp(&right.end_us))
            .then_with(|| left.name.cmp(&right.name))
    });
    events
}

/// Events intersecting `viewport`, edges included, in timeline order.
///
/// This is the "neighbouring work" a zoomed span should show: an event that
/// merely touches the edge is still partly on screen.
pub fn neighbors<'a>(events: &'a [Event], viewport: &Viewport) -> Vec<&'a Event> {
    events
        .iter()
        .filter(|event| event.start_us <= viewport.end_us && event.end_us >= viewport.start_us)
        .collect()
}

/// Focus the event at `index`: widen it by `context`, clamp to the trace and
/// list the events still visible.
///
/// This is the workflow behind a double-click on a span. `None` means the
/// index is out of range. `total` should cover the capture: a span outside it
/// can be clamped away from the event, exactly like the viewport does.
pub fn focus<'a>(
    events: &'a [Event],
    index: usize,
    context: f32,
    total: u64,
) -> Option<(Viewport, Vec<&'a Event>)> {
    let event = events.get(index)?;
    let viewport = clamp(&zoom_to(event.start_us, event.end_us, context), total);
    let visible = neighbors(events, &viewport);
    Some((viewport, visible))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_to_widens_by_context_on_each_side() {
        assert_eq!(
            zoom_to(10_000, 20_000, 0.5),
            Viewport {
                start_us: 5_000,
                end_us: 25_000
            }
        );
        // Rounding: 2001 us * 0.5 = 1000.5 pads to 1001.
        assert_eq!(
            zoom_to(1_000, 3_001, 0.5),
            Viewport {
                start_us: 0,
                end_us: 4_002
            }
        );
        // No context leaves the event exactly as selected.
        assert_eq!(
            zoom_to(10, 20, 0.0),
            Viewport {
                start_us: 10,
                end_us: 20
            }
        );
        // Reversed edges are normalised rather than treated as negative.
        assert_eq!(
            zoom_to(20, 10, 0.0),
            Viewport {
                start_us: 10,
                end_us: 20
            }
        );
    }

    #[test]
    fn zoom_to_zero_width_event_gets_one_us() {
        assert_eq!(
            zoom_to(500, 500, 1.0),
            Viewport {
                start_us: 500,
                end_us: 501
            }
        );
        // At the ceiling the span widens downward instead of overflowing.
        assert_eq!(
            zoom_to(u64::MAX, u64::MAX, 0.0),
            Viewport {
                start_us: u64::MAX - 1,
                end_us: u64::MAX
            }
        );
    }

    #[test]
    fn zoom_in_halves_width_around_center() {
        let view = Viewport {
            start_us: 0,
            end_us: 1_000,
        };
        assert_eq!(
            zoom(&view, 0.5, 500),
            Viewport {
                start_us: 250,
                end_us: 750
            }
        );
    }

    #[test]
    fn zoom_out_doubles_width_around_center() {
        let view = Viewport {
            start_us: 250,
            end_us: 750,
        };
        assert_eq!(
            zoom(&view, 2.0, 500),
            Viewport {
                start_us: 0,
                end_us: 1_000
            }
        );
    }

    #[test]
    fn zoom_keeps_center_proportional() {
        let view = Viewport {
            start_us: 0,
            end_us: 400,
        };
        let zoomed = zoom(&view, 0.5, 100);
        assert_eq!(
            zoomed,
            Viewport {
                start_us: 50,
                end_us: 250
            }
        );
        // 100 was a quarter into the old span and is still a quarter in.
        let offset = 100 - zoomed.start_us;
        assert_eq!(offset * 4, span_width(&zoomed));
        // Factor 1 is the identity for a center inside the span.
        assert_eq!(zoom(&view, 1.0, 100), view);
        // A tiny factor cannot collapse below the 1 us floor.
        let floor = zoom(
            &Viewport {
                start_us: 10,
                end_us: 11,
            },
            0.1,
            10,
        );
        assert_eq!(
            floor,
            Viewport {
                start_us: 10,
                end_us: 11
            }
        );
    }

    #[test]
    fn pan_shifts_both_edges() {
        let view = Viewport {
            start_us: 100,
            end_us: 200,
        };
        assert_eq!(
            pan(&view, 50),
            Viewport {
                start_us: 150,
                end_us: 250
            }
        );
        assert_eq!(
            pan(&view, -50),
            Viewport {
                start_us: 50,
                end_us: 150
            }
        );
        // Panning back to zero keeps the width.
        assert_eq!(
            pan(&view, -1_000),
            Viewport {
                start_us: 0,
                end_us: 100
            }
        );
    }

    #[test]
    fn pan_saturates_at_both_ends() {
        let view = Viewport {
            start_us: 100,
            end_us: 200,
        };
        assert_eq!(
            pan(&view, i64::MIN),
            Viewport {
                start_us: 0,
                end_us: 100
            }
        );
        // At the ceiling the end sticks and the start follows, so width stays.
        let top = Viewport {
            start_us: u64::MAX - 100,
            end_us: u64::MAX - 50,
        };
        assert_eq!(
            pan(&top, i64::MAX),
            Viewport {
                start_us: u64::MAX - 50,
                end_us: u64::MAX
            }
        );
    }

    #[test]
    fn clamp_keeps_viewport_inside_trace() {
        assert_eq!(
            clamp(
                &Viewport {
                    start_us: 100,
                    end_us: 200
                },
                1_000
            ),
            Viewport {
                start_us: 100,
                end_us: 200
            }
        );
        // Overhanging the right edge slides the span back, width intact.
        assert_eq!(
            clamp(
                &Viewport {
                    start_us: 950,
                    end_us: 1_050
                },
                1_000
            ),
            Viewport {
                start_us: 900,
                end_us: 1_000
            }
        );
        // Zero-length trace can only show the point at zero.
        assert_eq!(
            clamp(
                &Viewport {
                    start_us: 10,
                    end_us: 20
                },
                0
            ),
            Viewport {
                start_us: 0,
                end_us: 0
            }
        );
    }

    #[test]
    fn clamp_to_smaller_total_uses_whole_trace() {
        assert_eq!(
            clamp(
                &Viewport {
                    start_us: 100,
                    end_us: 500
                },
                300
            ),
            Viewport {
                start_us: 0,
                end_us: 300
            }
        );
        // Exactly as wide as the trace is still the whole trace.
        assert_eq!(
            clamp(
                &Viewport {
                    start_us: 100,
                    end_us: 400
                },
                300
            ),
            Viewport {
                start_us: 0,
                end_us: 300
            }
        );
    }

    #[test]
    fn visible_ratio_is_two_decimals() {
        assert_eq!(
            visible_ratio(
                &Viewport {
                    start_us: 0,
                    end_us: 250
                },
                1_000
            ),
            0.25
        );
        assert_eq!(
            visible_ratio(
                &Viewport {
                    start_us: 0,
                    end_us: 333
                },
                1_000
            ),
            0.33
        );
        assert_eq!(
            visible_ratio(
                &Viewport {
                    start_us: 0,
                    end_us: 1_000
                },
                1_000
            ),
            1.0
        );
        // An overhanging viewport never reports more than everything.
        assert_eq!(
            visible_ratio(
                &Viewport {
                    start_us: 0,
                    end_us: 2_000
                },
                1_000
            ),
            1.0
        );
        assert_eq!(
            visible_ratio(
                &Viewport {
                    start_us: 0,
                    end_us: 250
                },
                0
            ),
            0.0
        );
    }

    #[test]
    fn display_uses_shortest_readable_unit() {
        assert_eq!(
            display(&Viewport {
                start_us: 12_500,
                end_us: 30_000
            }),
            "12.5 ms - 30.0 ms"
        );
        assert_eq!(
            display(&Viewport {
                start_us: 500,
                end_us: 1_500
            }),
            "500.0 µs - 1.5 ms"
        );
        assert_eq!(
            display(&Viewport {
                start_us: 2_000_000,
                end_us: 3_500_000
            }),
            "2.0 s - 3.5 s"
        );
    }

    #[test]
    fn contains_includes_both_edges() {
        let view = Viewport {
            start_us: 100,
            end_us: 200,
        };
        assert!(contains(&view, 100));
        assert!(contains(&view, 150));
        assert!(contains(&view, 200));
        assert!(!contains(&view, 99));
        assert!(!contains(&view, 201));
    }

    #[test]
    fn parse_events_sorts_and_skips_junk() {
        let events = parse_events("200 250 b\n100 120 a\n500 600 c\njunk\n300 400\n100 120 a\n");
        let names: Vec<&str> = events.iter().map(|event| event.name.as_str()).collect();
        // Duplicate rows are kept (a trace can contain the same name twice);
        // junk and rows without a name are skipped.
        assert_eq!(names, vec!["a", "a", "b", "c"]);
        assert!(parse_events("").is_empty());
        // A reversed span is not an event.
        assert!(parse_events("20 10 bad\n").is_empty());
    }

    #[test]
    fn neighbors_include_touching_edges() {
        let events = parse_events("100 200 a\n250 300 b\n350 400 c\n");
        let view = Viewport {
            start_us: 200,
            end_us: 350,
        };
        let names: Vec<&str> = neighbors(&events, &view)
            .iter()
            .map(|event| event.name.as_str())
            .collect();
        // `a` ends and `c` starts exactly on the edges: both are still visible.
        assert_eq!(names, vec!["a", "b", "c"]);
        let inside = Viewport {
            start_us: 201,
            end_us: 349,
        };
        let names: Vec<&str> = neighbors(&events, &inside)
            .iter()
            .map(|event| event.name.as_str())
            .collect();
        assert_eq!(names, vec!["b"]);
    }

    #[test]
    fn focus_widens_clamps_and_lists_neighbors() {
        let events = parse_events("100 200 a\n250 300 b\n500 600 c\n");
        let (view, visible) = focus(&events, 1, 1.0, 1_000).expect("index in range");
        assert_eq!(
            view,
            Viewport {
                start_us: 200,
                end_us: 350
            }
        );
        let names: Vec<&str> = visible.iter().map(|event| event.name.as_str()).collect();
        assert_eq!(names, vec!["a", "b"]);
        // Clamped to the trace: the span slides back but keeps its width.
        let (view, visible) = focus(&events, 1, 0.0, 100).expect("index in range");
        assert_eq!(
            view,
            Viewport {
                start_us: 50,
                end_us: 100
            }
        );
        assert!(!visible.is_empty(), "neighbours of the clamped span");
        assert_eq!(focus(&events, 3, 1.0, 1_000), None);
    }
}
