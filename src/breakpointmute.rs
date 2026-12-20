//! Mute-all for debugger breakpoints.
//!
//! Muting temporarily suppresses stops without losing any breakpoint: every
//! breakpoint keeps its `enabled` flag, so unmuting restores exactly the ones
//! that were enabled. A muted breakpoint still appears in the list and can be
//! toggled like any other.

/// One breakpoint as shown in the debugger list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Breakpoint {
    pub id: u32,
    pub path: String,
    pub line: usize,
    pub enabled: bool,
    pub muted: bool,
}

/// Mute every breakpoint, keeping each `enabled` flag.
///
/// Why: `enabled` records the user's intent; muting is temporary and must not
/// lose it, otherwise unmuting could not restore the same set.
pub fn mute_all(breakpoints: &[Breakpoint]) -> Vec<Breakpoint> {
    breakpoints
        .iter()
        .map(|breakpoint| Breakpoint {
            muted: true,
            ..breakpoint.clone()
        })
        .collect()
}

/// Unmute the breakpoints that are enabled.
///
/// Disabled breakpoints keep their mute: they cannot stop anyway, and clearing
/// it would make a later re-enable start stopping without the user asking.
pub fn unmute_all(breakpoints: &[Breakpoint]) -> Vec<Breakpoint> {
    breakpoints
        .iter()
        .map(|breakpoint| {
            let mut restored = breakpoint.clone();
            if restored.enabled {
                restored.muted = false;
            }
            restored
        })
        .collect()
}

/// True when every breakpoint is muted; an empty list is not "muted".
///
/// Why: with nothing to stop at there is nothing to suppress, so the empty case
/// reports false and callers do not show a misleading mute state.
pub fn is_muted(breakpoints: &[Breakpoint]) -> bool {
    !breakpoints.is_empty() && breakpoints.iter().all(|breakpoint| breakpoint.muted)
}

/// Breakpoints that can actually stop execution: enabled and not muted.
pub fn active(breakpoints: &[Breakpoint]) -> Vec<&Breakpoint> {
    breakpoints
        .iter()
        .filter(|breakpoint| breakpoint.enabled && !breakpoint.muted)
        .collect()
}

/// Flip the `enabled` flag of every breakpoint with `id`.
///
/// Ids are normally unique; flipping every match keeps duplicates consistent
/// instead of toggling an arbitrary one.
pub fn toggle_enabled(breakpoints: &[Breakpoint], id: u32) -> Vec<Breakpoint> {
    breakpoints
        .iter()
        .map(|breakpoint| {
            let mut toggled = breakpoint.clone();
            if toggled.id == id {
                toggled.enabled = !toggled.enabled;
            }
            toggled
        })
        .collect()
}

/// Flip the `muted` flag of every breakpoint with `id`.
pub fn toggle_muted(breakpoints: &[Breakpoint], id: u32) -> Vec<Breakpoint> {
    breakpoints
        .iter()
        .map(|breakpoint| {
            let mut toggled = breakpoint.clone();
            if toggled.id == id {
                toggled.muted = !toggled.muted;
            }
            toggled
        })
        .collect()
}

/// Mute state captured before a global mute.
///
/// [`unmute_all`] clears the mute of every enabled breakpoint, which loses a
/// per-breakpoint mute the user had set on purpose. Keeping the ids and flags
/// lets [`restore`] put exactly those back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MuteSnapshot {
    states: Vec<(u32, bool)>,
}

impl MuteSnapshot {
    /// Ids that were muted when the snapshot was taken.
    pub fn muted_ids(&self) -> Vec<u32> {
        self.states
            .iter()
            .filter(|(_, muted)| *muted)
            .map(|(id, _)| *id)
            .collect()
    }
}

/// Mute every breakpoint and return the previous mute state with the result.
pub fn mute_all_snapshot(breakpoints: &[Breakpoint]) -> (Vec<Breakpoint>, MuteSnapshot) {
    let snapshot = MuteSnapshot {
        states: breakpoints
            .iter()
            .map(|breakpoint| (breakpoint.id, breakpoint.muted))
            .collect(),
    };
    (mute_all(breakpoints), snapshot)
}

/// Restore the mute state captured by [`mute_all_snapshot`].
///
/// Every breakpoint that existed at capture time returns to exactly its
/// previous flag, enabled or not. A breakpoint added since is left alone.
pub fn restore(breakpoints: &[Breakpoint], snapshot: &MuteSnapshot) -> Vec<Breakpoint> {
    breakpoints
        .iter()
        .map(|breakpoint| {
            let mut restored = breakpoint.clone();
            if let Some((_, was_muted)) = snapshot
                .states
                .iter()
                .find(|(id, _)| *id == restored.id)
            {
                restored.muted = *was_muted;
            }
            restored
        })
        .collect()
}

/// One-line count for the breakpoints list, e.g.
/// `5 breakpoint(s): 3 active, 1 muted, 1 disabled`.
///
/// The three buckets do not overlap: `muted` counts only enabled breakpoints,
/// because a disabled one is already reported as disabled.
pub fn summary(breakpoints: &[Breakpoint]) -> String {
    let active = breakpoints
        .iter()
        .filter(|breakpoint| breakpoint.enabled && !breakpoint.muted)
        .count();
    let muted = breakpoints
        .iter()
        .filter(|breakpoint| breakpoint.enabled && breakpoint.muted)
        .count();
    let disabled = breakpoints
        .iter()
        .filter(|breakpoint| !breakpoint.enabled)
        .count();
    format!(
        "{} breakpoint(s): {} active, {} muted, {} disabled",
        breakpoints.len(),
        active,
        muted,
        disabled
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bp(id: u32, enabled: bool, muted: bool) -> Breakpoint {
        Breakpoint {
            id,
            path: format!("Main{id}.kt"),
            line: id as usize,
            enabled,
            muted,
        }
    }

    #[test]
    fn mute_all_keeps_enabled() {
        let source = vec![bp(1, true, false), bp(2, false, false), bp(3, true, true)];
        let muted = mute_all(&source);
        assert!(muted.iter().all(|breakpoint| breakpoint.muted));
        let enabled: Vec<bool> = muted
            .iter()
            .map(|breakpoint| breakpoint.enabled)
            .collect();
        assert_eq!(enabled, vec![true, false, true]);
    }

    #[test]
    fn mute_is_idempotent() {
        let once = mute_all(&[bp(1, true, false), bp(2, false, false)]);
        let twice = mute_all(&once);
        assert_eq!(once, twice);
    }

    #[test]
    fn unmute_restores_enabled() {
        let source = vec![bp(1, true, false), bp(2, false, false), bp(3, false, true)];
        let restored = unmute_all(&mute_all(&source));
        assert!(!restored[0].muted);
        // Disabled breakpoints stay muted; they were never live.
        assert!(restored[1].muted);
        assert!(restored[2].muted);
    }

    #[test]
    fn is_muted_only_when_all_muted() {
        assert!(is_muted(&[bp(1, true, true), bp(2, false, true)]));
        assert!(!is_muted(&[bp(1, true, true), bp(2, true, false)]));
    }

    #[test]
    fn is_muted_empty_is_false() {
        assert!(!is_muted(&[]));
    }

    #[test]
    fn active_filters_enabled_and_unmuted() {
        let all = vec![bp(1, true, false), bp(2, true, true), bp(3, false, false)];
        let ids: Vec<u32> = active(&all).into_iter().map(|entry| entry.id).collect();
        assert_eq!(ids, vec![1]);
    }

    #[test]
    fn toggles_one_id() {
        let toggled = toggle_enabled(&[bp(1, true, false), bp(2, false, false)], 2);
        assert_eq!(toggled[0], bp(1, true, false));
        assert!(toggled[1].enabled);
        // Toggling back returns the original state.
        assert_eq!(
            toggle_enabled(&toggled, 2),
            vec![bp(1, true, false), bp(2, false, false)]
        );
    }

    #[test]
    fn summary_counts_buckets() {
        let all = vec![
            bp(1, true, false),
            bp(2, true, false),
            bp(3, true, false),
            bp(4, true, true),
            bp(5, false, false),
        ];
        assert_eq!(
            summary(&all),
            "5 breakpoint(s): 3 active, 1 muted, 1 disabled"
        );
    }

    #[test]
    fn toggle_muted_flips_one_id() {
        let toggled = toggle_muted(&[bp(1, true, false), bp(2, true, true)], 2);
        assert_eq!(toggled, vec![bp(1, true, false), bp(2, true, false)]);
        assert_eq!(
            toggle_muted(&toggled, 2),
            vec![bp(1, true, false), bp(2, true, true)]
        );
    }

    #[test]
    fn snapshot_restores_a_per_breakpoint_mute() {
        let source = vec![bp(1, true, false), bp(2, true, true), bp(3, false, false)];
        let (muted, snapshot) = mute_all_snapshot(&source);
        assert_eq!(snapshot.muted_ids(), vec![2]);
        assert!(muted.iter().all(|breakpoint| breakpoint.muted));

        let restored = restore(&muted, &snapshot);
        assert!(!restored[0].muted);
        // The breakpoint the user had muted on purpose stays muted.
        assert!(restored[1].muted);
        // A disabled one returns to its own previous flag too.
        assert!(!restored[2].muted);
    }

    #[test]
    fn snapshot_restore_keeps_new_breakpoints_as_they_are() {
        let (muted, snapshot) = mute_all_snapshot(&[bp(1, true, false)]);
        let with_new = [muted, vec![bp(9, true, true)]].concat();
        let restored = restore(&with_new, &snapshot);
        assert!(!restored[0].muted);
        // Not in the snapshot, so its own mute flag is left alone.
        assert!(restored[1].muted);
    }
}
