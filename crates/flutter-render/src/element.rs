//! Element tree, identity-based reconciliation, dirty rebuild queue, and `AppHost`.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::rc::Rc;

use crate::canvas::Framebuffer;
use crate::color::Color;
use crate::geometry::{Rect, Size};
use crate::layout::{self, LayoutNode, LayoutState, PaintData};
use crate::renderer;
use crate::widget::{
    ActionQueue, Axis, BuildContext, ButtonCallback, ElementId, Key, State, TextCallback,
    ThemeData, Widget,
};

const MAX_ACTION_FLUSH_ITERATIONS: usize = 64;

/// A mounted node in the element tree.
///
/// `StatefulElement` nodes keep `state: Some(Box<dyn State>)` alive across
/// rebuilds as long as `(widget_type, key)` matches.
pub struct ElementNode {
    pub id: ElementId,
    pub widget_type: &'static str,
    pub key: Option<Key>,
    pub widget: Widget,
    pub state: Option<Box<dyn State>>,
    pub children: Vec<ElementNode>,
    pub dirty: bool,
    pub rebuild_count: u64,
}

impl fmt::Debug for ElementNode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ElementNode")
            .field("id", &self.id)
            .field("widget_type", &self.widget_type)
            .field("key", &self.key)
            .field("has_state", &self.state.is_some())
            .field("dirty", &self.dirty)
            .field("rebuild_count", &self.rebuild_count)
            .field("children", &self.children.len())
            .finish()
    }
}

impl ElementNode {
    /// Downcasts this element's owned `State` (if any) to `S`.
    pub fn state_as<S: State>(&self) -> Option<&S> {
        self.state.as_deref().and_then(|s| s.as_any().downcast_ref::<S>())
    }

    /// Mutably downcasts this element's owned `State` (if any) to `S`.
    pub fn state_as_mut<S: State>(&mut self) -> Option<&mut S> {
        self.state.as_deref_mut().and_then(|s| s.as_any_mut().downcast_mut::<S>())
    }

    /// Returns `true` if `new_widget` has the same `(widget_type, key)` identity.
    pub fn can_update(&self, new_widget: &Widget) -> bool {
        self.widget_type == new_widget.widget_type() && self.key.as_ref() == new_widget.key()
    }
}

/// Serializable, read-only snapshot of a mounted widget/element tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidgetSnapshot {
    pub element_id: ElementId,
    pub widget_type: &'static str,
    pub key: Option<String>,
    pub label: Option<String>,
    pub rebuild_count: u64,
    pub children: Vec<WidgetSnapshot>,
}

impl WidgetSnapshot {
    /// Formats this snapshot as an indented multi-line tree string.
    pub fn to_pretty_string(&self) -> String {
        let mut out = String::new();
        self.write_indented(&mut out, 0);
        out
    }

    fn write_indented(&self, out: &mut String, depth: usize) {
        for _ in 0..depth {
            out.push_str("  ");
        }
        out.push_str(self.widget_type);
        if let Some(ref k) = self.key {
            out.push_str(&format!("[key={k}]"));
        }
        if let Some(ref lbl) = self.label {
            out.push_str(&format!("(\"{lbl}\")"));
        }
        out.push_str(&format!(" #{}", self.element_id.0));
        if self.rebuild_count > 0 {
            out.push_str(&format!(" [rebuilds={}]", self.rebuild_count));
        }
        out.push('\n');
        for child in &self.children {
            child.write_indented(out, depth + 1);
        }
    }
}

/// Owns a mounted element tree, handles state updates, dirty rebuilds, layout,
/// hit-testing, scrolling, text input focus, and rendering.
pub struct AppHost {
    root: Option<ElementNode>,
    next_id: u64,
    viewport: Size,
    theme: ThemeData,
    dirty_queue: VecDeque<ElementId>,
    pending_actions: ActionQueue,
    total_rebuilds: u64,
    last_layout: Option<LayoutNode>,
    scroll_offsets: HashMap<ElementId, f32>,
    text_values: HashMap<ElementId, String>,
    focused_id: Option<ElementId>,
}

impl AppHost {
    /// Mounts `root_widget` inside a viewport of `width x height` pixels and
    /// performs the initial layout pass.
    pub fn new(root_widget: Widget, width: u32, height: u32) -> Self {
        let mut host = Self {
            root: None,
            next_id: 1,
            viewport: Size::new(width as f32, height as f32),
            theme: ThemeData::default(),
            dirty_queue: VecDeque::new(),
            pending_actions: Rc::new(RefCell::new(Vec::new())),
            total_rebuilds: 0,
            last_layout: None,
            scroll_offsets: HashMap::new(),
            text_values: HashMap::new(),
            focused_id: None,
        };
        host.mount(root_widget);
        host
    }

    pub fn with_theme(mut self, theme: ThemeData) -> Self {
        self.theme = theme;
        if self.root.is_some() {
            let root_ctx = self.root_context();
            let dirty_all = collect_all_stateful_and_stateless_ids(self.root.as_ref());
            let _ = root_ctx;
            for id in dirty_all {
                self.mark_dirty(id);
            }
            self.rebuild_dirty();
            self.layout();
        }
        self
    }

    #[inline]
    pub fn viewport(&self) -> Size {
        self.viewport
    }

    #[inline]
    pub fn theme(&self) -> ThemeData {
        self.theme
    }

    #[inline]
    pub fn rebuild_count(&self) -> u64 {
        self.total_rebuilds
    }

    #[inline]
    pub fn root_element(&self) -> Option<&ElementNode> {
        self.root.as_ref()
    }

    #[inline]
    pub fn last_layout(&self) -> Option<&LayoutNode> {
        self.last_layout.as_ref()
    }

    /// Replaces the root widget, reconciling by `(widget_type, key)` when possible.
    pub fn mount(&mut self, root_widget: Widget) {
        let ctx = self.root_context();
        let next_id = &mut self.next_id;
        let existing = self.root.take();
        self.root = Some(match existing {
            Some(old) if old.can_update(&root_widget) => {
                update_element(old, root_widget, &ctx, next_id)
            }
            Some(mut old) => {
                dispose_subtree(&mut old);
                mount_element(root_widget, &ctx, next_id)
            }
            None => mount_element(root_widget, &ctx, next_id),
        });
        self.dirty_queue.clear();
        self.flush_actions();
        self.sync_interaction_state();
        self.layout();
    }

    /// Updates the viewport size and re-runs layout.
    pub fn set_viewport(&mut self, width: u32, height: u32) {
        self.viewport = Size::new(width as f32, height as f32);
        self.layout();
    }

    /// Marks the element with `id` dirty and enqueues it for rebuild.
    pub fn mark_dirty(&mut self, id: ElementId) {
        if let Some(ref mut root) = self.root {
            if let Some(node) = find_element_mut(root, id) {
                if !node.dirty {
                    node.dirty = true;
                    self.dirty_queue.push_back(id);
                }
            }
        }
    }

    /// Rebuilds all queued dirty elements in FIFO order. Returns the count rebuilt.
    pub fn rebuild_dirty(&mut self) -> usize {
        let mut rebuilt = 0usize;
        while let Some(id) = self.dirty_queue.pop_front() {
            let ctx = self.root_context();
            let next_id = &mut self.next_id;
            if let Some(ref mut root) = self.root {
                if rebuild_element_by_id(root, id, &ctx, next_id) {
                    rebuilt += 1;
                    self.total_rebuilds += 1;
                }
            }
        }
        rebuilt
    }

    /// Drains queued widget actions, invokes `State::on_action`, marks dirty
    /// elements, and rebuilds them. Returns the number of actions that caused state changes.
    pub fn flush_actions(&mut self) -> usize {
        let mut handled = 0usize;
        for _ in 0..MAX_ACTION_FLUSH_ITERATIONS {
            let batch: Vec<(ElementId, String)> = {
                let mut q = self.pending_actions.borrow_mut();
                if q.is_empty() {
                    break;
                }
                q.drain(..).collect()
            };

            for (scope_id, action) in batch {
                let changed = if let Some(ref mut root) = self.root {
                    if let Some(node) = find_element_mut(root, scope_id) {
                        node.state
                            .as_mut()
                            .map(|s| s.on_action(&action))
                            .unwrap_or(false)
                    } else {
                        false
                    }
                } else {
                    false
                };
                if changed {
                    handled += 1;
                    self.mark_dirty(scope_id);
                }
            }

            if !self.dirty_queue.is_empty() {
                self.rebuild_dirty();
            }
        }
        handled
    }

    /// Runs the two-pass `BoxConstraints` layout engine and caches the resulting tree.
    pub fn layout(&mut self) -> &LayoutNode {
        if let Some(ref root) = self.root {
            let state = LayoutState {
                scroll_offsets: Some(&self.scroll_offsets),
                text_values: Some(&self.text_values),
                focused_id: self.focused_id,
            };
            let node = layout::layout_root_with_state(root, self.viewport, &state);
            self.last_layout = Some(node);
        }
        self.last_layout
            .as_ref()
            .expect("AppHost always has a layout after mount")
    }

    /// Flushes pending actions/rebuilds, runs layout, and rasterizes into a framebuffer.
    pub fn render(&mut self, bg: Color) -> Framebuffer {
        self.flush_actions();
        if !self.dirty_queue.is_empty() {
            self.rebuild_dirty();
        }
        let w = self.viewport.width.round().max(0.0) as u32;
        let h = self.viewport.height.round().max(0.0) as u32;
        let mut fb = Framebuffer::new(w, h);
        let layout_tree = self.layout();
        renderer::paint_tree(layout_tree, &mut fb, bg);
        fb
    }

    /// Taps the first `Button` whose `key` or `label` matches `key_or_label`.
    /// Returns `true` if a matching button was found and tapped.
    pub fn tap_button(&mut self, key_or_label: &str) -> bool {
        let cb: Option<ButtonCallback> = self
            .root
            .as_ref()
            .and_then(|root| find_button_callback_by_name(root, key_or_label));
        if let Some(callback) = cb {
            callback();
            self.flush_actions();
            if !self.dirty_queue.is_empty() {
                self.rebuild_dirty();
            }
            self.layout();
            true
        } else {
            false
        }
    }

    /// Hit-tests the current layout tree at framebuffer point `(x, y)` and
    /// activates the topmost `Button` under that coordinate.
    pub fn tap_at(&mut self, x: f32, y: f32) -> bool {
        if self.last_layout.is_none() {
            self.layout();
        }
        let hit_id = self
            .last_layout
            .as_ref()
            .and_then(|tree| hit_test_button(tree, x, y));
        let Some(btn_id) = hit_id else {
            return false;
        };
        let cb = self
            .root
            .as_ref()
            .and_then(|root| find_button_callback_by_id(root, btn_id));
        if let Some(callback) = cb {
            callback();
            self.flush_actions();
            if !self.dirty_queue.is_empty() {
                self.rebuild_dirty();
            }
            self.layout();
            true
        } else {
            false
        }
    }

    /// Returns the resolved framebuffer `Rect` for the first `Button` matching `key_or_label`.
    pub fn find_button_rect(&self, key_or_label: &str) -> Option<Rect> {
        let tree = self.last_layout.as_ref()?;
        find_button_rect_in_layout(tree, key_or_label)
    }

    // -----------------------------------------------------------------------
    // Scrolling viewports
    // -----------------------------------------------------------------------

    /// Scrolls the first matching scroll viewport by `(dx, dy)` along its active axis.
    /// Returns `true` if a scrollable viewport changed offset.
    pub fn scroll_by(&mut self, dx: f32, dy: f32) -> bool {
        if self.last_layout.is_none() {
            self.layout();
        }
        let target = self
            .last_layout
            .as_ref()
            .and_then(|tree| find_first_scroll_viewport(tree, dx, dy));
        let Some((id, current, max_scroll, axis)) = target else {
            return false;
        };
        let delta = match axis {
            Axis::Vertical => dy,
            Axis::Horizontal => dx,
        };
        let next = (current + delta).clamp(0.0, max_scroll.max(0.0));
        if (next - current).abs() <= f32::EPSILON {
            return false;
        }
        self.scroll_offsets.insert(id, next);
        self.layout();
        true
    }

    /// Scrolls the innermost scroll viewport containing `(x, y)` by `dy` along
    /// its scroll axis. Returns `true` if the offset changed.
    pub fn scroll_at(&mut self, x: f32, y: f32, dy: f32) -> bool {
        if self.last_layout.is_none() {
            self.layout();
        }
        let target = self
            .last_layout
            .as_ref()
            .and_then(|tree| hit_test_scroll_viewport(tree, x, y));
        let Some((id, current, max_scroll, _axis)) = target else {
            return false;
        };
        let next = (current + dy).clamp(0.0, max_scroll.max(0.0));
        if (next - current).abs() <= f32::EPSILON {
            return false;
        }
        self.scroll_offsets.insert(id, next);
        self.layout();
        true
    }

    /// Returns the active scroll offset for the scroll viewport matching `key`.
    pub fn scroll_offset_for(&self, key: &str) -> Option<f32> {
        let tree = self.last_layout.as_ref()?;
        find_scroll_info_by_key(tree, key).map(|(_, off, _)| off)
    }

    /// Returns the computed maximum scroll offset for the scroll viewport matching `key`.
    pub fn max_scroll_for(&self, key: &str) -> Option<f32> {
        let tree = self.last_layout.as_ref()?;
        find_scroll_info_by_key(tree, key).map(|(_, _, max)| max)
    }

    /// Returns the visible viewport rectangle for the scroll viewport matching `key`.
    pub fn find_scroll_rect(&self, key: &str) -> Option<Rect> {
        let tree = self.last_layout.as_ref()?;
        find_scroll_info_by_key(tree, key).map(|(r, _, _)| r)
    }

    // -----------------------------------------------------------------------
    // TextField focus & keyboard input
    // -----------------------------------------------------------------------

    /// Returns the `ElementId` of the currently focused `TextField`, if any.
    #[inline]
    pub fn focused_element(&self) -> Option<ElementId> {
        self.focused_id
    }

    /// Returns the current text value of the focused `TextField`, if any.
    pub fn focused_text(&self) -> Option<String> {
        let id = self.focused_id?;
        self.text_values.get(&id).cloned()
    }

    /// Hit-tests `TextField` widgets at `(x, y)` (respecting scroll clipping)
    /// and updates focus accordingly. Returns `true` if a `TextField` gained focus.
    pub fn focus_at(&mut self, x: f32, y: f32) -> bool {
        if self.last_layout.is_none() {
            self.layout();
        }
        let hit = self
            .last_layout
            .as_ref()
            .and_then(|tree| hit_test_text_field(tree, x, y));
        self.focused_id = hit;
        if let Some(id) = hit {
            if !self.text_values.contains_key(&id) {
                if let Some(initial) = self
                    .root
                    .as_ref()
                    .and_then(|r| find_text_field_initial_value(r, id))
                {
                    self.text_values.insert(id, initial);
                }
            }
        }
        self.layout();
        hit.is_some()
    }

    /// Types a character into the currently focused `TextField`.
    /// Handles `'\x08'` as backspace and `'\n'`/`'\r'` as submit.
    pub fn input_char(&mut self, ch: char) -> bool {
        let Some(id) = self.focused_id else {
            return false;
        };
        if ch == '\x08' {
            return self.backspace();
        }
        if ch == '\n' || ch == '\r' {
            return self.submit_focused();
        }
        if ch.is_control() {
            return false;
        }
        let initial = self
            .root
            .as_ref()
            .and_then(|r| find_text_field_initial_value(r, id))
            .unwrap_or_default();
        let entry = self.text_values.entry(id).or_insert(initial);
        entry.push(ch);
        let new_val = entry.clone();

        let cb: Option<TextCallback> = self
            .root
            .as_ref()
            .and_then(|r| find_text_field_on_changed(r, id));
        if let Some(callback) = cb {
            callback(&new_val);
            self.flush_actions();
            if !self.dirty_queue.is_empty() {
                self.rebuild_dirty();
            }
        }
        self.layout();
        true
    }

    /// Removes the last character from the currently focused `TextField`.
    pub fn backspace(&mut self) -> bool {
        let Some(id) = self.focused_id else {
            return false;
        };
        let initial = self
            .root
            .as_ref()
            .and_then(|r| find_text_field_initial_value(r, id))
            .unwrap_or_default();
        let entry = self.text_values.entry(id).or_insert(initial);
        let popped = entry.pop().is_some();
        let new_val = entry.clone();
        if popped {
            let cb: Option<TextCallback> = self
                .root
                .as_ref()
                .and_then(|r| find_text_field_on_changed(r, id));
            if let Some(callback) = cb {
                callback(&new_val);
                self.flush_actions();
                if !self.dirty_queue.is_empty() {
                    self.rebuild_dirty();
                }
            }
            self.layout();
        }
        popped
    }

    /// Invokes `on_submitted` on the currently focused `TextField`, if any.
    pub fn submit_focused(&mut self) -> bool {
        let Some(id) = self.focused_id else {
            return false;
        };
        let val = self
            .text_values
            .get(&id)
            .cloned()
            .or_else(|| {
                self.root
                    .as_ref()
                    .and_then(|r| find_text_field_initial_value(r, id))
            })
            .unwrap_or_default();
        let cb: Option<TextCallback> = self
            .root
            .as_ref()
            .and_then(|r| find_text_field_on_submitted(r, id));
        if let Some(callback) = cb {
            callback(&val);
            self.flush_actions();
            if !self.dirty_queue.is_empty() {
                self.rebuild_dirty();
            }
        }
        self.layout();
        true
    }

    /// Returns the live text value of the first `TextField` matching `key`.
    pub fn text_field_value(&self, key: &str) -> Option<String> {
        let root = self.root.as_ref()?;
        let (id, initial) = find_text_field_by_key(root, key)?;
        Some(self.text_values.get(&id).cloned().unwrap_or(initial))
    }

    /// Returns the resolved bounding rectangle for the first `TextField` matching `key`.
    pub fn find_text_field_rect(&self, key: &str) -> Option<Rect> {
        let tree = self.last_layout.as_ref()?;
        find_text_field_rect_in_layout(tree, key)
    }

    fn sync_interaction_state(&mut self) {
        let mut live_ids = Vec::new();
        let mut initial_focused = None;
        if let Some(ref root) = self.root {
            collect_live_ids_and_focus(root, &mut live_ids, &mut initial_focused);
        }
        self.scroll_offsets.retain(|id, _| live_ids.contains(id));
        self.text_values.retain(|id, _| live_ids.contains(id));
        if let Some(fid) = self.focused_id {
            if !live_ids.contains(&fid) {
                self.focused_id = initial_focused;
            }
        } else {
            self.focused_id = initial_focused;
        }
    }

    /// Finds the first element whose owned state can be downcast to `S`.
    pub fn find_state<S: State>(&self) -> Option<&S> {
        self.root.as_ref().and_then(find_state_in_tree::<S>)
    }

    /// Finds the `ElementId` of the first element whose owned state can be downcast to `S`.
    pub fn find_state_element_id<S: State>(&self) -> Option<ElementId> {
        self.root.as_ref().and_then(find_state_id_in_tree::<S>)
    }

    /// Collects all rendered `Text` widget strings in tree order.
    pub fn collect_texts(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(ref root) = self.root {
            collect_texts_in_tree(root, &mut out);
        }
        out
    }

    /// Produces a read-only structural snapshot of the current element tree.
    pub fn snapshot(&self) -> Option<WidgetSnapshot> {
        self.root.as_ref().map(snapshot_node)
    }

    /// Formats the current element tree snapshot as indented text.
    pub fn snapshot_text(&self) -> String {
        self.snapshot()
            .map(|s| s.to_pretty_string())
            .unwrap_or_default()
    }

    fn root_context(&self) -> BuildContext {
        BuildContext::new(
            self.viewport,
            self.theme,
            ElementId(0),
            Rc::clone(&self.pending_actions),
        )
    }
}

fn alloc_id(next_id: &mut u64) -> ElementId {
    let id = ElementId(*next_id);
    *next_id += 1;
    id
}

fn mount_element(widget: Widget, ctx: &BuildContext, next_id: &mut u64) -> ElementNode {
    let id = alloc_id(next_id);
    let widget_type = widget.widget_type();
    let key = widget.key().cloned();

    match widget {
        Widget::Stateless(ref sw) => {
            let built = sw.build(ctx);
            let child = mount_element(built, ctx, next_id);
            ElementNode {
                id,
                widget_type,
                key,
                widget,
                state: None,
                children: vec![child],
                dirty: false,
                rebuild_count: 0,
            }
        }
        Widget::Stateful(ref sw) => {
            let mut state = sw.create_state();
            state.init_state();
            let scoped_ctx = ctx.with_scope(id);
            let built = state.build(&scoped_ctx);
            let child = mount_element(built, &scoped_ctx, next_id);
            ElementNode {
                id,
                widget_type,
                key,
                widget,
                state: Some(state),
                children: vec![child],
                dirty: false,
                rebuild_count: 0,
            }
        }
        other => {
            let children = other
                .direct_children()
                .into_iter()
                .map(|c| mount_element(c, ctx, next_id))
                .collect();
            ElementNode {
                id,
                widget_type,
                key,
                widget: other,
                state: None,
                children,
                dirty: false,
                rebuild_count: 0,
            }
        }
    }
}

fn update_element(
    mut node: ElementNode,
    new_widget: Widget,
    ctx: &BuildContext,
    next_id: &mut u64,
) -> ElementNode {
    node.widget = new_widget.clone();
    node.dirty = false;
    node.rebuild_count += 1;

    match new_widget {
        Widget::Stateless(ref sw) => {
            let built = sw.build(ctx);
            node.children = reconcile_children(node.children, vec![built], ctx, next_id);
        }
        Widget::Stateful(ref sw) => {
            let scoped_ctx = ctx.with_scope(node.id);
            if let Some(ref mut state) = node.state {
                state.did_update_widget(&**sw);
                let built = state.build(&scoped_ctx);
                node.children =
                    reconcile_children(node.children, vec![built], &scoped_ctx, next_id);
            } else {
                let mut state = sw.create_state();
                state.init_state();
                let built = state.build(&scoped_ctx);
                node.state = Some(state);
                node.children =
                    reconcile_children(node.children, vec![built], &scoped_ctx, next_id);
            }
        }
        other => {
            let new_children = other.direct_children();
            node.children = reconcile_children(node.children, new_children, ctx, next_id);
        }
    }

    node
}

fn reconcile_children(
    old_children: Vec<ElementNode>,
    new_widgets: Vec<Widget>,
    ctx: &BuildContext,
    next_id: &mut u64,
) -> Vec<ElementNode> {
    let mut old_slots: Vec<Option<ElementNode>> = old_children.into_iter().map(Some).collect();
    let mut result = Vec::with_capacity(new_widgets.len());

    for (idx, new_w) in new_widgets.into_iter().enumerate() {
        // Prefer exact key match among remaining old children when the new widget has a key.
        let match_idx = if new_w.key().is_some() {
            old_slots.iter().position(|slot| {
                slot.as_ref()
                    .map(|old| old.can_update(&new_w))
                    .unwrap_or(false)
            })
        } else if idx < old_slots.len()
            && old_slots[idx]
                .as_ref()
                .map(|old| old.can_update(&new_w))
                .unwrap_or(false)
        {
            Some(idx)
        } else {
            None
        };

        if let Some(m) = match_idx {
            let old = old_slots[m].take().expect("matched slot exists");
            result.push(update_element(old, new_w, ctx, next_id));
        } else {
            result.push(mount_element(new_w, ctx, next_id));
        }
    }

    // Dispose any unreferenced old elements.
    for mut leftover in old_slots.into_iter().flatten() {
        dispose_subtree(&mut leftover);
    }

    result
}

fn rebuild_element_by_id(
    node: &mut ElementNode,
    target: ElementId,
    ctx: &BuildContext,
    next_id: &mut u64,
) -> bool {
    if node.id == target {
        node.dirty = false;
        node.rebuild_count += 1;
        match node.widget.clone() {
            Widget::Stateful(_) => {
                let scoped_ctx = ctx.with_scope(node.id);
                if let Some(ref state) = node.state {
                    let built = state.build(&scoped_ctx);
                    let old_children = std::mem::take(&mut node.children);
                    node.children =
                        reconcile_children(old_children, vec![built], &scoped_ctx, next_id);
                }
            }
            Widget::Stateless(sw) => {
                let built = sw.build(ctx);
                let old_children = std::mem::take(&mut node.children);
                node.children = reconcile_children(old_children, vec![built], ctx, next_id);
            }
            _ => {}
        }
        return true;
    }

    let child_ctx = if node.state.is_some() {
        ctx.with_scope(node.id)
    } else {
        ctx.clone()
    };
    for child in &mut node.children {
        if rebuild_element_by_id(child, target, &child_ctx, next_id) {
            return true;
        }
    }
    false
}

fn dispose_subtree(node: &mut ElementNode) {
    for child in &mut node.children {
        dispose_subtree(child);
    }
    if let Some(ref mut state) = node.state {
        state.dispose();
    }
}

fn find_element_mut(node: &mut ElementNode, target: ElementId) -> Option<&mut ElementNode> {
    if node.id == target {
        return Some(node);
    }
    for child in &mut node.children {
        if let Some(found) = find_element_mut(child, target) {
            return Some(found);
        }
    }
    None
}

fn find_button_callback_by_name(node: &ElementNode, target: &str) -> Option<ButtonCallback> {
    if let Widget::Button(ref btn) = node.widget {
        let key_match = btn.key.as_ref().map(|k| k.as_str() == target).unwrap_or(false);
        let label_match = btn.label == target;
        if key_match || label_match {
            return btn.on_pressed.clone();
        }
    }
    for child in &node.children {
        if let Some(cb) = find_button_callback_by_name(child, target) {
            return Some(cb);
        }
    }
    None
}

fn find_button_callback_by_id(node: &ElementNode, target: ElementId) -> Option<ButtonCallback> {
    if node.id == target {
        if let Widget::Button(ref btn) = node.widget {
            return btn.on_pressed.clone();
        }
    }
    for child in &node.children {
        if let Some(cb) = find_button_callback_by_id(child, target) {
            return Some(cb);
        }
    }
    None
}

fn hit_test_button(node: &LayoutNode, x: f32, y: f32) -> Option<ElementId> {
    if let PaintData::ScrollViewport { viewport_rect, .. } = node.paint_data {
        if !viewport_rect.contains(x, y) {
            return None;
        }
    }
    // Check children in reverse paint order so topmost overlapping buttons win.
    for child in node.children.iter().rev() {
        if let Some(hit) = hit_test_button(child, x, y) {
            return Some(hit);
        }
    }
    if matches!(node.paint_data, PaintData::Button { .. }) && node.rect.contains(x, y) {
        Some(node.element_id)
    } else {
        None
    }
}

fn hit_test_text_field(node: &LayoutNode, x: f32, y: f32) -> Option<ElementId> {
    if let PaintData::ScrollViewport { viewport_rect, .. } = node.paint_data {
        if !viewport_rect.contains(x, y) {
            return None;
        }
    }
    for child in node.children.iter().rev() {
        if let Some(hit) = hit_test_text_field(child, x, y) {
            return Some(hit);
        }
    }
    if let PaintData::TextField { box_rect, .. } = node.paint_data {
        if box_rect.contains(x, y) || node.rect.contains(x, y) {
            return Some(node.element_id);
        }
    }
    None
}

fn hit_test_scroll_viewport(
    node: &LayoutNode,
    x: f32,
    y: f32,
) -> Option<(ElementId, f32, f32, Axis)> {
    if let PaintData::ScrollViewport { viewport_rect, .. } = node.paint_data {
        if !viewport_rect.contains(x, y) {
            return None;
        }
    }
    for child in node.children.iter().rev() {
        if let Some(found) = hit_test_scroll_viewport(child, x, y) {
            return Some(found);
        }
    }
    if let PaintData::ScrollViewport {
        viewport_rect,
        scroll_offset,
        max_scroll,
        axis,
        ..
    } = node.paint_data
    {
        if viewport_rect.contains(x, y) {
            return Some((node.element_id, scroll_offset, max_scroll, axis));
        }
    }
    None
}

fn find_first_scroll_viewport(
    node: &LayoutNode,
    dx: f32,
    dy: f32,
) -> Option<(ElementId, f32, f32, Axis)> {
    if let PaintData::ScrollViewport {
        scroll_offset,
        max_scroll,
        axis,
        ..
    } = node.paint_data
    {
        let matches_axis = match axis {
            Axis::Vertical => dy.abs() > f32::EPSILON,
            Axis::Horizontal => dx.abs() > f32::EPSILON,
        };
        if matches_axis {
            return Some((node.element_id, scroll_offset, max_scroll, axis));
        }
    }
    for child in &node.children {
        if let Some(found) = find_first_scroll_viewport(child, dx, dy) {
            return Some(found);
        }
    }
    None
}

fn find_scroll_info_by_key(node: &LayoutNode, target: &str) -> Option<(Rect, f32, f32)> {
    if let PaintData::ScrollViewport {
        viewport_rect,
        scroll_offset,
        max_scroll,
        ..
    } = node.paint_data
    {
        if node.key.as_ref().map(|k| k.as_str() == target).unwrap_or(false) {
            return Some((viewport_rect, scroll_offset, max_scroll));
        }
    }
    for child in &node.children {
        if let Some(found) = find_scroll_info_by_key(child, target) {
            return Some(found);
        }
    }
    None
}

fn find_text_field_initial_value(node: &ElementNode, target: ElementId) -> Option<String> {
    if node.id == target {
        if let Widget::TextField(ref tf) = node.widget {
            return Some(tf.value.clone());
        }
    }
    for child in &node.children {
        if let Some(v) = find_text_field_initial_value(child, target) {
            return Some(v);
        }
    }
    None
}

fn find_text_field_on_changed(node: &ElementNode, target: ElementId) -> Option<TextCallback> {
    if node.id == target {
        if let Widget::TextField(ref tf) = node.widget {
            return tf.on_changed.clone();
        }
    }
    for child in &node.children {
        if let Some(cb) = find_text_field_on_changed(child, target) {
            return Some(cb);
        }
    }
    None
}

fn find_text_field_on_submitted(node: &ElementNode, target: ElementId) -> Option<TextCallback> {
    if node.id == target {
        if let Widget::TextField(ref tf) = node.widget {
            return tf.on_submitted.clone();
        }
    }
    for child in &node.children {
        if let Some(cb) = find_text_field_on_submitted(child, target) {
            return Some(cb);
        }
    }
    None
}

fn find_text_field_by_key(node: &ElementNode, target: &str) -> Option<(ElementId, String)> {
    if let Widget::TextField(ref tf) = node.widget {
        if tf.key.as_ref().map(|k| k.as_str() == target).unwrap_or(false) {
            return Some((node.id, tf.value.clone()));
        }
    }
    for child in &node.children {
        if let Some(found) = find_text_field_by_key(child, target) {
            return Some(found);
        }
    }
    None
}

fn find_text_field_rect_in_layout(node: &LayoutNode, target: &str) -> Option<Rect> {
    if matches!(node.paint_data, PaintData::TextField { .. })
        && node.key.as_ref().map(|k| k.as_str() == target).unwrap_or(false)
    {
        return Some(node.rect);
    }
    for child in &node.children {
        if let Some(r) = find_text_field_rect_in_layout(child, target) {
            return Some(r);
        }
    }
    None
}

fn collect_live_ids_and_focus(
    node: &ElementNode,
    live: &mut Vec<ElementId>,
    initial_focused: &mut Option<ElementId>,
) {
    live.push(node.id);
    if initial_focused.is_none() {
        if let Widget::TextField(ref tf) = node.widget {
            if tf.focused {
                *initial_focused = Some(node.id);
            }
        }
    }
    for child in &node.children {
        collect_live_ids_and_focus(child, live, initial_focused);
    }
}

fn find_button_rect_in_layout(node: &LayoutNode, target: &str) -> Option<Rect> {
    if let PaintData::Button { ref label, .. } = node.paint_data {
        let key_match = node.key.as_ref().map(|k| k.as_str() == target).unwrap_or(false);
        if key_match || label == target {
            return Some(node.rect);
        }
    }
    for child in &node.children {
        if let Some(r) = find_button_rect_in_layout(child, target) {
            return Some(r);
        }
    }
    None
}

fn find_state_in_tree<S: State>(node: &ElementNode) -> Option<&S> {
    if let Some(s) = node.state_as::<S>() {
        return Some(s);
    }
    for child in &node.children {
        if let Some(found) = find_state_in_tree::<S>(child) {
            return Some(found);
        }
    }
    None
}

fn find_state_id_in_tree<S: State>(node: &ElementNode) -> Option<ElementId> {
    if node.state_as::<S>().is_some() {
        return Some(node.id);
    }
    for child in &node.children {
        if let Some(found) = find_state_id_in_tree::<S>(child) {
            return Some(found);
        }
    }
    None
}

fn collect_texts_in_tree(node: &ElementNode, out: &mut Vec<String>) {
    if let Widget::Text(ref t) = node.widget {
        out.push(t.text.clone());
    }
    for child in &node.children {
        collect_texts_in_tree(child, out);
    }
}

fn collect_all_stateful_and_stateless_ids(node: Option<&ElementNode>) -> Vec<ElementId> {
    let mut ids = Vec::new();
    if let Some(n) = node {
        collect_rebuildable(n, &mut ids);
    }
    ids
}

fn collect_rebuildable(node: &ElementNode, out: &mut Vec<ElementId>) {
    if matches!(node.widget, Widget::Stateful(_) | Widget::Stateless(_)) {
        out.push(node.id);
    }
    for child in &node.children {
        collect_rebuildable(child, out);
    }
}

fn snapshot_node(node: &ElementNode) -> WidgetSnapshot {
    let label = match &node.widget {
        Widget::Text(t) => Some(t.text.clone()),
        Widget::Button(b) => Some(b.label.clone()),
        Widget::TextField(tf) => Some(if tf.value.is_empty() {
            tf.placeholder.clone()
        } else {
            tf.value.clone()
        }),
        _ => None,
    };
    WidgetSnapshot {
        element_id: node.id,
        widget_type: node.widget_type,
        key: node.key.as_ref().map(|k| k.0.clone()),
        label,
        rebuild_count: node.rebuild_count,
        children: node.children.iter().map(snapshot_node).collect(),
    }
}
