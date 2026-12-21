//! RaikiriTreeSink — html5ever `TreeSink` implementation backed by
//! raikiri-dom::Document. Handle = arena index (usize).
//!
//! The raw sink constructor does not impose a DOM-node budget because the
//! `TreeSink::finish` contract cannot report a parse-limit error. Public parser
//! entry points use a private budget-aware constructor; callers that drive
//! this sink through `parse_with_sink` own the node-allocation policy.

pub(crate) mod row_store;

use std::borrow::Cow;
use std::cell::{Cell, Ref, RefCell};
use std::rc::Rc;

use html5ever::interface::{Attribute, ElementFlags, NodeOrText, QualName, TreeSink};
use html5ever::tendril::StrTendril;
use html5ever::tree_builder::{QuirksMode, Tracer, TreeBuilder};
use markup5ever::ns;
use raikiri_dom::Document;
use raikiri_traits::{Dom, Node, NodeId, NodeKind, RenderWarning, WarningKind};
use rustc_hash::{FxHashMap, FxHashSet};
use smol_str::SmolStr;
use xml5ever::tree_builder::XmlTreeBuilder;

use crate::fetch::mime_essence;
use crate::types::UncascadedDocument;

/// The raikiri implementation of html5ever `TreeSink`. Handles are indices
/// (`usize`) into the raikiri-dom arena; output is [`UncascadedDocument`].
/// Store QualName / Attribute metadata in an FxHashMap inside a RefCell,
/// keeping html5ever-specific types out of raikiri-dom::Node.
pub struct RaikiriTreeSink {
    /// Source contents and parents changed since the last reusable snapshot.
    /// TreeChanges separately tracks changed child and template edges.
    snapshot_dirty: RefCell<Option<FxHashSet<usize>>>,
    /// Whether any body or frameset candidate has ever been created, even
    /// detached or in another namespace. False rules out a reachable body.
    created_body_candidate: Cell<bool>,
    #[cfg(test)]
    pub(crate) snapshot_calls: Cell<usize>,
    #[cfg(test)]
    pub(crate) traced_handle_calls: Cell<usize>,
    row_capture: RefCell<Option<Rc<RefCell<row_store::RowCapture>>>>,
    document: RefCell<Document>,
    /// Handle → full QualName (namespace + local name). This backs the
    /// `Ref<'_, QualName>` returned by `elem_name()`. On `finish()`, copy only
    /// non-HTML namespaces to raikiri-dom::Node.namespace.
    qual_names: RefCell<FxHashMap<usize, QualName>>,
    overflow_element_handle: Cell<usize>,
    /// Handle → attributes. During parsing, `add_attrs_if_missing` merges them.
    /// On `finish()`, copy null-namespace attributes to raikiri-dom::Node.attributes,
    /// separate the `style` attribute into raikiri-dom::Node.inline_style,
    /// and preserve namespace-qualified attributes (for example SVG
    /// `xlink:href`) with their namespace URI, prefix, and local name.
    /// Once an element has been merged into, add to it only through
    /// `add_attrs_if_missing`, which keeps `attribute_names` in step.
    attributes: RefCell<FxHashMap<usize, Vec<Attribute>>>,
    /// Names already present on the elements that `add_attrs_if_missing`
    /// merges into (in practice `<html>` and `<body>`, once a start tag of
    /// theirs repeats), so that each merge asks a set instead of scanning
    /// every attribute the element gained from the tags before it. An entry
    /// is built from the element's attributes the first time it is merged
    /// into; from then on `add_attrs_if_missing` is the only code that adds an
    /// attribute to the element.
    attribute_names: RefCell<FxHashMap<usize, FxHashSet<QualName>>>,
    #[cfg(test)]
    pub(crate) attribute_name_sets_built: Cell<usize>,
    /// Buffer of nonfatal parse errors reported by html5ever. Move these to
    /// UncascadedDocument.warnings on `finish()`.
    warnings: RefCell<Vec<RenderWarning>>,
    /// How many parse error entries `parse_error` pushed to `warnings`, kept
    /// so that a parse error does not recount the vector.
    parse_errors: Cell<usize>,
    /// Document-wide quirks mode, intended for use by the cascade.
    quirks_mode: Cell<QuirksMode>,
    /// Maximum number of warnings recorded by `parse_error` (`None` = unlimited).
    /// Intended to receive [`raikiri_traits::RenderLimits::max_parse_warnings`];
    /// see that field's documentation for the rationale.
    max_parse_warnings: Option<usize>,
    /// Whether an HTML element whose start tag switches the tokenizer to
    /// text (see [`crate::attribute_limit::switches_tokenizer_to_text`]) was
    /// created and not popped yet: the tokenizer then reads its text.
    text_element_open: Cell<bool>,
    /// Comments created so far.
    comments_created: Cell<u64>,
    /// Maximum number of DOM arena nodes, including the virtual document root.
    max_dom_nodes: Option<u64>,
    /// Number of DOM nodes already allocated, including the virtual root.
    allocated_dom_nodes: Cell<u64>,
    /// First node count that exceeded `max_dom_nodes`, shared with the parser
    /// driver so it can stop reading at the next input chunk boundary.
    dom_node_limit_exceeded: Rc<Cell<Option<u64>>>,
    /// Character data for one insertion point that has not reached the
    /// Document yet. The tokenizer splits a text run at
    /// every input chunk boundary, and merging each piece into the Document's
    /// immutable text storage would copy the whole run again per piece.
    /// Every other tree mutation and every node creation calls
    /// [`RaikiriTreeSink::flush_text`] first, so the text lands at the same
    /// position and gets the same node id it always did, however the input
    /// was split.
    pending_text: RefCell<Option<(TextTarget, String)>>,
    /// Set once a streaming layout has delivered pages: attributes that a
    /// repeated `<html>` or `<body>` tag would add are then ignored, since
    /// they could restyle those pages.
    root_attributes_frozen: Cell<bool>,
    /// Elements whose ignored attributes were reported. One warning per
    /// element keeps a tag repeated throughout the input from adding a
    /// warning each time.
    root_attributes_reported: RefCell<Vec<usize>>,
    /// Deepest element nesting accepted, counted from `create_element` and
    /// `pop` calls (`None` = unchecked). Only a tree builder that pops every
    /// element it creates, such as xml5ever's, may set it.
    max_open_depth: Option<u32>,
    /// Elements created and not yet popped.
    open_depth: Cell<u32>,
    /// First open depth over `max_open_depth`, shared with the parser driver
    /// so it can stop reading at the next input chunk boundary.
    open_depth_limit_exceeded: Rc<Cell<Option<u64>>>,
    /// The subtree a streaming layout watches, if any: see
    /// [`RaikiriTreeSink::watch_subtree`].
    subtree_watch: RefCell<Option<SubtreeWatch>>,
}

/// Whether the tree changed anywhere but inside one subtree since the watch
/// started.
struct SubtreeWatch {
    /// The element the subtree starts at.
    root: usize,
    /// The nodes of the subtree other than `root`, including detached ones
    /// that were in it.
    inside: FxHashSet<usize>,
    /// Whether a node outside the subtree, `root` included for its
    /// attributes, gained or lost a child or an attribute.
    outside_changed: bool,
}

impl SubtreeWatch {
    /// Whether children added to `parent` land inside the subtree.
    fn contains_parent(&self, parent: usize) -> bool {
        parent == self.root || self.inside.contains(&parent)
    }
}

impl RaikiriTreeSink {
    /// Construct a new sink with an empty Document whose virtual root is at
    /// arena index 0.
    ///
    /// `max_parse_warnings` caps the warnings recorded by [`TreeSink::parse_error`]
    /// (`None` = unlimited). Callers normally pass the value of
    /// `raikiri_traits::RenderLimits::max_parse_warnings` directly.
    /// This raw sink has no DOM-node limit. The public `parse` and
    /// `parse_fragment` entry points use an internal budget-aware sink instead.
    /// Callers using `parse_with_sink` are responsible for their sink's DOM
    /// allocation limit.
    pub fn new(max_parse_warnings: Option<usize>) -> Self {
        Self::with_limits(max_parse_warnings, None)
    }

    pub(crate) fn with_limits(
        max_parse_warnings: Option<usize>,
        max_dom_nodes: Option<u64>,
    ) -> Self {
        let initial_node_count = 1;
        Self {
            snapshot_dirty: RefCell::new(None),
            created_body_candidate: Cell::new(false),
            #[cfg(test)]
            snapshot_calls: Cell::new(0),
            #[cfg(test)]
            traced_handle_calls: Cell::new(0),
            row_capture: RefCell::new(None),
            document: RefCell::new(Document::new()),
            qual_names: RefCell::new({
                let mut names = FxHashMap::default();
                names.insert(
                    OVERFLOW_HANDLE,
                    QualName::new(None, ns!(html), "div".into()),
                );
                names
            }),
            overflow_element_handle: Cell::new(OVERFLOW_HANDLE),
            attributes: RefCell::new(FxHashMap::default()),
            attribute_names: RefCell::new(FxHashMap::default()),
            #[cfg(test)]
            attribute_name_sets_built: Cell::new(0),
            warnings: RefCell::new(Vec::new()),
            parse_errors: Cell::new(0),
            quirks_mode: Cell::new(QuirksMode::NoQuirks),
            max_parse_warnings,
            text_element_open: Cell::new(false),
            comments_created: Cell::new(0),
            max_dom_nodes,
            allocated_dom_nodes: Cell::new(initial_node_count),
            dom_node_limit_exceeded: Rc::new(Cell::new(
                max_dom_nodes
                    .filter(|limit| initial_node_count > *limit)
                    .map(|_| initial_node_count),
            )),
            pending_text: RefCell::new(None),
            root_attributes_frozen: Cell::new(false),
            root_attributes_reported: RefCell::new(Vec::new()),
            max_open_depth: None,
            open_depth: Cell::new(0),
            open_depth_limit_exceeded: Rc::new(Cell::new(None)),
            subtree_watch: RefCell::new(None),
        }
    }

    /// Start watching the subtree of `root`, replacing any earlier watch:
    /// from now on, [`Self::only_watched_subtree_changed`] tells whether
    /// every change to the tree added, moved or removed nodes inside it.
    ///
    /// Adding a child to `root` or to a node inside it, removing one from
    /// there, and moving children between such nodes keep the watch. Any
    /// other change ends it: a node added, removed or moved anywhere else
    /// (foster parenting inserts content before an open table, outside it),
    /// a node moved into the subtree from outside, attributes merged into an
    /// element (repeated `<html>` and `<body>` tags), and character data
    /// outside the subtree. Template contents count as outside.
    pub(crate) fn watch_subtree(&self, root: usize) {
        let document = self.document.borrow();
        let inside = document.preorder(root).filter(|&id| id != root).collect();
        *self.subtree_watch.borrow_mut() = Some(SubtreeWatch {
            root,
            inside,
            outside_changed: false,
        });
    }

    /// End the watch that [`Self::watch_subtree`] started.
    pub(crate) fn stop_watching_subtree(&self) {
        *self.subtree_watch.borrow_mut() = None;
    }

    /// The root of the watched subtree, when the tree has changed only
    /// inside it since the watch started.
    pub(crate) fn only_watched_subtree_changed(&self) -> Option<usize> {
        self.subtree_watch
            .borrow()
            .as_ref()
            .filter(|watch| !watch.outside_changed)
            .map(|watch| watch.root)
    }

    /// Record that `node`, if any, is about to become a child of `parent`.
    fn note_insertion(&self, parent: usize, node: Option<usize>) {
        let mut watch = self.subtree_watch.borrow_mut();
        let Some(watch) = watch.as_mut().filter(|watch| !watch.outside_changed) else {
            return;
        };
        if !watch.contains_parent(parent) {
            watch.outside_changed = true;
            return;
        }
        let Some(node) = node else {
            return;
        };
        let document = self.document.borrow();
        // A node moved in from outside changes the tree outside as well.
        if document
            .parent_of(node)
            .is_some_and(|old| !watch.contains_parent(old))
        {
            watch.outside_changed = true;
            return;
        }
        watch.inside.extend(document.preorder(node));
    }

    /// Record a change to the children or the attributes of `id`.
    fn note_change_of(&self, id: usize, attributes: bool) {
        if let Some(watch) = self.subtree_watch.borrow_mut().as_mut()
            && (attributes && !watch.inside.contains(&id)
                || !attributes && !watch.contains_parent(id))
        {
            watch.outside_changed = true;
        }
    }

    /// Stops accepting elements nested deeper than `limit`: the first element
    /// that is, sets the signal from [`Self::open_depth_limit_signal`].
    pub(crate) fn with_open_depth_limit(mut self, limit: u32) -> Self {
        self.max_open_depth = Some(limit);
        self
    }

    pub(crate) fn open_depth_limit_signal(&self) -> Rc<Cell<Option<u64>>> {
        Rc::clone(&self.open_depth_limit_exceeded)
    }

    /// The open-depth limit and the first depth over it, once an element
    /// went past the limit.
    pub(crate) fn open_depth_limit_error(&self) -> Option<(u64, u64)> {
        let limit = self.max_open_depth?;
        self.open_depth_limit_exceeded
            .get()
            .map(|actual| (u64::from(limit), actual))
    }

    /// Whether the tokenizer reads the text of an element whose start tag
    /// switched it to text, and how many comments were created, for
    /// [`crate::attribute_limit::AttributeLimit`].
    pub(crate) fn tokenizer_progress(&self) -> (bool, u64) {
        (self.text_element_open.get(), self.comments_created.get())
    }

    pub(crate) fn dom_node_limit_signal(&self) -> Rc<Cell<Option<u64>>> {
        Rc::clone(&self.dom_node_limit_exceeded)
    }

    pub(crate) fn dom_node_limit_error(&self) -> Option<(u64, u64)> {
        self.dom_node_limit_exceeded.get().map(|actual| {
            (
                self.max_dom_nodes
                    .unwrap_or_else(|| actual.saturating_sub(1)),
                actual,
            )
        })
    }

    fn try_allocate_dom_node(&self) -> bool {
        if self.dom_node_limit_exceeded.get().is_some() {
            return false;
        }
        let actual = self.allocated_dom_nodes.get().saturating_add(1);
        if self.max_dom_nodes.is_some_and(|limit| actual > limit) {
            self.dom_node_limit_exceeded.set(Some(actual));
            return false;
        }
        self.allocated_dom_nodes.set(actual);
        true
    }

    /// Construct a detached element node and register its QualName and attributes
    /// in the metadata tables.
    ///
    /// Populate `Node.inline_style`, `Node.namespace`, and `Node.attributes`
    /// from the metadata tables together in [`RaikiriTreeSink::finish`].
    /// Here, only register the tag in the Document and store
    /// full-fidelity metadata in the side tables.
    fn make_element(&self, name: QualName, attrs: Vec<Attribute>) -> usize {
        self.flush_text();
        if !self.try_allocate_dom_node() {
            // One tree-builder token can reconstruct several formatting
            // elements. Keep their identities and names distinct until the
            // driver suspends (HTML fragments), stops passing input on (HTML
            // documents, at most a kilobyte later) or reaches the end of the
            // current piece of input (XHTML, where each start tag creates one
            // element), without allocating any DOM arena nodes.
            let handle = self.overflow_element_handle.get();
            self.overflow_element_handle.set(handle.saturating_sub(1));
            self.qual_names.borrow_mut().insert(handle, name);
            return handle;
        }
        let tag: SmolStr = AsRef::<str>::as_ref(&name.local).into();
        let idx = self
            .document
            .borrow_mut()
            .append_element(None, tag, None::<&str>);
        let local: &str = &name.local;
        if local.eq_ignore_ascii_case("body") || local.eq_ignore_ascii_case("frameset") {
            self.created_body_candidate.set(true);
        }
        self.qual_names.borrow_mut().insert(idx, name);
        self.attributes.borrow_mut().insert(idx, attrs);
        idx
    }

    /// Ignore attributes that later repeated `<html>` or `<body>` tags would
    /// add, recording a warning instead.
    pub(crate) fn freeze_root_attributes(&self) {
        self.root_attributes_frozen.set(true);
    }

    /// Whether a body candidate has been created. This is conservative:
    /// candidates need not be attached to the document or in HTML's namespace.
    pub(crate) fn has_created_body_candidate(&self) -> bool {
        self.created_body_candidate.get()
    }

    /// The document parsed so far, finished as [`TreeSink::finish`] would
    /// finish it, while the parser keeps its own state.
    pub(crate) fn snapshot(&self) -> UncascadedDocument {
        #[cfg(test)]
        self.snapshot_calls.update(|calls| calls + 1);
        self.flush_text();
        let mut qual_names = self.qual_names.borrow().clone();
        let node_count = self.document.borrow().node_count();
        qual_names.retain(|index, _| *index < node_count);
        assemble_document(
            self.document.borrow().clone(),
            self.warnings.borrow().clone(),
            &qual_names,
            &self.attributes.borrow(),
            convert_quirks(self.quirks_mode.get()),
        )
    }

    /// Reuse only an unmodified uncascaded snapshot from the previous call.
    /// Missing snapshots start a fresh tracking epoch with a full clone.
    pub(crate) fn snapshot_reusing(
        &self,
        previous: Option<Document>,
    ) -> (UncascadedDocument, usize) {
        self.flush_text();
        let tracking = self.snapshot_dirty.borrow().is_some();
        let Some(previous) = previous.filter(|_| tracking) else {
            let parsed = self.snapshot();
            let copied = parsed.dom.node_count();
            self.document.borrow_mut().enable_tree_change_tracking();
            self.snapshot_dirty
                .borrow_mut()
                .get_or_insert_with(FxHashSet::default)
                .clear();
            return (parsed, copied);
        };
        #[cfg(test)]
        self.snapshot_calls.update(|calls| calls + 1);
        let mut document = self.document.borrow_mut();
        let mut changed = document.take_tree_changes();
        changed.extend(
            self.snapshot_dirty
                .borrow_mut()
                .as_mut()
                .expect("tracking was enabled")
                .drain(),
        );
        let (document, copied) = document.snapshot_parser_nodes_into(previous, &changed);
        let parsed = assemble_document(
            document,
            self.warnings.borrow().clone(),
            &self.qual_names.borrow(),
            &self.attributes.borrow(),
            convert_quirks(self.quirks_mode.get()),
        );
        (parsed, copied)
    }

    fn note_snapshot_changes(&self, ids: impl IntoIterator<Item = usize>) {
        if let Some(dirty) = self.snapshot_dirty.borrow_mut().as_mut() {
            dirty.extend(ids);
        }
    }

    /// Append Text to the parent's last child.
    ///
    /// The HTML tokenizer may split a single inline run across callbacks.
    /// Separate adjacent Text nodes would become separate block leaves and cause
    /// spurious line breaks in normal flow. Merge with the last Text node as required by TreeSink.
    /// Consecutive pieces for one parent are buffered in `pending_text` and
    /// merged once, when another mutation or `finish` flushes them.
    fn append_text_smart(&self, parent: usize, text: StrTendril) {
        self.buffer_text(TextTarget::Append(parent), &text);
    }

    /// Adds `text` to the buffer, flushing first if it targets another
    /// insertion point.
    fn buffer_text(&self, target: TextTarget, text: &str) {
        if self.dom_node_limit_exceeded.get().is_some() {
            return;
        }
        let parent = match target {
            TextTarget::Append(parent) | TextTarget::Before { parent, .. } => parent,
        };
        self.note_insertion(parent, None);
        let previous = {
            let mut pending = self.pending_text.borrow_mut();
            if let Some((pending_target, buffer)) = pending.as_mut()
                && *pending_target == target
            {
                buffer.push_str(text);
                return;
            }
            pending.take()
        };
        if let Some((pending_target, buffer)) = previous {
            self.write_text(pending_target, buffer);
        }
        if self.dom_node_limit_exceeded.get().is_some() {
            return;
        }
        if self.text_target_would_allocate(target) && !self.try_allocate_dom_node() {
            return;
        }
        *self.pending_text.borrow_mut() = Some((target, text.to_owned()));
    }

    /// Writes buffered character data to the Document.
    fn flush_text(&self) {
        let pending = self.pending_text.borrow_mut().take();
        if let Some((target, buffer)) = pending {
            self.write_text(target, buffer);
        }
    }

    fn write_text(&self, target: TextTarget, text: String) {
        if self.dom_node_limit_exceeded.get().is_some() {
            return;
        }
        let mut document = self.document.borrow_mut();
        match target {
            TextTarget::Append(parent) => {
                let id = document.append_text_coalesced(parent, text);
                self.note_snapshot_changes([parent, id]);
            }
            TextTarget::Before { parent, sibling } => {
                let id = document.insert_text_before_coalesced(parent, sibling, text);
                self.note_snapshot_changes([parent, id]);
            }
        }
    }

    fn text_target_would_allocate(&self, target: TextTarget) -> bool {
        let document = self.document.borrow();
        match target {
            TextTarget::Append(parent) => document
                .child_ids(NodeId(parent as u64))
                .next_back()
                .and_then(|id| document.node(id))
                .is_none_or(|node| node.kind() != NodeKind::Text),
            TextTarget::Before { parent, sibling } => {
                let parent = NodeId(parent as u64);
                let sibling = NodeId(sibling as u64);
                // Foster parenting inserts in front of the last child, the
                // table, so the sibling is looked for from the end.
                let mut children = document.child_ids(parent).rev();
                children
                    .find(|&child| child == sibling)
                    .and_then(|_| children.next())
                    .and_then(|id| document.node(id))
                    .is_none_or(|node| node.kind() != NodeKind::Text)
            }
        }
    }
}

const OVERFLOW_HANDLE: usize = usize::MAX;

/// Where buffered character data will be inserted.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TextTarget {
    /// At the end of `parent`'s children.
    Append(usize),
    /// Directly before `sibling`, a child of `parent`.
    Before { parent: usize, sibling: usize },
}

impl Default for RaikiriTreeSink {
    fn default() -> Self {
        Self::new(raikiri_traits::RenderLimits::default().max_parse_warnings)
    }
}

impl TreeSink for RaikiriTreeSink {
    type Handle = usize;
    type Output = UncascadedDocument;
    type ElemName<'a> = Ref<'a, QualName>;

    fn finish(self) -> UncascadedDocument {
        self.flush_text();
        let mut qual_names = self.qual_names.into_inner();
        let node_count = self.document.borrow().node_count();
        qual_names.retain(|index, _| *index < node_count);
        assemble_document(
            self.document.into_inner(),
            self.warnings.into_inner(),
            &qual_names,
            &self.attributes.into_inner(),
            convert_quirks(self.quirks_mode.get()),
        )
    }

    fn parse_error(&self, msg: Cow<'static, str>) {
        // Streaming warnings share the vector; only parse errors count
        // toward the cap.
        let recorded = self.parse_errors.get();
        let message = match self.max_parse_warnings {
            // Unlimited (only reached when a consumer explicitly sets
            // `max_parse_warnings = None`).
            None => msg.into_owned(),
            // There is no slot for a real warning, but, as for cap > 0, add a
            // synthetic entry on the first call indicating that at least one
            // parse error occurred and was suppressed. An unconditional no-op
            // would make this case indistinguishable from zero parse errors
            // and would silently disable the trip-and-record behavior used
            // for cap > 0.
            Some(0) if recorded == 0 => {
                "parse errors suppressed (max_parse_warnings = 0)".to_owned()
            }
            // Reserve the last slot for a synthetic entry indicating that
            // later errors were suppressed. Without it, consumers could not
            // distinguish exactly cap errors from many more. Record at most
            // cap - 1 real parse errors.
            Some(cap) if recorded + 1 < cap => msg.into_owned(),
            Some(cap) if recorded + 1 == cap => {
                format!("further parse errors suppressed after reaching the {cap}-warning cap")
            }
            // Past the cap: nothing more is recorded.
            Some(_) => return,
        };
        self.parse_errors.set(recorded + 1);
        self.warnings.borrow_mut().push(RenderWarning::new(
            WarningKind::HtmlParseError { message },
            String::new(),
        ));
    }

    fn get_document(&self) -> usize {
        self.document.borrow().root_id().0 as usize
    }

    fn elem_name<'a>(&'a self, target: &'a usize) -> Ref<'a, QualName> {
        Ref::map(self.qual_names.borrow(), |m| {
            m.get(target)
                .expect("elem_name called on non-element handle")
        })
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> usize {
        if let Some(limit) = self.max_open_depth {
            let depth = self.open_depth.get().saturating_add(1);
            self.open_depth.set(depth);
            if depth > limit && self.open_depth_limit_exceeded.get().is_none() {
                self.open_depth_limit_exceeded.set(Some(u64::from(depth)));
            }
        }
        if crate::attribute_limit::switches_tokenizer_to_text(&name) {
            self.text_element_open.set(true);
        }
        let idx = self.make_element(name, attrs);
        if self.dom_node_limit_exceeded.get().is_some() {
            return idx;
        }
        // When creating a `<template>` element, html5ever sets
        // `flags.template=true` (markup5ever `create_element_with_flags`).
        // Eagerly allocate a fragment root and store it in the template_contents
        // slot. Later `TreeSink::append(get_template_contents(t), ...)` calls
        // append children to the fragment root. The template element's own children
        // remain empty, as in blitz; see
        // `Document::allocate_template_fragment_root` documentation.
        if flags.template {
            if !self.try_allocate_dom_node() {
                return idx;
            }
            self.document
                .borrow_mut()
                .allocate_template_fragment_root(idx);
        }
        idx
    }

    fn create_comment(&self, text: StrTendril) -> usize {
        self.comments_created.set(self.comments_created.get() + 1);
        // Persist as a NodeData::Comment variant
        // (previously a "#comment" pseudo-tag Element stripped in sink.finish).
        // Allocate detached (parent=None); html5ever later attaches it with
        // append(parent, ...).
        self.flush_text();
        if !self.try_allocate_dom_node() {
            return OVERFLOW_HANDLE;
        }
        self.document
            .borrow_mut()
            .append_comment(None, text.to_string())
    }

    fn create_pi(&self, target: StrTendril, data: StrTendril) -> usize {
        // Persist as a NodeData::ProcessingInstruction variant
        // (previously a "#pi" pseudo-tag Element that was stripped).
        self.flush_text();
        if !self.try_allocate_dom_node() {
            return OVERFLOW_HANDLE;
        }
        self.document.borrow_mut().append_processing_instruction(
            None,
            target.to_string(),
            data.to_string(),
        )
    }

    fn append(&self, parent: &usize, child: NodeOrText<usize>) {
        if self.dom_node_limit_exceeded.get().is_some() {
            return;
        }
        match child {
            NodeOrText::AppendNode(c) => {
                self.flush_text();
                // The child can itself be a fragment whose children are drained.
                self.note_snapshot_changes([*parent, c]);
                self.note_insertion(*parent, Some(c));
                self.document.borrow_mut().attach_child(*parent, c);
            }
            NodeOrText::AppendText(text) => {
                self.append_text_smart(*parent, text);
            }
        }
    }

    fn append_based_on_parent_node(
        &self,
        element: &usize,
        prev_element: &usize,
        child: NodeOrText<usize>,
    ) {
        if self.dom_node_limit_exceeded.get().is_some() {
            return;
        }
        // Implement proper foster parenting later. It does not arise in the
        // current hello-world case; for now, insert_before if there is a parent,
        // otherwise append as a child of prev_element.
        let has_parent = self.document.borrow().parent_of(*element).is_some();
        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    // Note: raikiri-dom now represents NodeKind::Comment and
    // NodeKind::ProcessingInstruction as variants, so create_comment and
    // create_pi directly allocate the corresponding NodeData variants above.
    // The old two-stage "#comment" / "#pi" pseudo-tag and
    // strip_non_element_stubs approach is gone.

    fn append_doctype_to_document(
        &self,
        _name: StrTendril,
        _public_id: StrTendril,
        _system_id: StrTendril,
    ) {
        // Do not create a doctype node yet; a separate callback reports quirks_mode.
    }

    fn pop(&self, node: &usize) {
        let text_element = self
            .qual_names
            .borrow()
            .get(node)
            .is_some_and(crate::attribute_limit::switches_tokenizer_to_text);
        if text_element {
            self.text_element_open.set(false);
        }
        if let Some(capture) = self.row_capture.borrow().as_ref() {
            self.record_closed_table_row(*node, capture);
        }
        if self.max_open_depth.is_some() {
            self.open_depth.set(self.open_depth.get().saturating_sub(1));
        }
    }

    fn get_template_contents(&self, target: &usize) -> usize {
        if self.dom_node_limit_exceeded.get().is_some() {
            return OVERFLOW_HANDLE;
        }
        // When `create_element` sees `flags.template=true`, it stores
        // the fragment root's arena index in the `template_contents` slot.
        // The index returned here becomes the parent handle for subsequent
        // html5ever `TreeSink::append` calls: template contents become children
        // of the fragment root, while the template element itself retains
        // an empty children list.
        //
        // Defensive fallback: directly built elements (for example, in unit tests)
        // may lack a wired `template_contents` slot. Return `*target` as before.
        // Nodes appended through this fallback become ordinary light-DOM
        // children of the template element, which stay in-document per the
        // template-contents contract (only the wired fragment is inert).
        let doc = self.document.borrow();
        doc.get_node(*target)
            .and_then(|n| n.template_contents())
            .unwrap_or(*target)
    }

    fn same_node(&self, x: &usize, y: &usize) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, mode: QuirksMode) {
        self.quirks_mode.set(mode);
    }

    fn append_before_sibling(&self, sibling: &usize, new_node: NodeOrText<usize>) {
        if self.dom_node_limit_exceeded.get().is_some() {
            return;
        }
        let parent = self
            .document
            .borrow()
            .parent_of(*sibling)
            .expect("append_before_sibling: sibling has no parent");
        match new_node {
            NodeOrText::AppendNode(c) => {
                self.flush_text();
                self.note_snapshot_changes([parent, c]);
                self.note_snapshot_changes(self.document.borrow().parent_of(c));
                self.note_insertion(parent, Some(c));
                // Detach if already attached (TreeSink contract: new_node can have an
                // old parent).
                self.document.borrow_mut().detach_from_parent(c);
                self.document
                    .borrow_mut()
                    .insert_child_before(parent, *sibling, c);
            }
            NodeOrText::AppendText(text) => {
                self.buffer_text(
                    TextTarget::Before {
                        parent,
                        sibling: *sibling,
                    },
                    &text,
                );
            }
        }
    }

    fn add_attrs_if_missing(&self, target: &usize, attrs: Vec<Attribute>) {
        if self.dom_node_limit_exceeded.get().is_some() {
            return;
        }
        let mut store = self.attributes.borrow_mut();
        let existing = store.entry(*target).or_default();
        let mut name_sets = self.attribute_names.borrow_mut();
        let known = name_sets.entry(*target).or_insert_with(|| {
            #[cfg(test)]
            self.attribute_name_sets_built
                .set(self.attribute_name_sets_built.get() + 1);
            existing.iter().map(|a| a.name.clone()).collect()
        });
        let missing: Vec<Attribute> = attrs
            .into_iter()
            .filter(|a| !known.contains(&a.name))
            .collect();
        if missing.is_empty() {
            return;
        }
        if self.root_attributes_frozen.get() {
            let mut reported = self.root_attributes_reported.borrow_mut();
            if reported.contains(target) {
                return;
            }
            reported.push(*target);
            let names: Vec<&str> = missing.iter().map(|a| a.name.local.as_ref()).collect();
            self.warnings.borrow_mut().push(
                RenderWarning::new(
                    WarningKind::StreamingContentIgnored,
                    format!(
                        "attributes {} of a repeated <html> or <body> tag arrived after pages \
                     were delivered; attributes of later repeated tags are ignored too",
                        names.join(", ")
                    ),
                )
                .node_id(Some(raikiri_traits::NodeId(*target as u64))),
            );
            return;
        }
        self.note_change_of(*target, true);
        known.extend(missing.iter().map(|a| a.name.clone()));
        existing.extend(missing);
    }

    fn remove_from_parent(&self, target: &usize) {
        if self.dom_node_limit_exceeded.get().is_some() {
            return;
        }
        self.flush_text();
        self.note_snapshot_changes(self.document.borrow().parent_of(*target));
        if let Some(parent) = self.document.borrow().parent_of(*target) {
            self.note_change_of(parent, false);
        }
        self.document.borrow_mut().detach_from_parent(*target);
    }

    fn reparent_children(&self, node: &usize, new_parent: &usize) {
        if self.dom_node_limit_exceeded.get().is_some() {
            return;
        }
        self.flush_text();
        self.note_snapshot_changes([*node, *new_parent]);
        self.note_change_of(*node, false);
        self.note_change_of(*new_parent, false);
        self.document
            .borrow_mut()
            .reparent_children(*node, *new_parent);
    }

    fn is_mathml_annotation_xml_integration_point(&self, handle: &usize) -> bool {
        // HTML5 §13.2.5 Tree construction: MathML `annotation-xml` element is
        // an HTML integration point iff its `encoding` attribute value is an
        // ASCII case-insensitive match for `text/html` or `application/xhtml+xml`.
        // Inspect metadata tables (qual_names + attributes) directly.
        let qual_names = self.qual_names.borrow();
        let Some(name) = qual_names.get(handle) else {
            return false;
        };
        if name.ns != ns!(mathml) || AsRef::<str>::as_ref(&name.local) != "annotation-xml" {
            return false;
        }
        let attributes = self.attributes.borrow();
        let Some(attrs) = attributes.get(handle) else {
            return false;
        };
        // HTML spec §13.2.5.32: duplicate attribute → ignore later occurrences
        // (first-wins). To honor the contract checked by `wire_side_tables` and
        // `sink_first_wins_on_duplicate_style_attribute`, use find() rather than
        // any(): take the first null-namespace encoding attribute and inspect only its value.
        let Some(encoding) = attrs
            .iter()
            .find(|a| a.name.ns == ns!() && AsRef::<str>::as_ref(&a.name.local) == "encoding")
        else {
            return false;
        };
        encoding.value.eq_ignore_ascii_case("text/html")
            || encoding.value.eq_ignore_ascii_case("application/xhtml+xml")
    }
}

/// A stylesheet-bearing element in `<head>`, retained in tree order so the
/// parse layer can interleave inline and fetched external sheets without
/// changing stylesheet collection order.
///
/// `<template>` subtrees are inert and skipped. An explicit stack avoids call
/// stack growth for attacker-controlled deep documents.
#[derive(Debug)]
pub(crate) enum HeadStylesheetSource {
    Inline {
        node_id: raikiri_traits::NodeId,
    },
    External {
        node_id: raikiri_traits::NodeId,
        href: String,
    },
}

/// Collect inline and external stylesheet elements in document order.
///
/// The sink still exposes only inline text in `UncascadedDocument` at finish;
/// this internal projection lets the post-parse network pass rebuild the same
/// vector with external responses at their actual `<link>` positions.
pub(crate) fn collect_head_stylesheet_sources(doc: &Document) -> Vec<HeadStylesheetSource> {
    use raikiri_traits::{Element, Node};

    let Some(head_id) = find_head_element(doc) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    walk_in_document_order(doc, head_id, |id, node| {
        let Some(el) = node.as_element() else {
            return Walk::Descend;
        };
        if is_stylesheet_style_element(&el) {
            if inline_stylesheet_has_content(doc, id) {
                out.push(HeadStylesheetSource::Inline { node_id: id });
            }
            // `<style>` contents are CSS text, not nested HTML elements.
            return Walk::SkipChildren;
        }
        if el.tag_name() == "link"
            && is_stylesheet_link(el.attr("rel"), el.attr("type"), el.attr("title"))
            && let Some(href) = el.attr("href")
        {
            let trimmed_href = href.trim();
            if !trimmed_href.is_empty() {
                out.push(HeadStylesheetSource::External {
                    node_id: id,
                    href: trimmed_href.to_owned(),
                });
            }
        }
        Walk::Descend
    });
    out
}

fn inline_stylesheet_text(doc: &Document, node_id: raikiri_traits::NodeId) -> String {
    if let Some(source) = doc.stylesheet_source(node_id.0 as usize) {
        return source.to_owned();
    }
    use raikiri_traits::{Dom, Node};

    let mut text = String::new();
    for child_id in doc.child_ids(node_id) {
        if let Some(child) = doc.node(child_id)
            && let Some(value) = child.text_content()
        {
            text.push_str(value);
        }
    }
    strip_xhtml_cdata_wrapper(&text)
}

/// Remove the XML CDATA wrapper used by XHTML WPT inline stylesheets.
///
/// HTML's style-data state leaves the wrapper in the text node when an XHTML
/// test is parsed through the HTML-compatible sink. CSS sees `<![CDATA[` as
/// invalid leading tokens otherwise, so the whole stylesheet is silently
/// dropped even though the same source is valid in an XML-aware browser.
fn strip_xhtml_cdata_wrapper(text: &str) -> String {
    let trimmed = text.trim();
    trimmed
        .strip_prefix("<![CDATA[")
        .and_then(|inner| inner.strip_suffix("]]>"))
        .map_or_else(|| text.to_owned(), ToOwned::to_owned)
}

/// Return whether an element is a stylesheet-bearing `<style>` element.
///
/// Host document CSS accepts HTML/XHTML and SVG style elements. SVG style
/// text also remains in its subtree so the SVG parser can apply paint-only
/// properties to the serialized vector content.
fn is_stylesheet_style_element(element: &impl raikiri_traits::Element) -> bool {
    element.tag_name() == "style"
        && matches!(
            element.namespace_uri(),
            None | Some("http://www.w3.org/1999/xhtml") | Some("http://www.w3.org/2000/svg")
        )
}

fn inline_stylesheet_has_content(doc: &Document, node_id: raikiri_traits::NodeId) -> bool {
    if let Some(source) = doc.stylesheet_source(node_id.0 as usize) {
        return !source.is_empty();
    }
    use raikiri_traits::{Dom, Node};

    doc.child_ids(node_id).any(|child_id| {
        let Some(child) = doc.node(child_id) else {
            return false;
        };
        child.text_content().is_some_and(|text| !text.is_empty())
    })
}

/// Inline stylesheet text paired with the `<style>` element's `media`
/// attribute.
pub(crate) fn extract_inline_stylesheets(doc: &Document) -> Vec<(String, Option<String>)> {
    let inline = |node_id| {
        (
            inline_stylesheet_text(doc, node_id),
            stylesheet_media_attribute(doc, node_id),
        )
    };
    let mut sources = collect_head_stylesheet_sources(doc)
        .into_iter()
        .filter_map(|source| match source {
            HeadStylesheetSource::Inline { node_id } => Some(inline(node_id)),
            HeadStylesheetSource::External { .. } => None,
        })
        .collect::<Vec<_>>();

    // WPT and browser HTML commonly place metadata `<style>` after the implicit
    // head, including directly in the body. Keep the existing head projection
    // first, then append body/outside-head styles in document order.
    sources.extend(
        collect_body_inline_stylesheet_ids(doc)
            .into_iter()
            .map(inline),
    );
    sources
}

/// The `media` attribute of a `<style>` or `<link>` element.
///
/// HTML Standard §4.2.4 and §4.2.6: the attribute is a media query list that
/// says which media the stylesheet applies to; when it is omitted the
/// stylesheet applies to all media. The cascade evaluates it.
pub(crate) fn stylesheet_media_attribute(
    doc: &Document,
    node_id: raikiri_traits::NodeId,
) -> Option<String> {
    use raikiri_traits::{Dom, Element, Node};

    doc.node(node_id)?
        .as_element()?
        .attr("media")
        .map(ToOwned::to_owned)
}

/// Non-empty stylesheet `<style>` elements outside `<head>`, in document
/// order. Their sheets end the sink's `stylesheet_sources`, one each.
pub(crate) fn collect_body_inline_stylesheet_ids(doc: &Document) -> Vec<raikiri_traits::NodeId> {
    use raikiri_traits::{Dom, Node};

    let head_id = find_head_element(doc);
    let mut out = Vec::new();
    walk_in_document_order(doc, doc.root_id(), |id, node| {
        if head_id == Some(id) {
            return Walk::SkipChildren;
        }
        if node
            .as_element()
            .is_some_and(|element| is_stylesheet_style_element(&element))
        {
            if inline_stylesheet_has_content(doc, id) {
                out.push(id);
            }
            return Walk::SkipChildren;
        }
        Walk::Descend
    });
    out
}

/// Find the `<head>` element in the Document tree.
/// It is usually the first child under `<html>`, but html5ever tree building
/// can place it elsewhere. Return None if a linear scan finds no head.
fn find_head_element(doc: &Document) -> Option<raikiri_traits::NodeId> {
    use raikiri_traits::{Dom, Element, Node};

    let mut head = None;
    walk_in_document_order(doc, doc.root_id(), |id, node| {
        if node.as_element().is_some_and(|el| el.tag_name() == "head") {
            head = Some(id);
            return Walk::Stop;
        }
        Walk::Descend
    });
    head
}

/// What [`walk_in_document_order`] does after visiting a node.
enum Walk {
    /// Visit the node's children next.
    Descend,
    /// Leave the node's descendants out.
    SkipChildren,
    /// End the walk.
    Stop,
}

/// Visit `root` and its descendants in document order, leaving out nodes
/// that are not in the document together with their subtrees. An explicit
/// stack keeps deeply nested markup from overflowing the call stack.
fn walk_in_document_order<'a>(
    doc: &'a Document,
    root: raikiri_traits::NodeId,
    mut visit: impl FnMut(
        raikiri_traits::NodeId,
        <Document as raikiri_traits::Dom>::NodeRef<'a>,
    ) -> Walk,
) {
    use raikiri_traits::{Dom, Node};

    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.node(id) else {
            continue;
        };
        if !node.is_in_document() {
            continue;
        }
        match visit(id, node) {
            Walk::Descend => {
                // Push in reverse so LIFO pop yields document order.
                let first_child = stack.len();
                stack.extend(doc.child_ids(id));
                stack[first_child..].reverse();
            }
            Walk::SkipChildren => {}
            Walk::Stop => return,
        }
    }
}

/// Find the first `<base>` element with a nonempty `href` inside `<head>`
/// in document (tree) order. Return `None` if there is none.
///
/// The HTML Standard's "document base URL" algorithm
/// (§4.2.7 The base element / §urls-and-fetching "document base URL")
/// uses the frozen base URL of the first `<base>` element **with an href
/// attribute** in the document, even if that attribute has an empty value.
/// This implementation cannot strictly reproduce that behavior:
/// `raikiri_traits::Element::attr` normalizes empty attribute values to `None`
/// (see the `disabled` attribute discussion in
/// `collect_external_stylesheet_hrefs`). Thus the trait cannot distinguish
/// `<base href="">` from `<base>` without an href attribute: it lacks a
/// `has_attribute` method, and adding one would expand the public raikiri-traits API.
/// Instead of the strict behavior (for example, in `<base href=""><base
/// href="https://cdn.example/">`, the first, empty href freezes the document
/// base URL and the second element is ignored), choose the first `<base>` with
/// a nonempty href. This gives nearly the same result for ordinary documents.
/// With only an empty-href `<base>`, joining against the fallback base URL
/// returns that same URL as ignoring the element would.
///
/// Search only inside the head with DFS, as in
/// `collect_external_stylesheet_hrefs`. Defer `<base>` elements in `<body>`:
/// this scope does not process stylesheet links outside `<head>`, so there
/// would be no stylesheet to which a body `<base>` could apply.
///
/// Trim href values. `Element::attr` filters only truly empty strings (`""`),
/// so whitespace-only `href="   "` values reach this code. Without trimming,
/// `Url::join("   ")` in `resolve_url` would resolve to the base URL itself
/// (as described for link hrefs in `collect_external_stylesheet_hrefs`),
/// mistaking an effectively empty href for an override.
pub(crate) fn find_document_base_href(doc: &Document) -> Option<String> {
    use raikiri_traits::{Element, Node};

    let head_id = find_head_element(doc)?;

    let mut base_href = None;
    walk_in_document_order(doc, head_id, |_, node| {
        if let Some(el) = node.as_element()
            && el.tag_name() == "base"
            && let Some(href) = el.attr("href")
        {
            let trimmed = href.trim();
            if !trimmed.is_empty() {
                base_href = Some(trimmed.to_string());
                return Walk::Stop;
            }
        }
        Walk::Descend
    });
    base_href
}

/// Collect `<link rel="stylesheet" href="...">` elements inside `<head>`
/// in document order.
///
/// Keep collection of external links scoped to head-only DFS. Body `<link>`
/// support is deferred separately from body inline `<style>` support.
/// Do not fetch resources here (`NetworkProvider` I/O): `TreeSink::finish()`
/// in this module must remain free of I/O. Adding observable side effects
/// to the sink would cross the wall/sink boundary. Collect hrefs only; defer
/// fetching to post-processing in `parse.rs::parse_with_sink`, where
/// `ParseOptions::network` and `base_url` are available.
///
/// Do not inspect the `disabled` boolean attribute. The
/// `raikiri_traits::Element::attr` contract normalizes valueless and empty
/// values (`disabled` and `disabled=""`) to `None` (see
/// `raikiri-dom/src/dom_impl.rs::ElementRef::attr` and its
/// `.filter(|s| !s.is_empty())`). The trait cannot inspect the **presence**
/// of a boolean attribute rather than its **value**, because it lacks
/// `has_attribute`. Adding that method would expand the public raikiri-traits
/// API and cross wall/traits; it is tracked as a separate follow-up.
///
/// The hrefs collected here are raw attribute values, not yet adjusted
/// for `<base>`. [`find_document_base_href`] separately locates and resolves
/// `<base href>` inside `<head>`. The choice of base URL for resolving each
/// href belongs to `parse.rs::fetch_external_stylesheets`. This function
/// only collects hrefs; it does not resolve URLs.
///
/// Preferred/selected stylesheet-set semantics for `rel="alternate stylesheet"`
/// with a `title` are not implemented. See the `is_stylesheet_link` docs for
/// why alternate links with nonempty titles are always excluded. Another
/// deviation remains, in the other direction, and is not covered there:
/// titled non-alternate links (preferred stylesheets) are always applied
/// because preferred sets are not tracked. Per spec, a named set other than
/// the preferred set should be disabled when there are multiple sets;
/// that behavior is missing for both `<link>` and `<style>`.
#[cfg(test)]
pub(crate) fn collect_external_stylesheet_hrefs(
    doc: &Document,
) -> Vec<(raikiri_traits::NodeId, String)> {
    collect_head_stylesheet_sources(doc)
        .into_iter()
        .filter_map(|source| match source {
            HeadStylesheetSource::Inline { .. } => None,
            HeadStylesheetSource::External { node_id, href } => Some((node_id, href)),
        })
        .collect()
}

/// Return true only if the `rel` token list includes `stylesheet` (ASCII
/// case-insensitive) and `type` is absent, empty, or `text/css`
/// (case-insensitive, ignoring MIME parameters).
/// This implements only the relevant external-resource-link checks from
/// HTML Standard §4.2.4 (The link element). `crossorigin`, `integrity`, and
/// `disabled` remain out of scope (see `collect_external_stylesheet_hrefs`).
/// `media` does not decide whether the sheet is fetched; it is recorded with
/// the sheet (see [`stylesheet_media_attribute`]) and evaluated by the cascade.
///
/// An empty `type` attribute (`type=""`) means no type was specified, just
/// as if the attribute were absent. The gate checks whether a MIME **value**
/// was specified, not merely whether the attribute exists, so an empty
/// value imposes no restriction (and is compatible with stylesheets).
/// `Element::attr` returns `Some("")` for `type=""`, intentionally distinguishing
/// it from absence (see `raikiri-dom::dom_impl::ElementRef::attr`). This
/// function therefore treats an empty value as unrestricted explicitly.
///
/// For nonempty `type`, ignore anything after `;` (a MIME parameter, such as
/// `text/css; charset=utf-8`). This matches browsers' actual "type attribute
/// gate": they ignore parameters and compare only the MIME essence.
///
/// If `rel` also contains `alternate` and `title` is nonempty, return
/// false unconditionally (do not apply the sheet). The CSSOM "add a CSS
/// style sheet" algorithm (<https://drafts.csswg.org/cssom/#add-a-css-style-sheet>)
/// only enables this type of sheet under these conditions:
///
/// - Step 4 changes the preferred stylesheet set name to this sheet's
///   title only if the alternate flag is unset and the preferred set name
///   is empty. Alternate sheets therefore cannot determine the preferred
///   set name.
/// - Step 5 unsets the disabled flag if the title is empty, matches the
///   preferred set name (when the last set name is null), or matches
///   the last set name selected by the user.
///
/// Therefore, whether an alternate sheet with a nonempty title is active
/// depends on titles of other `<link>` elements (which determine the
/// preferred set name) or the user's selected stylesheet set (last set name).
/// This crate tracks neither. This predicate sees only attributes of one
/// `<link>` and cannot make that decision, so it always excludes the sheet.
/// That does **not** mean the spec could never select such a sheet; rather,
/// this predicate lacks the information needed to tell if it is selected.
/// An alternate sheet with an empty title remains applicable: the first
/// branch of step 5 (empty title) unsets the disabled flag unconditionally,
/// as before.
fn is_stylesheet_link(rel: Option<&str>, type_attr: Option<&str>, title: Option<&str>) -> bool {
    let Some(rel) = rel else {
        return false;
    };
    let mut has_stylesheet_token = false;
    let mut has_alternate_token = false;
    for token in rel.split_ascii_whitespace() {
        if token.eq_ignore_ascii_case("stylesheet") {
            has_stylesheet_token = true;
        } else if token.eq_ignore_ascii_case("alternate") {
            has_alternate_token = true;
        }
    }
    if !has_stylesheet_token {
        return false;
    }
    // Titled alternate stylesheet: excluded unconditionally, see doc
    // comment above. Checks non-emptiness directly (rather than relying on
    // `Element::attr`'s empty-string-to-`None` normalization at the sole
    // call site) so the predicate is self-consistent for any caller,
    // including this module's own unit tests below.
    if has_alternate_token && title.is_some_and(|t| !t.is_empty()) {
        return false;
    }
    type_attr.is_none_or(|t| t.is_empty() || mime_essence(t).eq_ignore_ascii_case("text/css"))
}

/// Copy the contents of the metadata tables (`qual_names` / `attributes`)
/// into raikiri-dom::Node.
///
/// - `qual_names`: if an element's namespace URI is not the HTML default
///   (`ns!(html)`), store it in `Node.namespace`; HTML uses optimized `None`.
/// - `attributes`: copy null-namespace attributes to raikiri-dom and preserve
///   namespace-qualified attributes such as SVG `xlink:href` with their
///   namespace URI, prefix, and local name. Separate `style` into
///   `Node.inline_style`; store the rest in ordered `Node.attributes`.
///
/// This single-pass conversion runs once, during `finish()`. During parsing,
/// only the metadata tables (RefCell) change; Node remains unchanged.
/// Bulk population on finish handles attributes supplied by html5ever in
/// either add_attrs_if_missing / create_element callback order.
fn wire_side_tables(
    doc: &mut Document,
    qual_names: &FxHashMap<usize, QualName>,
    attributes: &FxHashMap<usize, Vec<Attribute>>,
) {
    for (idx, name) in qual_names {
        if *idx == OVERFLOW_HANDLE {
            continue;
        }
        // Keep Node.namespace = None for the default HTML namespace (optimized path).
        // Store other svg / mathml / xml / ... namespace URIs as SmolStr.
        let namespace =
            (name.ns != ns!(html)).then(|| SmolStr::new(AsRef::<str>::as_ref(&name.ns)));
        let prefix = name
            .prefix
            .as_ref()
            .map(|prefix| SmolStr::new(AsRef::<str>::as_ref(prefix)));
        if namespace.is_some() || prefix.is_some() {
            doc.set_element_namespace_info(*idx, namespace, prefix);
        }
    }
    for (idx, attrs) in attributes {
        let mut inline_style: Option<SmolStr> = None;
        let mut native: Vec<(SmolStr, SmolStr)> = Vec::with_capacity(attrs.len());
        let mut namespaced = Vec::new();
        for a in attrs {
            if a.name.ns != ns!() {
                namespaced.push((
                    SmolStr::new(AsRef::<str>::as_ref(&a.name.ns)),
                    a.name
                        .prefix
                        .as_ref()
                        .map(|prefix| SmolStr::new(AsRef::<str>::as_ref(prefix))),
                    SmolStr::new(AsRef::<str>::as_ref(&a.name.local)),
                    SmolStr::new(a.value.as_ref()),
                ));
                continue;
            }
            let local = AsRef::<str>::as_ref(&a.name.local);
            if local == "style" {
                // The Element trait maps empty `style=""` to None. Keep the raw value
                // on Node without normalizing it at this boundary; dom_impl filters it.
                // html5ever is expected to deduplicate attributes during parsing, but do
                // not depend on that: defensively use first-wins. This matches
                // Node.attributes.find() first-match behavior and HTML spec §13.2.5.32,
                // which says to ignore later occurrences of duplicate attributes.
                if inline_style.is_none() {
                    inline_style = Some(SmolStr::new(a.value.as_ref()));
                }
                continue;
            }
            native.push((SmolStr::new(local), SmolStr::new(a.value.as_ref())));
        }
        if let Some(source) = inline_style {
            doc.set_element_inline_style(*idx, Some(source));
        }
        if !native.is_empty() {
            doc.set_element_attributes(*idx, native);
        }
        for (namespace, prefix, local, value) in namespaced {
            let _ = doc.set_element_namespaced_attribute(*idx, namespace, prefix, local, value);
        }
    }
}

/// Convert html5ever `QuirksMode` to raikiri-native `QuirksMode`
/// without exposing an html5ever type in raikiri-traits.
fn convert_quirks(mode: QuirksMode) -> raikiri_traits::QuirksMode {
    match mode {
        QuirksMode::Quirks => raikiri_traits::QuirksMode::Quirks,
        QuirksMode::LimitedQuirks => raikiri_traits::QuirksMode::LimitedQuirks,
        QuirksMode::NoQuirks => raikiri_traits::QuirksMode::NoQuirks,
    }
}

/// Turn the tree builder's state into an [`UncascadedDocument`]: copy the
/// metadata tables onto the nodes, record the quirks mode, mark in-document
/// nodes and extract inline stylesheets.
fn assemble_document(
    mut document: Document,
    warnings: Vec<RenderWarning>,
    qual_names: &FxHashMap<usize, QualName>,
    attributes: &FxHashMap<usize, Vec<Attribute>>,
    quirks_mode: raikiri_traits::QuirksMode,
) -> UncascadedDocument {
    // Copy metadata tables into raikiri-dom::Node.
    // qual_names → Node.namespace (non-HTML only).
    // attributes → Node.attributes (null namespace, excluding style) + Node.inline_style.
    wire_side_tables(&mut document, qual_names, attributes);

    // Store the value reported by html5ever's set_quirks_mode callback on the
    // Document itself. The cascade (raikiri-style id/class selector matching)
    // reads it through `impl StyleDom for Document`.
    document.set_quirks_mode(quirks_mode);

    // Remove the old strip_non_element_stubs behavior (which physically removed
    // pseudo-tag "#comment" and "#pi" Elements from the tree).
    // Persist Comment and ProcessingInstruction as the NodeData::Comment and
    // NodeData::ProcessingInstruction variants in the tree, matching WHATWG
    // DOM §4 NodeType. Both variants have their IS_IN_DOCUMENT bit cleared
    // by `mark_in_document_flags` step 2. Therefore:
    //
    // - The TaffyChildIter is_in_document filter excludes them from layout child
    //   counts (raikiri-dom/src/layout/dispatch.rs:38,61,71).
    // - extract_inline_stylesheets / find_head_element / find_body skip them via
    //   the is_in_document() and Element gates.
    // - All cascade and paint traversals skip them through the same gates.
    //
    // Clear IS_IN_DOCUMENT on detached template contents, detached nodes
    // (transient foster parenting), and Comment/PI nodes. Do this before
    // extract_inline_stylesheets, which skips them through the
    // is_in_document() gate.
    document.mark_in_document_flags();

    let stylesheet_sources = extract_inline_stylesheets(&document)
        .into_iter()
        .map(|(source, media)| crate::StylesheetSource::new(source, media))
        .collect();
    UncascadedDocument {
        dom: document,
        stylesheet_sources,
        user_stylesheet_sources: Vec::new(),
        user_stylesheet_insertion_index: 0,
        warnings,
        quirks_mode,
    }
}

/// Every element handle the tree builder holds, in the order
/// [`TreeBuilder::trace_handles`] reports them: its stack of open elements
/// from the root down, then the list of active formatting elements and its
/// head and form element pointers. The document handle is left out.
///
/// The tree builder does not tell the sink about every element it pops, so
/// this is the only way to see which elements may still receive children.
/// The list over-approximates the stack of open elements; the streaming
/// layout's stable frontier search narrows it to the elements still open.
pub(crate) fn traced_handles(builder: &TreeBuilder<usize, RaikiriTreeSink>) -> Vec<usize> {
    collect_traced(|tracer| builder.trace_handles(tracer))
}

/// [`traced_handles`] for xml5ever's tree builder: its stack of open
/// elements from the root down, then the element it is working on.
pub(crate) fn traced_xml_handles(builder: &XmlTreeBuilder<usize, RaikiriTreeSink>) -> Vec<usize> {
    collect_traced(|tracer| builder.trace_handles(tracer))
}

/// The handles a tree builder reports to the tracer it is given, without the
/// first, which is the document itself.
fn collect_traced(trace: impl FnOnce(&dyn Tracer<Handle = usize>)) -> Vec<usize> {
    struct Collect(RefCell<Vec<usize>>);
    impl Tracer for Collect {
        type Handle = usize;
        fn trace_handle(&self, node: &usize) {
            self.0.borrow_mut().push(*node);
        }
    }
    let collect = Collect(RefCell::new(Vec::new()));
    trace(&collect);
    let mut handles = collect.0.into_inner();
    handles.remove(0);
    handles
}

#[cfg(test)]
mod tests;
