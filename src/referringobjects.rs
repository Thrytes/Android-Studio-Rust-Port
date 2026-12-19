//! Referring objects for a heap object graph (catalog RS-616).
//!
//! The debugger's Objects view answers "who holds a reference to this
//! object?": it lists the immediate referrers of one object, groups them by
//! class, and can show a shortest reference chain back to a GC root. This
//! module is the pure model behind that view. It keeps an object graph
//! (objects, named fields and root markers), answers referrer queries, and
//! walks reference chains without looping on cycles.
//!
//! # Snapshot format
//!
//! A graph is loaded from a small line-oriented text format, one object per
//! line:
//!
//! ```text
//! # <id> <class> [<field>=<target> ...]
//! root <id>
//! ```
//!
//! * `#` starts a comment; blank lines are ignored.
//! * Ids are decimal, or hexadecimal with a `0x` prefix (`0x7f01a2b3`).
//! * Class and field names are single tokens (no whitespace).
//! * `root <id>` marks a GC root; it may appear before its object.
//! * A field token without `=`, an empty field name or a bad id is an error
//!   reported with its 1-based line number - malformed input never panics.
//!
//! Everything is `std` only so the module compiles and tests on its own:
//! `rustc --edition 2021 --test src/referringobjects.rs`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::error::Error;
use std::fmt;
use std::str::FromStr;

/// Identity of one object in the heap, as the JVM reports it.
///
/// Ids are opaque numbers: two objects are the same object only when their
/// ids are equal. The debugger prints them in hexadecimal, which is also how
/// [`Display`](fmt::Display) renders them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId(u64);

impl ObjectId {
    /// Wrap a raw id.
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    /// The raw numeric id.
    pub const fn raw(self) -> u64 {
        self.0
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "0x{:x}", self.0)
    }
}

impl FromStr for ObjectId {
    type Err = String;

    /// Parse a decimal id, or hexadecimal when prefixed with `0x`/`0X`.
    ///
    /// A bare id is always decimal, so `16` and `0x10` name the same object
    /// while `10` names a different one.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        if text.is_empty() {
            return Err("empty object id".to_string());
        }
        let (digits, radix) = match text
            .strip_prefix("0x")
            .or_else(|| text.strip_prefix("0X"))
        {
            Some(hex) => (hex, 16),
            None => (text, 10),
        };
        if digits.is_empty() {
            return Err(format!("object id `{text}` has no digits"));
        }
        u64::from_str_radix(digits, radix)
            .map(ObjectId)
            .map_err(|_| format!("object id `{text}` is not a valid base-{radix} number"))
    }
}

/// One named reference held by an object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    /// Field name as the VM reports it, e.g. `this$0` or `mActivity`.
    pub name: String,
    /// Object the field points at.
    pub target: ObjectId,
}

/// One object and the references it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeapObject {
    pub id: ObjectId,
    /// Fully qualified class name, e.g. `com.example.MainActivity`.
    pub class: String,
    /// Outgoing references, in source order. Duplicate names are possible
    /// (shadowed fields), so lookups return the first match.
    pub fields: Vec<Field>,
}

impl HeapObject {
    /// A new object with no fields.
    pub fn new(id: ObjectId, class: impl Into<String>) -> Self {
        Self {
            id,
            class: class.into(),
            fields: Vec::new(),
        }
    }

    /// Builder: add one outgoing reference.
    pub fn with_field(mut self, name: impl Into<String>, target: ObjectId) -> Self {
        self.fields.push(Field {
            name: name.into(),
            target,
        });
        self
    }

    /// First reference named `name`, if any.
    pub fn field(&self, name: &str) -> Option<ObjectId> {
        self.fields
            .iter()
            .find(|field| field.name == name)
            .map(|field| field.target)
    }
}

/// One object that directly refers to the inspected object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Referrer {
    /// The object holding the reference.
    pub object: ObjectId,
    /// Class of `object`, copied for display without a second lookup.
    pub class: String,
    /// Field on `object` that points at the inspected object.
    pub field: String,
}

/// Referrers of one object collapsed by their class - the grouping the
/// Objects view shows above the flat list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassGroup {
    pub class: String,
    /// Distinct referring objects of this class, in id order.
    pub objects: Vec<ObjectId>,
}

impl ClassGroup {
    /// Number of distinct objects in the group.
    pub fn count(&self) -> usize {
        self.objects.len()
    }
}

/// One hop of a reference chain: `from` holds `field`, which leads toward the
/// inspected object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathStep {
    pub from: ObjectId,
    pub class: String,
    pub field: String,
}

/// A shortest reference chain from an inspected object up to a GC root.
///
/// `steps` is ordered nearest-first: `steps[0]` is an immediate referrer of
/// `target`, and the `from` of the last step is the root. An empty chain means
/// the target itself is marked as a root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootPath {
    pub target: ObjectId,
    pub steps: Vec<PathStep>,
}

impl RootPath {
    /// The root at the end of the chain (the target itself for a direct root).
    pub fn root(&self) -> ObjectId {
        self.steps
            .last()
            .map(|step| step.from)
            .unwrap_or(self.target)
    }

    /// True when an immediate referrer is already a root.
    pub fn is_direct(&self) -> bool {
        self.steps.len() == 1
    }

    /// Render the chain for a tooltip, e.g.
    /// `0x108 <- 0x100 com.example.MainActivity.fragment <- 0x120 android.app.ActivityThread.mActivity (root)`.
    pub fn render(&self) -> String {
        let mut out = self.target.to_string();
        for step in &self.steps {
            out.push_str(&format!(
                " <- {} {}.{}",
                step.from, step.class, step.field
            ));
        }
        out.push_str(" (root)");
        out
    }
}

/// Error while parsing a snapshot, with the 1-based source line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub message: String,
}

impl ParseError {
    fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl Error for ParseError {}

/// Objects, their outgoing references and the GC roots of one heap snapshot.
///
/// Queries scan the graph, which is fine for a debugger snapshot: the graph is
/// read far more often than it is edited, and keeping it as plain sorted maps
/// makes every result deterministic. Cycles are expected in real heaps and
/// every traversal here terminates on them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeapGraph {
    objects: BTreeMap<ObjectId, HeapObject>,
    roots: BTreeSet<ObjectId>,
}

impl HeapGraph {
    /// An empty graph.
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse the snapshot format described in the module docs.
    ///
    /// Returns the first error with its line number; a partially built graph
    /// is discarded. Duplicate object ids are an error, duplicate field names
    /// are not (shadowed fields exist in real objects).
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        let mut graph = Self::new();
        let mut roots = Vec::new();
        for (index, raw) in text.lines().enumerate() {
            let line = index + 1;
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let mut parts = trimmed.split_whitespace();
            let Some(first) = parts.next() else {
                continue;
            };
            if first == "root" {
                let token = parts.next().ok_or_else(|| {
                    ParseError::new(line, "root needs an object id")
                })?;
                if parts.next().is_some() {
                    return Err(ParseError::new(line, "root takes exactly one object id"));
                }
                let id = ObjectId::from_str(token).map_err(|msg| ParseError::new(line, msg))?;
                roots.push(id);
                continue;
            }
            let id = ObjectId::from_str(first).map_err(|msg| ParseError::new(line, msg))?;
            let class = parts
                .next()
                .ok_or_else(|| ParseError::new(line, "object needs a class name"))?;
            let mut object = HeapObject::new(id, class);
            for token in parts {
                let (name, target) = token.split_once('=').ok_or_else(|| {
                    ParseError::new(line, format!("field `{token}` is not name=target"))
                })?;
                if name.is_empty() {
                    return Err(ParseError::new(
                        line,
                        format!("field `{token}` has an empty name"),
                    ));
                }
                let target =
                    ObjectId::from_str(target).map_err(|msg| ParseError::new(line, msg))?;
                object.fields.push(Field {
                    name: name.to_string(),
                    target,
                });
            }
            if graph.insert(object).is_some() {
                return Err(ParseError::new(line, format!("object {id} is declared twice")));
            }
        }
        for id in roots {
            graph.roots.insert(id);
        }
        Ok(graph)
    }

    /// Add or replace one object. Roots are unaffected by insertion.
    pub fn insert(&mut self, object: HeapObject) -> Option<HeapObject> {
        self.objects.insert(object.id, object)
    }

    /// Drop one object. Root markers and references held by other objects are
    /// left alone, so [`dangling_references`](Self::dangling_references) will
    /// report any edge that pointed at it.
    pub fn remove(&mut self, id: ObjectId) -> Option<HeapObject> {
        self.objects.remove(&id)
    }

    /// The object with this id, if present.
    pub fn get(&self, id: ObjectId) -> Option<&HeapObject> {
        self.objects.get(&id)
    }

    /// Number of objects.
    pub fn len(&self) -> usize {
        self.objects.len()
    }

    /// True when no object is present (roots may still be marked).
    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }

    /// Iterate objects in id order.
    pub fn objects(&self) -> impl Iterator<Item = &HeapObject> {
        self.objects.values()
    }

    /// Mark an object as a GC root, even before the object is inserted.
    /// Returns true when the marker was new.
    pub fn mark_root(&mut self, id: ObjectId) -> bool {
        self.roots.insert(id)
    }

    /// Remove a root marker. Returns true when it was marked.
    pub fn unmark_root(&mut self, id: ObjectId) -> bool {
        self.roots.remove(&id)
    }

    /// Whether this id is marked as a GC root.
    pub fn is_root(&self, id: ObjectId) -> bool {
        self.roots.contains(&id)
    }

    /// Root ids in ascending order.
    pub fn roots(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.roots.iter().copied()
    }

    /// Every object holding a direct reference to `id`, sorted by class, then
    /// object id, then field name. Empty for an unknown object.
    pub fn referrers(&self, id: ObjectId) -> Vec<Referrer> {
        let mut found = Vec::new();
        for object in self.objects.values() {
            for field in &object.fields {
                if field.target == id {
                    found.push(Referrer {
                        object: object.id,
                        class: object.class.clone(),
                        field: field.name.clone(),
                    });
                }
            }
        }
        found.sort_by(|a, b| {
            a.class
                .cmp(&b.class)
                .then(a.object.cmp(&b.object))
                .then(a.field.cmp(&b.field))
        });
        found
    }

    /// Referrers collapsed by class, classes in name order. An object that
    /// refers through two fields is listed once in its group.
    pub fn grouped_referrers(&self, id: ObjectId) -> Vec<ClassGroup> {
        let mut groups: BTreeMap<String, Vec<ObjectId>> = BTreeMap::new();
        for referrer in self.referrers(id) {
            let objects = groups.entry(referrer.class).or_default();
            if !objects.contains(&referrer.object) {
                objects.push(referrer.object);
            }
        }
        groups
            .into_iter()
            .map(|(class, objects)| ClassGroup { class, objects })
            .collect()
    }

    /// Shortest reference chain from `id` up to any marked root.
    ///
    /// Breadth-first search over reverse edges, so the result has the fewest
    /// hops; ties are broken by the sorted referrer order. Returns `None` when
    /// the object is unreachable from every root, and a chain with no steps
    /// when `id` itself is a root. Cycles are visited once and cannot loop.
    pub fn shortest_path_to_root(&self, id: ObjectId) -> Option<RootPath> {
        if self.is_root(id) {
            return Some(RootPath {
                target: id,
                steps: Vec::new(),
            });
        }
        let mut visited = BTreeSet::new();
        visited.insert(id);
        let mut queue = VecDeque::new();
        queue.push_back((id, Vec::<PathStep>::new()));
        while let Some((current, steps)) = queue.pop_front() {
            for referrer in self.referrers(current) {
                if !visited.insert(referrer.object) {
                    continue;
                }
                let mut next = steps.clone();
                next.push(PathStep {
                    from: referrer.object,
                    class: referrer.class,
                    field: referrer.field,
                });
                if self.is_root(referrer.object) {
                    return Some(RootPath { target: id, steps: next });
                }
                queue.push_back((referrer.object, next));
            }
        }
        None
    }

    /// References whose target is not present in the graph, as
    /// `(holder, field, missing target)` in object id order.
    ///
    /// Useful after removing an object or when a snapshot was filtered:
    /// dangling edges never break traversal, but a report should say so.
    pub fn dangling_references(&self) -> Vec<(ObjectId, String, ObjectId)> {
        let mut found = Vec::new();
        for object in self.objects.values() {
            for field in &object.fields {
                if !self.objects.contains_key(&field.target) {
                    found.push((object.id, field.name.clone(), field.target));
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small but realistic leak: a destroyed activity is kept alive by a
    /// fragment callback, and the activity thread is the GC root.
    const SNAPSHOT: &str = "\
# Objects captured from a running debuggee.
# <id> <class> [<field>=<target> ...]
0x100 com.example.MainActivity fragment=0x108
0x108 com.example.ui.ProfileFragment callback=0x100
0x110 com.example.data.UserRepository singleton=0x118
0x118 com.example.data.UserRepository$Listener
0x120 android.app.ActivityThread mActivity=0x100 mRepo=0x110
root 0x120
";

    fn graph() -> HeapGraph {
        HeapGraph::parse(SNAPSHOT).unwrap()
    }

    fn id(text: &str) -> ObjectId {
        text.parse().unwrap()
    }

    #[test]
    fn parses_a_realistic_snapshot() {
        let graph = graph();
        assert_eq!(graph.len(), 5);
        let activity = graph.get(id("0x100")).unwrap();
        assert_eq!(activity.class, "com.example.MainActivity");
        assert_eq!(activity.field("fragment"), Some(id("0x108")));
        assert_eq!(activity.field("missing"), None);
        assert!(graph.is_root(id("0x120")));
        assert!(!graph.is_root(id("0x100")));
    }

    #[test]
    fn parse_ignores_comments_and_blank_lines() {
        let graph = HeapGraph::parse("\n# only a comment\n\n0x1 A\n\n").unwrap();
        assert_eq!(graph.len(), 1);
        assert_eq!(graph.get(id("0x1")).unwrap().class, "A");
    }

    #[test]
    fn parse_accepts_root_before_object() {
        let graph = HeapGraph::parse("root 0x2\n0x2 A\n").unwrap();
        assert!(graph.is_root(id("0x2")));
    }

    #[test]
    fn parse_reports_duplicate_object_with_line() {
        let error = HeapGraph::parse("0x1 A\n# gap\n0x1 B\n").unwrap_err();
        assert_eq!(error.line, 3);
        assert!(error.message.contains("declared twice"));
    }

    #[test]
    fn parse_reports_malformed_field() {
        let error = HeapGraph::parse("0x1 A broken\n").unwrap_err();
        assert_eq!(error.line, 1);
        assert!(error.message.contains("name=target"));
    }

    #[test]
    fn parse_reports_empty_field_name() {
        let error = HeapGraph::parse("0x1 A =0x2\n").unwrap_err();
        assert!(error.message.contains("empty name"));
    }

    #[test]
    fn parse_reports_bad_ids() {
        assert!(HeapGraph::parse("zz A\n").is_err());
        assert!(HeapGraph::parse("0x1 A f=zz\n").is_err());
        assert!(HeapGraph::parse("0x1\n").is_err());
    }

    #[test]
    fn parse_reports_bad_root_lines() {
        assert!(HeapGraph::parse("root\n").is_err());
        assert!(HeapGraph::parse("root 0x1 extra\n").is_err());
        assert!(HeapGraph::parse("root nope\n").is_err());
    }

    #[test]
    fn malformed_input_never_panics() {
        let inputs = [
            "",
            "# only a comment",
            "root",
            "root 0x",
            "0x",
            "0x1",
            "0x1 A f=",
            "0x1 A =",
            "0x1 A f=0x2 f=0x3",
            "0x1 A 0x2",
            "0x1 A f=0x2\n0x1 B",
            "0x1 A\nroot 0x1\nroot 0x1",
            "\u{0}\u{1}",
            "0x1 \u{00e9}",
        ];
        for input in inputs {
            // The contract is only "no panic"; both answers are acceptable.
            let _ = HeapGraph::parse(input);
        }
    }

    #[test]
    fn object_id_parses_decimal_and_hex() {
        assert_eq!(id("16"), id("0x10"));
        assert_eq!(id("0X10"), ObjectId::new(16));
        assert_eq!(id(" 0x7f ").raw(), 0x7f);
    }

    #[test]
    fn object_id_rejects_garbage() {
        for text in ["", " ", "0x", "-1", "0xzz", "1 2", "ten"] {
            assert!(text.parse::<ObjectId>().is_err(), "{text:?}");
        }
    }

    #[test]
    fn object_id_displays_as_hex() {
        assert_eq!(ObjectId::new(0x7f01).to_string(), "0x7f01");
        assert_eq!(format!("{:?}", ObjectId::new(16)), "ObjectId(16)");
    }

    #[test]
    fn insert_get_and_remove_roundtrip() {
        let mut graph = HeapGraph::new();
        assert!(graph.is_empty());
        assert_eq!(graph.insert(HeapObject::new(id("0x1"), "A")), None);
        let old = graph
            .insert(HeapObject::new(id("0x1"), "B"))
            .expect("replaced object");
        assert_eq!(old.class, "A");
        assert_eq!(graph.get(id("0x1")).unwrap().class, "B");
        assert_eq!(graph.len(), 1);
        assert_eq!(graph.remove(id("0x1")).unwrap().class, "B");
        assert!(graph.get(id("0x1")).is_none());
        assert!(graph.remove(id("0x1")).is_none());
    }

    #[test]
    fn referrers_are_sorted_and_complete() {
        let graph = graph();
        let referrers = graph.referrers(id("0x100"));
        assert_eq!(referrers.len(), 2);
        // Sorted by class: android.app.ActivityThread before com.example...
        assert_eq!(referrers[0].object, id("0x120"));
        assert_eq!(referrers[0].class, "android.app.ActivityThread");
        assert_eq!(referrers[0].field, "mActivity");
        assert_eq!(referrers[1].object, id("0x108"));
        assert_eq!(referrers[1].field, "callback");
        assert!(graph.referrers(id("0x999")).is_empty());
    }

    #[test]
    fn grouped_referrers_groups_by_class() {
        let graph = graph();
        let groups = graph.grouped_referrers(id("0x100"));
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].class, "android.app.ActivityThread");
        assert_eq!(groups[0].objects, vec![id("0x120")]);
        assert_eq!(groups[0].count(), 1);
        assert_eq!(groups[1].class, "com.example.ui.ProfileFragment");
    }

    #[test]
    fn grouped_referrers_lists_an_object_once() {
        let mut graph = HeapGraph::new();
        graph.insert(
            HeapObject::new(id("0x1"), "Holder")
                .with_field("a", id("0x2"))
                .with_field("b", id("0x2")),
        );
        graph.insert(HeapObject::new(id("0x2"), "Target"));
        let groups = graph.grouped_referrers(id("0x2"));
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].objects, vec![id("0x1")]);
    }

    #[test]
    fn shortest_path_to_root_is_direct() {
        let path = graph().shortest_path_to_root(id("0x100")).unwrap();
        assert_eq!(path.target, id("0x100"));
        assert_eq!(path.steps.len(), 1);
        assert!(path.is_direct());
        assert_eq!(path.root(), id("0x120"));
        assert_eq!(path.steps[0].class, "android.app.ActivityThread");
    }

    #[test]
    fn shortest_path_to_root_walks_multiple_hops() {
        let path = graph().shortest_path_to_root(id("0x118")).unwrap();
        let hops: Vec<(ObjectId, &str)> = path
            .steps
            .iter()
            .map(|step| (step.from, step.field.as_str()))
            .collect();
        assert_eq!(
            hops,
            vec![(id("0x110"), "singleton"), (id("0x120"), "mRepo")]
        );
        assert_eq!(path.root(), id("0x120"));
        assert!(!path.is_direct());
    }

    #[test]
    fn shortest_path_to_root_prefers_the_shorter_chain() {
        let mut graph = HeapGraph::new();
        graph.insert(HeapObject::new(id("0x1"), "Target"));
        graph.insert(HeapObject::new(id("0x2"), "Middle").with_field("inner", id("0x1")));
        graph.insert(HeapObject::new(id("0x3"), "Root").with_field("direct", id("0x1")));
        graph.insert(HeapObject::new(id("0x4"), "Root2").with_field("far", id("0x2")));
        graph.mark_root(id("0x4"));
        graph.mark_root(id("0x3"));
        let path = graph.shortest_path_to_root(id("0x1")).unwrap();
        assert_eq!(path.steps.len(), 1);
        assert_eq!(path.steps[0].from, id("0x3"));
    }

    #[test]
    fn shortest_path_to_root_handles_cycles() {
        let mut graph = HeapGraph::new();
        graph.insert(HeapObject::new(id("0x1"), "A").with_field("b", id("0x2")));
        graph.insert(HeapObject::new(id("0x2"), "B").with_field("a", id("0x1")));
        // A root exists but nothing points at it from the cycle.
        graph.mark_root(id("0x9"));
        assert_eq!(graph.shortest_path_to_root(id("0x1")), None);
    }

    #[test]
    fn shortest_path_to_root_of_a_root_has_no_steps() {
        let mut graph = HeapGraph::new();
        graph.insert(HeapObject::new(id("0x1"), "A"));
        graph.mark_root(id("0x1"));
        let path = graph.shortest_path_to_root(id("0x1")).unwrap();
        assert!(path.steps.is_empty());
        assert_eq!(path.root(), id("0x1"));
        // An id that is neither a root nor in the graph has no path.
        assert_eq!(graph.shortest_path_to_root(id("0x42")), None);
    }

    #[test]
    fn self_reference_is_handled() {
        let mut graph = HeapGraph::new();
        graph.insert(HeapObject::new(id("0x1"), "A").with_field("self", id("0x1")));
        assert_eq!(graph.referrers(id("0x1")), vec![Referrer {
            object: id("0x1"),
            class: "A".to_string(),
            field: "self".to_string(),
        }]);
        assert_eq!(graph.shortest_path_to_root(id("0x1")), None);
        graph.mark_root(id("0x1"));
        assert!(graph.shortest_path_to_root(id("0x1")).unwrap().steps.is_empty());
    }

    #[test]
    fn root_markers_can_be_added_and_removed() {
        let mut graph = HeapGraph::new();
        assert!(graph.mark_root(id("0x1")));
        assert!(!graph.mark_root(id("0x1")));
        assert!(graph.is_root(id("0x1")));
        assert_eq!(graph.roots().collect::<Vec<_>>(), vec![id("0x1")]);
        assert!(graph.unmark_root(id("0x1")));
        assert!(!graph.unmark_root(id("0x1")));
        assert!(!graph.is_root(id("0x1")));
    }

    #[test]
    fn dangling_references_are_reported() {
        let mut graph = graph();
        graph.remove(id("0x108"));
        let dangling = graph.dangling_references();
        assert_eq!(dangling, vec![(id("0x100"), "fragment".to_string(), id("0x108"))]);
        // The edge is still there, which is exactly what the report shows.
        assert_eq!(graph.referrers(id("0x108")).len(), 1);
    }

    #[test]
    fn root_path_render_reads_near_to_far() {
        let path = graph().shortest_path_to_root(id("0x108")).unwrap();
        assert_eq!(
            path.render(),
            "0x108 <- 0x100 com.example.MainActivity.fragment <- 0x120 android.app.ActivityThread.mActivity (root)"
        );
        let direct = RootPath {
            target: id("0x7"),
            steps: Vec::new(),
        };
        assert_eq!(direct.render(), "0x7 (root)");
    }

    #[test]
    fn objects_iterate_in_id_order() {
        let graph = graph();
        let ids: Vec<ObjectId> = graph.objects().map(|object| object.id).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(ids, sorted);
    }
}
