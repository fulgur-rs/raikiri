use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

use selectors::attr::{AttrSelectorOperator, CaseSensitivity, ParsedCaseSensitivity};
use selectors::parser::{
    Combinator, NthOfSelectorData, NthSelectorData, RelativeSelector, Selector, SelectorIter,
    SelectorList,
};

use crate::style_dom::{
    StyleDom, StyleElement, StyleNode, StyleNodeId, StyleNodeKind, StyleQuirksMode,
};
use crate::{Direction, PseudoElem, RaikiriSelectorImpl};

use crate::error::{CascadeError, CascadeLimitKind};

use super::collect::{Specificity, specificity_of};
use super::lang::{effective_language, lang_pseudo_matches};
use super::resolve_directionality;

mod class_index;
use class_index::ClassLookup;
mod filtered_nth;
use filtered_nth::FilteredNthCache;
mod later_sibling;
use later_sibling::{LaterSiblingCache, LaterSiblingKey, LaterSiblingPlan};
mod has_cache;
use has_cache::HasCache;

/// The matching parameters that stay constant for one whole match call — a
/// stylesheet cascade walk, or one [`crate::SelectorQuery`] entry-point call.
///
/// Per-candidate values (the element, its id, its ancestor chain and the
/// `:has()` anchor binding) remain explicit parameters of the matcher
/// functions, because combinator and `:has()` searches change them while
/// everything bundled here is passed through unchanged.
pub(crate) struct MatchContext<'a, D: StyleDom> {
    pub(crate) dom: &'a D,
    pub(crate) quirks_mode: StyleQuirksMode,
    /// The `:scope` element, if any; see the `Component::Scope` arm of
    /// [`compound_matches`].
    pub(crate) scope: Option<StyleNodeId>,
    /// Whether detached siblings count as candidates; see
    /// [`is_candidate_element`].
    pub(crate) allow_detached: bool,
    pub(crate) caches: &'a MatchCaches,
}

// Implemented by hand: `#[derive]` would add a `D: Clone`/`D: Copy` bound,
// although only `&D` is stored.
impl<D: StyleDom> Clone for MatchContext<'_, D> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<D: StyleDom> Copy for MatchContext<'_, D> {}

impl<'a, D: StyleDom> MatchContext<'a, D> {
    pub(crate) fn new(
        dom: &'a D,
        quirks_mode: StyleQuirksMode,
        scope: Option<StyleNodeId>,
        allow_detached: bool,
        caches: &'a MatchCaches,
    ) -> Self {
        Self {
            dom,
            quirks_mode,
            scope,
            allow_detached,
            caches,
        }
    }
}

/// Parents with fewer direct children (of any node kind) than this are
/// scanned directly instead of getting a cached [`SiblingInfo`]. A deep,
/// narrow tree would otherwise pay one `Vec` plus one map allocation per
/// parent for a scan that is already cheap.
const SIBLING_CACHE_MIN_CHILDREN: usize = 8;

/// Memoized matching facts shared by every match performed through one
/// [`MatchContext`].
///
/// # Soundness precondition
///
/// Entries depend on the DOM and matching parameters, so the DOM must not change
/// while a `MatchCaches` is alive. Callers create one per stylesheet cascade
/// (which borrows the DOM immutably for the whole walk) or per
/// [`crate::SelectorQuery`] call; [`StyleDom`] reads never mutate.
///
/// The language and directionality memos are keyed by element id alone.
/// That is sound because every ancestor slice the matcher passes alongside an
/// element is that element's own ancestor chain (as seen from the walk's
/// starting point): combinator and `:has()` searches only ever shrink,
/// extend, or pass through the subject's chain, never pair an element with a
/// different one. The `:has()` search path is kept between searches on the
/// same basis, see [`seed_ancestor_path`].
///
/// # Re-entrancy
///
/// Building a [`SiblingInfo`], an effective language or a directionality
/// only reads the DOM and never calls back into the matcher, so it cannot
/// re-enter their `RefCell`s. Filtered ranks do call back into the matcher;
/// their cache borrow ends before construction and their budget is checked
/// again afterwards. No borrow is ever held across a matcher recursion.
#[derive(Default)]
pub(crate) struct MatchCaches {
    /// A single-candidate query cannot amortize indexing a wide sibling list.
    single_match: bool,
    work: Rc<SelectorWork>,
    /// Filtered sibling ranks, bounded per immutable match operation.
    filtered_nth: RefCell<FilteredNthCache>,
    /// Left-side results of `~` frames; see [`LaterSiblingCache`].
    later_siblings: RefCell<LaterSiblingCache>,
    /// Keyed by `(parent_id, allow_detached)`; see [`SiblingInfo`].
    siblings: RefCell<FxHashMap<(StyleNodeId, bool), Rc<SiblingInfo>>>,
    /// Effective content language per element id; see [`effective_language`].
    languages: RefCell<FxHashMap<StyleNodeId, Rc<str>>>,
    /// Resolved directionality per element id; see [`resolve_directionality`].
    directions: RefCell<FxHashMap<StyleNodeId, Direction>>,
    /// Directionality each element passes to its children, recorded for the
    /// ancestors a resolution walked through; see [`resolve_directionality`].
    inherited_directions: RefCell<FxHashMap<StyleNodeId, Direction>>,
    /// `:has()` results per anchor; see [`HasCache`].
    has: RefCell<HasCache>,
    /// Reusable buffers for `:has()` searches; see [`HasScratch`].
    has_scratch: RefCell<Vec<HasScratch>>,
}

/// Buffers for one `:has()` relative-selector search, reused across searches
/// so each evaluation does not allocate a fresh ancestor path and stack.
///
/// They live in a pool rather than a single slot so that a search started
/// while another is in progress gets its own buffers. The parser currently
/// rejects `:has()` nested inside `:has()`, so the pool normally holds one
/// entry.
#[derive(Default)]
struct HasScratch {
    /// The ancestor chain of the candidate being matched, root-most first.
    ///
    /// It is not cleared between searches: the next anchor's chain usually
    /// shares a long prefix with what the last search left here, and
    /// [`seed_ancestor_path`] copies only the rest.
    path: Vec<StyleNodeId>,
    /// Pending candidates with the `path` length to truncate to first.
    stack: Vec<(StyleNodeId, usize)>,
}

/// Shared deterministic work count for one immutable matching operation.
/// Keep the remaining count separate so the hot path updates just one word.
pub(super) struct SelectorWork {
    left: Cell<u64>,
    limit: Cell<Option<u64>>,
}

impl Default for SelectorWork {
    fn default() -> Self {
        Self::new(None)
    }
}

impl SelectorWork {
    pub(super) fn new(limit: Option<u64>) -> Self {
        Self {
            left: Cell::new(limit.unwrap_or(u64::MAX)),
            limit: Cell::new(limit),
        }
    }

    #[inline]
    pub(super) fn charge(&self, amount: u64) -> Result<(), CascadeError> {
        let left = self.left.get();
        if amount > left {
            return self.overflow(amount, left);
        }
        self.left.set(left - amount);
        Ok(())
    }

    pub(super) fn count(&self) -> u64 {
        self.limit.get().unwrap_or(u64::MAX) - self.left.get()
    }

    #[cold]
    #[inline(never)]
    fn overflow(&self, amount: u64, left: u64) -> Result<(), CascadeError> {
        if let Some(limit) = self.limit.get() {
            return Err(CascadeError::LimitExceeded {
                kind: CascadeLimitKind::SelectorWork,
                limit,
                actual: (limit - left).saturating_add(amount),
            });
        }
        self.left.set(0);
        Ok(())
    }

    #[cfg(test)]
    fn reset(&self, limit: Option<u64>) {
        self.limit.set(limit);
        self.left.set(limit.unwrap_or(u64::MAX));
    }
}

impl MatchCaches {
    pub(crate) fn with_work_limit(limit: Option<u64>) -> Self {
        Self::with_query_work(Rc::new(SelectorWork::new(limit)), false)
    }

    pub(super) fn with_query_work(work: Rc<SelectorWork>, single_match: bool) -> Self {
        Self {
            single_match,
            work,
            filtered_nth: RefCell::new(if single_match {
                FilteredNthCache::with_limits(0, 0)
            } else {
                FilteredNthCache::default()
            }),
            later_siblings: RefCell::default(),
            siblings: RefCell::default(),
            languages: RefCell::default(),
            directions: RefCell::default(),
            inherited_directions: RefCell::default(),
            has: RefCell::default(),
            has_scratch: RefCell::default(),
        }
    }

    pub(crate) fn work_count(&self) -> u64 {
        self.work.count()
    }

    /// One-shot queries scan filtered ranks and `:has()` sibling roots directly
    /// rather than building indexes intended for repeated candidates.
    pub(super) fn for_single_match() -> Self {
        Self::with_query_work(Rc::default(), true)
    }

    /// Takes a [`HasScratch`] from the pool (or a new one), with an empty
    /// stack. Its `path` still holds what the previous search left, which
    /// [`seed_ancestor_path`] reconciles with the next anchor's chain.
    fn take_has_scratch(&self) -> HasScratch {
        let mut scratch = self.has_scratch.borrow_mut().pop().unwrap_or_default();
        scratch.stack.clear();
        scratch
    }

    /// Returns a [`HasScratch`] to the pool, keeping its capacity.
    fn return_has_scratch(&self, scratch: HasScratch) {
        self.has_scratch.borrow_mut().push(scratch);
    }

    /// The effective content language of `elem` (see [`effective_language`]),
    /// computed once per element.
    ///
    /// The ancestor walk stops at the first ancestor whose language is
    /// already recorded, and records every ancestor it passes: those carry
    /// no language of their own, so they share the element's.
    /// Each element is then walked over at most once per matcher instead of
    /// once per descendant that asks.
    fn content_language<D: StyleDom, E: StyleElement>(
        &self,
        dom: &D,
        elem: &E,
        elem_id: StyleNodeId,
        ancestors: &[StyleNodeId],
    ) -> Result<Rc<str>, CascadeError> {
        if let Some(lang) = self.languages.borrow().get(&elem_id) {
            return Ok(Rc::clone(lang));
        }
        let (lang, walked) = effective_language(
            dom,
            elem,
            ancestors,
            |ancestor_id| self.languages.borrow().get(&ancestor_id).cloned(),
            || self.work.charge(1),
        )?;
        let mut languages = self.languages.borrow_mut();
        for &ancestor_id in &ancestors[walked..] {
            languages.insert(ancestor_id, Rc::clone(&lang));
        }
        languages.insert(elem_id, Rc::clone(&lang));
        Ok(lang)
    }

    /// The directionality of `elem`, computed once per element.
    fn directionality<D: StyleDom, E: StyleElement>(
        &self,
        dom: &D,
        elem: &E,
        elem_id: StyleNodeId,
        ancestors: &[StyleNodeId],
    ) -> Result<Direction, CascadeError> {
        if let Some(&dir) = self.directions.borrow().get(&elem_id) {
            return Ok(dir);
        }
        let (dir, inherited_from) = resolve_directionality(
            dom,
            elem,
            elem_id,
            ancestors,
            |ancestor| self.inherited_directions.borrow().get(&ancestor).copied(),
            || self.work.charge(1),
        )?;
        if let Some(start) = inherited_from {
            let mut inherited = self.inherited_directions.borrow_mut();
            for &ancestor in &ancestors[start..] {
                inherited.insert(ancestor, dir);
            }
            inherited.insert(elem_id, dir);
        }
        self.directions.borrow_mut().insert(elem_id, dir);
        Ok(dir)
    }

    /// The cached [`SiblingInfo`] for `parent_id`, built on first use, or
    /// `None` when the parent has fewer than [`SIBLING_CACHE_MIN_CHILDREN`]
    /// direct children and the caller should scan directly instead.
    #[cfg(test)]
    pub(crate) fn cached_sibling_parents(&self) -> usize {
        self.siblings.borrow().len()
    }

    fn sibling_info<D: StyleDom>(
        &self,
        dom: &D,
        parent_id: StyleNodeId,
        allow_detached: bool,
    ) -> Result<Option<Rc<SiblingInfo>>, CascadeError> {
        let key = (parent_id, allow_detached);
        if let Some(info) = self.siblings.borrow().get(&key) {
            return Ok(Some(Rc::clone(info)));
        }
        let mut children = 0;
        for _ in dom.child_ids(parent_id).take(SIBLING_CACHE_MIN_CHILDREN) {
            self.work.charge(1)?;
            children += 1;
        }
        if children < SIBLING_CACHE_MIN_CHILDREN {
            return Ok(None);
        }
        let info = Rc::new(SiblingInfo::build(
            dom,
            parent_id,
            allow_detached,
            &self.work,
        )?);
        self.siblings.borrow_mut().insert(key, Rc::clone(&info));
        Ok(Some(info))
    }
}

/// The candidate element children of one parent, precomputed so that
/// unfiltered structural pseudo-classes ([`matches_nth`]) and the `+`
/// combinator ([`immediate_preceding_sibling`]) answer in O(1) per element
/// instead of rescanning the sibling list.
///
/// Uses exactly the filter of [`sibling_position`]: a child counts when
/// [`is_candidate_element`] accepts it and it resolves to an element.
struct SiblingInfo {
    /// Candidate element children in document order.
    elements: Vec<StyleNodeId>,
    /// Index into `elements` for each candidate child.
    index_of: FxHashMap<StyleNodeId, usize>,
    /// Per entry of `elements`: its 1-based position among candidates with
    /// the same tag name, and the number of such candidates.
    of_type: Vec<(i32, i32)>,
}

impl SiblingInfo {
    fn build<D: StyleDom>(
        dom: &D,
        parent_id: StyleNodeId,
        allow_detached: bool,
        work: &SelectorWork,
    ) -> Result<Self, CascadeError> {
        let mut elements = Vec::new();
        // Per element: its tag group and its 1-based index within that group.
        let mut groups: Vec<(usize, i32)> = Vec::new();
        // Groups are keyed by exact tag-name equality, the same comparison
        // `sibling_position` uses for the `-of-type` variants. Only distinct
        // tags allocate.
        let mut group_of_tag: HashMap<String, usize> = HashMap::new();
        let mut group_totals: Vec<i32> = Vec::new();
        for child_id in dom.child_ids(parent_id) {
            work.charge(1)?;
            if !is_candidate_element(dom, child_id, allow_detached) {
                continue;
            }
            let Some(child_node) = dom.node(child_id) else {
                continue; // cov:ignore: is_candidate_element already required a node for this id
            };
            let Some(sibling) = child_node.as_element() else {
                continue; // cov:ignore: is_candidate_element already required an element node
            };
            let tag = sibling.tag_name();
            let group = match group_of_tag.get(tag) {
                Some(&group) => group,
                None => {
                    group_of_tag.insert(tag.to_owned(), group_totals.len());
                    group_totals.push(0);
                    group_totals.len() - 1
                }
            };
            group_totals[group] += 1;
            groups.push((group, group_totals[group]));
            elements.push(child_id);
        }
        let index_of = elements
            .iter()
            .enumerate()
            .map(|(index, &id)| (id, index))
            .collect();
        let of_type = groups
            .into_iter()
            .map(|(group, index)| (index, group_totals[group]))
            .collect();
        Ok(Self {
            elements,
            index_of,
            of_type,
        })
    }
}

/// Matches one compound selector against `elem`, stopping when `iter` reaches the
/// next combinator or the end of the selector.
///
/// Both the initial rightmost-compound check in [`match_complex_selector_list`]
/// and candidate checks across combinators ([`match_combinator_chain`] /
/// [`match_from_element`]) use this function. Ancestor checks for descendant/child
/// combinators and sibling checks for NextSibling/LaterSibling share this helper.
/// It extracts the former `match_simple_selectors` body without changing any
/// per-component matching logic.
///
/// Iterating `iter: &mut SelectorIter` with `for component in iter` stops
/// at a combinator by the `selectors` crate's own contract (`Selector::iter`
/// documentation, verbatim:
/// "Returns an iterator over this selector in matching order
/// (right-to-left). When a combinator is reached, the iterator will return
/// None, and next_sequence() may be called to continue to the next
/// sequence."). `Component::Combinator` never appears as a component in this
/// loop: `SelectorIter::next()` stores the combinator internally and returns
/// `None`. The caller must distinguish a `false` result from a successful
/// compound followed by another combinator. It calls `iter.next_sequence()`
/// for the latter case; `true` only means no component of this compound failed.
///
/// Returns `true` if every component in this compound matches:
/// - `Component::LocalName(name)` — compare `elem.tag_name()` with
///   `eq_ignore_ascii_case`.
/// - `Component::ExplicitUniversalType` — always matches.
/// - `Component::ID` — compare with `elem.id()` (CSS Selectors L4
///   <https://www.w3.org/TR/selectors-4/#id-selectors>, verbatim: "When
///   matching against a document which is in quirks mode, IDs must be
///   matched ASCII case-insensitively; ID selectors are otherwise
///   case-sensitive"). Use `eq_ignore_ascii_case` only when `quirks_mode` is
///   [`StyleQuirksMode::Quirks`]; [`StyleQuirksMode::NoQuirks`] and
///   [`StyleQuirksMode::LimitedQuirks`] use exact matching. "Limited-quirks"
///   has a distinct DOM Standard definition from "quirks mode" and is not folded.
/// - `Component::Class` — `elem.has_class()` /
///   `elem.has_class_ascii_case_insensitive()` (CSS Selectors L4
///   <https://www.w3.org/TR/selectors-4/#class-html>, verbatim: "When matching
///   against a document which is in quirks mode, class names must be matched
///   ASCII case-insensitively; class selectors are otherwise case-sensitive").
///   Use the same `quirks_mode` branch as for IDs. Both variants share the same
///   HTML-spec ASCII whitespace tokenisation; see [`StyleElement::has_class`].
/// - `Component::AttributeInNoNamespaceExists` / `Component::AttributeInNoNamespace`
///   — use `elem.attr()` (CSS Selectors L4
///   <https://www.w3.org/TR/selectors-4/#attribute-selectors>). For an existence
///   selector (`[foo]`), choose the `local_name` or `local_name_lower` lookup key
///   according to the element's namespace (see the relevant match arm).
///   For selectors with values, see [`resolve_case_sensitivity`].
/// - `Component::NonTSPseudoClass(PseudoClass::Lang(_) | PseudoClass::Dir(_))`
///   — resolve inherited effective language or directionality through
///   [`super::lang::language_range_matches`] / [`resolve_directionality`]
///   using `dom` and `ancestors` (the element's ancestor chain). This arm still
///   returns `false` for `PseudoClass::Hover` / `PseudoClass::Active`; dynamic
///   pseudo-classes remain outside the scope of this implementation.
/// - `Component::Root` (`:root`, CSS Selectors L4
///   §13.1 <https://www.w3.org/TR/selectors-4/#the-root-pseudo>) — matches
///   iff [`is_document_root_element`] (no element ancestor, in-document, and
///   immediate parent is the `Document` node). The matcher passes `ancestors`
///   root-first/immediate-parent-last — [`super::inherit::walk_from`]'s
///   doc establishes that only `StyleNodeKind::Element` nodes are ever
///   pushed onto `ancestor_path`, so an empty `ancestors` slice alone would
///   also hold for any disconnected root or fragment top-level child; the
///   parent + in-document checks exclude those, leaving exactly the spec's
///   "root of the document" (the `html` element in HTML documents).
/// - `Component::Scope` (`:scope`, CSS Selectors L4 §14.3.3
///   <https://www.w3.org/TR/selectors-4/#the-scope-pseudo>) — matches iff
///   `elem_id == scope` when a scope element is given, or falls back to
///   `:root` semantics ([`is_document_root_element`]) when it is not — the same
///   two-way rule the upstream `selectors` crate's own matcher applies to
///   this component (its `matching.rs`, `Component::Scope | Component::
///   ImplicitScope => match context.shared.scope_element { Some(e) => ...,
///   None => element.is_root() }`; this crate does not use that matcher,
///   but mirrors its rule here). `scope` is always `None` in a stylesheet
///   cascade (nothing here ever supplies one), so this arm never actually
///   changes cascade matching; it only takes effect through
///   [`crate::SelectorQuery::matches_scoped`], the DOM query entry point
///   `Element.matches`/`closest`/`querySelector`/`querySelectorAll` use
///   when their `this` is itself an `Element` (DOM §4.2.6, DOM §4.9).
/// - `Component::Empty` (`:empty`, CSS Selectors
///   L4 §13.2 <https://www.w3.org/TR/selectors-4/#the-empty-pseudo>) — see
///   [`matches_empty`] doc for the whitespace handling.
/// - `Component::Is` / `Component::Where` (`:is()` / `:where()`) — recursively
///   match their selector lists against the same element. Invalid branches
///   produced by forgiving parsing fail closed in the ordinary matcher, while
///   the rule-tree gate keeps the valid branches available.
/// - `Component::Has` (`:has()`) — evaluate each relative selector by binding
///   its `RelativeSelectorAnchor` to the subject and searching the appropriate
///   descendant or sibling region. Nested `:has()` is rejected by the parser
///   and remains a fail-closed matcher case.
/// - `Component::Nth(data)` (`:first-child`/`:last-child`/`:only-child`/
///   `:nth-child()`/`:nth-last-child()` and their `-of-type` counterparts,
///   CSS Selectors L4 §13.3/§13.4) — see
///   [`matches_nth`] doc for the sibling-position algorithm and its spec
///   citation. Reuses `ancestors.last().copied().unwrap_or_else(||
///   dom.root_id())` for its sibling-list parent — the exact same
///   root-fallback idiom [`match_combinator_chain`]'s `NextSibling`/
///   `LaterSibling` arms already established for
///   an unrelated reason (sibling lookup key, not a compound-match
///   target); both fall back for the same underlying reason ("the root
///   element's parent-in-tree is the Document node, not an `Element`, but
///   `StyleDom::child_ids` still works against it").
/// - `Component::NthOf(data)` (`:nth-child(An+B of S)` /
///   `:nth-last-child(An+B of S)`, CSS Selectors L4 §13.3.1/§13.3.2) — see
///   [`matches_nth_of`] for the filtered sibling-position algorithm. Each
///   direct element child is first matched against the stored selector-list
///   `S` using the same complex-selector matcher as a stylesheet selector;
///   only matching children contribute to the 1-based position.
///
/// `Component::RelativeSelectorAnchor` matches only when the enclosing
/// `:has()` matcher supplies the subject id; an anchor cannot match in an
/// ordinary stylesheet selector. Other components include namespace-qualified
/// attribute selectors (always `Component::AttributeOther`) and valued
/// attribute selectors with non-lowercase local names (also
/// `Component::AttributeOther`; an unvalued existence selector with a
/// non-lowercase name remains `AttributeInNoNamespaceExists` if it has no
/// explicit namespace; see the comment on `is_supported_selector_list` in
/// `ruletree.rs`). The `is_supported_selector_list` gate should already have
/// dropped these components when building the rule tree, but they still fail
/// matching as a safety net.
pub(crate) fn compound_matches<D: StyleDom, E: StyleElement>(
    ctx: MatchContext<'_, D>,
    iter: &mut SelectorIter<'_, RaikiriSelectorImpl>,
    elem: &E,
    elem_id: StyleNodeId,
    ancestors: &[StyleNodeId],
    relative_anchor: Option<StyleNodeId>,
) -> Result<bool, CascadeError> {
    use selectors::parser::Component;

    let dom = ctx.dom;
    let mut classes = ClassLookup::default();

    for component in iter {
        ctx.caches.work.charge(1)?;
        let component_matches = match component {
            Component::LocalName(local) => {
                // `local.name` is an Atom (`raikiri-style::Atom`); compare it to the tag name.
                elem.tag_name().eq_ignore_ascii_case(local.name.0.as_str())
            }
            Component::ExplicitUniversalType | Component::ExplicitAnyNamespace => true,
            Component::Namespace(_, uri) | Component::DefaultNamespace(uri) => {
                // The StyleElement contract uses None for the HTML namespace.
                elem.namespace_uri()
                    .unwrap_or("http://www.w3.org/1999/xhtml")
                    == uri.0.as_str()
            }
            Component::ExplicitNoNamespace => elem.namespace_uri() == Some(""),
            // CSS Selectors L4 id-selectors / class-html (verbatim
            // quoted on the function doc
            // above): ASCII-case-fold only under full quirks mode.
            // `LimitedQuirks` is a *separate* DOM Standard dfn from
            // "quirks mode" (confirmed via direct fetch of
            // <https://dom.spec.whatwg.org/#concept-document-quirks>) and
            // does not get the fold, matching `NoQuirks`.
            Component::ID(id) => match ctx.quirks_mode {
                StyleQuirksMode::Quirks => elem
                    .id()
                    .is_some_and(|elem_id| elem_id.eq_ignore_ascii_case(id.0.as_str())),
                StyleQuirksMode::NoQuirks | StyleQuirksMode::LimitedQuirks => {
                    elem.id() == Some(id.0.as_str())
                }
            },
            Component::Class(class) => classes.matches(
                elem,
                class.0.as_str(),
                ctx.quirks_mode == StyleQuirksMode::Quirks,
                &ctx.caches.work,
            )?,
            Component::AttributeInNoNamespaceExists {
                local_name,
                local_name_lower,
            } => {
                // Which key to look up under `elem.attr()` depends on
                // the *element's* namespace, unlike the with-value arm
                // below (whose lowercase guarantee comes from the
                // selector's own parse, not the element). HTML LS's
                // "attributes on HTML elements in HTML documents are
                // lowercased" scoping
                // (https://html.spec.whatwg.org/multipage/semantics-other.html#case-sensitivity-of-selectors)
                // only covers HTML-namespace elements — html5ever's
                // tokenizer/tree-builder already lower-cases attribute
                // names for those (confirmed via
                // `crates/raikiri-html/src/sink.rs`'s `wire_side_tables`,
                // which stores `a.name.local` verbatim with no extra
                // lowercasing pass of its own), so `local_name_lower` is
                // the correct — and actually-stored — key there. Foreign
                // (SVG/MathML) elements are outside that HTML LS scope:
                // html5ever's "adjust foreign attributes" step can
                // restore specific attributes to their original mixed
                // case (e.g. `viewBox`), and `wire_side_tables` stores
                // whatever case html5ever produced, unmodified — so
                // `local_name` (the selector's own, unmodified case) is
                // the correct key for those.
                let key = if elem.namespace_uri().is_none() {
                    local_name_lower
                } else {
                    local_name
                };
                elem.attr(key.0.as_str()).is_some()
            }
            Component::AttributeInNoNamespace {
                local_name,
                operator,
                value,
                case_sensitivity,
            } => match elem.attr(local_name.0.as_str()) {
                // Using `local_name` directly is safe only in this with-value arm; unlike
                // the `AttributeInNoNamespaceExists` arm above, the element's namespace does
                // not matter. The `selectors` crate parser chooses `AttributeInNoNamespace`
                // only when the *selector's own* local name is already ASCII-lowercase.
                // Other names become `Component::AttributeOther` and are dropped by
                // `is_supported_selector_list`. This lowercase guarantee comes from parsing
                // the selector, independent of whether the matched element is HTML or foreign,
                // so no namespace branch is needed here.
                Some(attr_value) => {
                    let case = resolve_case_sensitivity(*case_sensitivity, elem);
                    let (matched, compared) =
                        attribute_value_compare(*operator, attr_value, value.0.as_str(), case);
                    ctx.caches.work.charge(class_index::scan_work(compared))?;
                    matched
                }
                None => false,
            },
            Component::NonTSPseudoClass(pseudo) => match pseudo {
                crate::PseudoClass::Link | crate::PseudoClass::AnyLink => elem.is_link(),
                crate::PseudoClass::Visited => false,
                crate::PseudoClass::Focus => dom.focused_element() == Some(elem_id),
                crate::PseudoClass::FocusVisible => dom.focus_visible_element() == Some(elem_id),
                crate::PseudoClass::FocusWithin => {
                    let mut current = dom.focused_element();
                    while let Some(id) = current {
                        ctx.caches.work.charge(1)?;
                        if id == elem_id {
                            break;
                        }
                        current = dom.parent_id(id);
                    }
                    current.is_some()
                }
                // Both resolve an inherited property of the element, memoized
                // per element for the lifetime of `ctx.caches`.
                crate::PseudoClass::Lang(ranges) => lang_pseudo_matches(
                    ranges,
                    &ctx.caches.content_language(dom, elem, elem_id, ancestors)?,
                ),
                crate::PseudoClass::Dir(dir) => {
                    ctx.caches.directionality(dom, elem, elem_id, ancestors)? == *dir
                }
                // `:hover` and `:active` remain unsupported dynamic pseudo-classes.
                // `is_supported_selector_list` drops them when building the rule tree (pinned
                // by `ruletree::tests::pseudo_class_selector_still_dropped`). The test
                // `match_complex_selector_list_rejects_unsupported_component_via_safety_net`
                // invokes this function directly to check the defensive failure.
                crate::PseudoClass::Hover | crate::PseudoClass::Active => false,
            },
            Component::Root => is_document_root_element(dom, elem_id, ancestors),
            Component::Scope => match ctx.scope {
                Some(scope_id) => elem_id == scope_id,
                None => is_document_root_element(dom, elem_id, ancestors),
            },
            Component::Empty => matches_empty(ctx, elem_id)?,
            Component::Negation(selectors) => !selector_slice_matches_with_anchor(
                selectors.slice(),
                ctx,
                elem,
                elem_id,
                ancestors,
                relative_anchor,
            )?,
            Component::Is(selectors) | Component::Where(selectors) => {
                selector_slice_matches_with_anchor(
                    selectors.slice(),
                    ctx,
                    elem,
                    elem_id,
                    ancestors,
                    relative_anchor,
                )?
            }
            Component::Has(_) if relative_anchor.is_some() => false,
            Component::Has(relative_selectors) => {
                has_cache::matches(ctx, relative_selectors, elem_id, ancestors)?
            }
            Component::Nth(data) => {
                // Sibling-list parent: the element parent when present,
                // otherwise the true immediate parent (Document for the
                // document element, a DocumentFragment for fragment
                // top-level children) via `StyleDom::parent_id`. A detached
                // root with no parent has no sibling list at all.
                let Some(sibling_parent) =
                    ancestors.last().copied().or_else(|| dom.parent_id(elem_id))
                else {
                    return Ok(false);
                };
                matches_nth(ctx, sibling_parent, elem_id, elem.tag_name(), data)?
            }
            Component::NthOf(data) => {
                let Some(sibling_parent) =
                    ancestors.last().copied().or_else(|| dom.parent_id(elem_id))
                else {
                    return Ok(false);
                };
                matches_nth_of(
                    ctx,
                    sibling_parent,
                    elem_id,
                    elem.tag_name(),
                    data,
                    ancestors,
                )?
            }
            Component::RelativeSelectorAnchor => relative_anchor == Some(elem_id),
            _ => {
                // Other components (`AttributeOther`) should have been dropped during
                // rule-tree construction, but fail matching here as a safety net.
                false
            }
        };
        if !component_matches {
            return Ok(false);
        }
    }
    Ok(true)
}

/// CSS Text Module Level 4 "document white space character" (see
/// [`matches_empty`]'s doc for the full verbatim citation and provenance,
/// including the deliberate exclusion of form feed U+000C). For
/// HTML-parsed content this set is `{space, tab, line feed}`; carriage
/// return (U+000D) is also included — CSS Text 3 §4
/// <https://www.w3.org/TR/css-text-3/#white-space-processing> states it is
/// "treated identically to spaces (U+0020) in all respects", even though CR
/// is not itself a segment break (a segment break is line feed (U+000A) for
/// HTML-parsed content, per the same section).
///
/// CR-inclusion is not dead weight against a non-HTML-normalized
/// [`StyleDom`]: an HTML parser folds a *literal* CR/CRLF byte in the source
/// to LF during input-stream preprocessing, but a numeric character
/// reference such as `&#x0D;` is decoded to U+000D during tokenization,
/// *after* that normalization step, so a real DOM text node produced by a
/// conformant parser can and does contain a literal U+000D. §4's own
/// closing sentence on this point: "the character is preserved — and the
/// above rule observable — when encoded using an escape sequence
/// (`&#x0d;`)."
fn is_document_white_space(c: char) -> bool {
    matches!(c, '\u{0020}' | '\u{0009}' | '\u{000A}' | '\u{000D}')
}

/// `:empty` (CSS Selectors L4 §13.2
/// <https://www.w3.org/TR/selectors-4/#the-empty-pseudo>) — whether
/// `elem_id` has no children that count toward emptiness.
///
/// CSS Selectors Level 4 allows document whitespace characters in an empty
/// element. The implementation treats space, tab, line feed, and carriage
/// return as document whitespace, while non-empty text and element children
/// make the element non-empty. Comments and processing instructions do not.
///
/// CSS Text Level 4 defines document whitespace as spaces, tabs, and segment
/// breaks; HTML normalizes segment breaks to line feeds and treats carriage
/// return as a space.
/// <https://drafts.csswg.org/css-text-4/#white-space-rules>
///
/// # Node-kind coverage
///
/// [`StyleNodeKind`] has no CDATA/entity-reference variant — HTML parsing
/// produces neither (html5ever folds CDATA-section syntax outside foreign
/// content into a bogus comment per HTML LS tokenization, and HTML has no
/// entity-reference *nodes* the way XML does, only inline character
/// reference expansion during tokenization) — so only `Element` and `Text`
/// need an explicit arm below; `Comment` / `ProcessingInstruction` /
/// `DocumentFragment` (`<template>` contents live in a separate detached
/// tree per that variant's own doc, so they never appear in `child_ids`
/// here regardless) fall through to "does not affect emptiness", matching
/// the spec text's "comments, processing instructions, and other nodes
/// must not affect" clause.
pub(crate) fn matches_empty<D: StyleDom>(
    ctx: MatchContext<'_, D>,
    elem_id: StyleNodeId,
) -> Result<bool, CascadeError> {
    let dom = ctx.dom;
    for child_id in dom.child_ids(elem_id) {
        ctx.caches.work.charge(1)?;
        let empty = match dom.node(child_id) {
            Some(node) => match node.kind() {
                StyleNodeKind::Element => false,
                StyleNodeKind::Text => node
                    .text_content()
                    .unwrap_or("")
                    .chars()
                    .all(is_document_white_space),
                StyleNodeKind::Comment
                | StyleNodeKind::ProcessingInstruction
                | StyleNodeKind::DocumentFragment
                | StyleNodeKind::Document => true,
            },
            // cov:ignore: `child_ids` only ever yields ids that `dom.node`
            // resolves (`StyleDom` trait doc: "child_ids(id) returns an empty
            // iterator for invalid id", implying ids it does yield are valid) —
            // defensive fallback in the same posture as `match_from_element`'s
            // own `dom.node(elem_id)` guard.
            None => true,
        };
        if !empty {
            return Ok(false);
        }
    }
    Ok(true)
}

/// 1-based sibling position of `elem_id` among `parent_id`'s element children
/// (in-document only when `allow_detached` is false; same-tree elements when
/// true), both from the start and from the end, plus the total count of such
/// siblings — shared arithmetic behind `Component::Nth` and `Component::NthOf`
/// matching ([`matches_nth`] / [`matches_nth_of`]).
///
/// `of_type == false` (`:nth-child`/`:first-child`/`:last-child`/
/// `:only-child`) counts **all** element siblings regardless of tag; CSS
/// Selectors L3 §6.6 structural-pseudos preamble (verbatim, <https://www.w3.org/TR/selectors-3/#structural-pseudos> —
/// same feature, L4 does not change this): "Standalone text and other
/// non-element nodes are not counted when calculating the position of an
/// element in its list of siblings; index numbering starts at 1."
///
/// `of_type == true` (`:nth-of-type`/`:first-of-type`/`:last-of-type`/
/// `:only-of-type`) additionally restricts to siblings sharing `elem_tag`
/// — same source, verbatim: "an+b−1 siblings with the same expanded
/// element name". "Expanded element name" is tag name **and** namespace.
/// This sibling grouping currently compares local names only; unlike
/// selector-vs-element namespace matching, namespace-aware typed sibling
/// counting is not yet implemented. Plain `==` (not
/// `eq_ignore_ascii_case`, unlike the selector-vs-element `LocalName` arm)
/// — html5ever already normalises HTML tag names to lowercase before they
/// ever reach `StyleElement::tag_name`, and "expanded name" comparison for
/// non-HTML (SVG/MathML) content is case-sensitive per XML tag-name rules,
/// so exact comparison is correct for both.
///
/// When `selector_filter` is present, a child contributes only if it matches
/// at least one selector in that list. The candidate is evaluated with the
/// same `ancestors` and `ctx` as the element being matched, because all
/// direct siblings share that parent context.
///
/// This is the direct scan. [`matches_nth`] answers from a cached
/// [`SiblingInfo`] instead when the parent is wide enough to have one.
pub(crate) fn sibling_position<D: StyleDom>(
    ctx: MatchContext<'_, D>,
    parent_id: StyleNodeId,
    elem_id: StyleNodeId,
    elem_tag: &str,
    of_type: bool,
    selector_filter: Option<&[Selector<RaikiriSelectorImpl>]>,
    ancestors: &[StyleNodeId],
) -> Result<(i32, i32, i32), CascadeError> {
    let dom = ctx.dom;
    let mut total = 0i32;
    let mut index_from_start = 0i32;
    for child_id in dom.child_ids(parent_id) {
        ctx.caches.work.charge(1)?;
        let Some(child_node) = dom.node(child_id) else {
            continue; // cov:ignore: defensive against a detached/inert child_id that dom.node() can't resolve; no StyleDom impl in this crate's test corpus produces one.
        };
        // Candidates are already constrained to the subject's own parent (same
        // tree); `allow_detached` decides whether inert siblings count. See
        // `is_candidate_element` doc for the cascade vs query distinction.
        if !is_candidate_element(dom, child_id, ctx.allow_detached) {
            continue;
        }
        let Some(sibling) = child_node.as_element() else {
            continue;
        };
        if of_type && sibling.tag_name() != elem_tag {
            continue;
        }
        if let Some(selectors) = selector_filter
            && !selector_slice_matches(selectors, ctx, &sibling, child_id, ancestors)?
        {
            continue;
        }
        total += 1;
        if child_id == elem_id {
            index_from_start = total;
        }
    }
    let index_from_end = total - index_from_start + 1;
    Ok((index_from_start, index_from_end, total))
}

/// `Component::Nth` — covers `:first-child`/`:last-child`/`:only-child`/
/// `:nth-child()`/`:nth-last-child()` (CSS Selectors L4 §13.3
/// <https://www.w3.org/TR/selectors-4/#the-first-child-pseudo> area) and
/// their `-of-type` counterparts (§13.4
/// <https://www.w3.org/TR/selectors-4/#the-nth-of-type-pseudo> area) — the
/// `selectors` crate itself parses all ten syntaxes into this one
/// `Component` variant, distinguished only by `NthSelectorData::ty`
/// (`selectors` 0.39.0 `parser.rs`'s `NthSelectorData::only`/`first`/`last`
/// constructors and `parse_nth_pseudo_class`, the dependency's own public parse dispatch — not a Stylo reference).
///
/// The structural sibling-position rules are defined by Selectors Level 3
/// §6.6 and retained by Level 4.
///
/// Selectors **Level 3** §6.6
/// <https://www.w3.org/TR/selectors-3/#structural-pseudos> (verbatim,
/// again the same feature, unchanged by L4
/// except for the `An+B of S` extension handled by [`matches_nth_of`]):
/// "The :nth-child(an+b) pseudo-class notation represents an element that
/// has an+b-1 siblings before it in the document tree... The
/// :nth-last-child(an+b) pseudo-class notation represents an element that
/// has an+b-1 siblings after it... :first-child — Same as :nth-child(1)...
/// :last-child — Same as :nth-last-child(1)... :only-child — represents an
/// element that has no siblings... :nth-of-type(an+b) — an element that
/// has an+b-1 siblings with the same expanded element name before it...
/// :only-of-type — an element that has no siblings with the same expanded
/// element name."
///
/// Implementation: convert "an+b−1 siblings before/after" into a 1-based
/// index ([`sibling_position`]) and let `AnPlusB::matches_index` (the
/// `selectors` crate's own An+B arithmetic, already used as-is — no
/// hand-rolled micro-syntax math here) decide. `:only-*` is `total == 1`
/// directly (an element with exactly one matching sibling — itself — has
/// "no siblings" in the relevant filtered sense) rather than routing
/// through `an_plus_b`, matching how `NthSelectorData::only()` fixes
/// `an_plus_b` at a placeholder `AnPlusB(0, 1)` that was never meant to be
/// evaluated for this `ty`.
///
/// The root element (`parent_id` resolved by the caller to `ancestors.last()
/// .copied().unwrap_or_else(|| dom.root_id())` when there is no element
/// ancestor, see the `Component::Nth` arm's own comment in
/// [`compound_matches`]) trivially satisfies `:first-child`/
/// `:last-child`/`:only-child`/`:nth-child(1)` — it has zero element
/// siblings before or after it, which the "an+b-1 siblings before/after
/// it" framing above does not require a *parent element* to state, only a
/// sibling list (possibly of size 1, itself alone).
///
/// Wide parents answer from the [`SiblingInfo`] cached in `ctx.caches`, so a
/// sibling list of `n` elements costs O(n) in total rather than O(n) per
/// element. The cached positions use the same candidate filter and tag
/// comparison as [`sibling_position`], which still handles narrow parents.
fn matches_nth<D: StyleDom>(
    ctx: MatchContext<'_, D>,
    parent_id: StyleNodeId,
    elem_id: StyleNodeId,
    elem_tag: &str,
    data: &NthSelectorData,
) -> Result<bool, CascadeError> {
    let of_type = data.ty.is_of_type();
    let (from_start, from_end, total) =
        match ctx
            .caches
            .sibling_info(ctx.dom, parent_id, ctx.allow_detached)?
        {
            Some(info) => match info.index_of.get(&elem_id) {
                Some(&index) => {
                    let (from_start, total) = if of_type {
                        info.of_type[index]
                    } else {
                        // The element count of one sibling list fits in
                        // `i32`, the type `sibling_position` counts in.
                        (index as i32 + 1, info.elements.len() as i32)
                    };
                    (from_start, total - from_start + 1, total)
                }
                // Not a candidate itself (an inert subject with
                // `allow_detached = false`, which the cascade never visits):
                // `sibling_position` reports position 0 for that too, which
                // `matches_nth_position` rejects.
                None => (0, 0, 0),
            },
            // Without a selector filter `sibling_position` never reads the
            // ancestor chain.
            None => sibling_position(ctx, parent_id, elem_id, elem_tag, of_type, None, &[])?,
        };
    Ok(matches_nth_position(from_start, from_end, total, data))
}

/// `Component::NthOf` matching for CSS Selectors L4's `:nth-child(An+B of S)`
/// and `:nth-last-child(An+B of S)` forms. The specification defines the
/// position among the inclusive siblings that match `S`; the selector-list
/// matcher therefore runs for every direct element child before the normal
/// `An+B` arithmetic is applied.
///
/// Wide sibling lists share filter-specific ranks through [`FilteredNthCache`].
/// Small lists and entries exceeding its budget use the direct scan.
fn matches_nth_of<D: StyleDom>(
    ctx: MatchContext<'_, D>,
    parent_id: StyleNodeId,
    elem_id: StyleNodeId,
    elem_tag: &str,
    data: &NthOfSelectorData<RaikiriSelectorImpl>,
    ancestors: &[StyleNodeId],
) -> Result<bool, CascadeError> {
    let nth_data = data.nth_data();
    let (from_start, from_end, total) =
        match filtered_nth::position(ctx, parent_id, elem_id, data, ancestors)? {
            Some(position) => position,
            None => sibling_position(
                ctx,
                parent_id,
                elem_id,
                elem_tag,
                nth_data.ty.is_of_type(),
                Some(data.selectors()),
                ancestors,
            )?,
        };
    Ok(matches_nth_position(from_start, from_end, total, nth_data))
}

fn matches_nth_position(
    from_start: i32,
    from_end: i32,
    total: i32,
    data: &NthSelectorData,
) -> bool {
    if from_start == 0 {
        // Defensive: `elem_id` was not found among `parent_id`'s (filtered)
        // element children at all — unreachable given the cascade walk's
        // ancestor-path invariant (every `elem_id`/`parent_id` pair this is
        // ever called with really is a child/parent pair in the walked
        // tree), same posture as `match_from_element`'s own defensive
        // guards. Guards specifically against `AnPlusB(0, 0)`
        // (`:nth-child(0)`, a degenerate but syntactically valid selector)
        // spuriously matching via `matches_index(0) == true` if that
        // invariant were ever violated.
        // cov:ignore: unreachable given the invariant above; would need a
        // `StyleDom` impl that lies about an element's own parent to
        // exercise.
        return false;
    }
    if data.ty.is_only() {
        total == 1
    } else if data.ty.is_from_end() {
        data.an_plus_b.matches_index(from_end)
    } else {
        data.an_plus_b.matches_index(from_start)
    }
}

/// Matches a selector list against `elem` (and, for combinators, ancestor
/// elements in `ancestors` or preceding siblings found from `elem_id`).
///
/// # Combinator support
///
/// Initially only single-element (compound-only) matching was supported, and
/// the `is_supported_selector_list` gate in `ruletree.rs` dropped selectors
/// with combinators before they reached the rule tree. Descendant (space, CSS
/// Selectors L4 <https://www.w3.org/TR/selectors-4/#descendant-combinators>)
/// and child (`>`, <https://www.w3.org/TR/selectors-4/#child-combinators>) were
/// added first. Adjacent sibling (`+`,
/// <https://www.w3.org/TR/selectors-4/#adjacent-sibling-combinators>) and
/// general sibling (`~`,
/// <https://www.w3.org/TR/selectors-4/#general-sibling-combinators>) followed.
/// All four combinators are supported; see [`match_combinator_chain`]. The
/// CSSWG Editor's Draft <https://drafts.csswg.org/selectors-4/#complex>
/// describes matching a complex selector (verbatim; see the provenance note
/// in [`match_combinator_chain`]): "A given element ... is said to match a
/// complex selector when it matches the final compound selector ... in the
/// sequence, and every preceding unit of the sequence also matches an
/// element ..., with the correct relationship between consecutive units as
/// expressed by the combinators separating them". This function implements
/// that rule right-to-left, from `elem` to ancestors or siblings, by iterating
/// with `Selector::iter` and `SelectorIter::next_sequence`:
///
/// 1. Check the rightmost compound against `elem` with [`compound_matches`].
/// 2. If it fails, move to the next selector.
/// 3. Otherwise, inspect the next combinator with `iter.next_sequence()`:
///    - `None` means the entire selector matches.
///    - `Some(combinator)` delegates to [`match_combinator_chain`], which checks
///      the next compound against the immediate parent (child), any ancestor
///      (descendant), the immediate preceding sibling (next-sibling), or any
///      preceding sibling (later-sibling).
///
/// `ancestors` runs from the root to the immediate parent (`ancestors.last()`
/// is `elem`'s parent), following the DFS order of
/// [`super::inherit::walk_from`] (see its documentation). `elem_id` is
/// the id of `elem`. Sibling combinators use it as the stopping point when
/// searching [`StyleDom::child_ids`] for children before `elem` (see the
/// `NextSibling`/`LaterSibling` arms of [`match_combinator_chain`]). It is
/// also passed to [`compound_matches`]: structural pseudo-classes such as
/// `:root`, `:empty`, and `:nth-child()` need `dom`, `elem_id`, and
/// `ancestors.last()` (the parent), which the borrowed `elem` alone cannot
/// provide.
///
/// Returns the greatest specificity of any matching selector, or `None` if
/// none matches. `specificity_of` computes specificity for the whole complex
/// selector, across combinators; adding combinators did not change this call
/// because the `selectors` crate computes it from the complete selector.
pub(crate) fn match_complex_selector_list<D: StyleDom, E: StyleElement>(
    list: &SelectorList<RaikiriSelectorImpl>,
    ctx: MatchContext<'_, D>,
    elem: &E,
    elem_id: StyleNodeId,
    ancestors: &[StyleNodeId],
) -> Result<Option<Specificity>, CascadeError> {
    match_complex_selectors(list.slice().iter(), ctx, elem, elem_id, ancestors)
}

/// Returns the maximum specificity among the supplied conservative candidates.
pub(crate) fn match_complex_selectors<'s, D: StyleDom, E: StyleElement>(
    selectors: impl IntoIterator<Item = &'s Selector<RaikiriSelectorImpl>>,
    ctx: MatchContext<'_, D>,
    elem: &E,
    elem_id: StyleNodeId,
    ancestors: &[StyleNodeId],
) -> Result<Option<Specificity>, CascadeError> {
    let mut best: Option<Specificity> = None;
    for selector in selectors {
        if selector_matches(ctx, selector, elem, elem_id, ancestors)? {
            let spec = specificity_of(selector);
            best = Some(match best {
                Some(prev) => prev.max(spec),
                None => spec,
            });
        }
    }
    Ok(best)
}

fn selector_slice_matches<D: StyleDom, E: StyleElement>(
    selectors: &[Selector<RaikiriSelectorImpl>],
    ctx: MatchContext<'_, D>,
    elem: &E,
    elem_id: StyleNodeId,
    ancestors: &[StyleNodeId],
) -> Result<bool, CascadeError> {
    selector_slice_matches_with_anchor(selectors, ctx, elem, elem_id, ancestors, None)
}

fn selector_slice_matches_with_anchor<D: StyleDom, E: StyleElement>(
    selectors: &[Selector<RaikiriSelectorImpl>],
    ctx: MatchContext<'_, D>,
    elem: &E,
    elem_id: StyleNodeId,
    ancestors: &[StyleNodeId],
    relative_anchor: Option<StyleNodeId>,
) -> Result<bool, CascadeError> {
    for selector in selectors {
        if selector_matches_with_anchor(ctx, selector, elem, elem_id, ancestors, relative_anchor)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn selector_matches<D: StyleDom, E: StyleElement>(
    ctx: MatchContext<'_, D>,
    selector: &Selector<RaikiriSelectorImpl>,
    elem: &E,
    elem_id: StyleNodeId,
    ancestors: &[StyleNodeId],
) -> Result<bool, CascadeError> {
    selector_matches_with_anchor(ctx, selector, elem, elem_id, ancestors, None)
}

/// Matches a selector while optionally binding the internal
/// `RelativeSelectorAnchor` component generated for a `:has()` argument to a
/// particular element. Ordinary stylesheet selectors use [`selector_matches`]
/// and therefore cannot match that internal component.
fn selector_matches_with_anchor<D: StyleDom, E: StyleElement>(
    ctx: MatchContext<'_, D>,
    selector: &Selector<RaikiriSelectorImpl>,
    elem: &E,
    elem_id: StyleNodeId,
    ancestors: &[StyleNodeId],
    relative_anchor: Option<StyleNodeId>,
) -> Result<bool, CascadeError> {
    let mut iter = selector.iter();
    Ok(
        compound_matches(ctx, &mut iter, elem, elem_id, ancestors, relative_anchor)?
            && match iter.next_sequence() {
                None => true,
                Some(combinator) => match_combinator_chain(
                    ctx,
                    combinator,
                    elem_id,
                    ancestors,
                    selector,
                    iter,
                    relative_anchor,
                )?,
            },
    )
}

/// Matches the relative selector list stored by `:has()` against an anchor
/// element. `selectors` stores each relative selector with an internal
/// `RelativeSelectorAnchor` at its left edge, so the normal right-to-left
/// matcher can be reused once that marker is bound to `anchor_id`.
///
/// The search buffers come from [`MatchCaches`]' `:has()` scratch pool, so a
/// repeated evaluation reuses their capacity instead of allocating a root
/// list, two copies of the ancestor chain, and a stack every time.
fn has_relative_selector_matches<D: StyleDom>(
    ctx: MatchContext<'_, D>,
    relative_selectors: &[RelativeSelector<RaikiriSelectorImpl>],
    anchor_id: StyleNodeId,
    anchor_ancestors: &[StyleNodeId],
) -> Result<bool, CascadeError> {
    let mut scratch = ctx.caches.take_has_scratch();
    for relative_selector in relative_selectors {
        if relative_selector_matches(
            ctx,
            relative_selector,
            anchor_id,
            anchor_ancestors,
            &mut scratch,
        )? {
            ctx.caches.return_has_scratch(scratch);
            return Ok(true);
        }
    }
    ctx.caches.return_has_scratch(scratch);
    Ok(false)
}

/// Leaves `path` holding exactly `chain` (an anchor's ancestors) and charges
/// for what it had to copy, instead of copying the whole chain for every
/// anchor.
///
/// Every `:has()` search starts from its anchor's chain, and a stylesheet
/// walk or a `querySelectorAll` visits anchors in document order, so the next
/// anchor's chain mostly repeats what the last search left in `path`. A chain
/// of depth `n` that is visited top down would otherwise copy and charge
/// `n²/2` ids in all, even when every search ends at the anchor's first
/// child.
///
/// An element's ancestor chain is fixed for the lifetime of a
/// [`MatchCaches`] (see its soundness precondition), and `path` is always the
/// chain of the node at its end, extended downwards by the search. Two such
/// paths that hold the same node at the same depth therefore agree on every
/// position above it, so the positions where `path` and `chain` agree form a
/// prefix and a binary search finds where they part. Its `O(log depth)`
/// comparisons are not charged; only the ids copied are.
fn seed_ancestor_path<D: StyleDom>(
    ctx: MatchContext<'_, D>,
    path: &mut Vec<StyleNodeId>,
    chain: &[StyleNodeId],
) -> Result<(), CascadeError> {
    let (mut shared, mut end) = (0, path.len().min(chain.len()));
    while shared < end {
        let middle = shared + (end - shared) / 2;
        if path[middle] == chain[middle] {
            shared = middle + 1;
        } else {
            end = middle;
        }
    }
    debug_assert_eq!(
        path[..shared],
        chain[..shared],
        "an element was paired with two different ancestor chains"
    );
    ctx.caches.work.charge((chain.len() - shared) as u64)?;
    path.truncate(shared);
    path.extend_from_slice(&chain[shared..]);
    Ok(())
}

/// One relative selector of [`has_relative_selector_matches`]: seeds
/// `scratch` with the candidate roots and their shared ancestor chain, then
/// runs the region search.
fn relative_selector_matches<D: StyleDom>(
    ctx: MatchContext<'_, D>,
    relative_selector: &RelativeSelector<RaikiriSelectorImpl>,
    anchor_id: StyleNodeId,
    anchor_ancestors: &[StyleNodeId],
    scratch: &mut HasScratch,
) -> Result<bool, CascadeError> {
    scratch.stack.clear();
    seed_ancestor_path(ctx, &mut scratch.path, anchor_ancestors)?;
    match relative_selector.selector.combinator_at_parse_order(1) {
        Combinator::Child | Combinator::Descendant => {
            // The roots are the anchor's element children, so the anchor
            // joins their ancestor chain.
            ctx.caches.work.charge(1)?;
            scratch.path.push(anchor_id);
            let depth = scratch.path.len();
            for id in ctx.dom.child_ids(anchor_id) {
                ctx.caches.work.charge(1)?;
                if is_candidate_element(ctx.dom, id, ctx.allow_detached) {
                    scratch.stack.push((id, depth));
                }
            }
        }
        Combinator::NextSibling | Combinator::LaterSibling => {
            let Some(parent_id) = anchor_ancestors
                .last()
                .copied()
                .or_else(|| ctx.dom.parent_id(anchor_id))
            else {
                return Ok(false);
            };
            // The roots are the anchor's following element siblings, which
            // share the anchor's own ancestor chain.
            let depth = scratch.path.len();
            let only_first = relative_selector.match_hint.is_next_sibling();
            if only_first
                && !ctx.caches.single_match
                && let Some(info) =
                    ctx.caches
                        .sibling_info(ctx.dom, parent_id, ctx.allow_detached)?
                && let Some(&index) = info.index_of.get(&anchor_id)
            {
                if let Some(&next) = info.elements.get(index + 1) {
                    ctx.caches.work.charge(1)?;
                    scratch.stack.push((next, depth));
                }
            } else {
                let mut following = false;
                for child_id in ctx.dom.child_ids(parent_id) {
                    ctx.caches.work.charge(1)?;
                    if child_id == anchor_id {
                        following = true;
                        continue;
                    }
                    if following && is_candidate_element(ctx.dom, child_id, ctx.allow_detached) {
                        scratch.stack.push((child_id, depth));
                        if only_first {
                            break;
                        }
                    }
                }
            }
        }
        // The parser rejects pseudo-element/slot/part combinators inside
        // `:has()`. Keep the matcher fail-closed if a future parser path
        // constructs one anyway.
        // cov:ignore: `selectors` does not construct these combinators in a :has() relative selector
        Combinator::PseudoElement | Combinator::Part | Combinator::SlotAssignment => {
            return Ok(false);
        }
    }
    // The stack is LIFO and the roots were pushed in document order; reverse
    // them so the search visits them in document order.
    scratch.stack.reverse();
    relative_selector_matches_in_regions(
        ctx,
        &relative_selector.selector,
        scratch,
        relative_selector.match_hint.is_subtree(),
        anchor_id,
    )
}

/// Searches the candidate roots seeded in `scratch` and, when the relative
/// selector can reach deeper nodes, their element subtrees. The explicit
/// stack avoids consuming the native call stack on deeply nested untrusted
/// markup.
fn relative_selector_matches_in_regions<D: StyleDom>(
    ctx: MatchContext<'_, D>,
    selector: &Selector<RaikiriSelectorImpl>,
    scratch: &mut HasScratch,
    include_descendants: bool,
    anchor_id: StyleNodeId,
) -> Result<bool, CascadeError> {
    let dom = ctx.dom;
    // Keep one mutable ancestor path and record only its length in each stack
    // entry. Cloning the full path into every pending child makes a deep,
    // branched `:has()` miss retain O(depth²) ancestor ids at a choice point;
    // truncating on pop gives the same DFS paths with O(depth + pending nodes)
    // storage instead.
    let HasScratch {
        path: ancestor_path,
        stack,
    } = scratch;
    while let Some((candidate_id, depth)) = stack.pop() {
        ctx.caches.work.charge(1)?;
        ancestor_path.truncate(depth);
        if !is_candidate_element(dom, candidate_id, ctx.allow_detached) {
            continue;
        }
        let Some(node) = dom.node(candidate_id) else {
            continue; // cov:ignore: is_candidate_element already required a node for this id
        };
        let Some(elem) = node.as_element() else {
            continue; // cov:ignore: is_candidate_element already required an element node
        };
        if selector_matches_with_anchor(
            ctx,
            selector,
            &elem,
            candidate_id,
            ancestor_path,
            Some(anchor_id),
        )? {
            return Ok(true);
        }
        if !include_descendants {
            continue;
        }

        ancestor_path.push(candidate_id);
        let child_depth = ancestor_path.len();
        let start = stack.len();
        for child_id in dom.child_ids(candidate_id) {
            ctx.caches.work.charge(1)?;
            stack.push((child_id, child_depth));
        }
        // The stack is LIFO, but child_ids is in document order. Reverse only
        // the newly appended entries so traversal remains pre-order.
        stack[start..].reverse();
    }
    Ok(false)
}

/// `::before`/`::after` counterpart of [`selector_matches`]: if `selector`
/// targets a `::before`/`::after` pseudo-element at all
/// ([`Selector::pseudo_element`], an `O(1)` bitflag-backed check — cheap
/// `None` for the overwhelmingly common non-pseudo selector) *and* the rest
/// of the selector (the originating element's own compound/combinator chain,
/// to the left of the `::before`/`::after`) matches `elem`, returns that
/// pseudo-element. Otherwise `None` — including when `elem` doesn't match
/// the originating-element part.
///
/// `elem` itself is never matched against `Component::PseudoElement`
/// directly — that component only ever reaches [`compound_matches`] through
/// this function's own one-compound skip below, never through
/// [`selector_matches`]'s ordinary rightmost-compound match (which
/// `compound_matches`'s `_ => false` safety net already rejects a bare
/// `Component::PseudoElement` on, so an ordinary selector ending in
/// `::before`/`::after` correctly never matches the real element as itself —
/// this is what keeps [`match_complex_selector_list`] from also matching a
/// `.foo::before` rule directly onto `.foo` the real element, with no
/// changes needed to that function or `compound_matches`).
///
/// # Why `Component::PseudoElement` is restricted to the leading compound
///
/// The parser rejects a pseudo-class, another pseudo-element, or a following
/// compound after `::before`/`::after`. A successfully parsed selector
/// therefore contains at most one pseudo-element, in its own leading compound.
///
/// `ctx.scope` is ignored: this path only serves the stylesheet cascade,
/// which never binds a `:scope` element.
pub(crate) fn selector_matches_pseudo_element<D: StyleDom, E: StyleElement>(
    ctx: MatchContext<'_, D>,
    selector: &Selector<RaikiriSelectorImpl>,
    elem: &E,
    elem_id: StyleNodeId,
    ancestors: &[StyleNodeId],
) -> Result<Option<PseudoElem>, CascadeError> {
    let ctx = MatchContext { scope: None, ..ctx };
    let Some(&pseudo) = selector.pseudo_element() else {
        return Ok(None);
    };
    // These valid names preserve their selector-list siblings, but this
    // renderer has no top-layer or native file-button boxes to match.
    if matches!(
        pseudo,
        PseudoElem::Backdrop | PseudoElem::FileSelectorButton
    ) {
        return Ok(None);
    }
    let mut iter = selector.iter();
    // Skip past the (sole) pseudo-element compound — same idiom the
    // `selectors` crate's own `Selector::parts()` uses to skip a leading
    // pseudo-element compound before inspecting the rest of the selector
    // (`selectors` v0.39.0 `parser.rs`).
    for _ in &mut iter {
        ctx.caches.work.charge(1)?;
    }
    let combinator = iter.next_sequence();
    // cov:ignore: panic-message literal only executed on assertion failure
    // — this crate's whole selector-parsing surface (see this function's
    // doc) guarantees `combinator == Some(Combinator::PseudoElement)`
    // whenever `selector.pseudo_element()` returned `Some` above, so this
    // never fails while any test in this crate runs.
    debug_assert_eq!(
        combinator,
        Some(Combinator::PseudoElement),
        "Selector::pseudo_element() returned Some, so `selectors` must have \
         bridged it with Combinator::PseudoElement — see this function's \
         doc for why that's the only shape a successfully-parsed selector \
         can take here"
    );
    let matches = compound_matches(ctx, &mut iter, elem, elem_id, ancestors, None)?
        && match iter.next_sequence() {
            None => true,
            Some(next_combinator) => match_combinator_chain(
                ctx,
                next_combinator,
                elem_id,
                ancestors,
                selector,
                iter,
                None,
            )?,
        };
    Ok(matches.then_some(pseudo))
}

/// After [`match_complex_selector_list`] matches the rightmost compound
/// against `elem`, check the remaining combinator/compound sequence by walking
/// back through `ancestors` or preceding siblings found from `current_id`.
///
/// - [`Combinator::Child`] (CSS Selectors L4
///   <https://www.w3.org/TR/selectors-4/#child-combinators>, verbatim: "A
///   child combinator describes a childhood relationship between two
///   elements") — try exactly one candidate: the last entry in `ancestors`
///   (the immediate parent). It must match the next compound; if more
///   combinators remain to the left, the rest must match from that parent's
///   ancestors. No backtracking is needed: `>` uniquely identifies the parent.
/// - [`Combinator::Descendant`] (CSS Selectors L4
///   <https://www.w3.org/TR/selectors-4/#descendant-combinators>, verbatim:
///   "A selector of the form A B represents an element B that is an
///   arbitrary descendant of some ancestor element A") — try each ancestor
///   from the immediate parent toward the root. For a candidate that matches
///   the next compound, continue matching the remaining sequence from that
///   candidate. If the rest fails, retry with the next, more distant ancestor.
///   `iter.clone()` gives each candidate an independent iterator copy
///   (`selectors::parser::SelectorIter` implements `Clone`). This follows the
///   CSSWG Editor's Draft <https://drafts.csswg.org/selectors-4/#complex>
///   definition of complex matching: each unit matches some element while
///   adjacent units satisfy their combinator relationship.
///
///   The retry is required when a descendant combinator is followed by a
///   child combinator: each candidate may have a different immediate parent.
///   For example, `.x > .y .target` can require trying an outer `.y` after
///   the nearer `.y` fails the child relation. The result is independent of
///   candidate order because matching asks whether any candidate succeeds.
/// - [`Combinator::NextSibling`] (CSS Selectors L4
///   <https://www.w3.org/TR/selectors-4/#adjacent-sibling-combinators>
///   §14.3, verbatim: "The elements represented by the two compound
///   selectors share the same parent in the document tree and the element
///   represented by the first compound selector immediately precedes the
///   element represented by the second one. Non-element nodes (e.g. text
///   between elements) are ignored when considering the adjacency of
///   elements.") — try only the element immediately before `current_id` in
///   the child list of its parent (`ancestors.last()`, or
///   [`StyleDom::root_id`] when absent; see the note below), obtained through
///   [`immediate_preceding_sibling`]. There is no backtracking: `+` identifies
///   exactly one preceding sibling, as [`Combinator::Child`] does for parents.
/// - [`Combinator::LaterSibling`] (CSS Selectors L4
///   <https://www.w3.org/TR/selectors-4/#general-sibling-combinators> §14.4,
///   verbatim: "The elements represented by the two compound selectors
///   share the same parent in the document tree and the element
///   represented by the first compound selector precedes (not necessarily
///   immediately) the element represented by the second one.") — try the
///   parent's children from the beginning, stopping at `current_id`. When a
///   candidate matches, continue checking the sequence to its left from
///   there. As with [`Combinator::Descendant`], retry candidates along a
///   single linear list. Sibling lists do not branch, so search order cannot
///   affect correctness; this uses the natural `child_ids` order (earliest
///   sibling first).
///
/// # Resolving the parent when `ancestors.last()` is empty
///
/// `ancestor_path` contains only nodes of `Element` kind (see
/// [`super::inherit::walk_from`]). If `current_id`'s parent is the
/// [`StyleNodeKind::Document`] root itself, as with an element directly under
/// the document (`<html>`, for example), `ancestors` is empty. `Child` and
/// `Descendant` correctly treat this as no parent capable of matching a
/// compound (`ancestors.split_last() => None`). A sibling combinator does not
/// match the parent against a compound; it only needs the parent id as the
/// lookup key for [`StyleDom::child_ids`]. Even under the root, siblings can
/// exist: `<h2>` and `<p>` can both be direct document children, as in the
/// acceptance test. Only the `NextSibling`/`LaterSibling` arms therefore look
/// up [`StyleDom::parent_id`] when `ancestors.last()` is `None` (the
/// `Document` node for the document element, a `DocumentFragment` for
/// fragment top-level children, `None` for a detached root with no siblings).
/// `Child` and `Descendant` must not fall back: the root never matches a
/// compound.
///
/// Other combinators ([`Combinator::PseudoElement`] /
/// [`Combinator::SlotAssignment`] / [`Combinator::Part`]) are outside this
/// function's supported set. [`Combinator::SlotAssignment`] and
/// [`Combinator::Part`] remain pseudo-element-only combinators. This crate's
/// `parse_selector_list` (`RaikiriSelectorImpl`) rejects their `::slotted()`
/// and `::part()` syntax because `parse_slotted` and `parse_part` are not
/// overridden (see the `is_supported_selector` doc in `ruletree.rs`). Thus a
/// `SelectorList` produced by this crate cannot reach them.
/// [`Combinator::PseudoElement`] (`::before`/`::after`) differs: it now parses,
/// enters a `SelectorList`, and survives the `is_supported_selector` rule-tree
/// gate. But [`super::collect::Collector::collect`] dispatches to a separate
/// matcher, [`selector_matches_pseudo_element`], *before* this function. Neither
/// caller of [`match_combinator_chain`] ([`selector_matches`] or the explicit
/// continuation of [`match_from_element`]) passes it this combinator. As with
/// the `_ => false` safety net in [`compound_matches`], reaching any of these
/// combinators here fails matching.
///
/// # Implementation: explicit `Vec` stack, not native recursion
///
/// The matcher uses an explicit heap-backed stack so selector depth does not
/// consume the native call stack.
///
/// The fix below uses an explicit `Vec`-based stack, the same *technique*
/// the cascade walk uses for its own traversal — but not the same
/// *shape*: the walk is a plain DFS with no backtracking (visit
/// every node once), whereas [`Combinator::Descendant`] /
/// [`Combinator::LaterSibling`] must try multiple candidates in order and
/// fall back to the next one when a deeper match fails entirely (see this
/// doc's "load-bearing" retry note above). So each stack entry here is a
/// *choice point* (a [`PendingCandidates`] cursor over not-yet-tried
/// candidates for one level of the chain, plus the ancestors to hand a
/// matched candidate and the [`SelectorIter`] to resume from) rather than a
/// bare node id — pushed when a candidate's compound matches and a further
/// combinator remains (going one level deeper/further left), popped when a
/// level's candidates are exhausted (backtracking to the next candidate of
/// the parent choice point). A full match short-circuits immediately
/// (`return true`) without draining the stack; only exhausting the
/// outermost choice point's candidates yields an overall `false`.
///
/// The "continue matching" descriptions above refer to the *logical*
/// structure of the search: CSS complex selectors are themselves defined
/// recursively (CSSWG ED `#complex`, cited above). The implementation uses
/// explicit stack push/pop for that logical recursion, never the native call
/// stack.
///
/// # Memoization: bounding backtracking to polynomial time
///
/// The explicit-stack rewrite above removes the native-stack-overflow risk,
/// but on its own does nothing about a second, independent problem: the
/// backtracking itself. [`Combinator::Descendant`]'s retry (this doc's
/// "load-bearing" note above) tries every remaining ancestor as a candidate,
/// and — when a candidate's compound matches but everything further left
/// ultimately fails to complete the match — falls back to the next
/// (farther) candidate. When every remaining ancestor's compound matches
/// (e.g. a `div`-only complex selector against a chain of `<div>`s) and the
/// selector is ultimately unsatisfiable (typically: it needs more ancestor
/// "slots" than the chain actually has, at that point in the search), every
/// combination of candidates gets tried before the search can conclude
/// failure. Writing `S(k)` for the number of [`match_from_element`] calls
/// needed to *prove* failure with `k` ancestors available and always more
/// remaining compounds than ancestors (the unsatisfiable case) gives the
/// recurrence `S(0) = 1`, `S(k) = S(0) + S(1) + ... + S(k-1)` (one recursive
/// call per candidate, ancestors-remaining shrinking from `k-1` down to `0`
/// as the candidate gets farther from the target) — which solves to
/// `S(k) = 2^(k-1)` for `k >= 1`. A `div`-only complex selector with exactly
/// as many compounds as the ancestor chain is deep (the "exact fit" case —
/// every compound has a slot, no unsatisfiable point is ever reached) does
/// *not* hit this bound: it matches via the nearest-candidate-first path.
/// An unsatisfiable selector with one more compound than available ancestors
/// reaches the `S(k) = 2^(k-1)` bound. This is an untrusted-depth CPU-exhaustion
/// risk,
/// not merely a slow path: a sufficiently deep DOM chain
/// (attacker-controlled markup depth) matched against a same-shape selector
/// (attacker-controlled stylesheet) makes `S(k)` explode long before any
/// stack limit is reached — the *fixed* [`match_combinator_chain`] above
/// still performed 2^(k-1) [`match_from_element`] calls, just on the heap
/// instead of the native stack.
///
/// Content mismatch (not just a numeric shortfall) can trigger the exact
/// same blowup: e.g. a selector whose leftmost compound is `span` matched
/// against a chain where every ancestor is `div`, with the compound *count*
/// otherwise exactly matching the ancestor count. The `span` compound never
/// matches any candidate, so the search is just as unsatisfiable as the
/// "one compound too many" case above, and every combination of candidates
/// for the intervening `div` compounds still gets tried before the `span`
/// failure is reached each time — choosing an ancestor at position `i`
/// (instead of the nearest one) leaves `i - 1` ancestors for `m - 1`
/// remaining compounds, and unless `i` happens to be exactly the position
/// that keeps the count matching, this only defers the failure rather than
/// pruning it. A fix that only compares compound and ancestor *counts*
/// (rejecting whenever remaining compounds exceed remaining ancestors)
/// would close the first shape but not this one — an attacker can always
/// reach it with a one-token substitution in an otherwise-exact-fit
/// selector, e.g. swapping one `div` for a compound the DOM never has.
///
/// The fix memoizes **candidates already proven to fail** — same
/// motivation as memoized backtracking in text-pattern matching (the
/// classic fix for the analogous `a?a?a?...aaa...a` vs `aaa...a`
/// exponential-regex-backtracking shape), applied here to a fixed
/// ancestor/sibling chain instead of a string. The key insight: at the
/// point [`match_combinator_chain`]'s loop is about to try `candidate_id`
/// against the compound `frame` (the current top of the explicit stack)
/// introduces, "does `candidate_id` satisfy this compound *and* everything
/// further left" is a pure function of exactly two things —
///
/// - `candidate_id` itself (which pins down its exact position in the
///   fixed ancestor chain, and hence its own remaining-ancestors slice —
///   see the soundness argument below), and
/// - how many compounds are left to satisfy, i.e. how many frames are
///   currently on `stack` (`stack.len()`, called `depth` below — every
///   combinator, of all four kinds, pushes exactly one frame per level, so
///   this is a stable position marker for "which compound in the fixed
///   original chain are we about to test" regardless of how many
///   backtracking attempts came before).
///
/// So `(candidate_id, depth)` is used as the memo key. **Soundness
/// argument for why `depth` need not be paired with the ancestors slice
/// itself**: every `ancestors`/`candidate_ancestors` value that ever
/// appears anywhere in this search — whether produced by
/// [`Combinator::Child`]/[`Combinator::Descendant`]'s `split_last`-based
/// shrinking or inherited unchanged through a
/// [`Combinator::NextSibling`]/[`Combinator::LaterSibling`] jump (siblings
/// share a parent, hence share the same full ancestor chain — this doc's
/// "load-bearing" retry note establishes this for the shrinking case, and
/// [`match_from_element`]'s own doc establishes it for the sibling case) —
/// is always *some prefix* of the one fixed root-to-target
/// ancestor array this function's own `ancestors` parameter starts with
/// (shrinking only ever drops the array's own tail, and passing it through
/// unchanged is trivially still the same prefix). That original array has
/// no repeated node (it is a single straight ancestor chain in a tree, and
/// a tree has no cycles), so a specific node's position within it — and
/// hence the length of the "everything above this node" prefix — is fixed
/// once and for all by which node it is, independent of which backtracking
/// path reached it. So `candidate_id` alone already determines the
/// ancestors it will be evaluated against; there is no way for the same
/// `(candidate_id, depth)` pair to legitimately mean two different
/// sub-problems.
///
/// Recording: a candidate is memoized as failed either immediately (its
/// compound didn't match at all) or once the frame it was pushed into (for
/// its own further-left continuation) is fully exhausted without a match —
/// at that point `(candidate_id, depth)` is a *proven* dead end, valid for
/// every future backtracking path that might otherwise re-examine the same
/// candidate at the same position. The one exception is `depth == 1` (the
/// outermost frame, this function's own entry point): nothing ever pushes a
/// *second* frame back down to `stack.len() == 1`, so that frame is visited
/// exactly once per call regardless of how many of its own candidates get
/// tried — a `depth == 1` failure can provably never be looked up again, so
/// the immediate-mismatch recording below skips it rather than pay for an
/// `insert` (and, on a query that never backtracks at all, the memo's first
/// heap allocation) that nothing will ever read. Successes are never
/// memoized either: finding one short-circuits the whole search immediately
/// (`return true`), so there is never a later query for it to serve. Every
/// other `(candidate_id, depth)` pair is thus fully resolved (real work,
/// not a cache hit) at most once per [`match_combinator_chain`] call,
/// bounding the total number of [`match_from_element`] calls to a
/// low-degree polynomial in the ancestor/compound counts instead of
/// `2^depth`. The memo (an [`FxHashSet`]: its keys are node ids and
/// small depths, so SipHash's flooding resistance buys nothing) is created fresh per call and never
/// shared across calls — [`Combinator::Descendant`]'s search space for one
/// element/selector pair has no bearing on any other — and `FxHashSet::default()`
/// performs no heap allocation until the first `insert`, so the common
/// shape of a shallow selector (few combinators, hence few distinct
/// `depth` values) failing at its very first (`depth == 1`) combinator
/// check — e.g. `nav > a` where `nav` itself doesn't match anything —
/// touches the memo only via lookups against an empty set and pays nothing
/// beyond the empty struct. Selectors with more combinators that still
/// resolve without ever backtracking do perform a handful of `insert`s (at
/// most one per combinator actually walked, not `2^depth` of them) even
/// though nothing reads them back in that particular call.
///
/// This bound is not specific to [`Combinator::Descendant`]: the same memo
/// applies uniformly to every candidate examined in this function's loop,
/// regardless of which combinator produced it, so the identical
/// pathological shape on a [`Combinator::LaterSibling`] chain (`* ~ * ~ *
/// ~ ... ~ *` against a run of uniformly-matching siblings) is bounded the
/// same way, as a direct consequence rather than a separate fix.
fn match_combinator_chain<D: StyleDom>(
    ctx: MatchContext<'_, D>,
    combinator: Combinator,
    current_id: StyleNodeId,
    ancestors: &[StyleNodeId],
    selector: &Selector<RaikiriSelectorImpl>,
    iter: SelectorIter<'_, RaikiriSelectorImpl>,
    relative_anchor: Option<StyleNodeId>,
) -> Result<bool, CascadeError> {
    struct Frame<'a, 's, D: StyleDom> {
        candidates: PendingCandidates<'a, D>,
        /// Ancestors [`Combinator::NextSibling`]/[`Combinator::LaterSibling`]
        /// candidates are evaluated against — unchanged across every
        /// candidate in this frame (siblings share a parent). Unused by
        /// [`Combinator::Child`]/[`Combinator::Descendant`], whose
        /// candidates carry their own (shrinking) ancestors directly out of
        /// `PendingCandidates::next` instead.
        ancestors_unchanged: &'a [StyleNodeId],
        /// Positioned at the compound this frame's combinator introduced;
        /// cloned fresh for every candidate attempt (`Descendant`/
        /// `LaterSibling` mirror the pre-fix code's own per-candidate
        /// `iter.clone()`; `Child`/`NextSibling` are newly cloned here too,
        /// for uniform frame handling across all four combinators — each
        /// has exactly one candidate, so the pre-fix code moved `iter`
        /// instead of cloning it. Negligible cost, no heap allocation; the
        /// broader allocation picture may be revisited in future perf
        /// work).
        iter: SelectorIter<'s, RaikiriSelectorImpl>,
        /// `(candidate_id, depth)` memo key this frame was pushed *for* —
        /// i.e. what to record as a proven dead end in `memo` once this
        /// frame's own candidates are exhausted without a match (see this
        /// function's "Memoization" doc). `None` only for the outermost
        /// frame (pushed directly from this function's own arguments, not
        /// from a candidate choice one level up — there is nothing to
        /// record a failure *against* for it, and its own exhaustion is
        /// this function's overall `false` return, not a sub-result any
        /// other choice point could ever re-query).
        origin: Option<(StyleNodeId, usize)>,
    }

    let mut memo: FxHashSet<(StyleNodeId, usize)> = FxHashSet::default();
    // The stack is seeded with one frame and gains one more per combinator
    // crossed. Building it as `vec![frame]` (the previous form) allocates
    // for exactly one element, so pushing a second frame — i.e. a selector
    // with 2+ combinators — already forces a reallocate-and-copy of every
    // frame so far. Reserving 4 slots up front covers up to 3 crossed
    // combinators (stack length 1 through 4) without regrowing; a selector
    // with 4 crossed combinators (5 frames) still regrows once, from
    // capacity 4 to 8.
    ctx.caches.work.charge(1)?;
    let mut stack = Vec::with_capacity(4);
    stack.push(Frame {
        candidates: pending_candidates_for(
            ctx,
            combinator,
            current_id,
            ancestors,
            selector,
            &iter,
            relative_anchor,
        )?,
        ancestors_unchanged: ancestors,
        iter,
        origin: None,
    });
    loop {
        // `stack.len()` at this point uniquely identifies "which compound
        // in the fixed original chain the frame about to be examined
        // introduced" — see this function's "Memoization" doc for why this
        // is a stable position marker independent of backtracking history.
        let depth = stack.len();
        let Some(frame) = stack.last_mut() else {
            // Outermost choice point exhausted with no full match found.
            return Ok(false);
        };
        if matches!(frame.candidates, PendingCandidates::Satisfied) {
            // A `~` frame whose left side an earlier sibling is already
            // known to satisfy: everything right of it matched on the way
            // here, so the whole selector matches.
            record_later_sibling_matches(ctx, stack.iter().map(|frame| &frame.candidates));
            return Ok(true);
        }
        let Some((candidate_id, candidate_ancestors)) =
            frame.candidates.next(ctx, frame.ancestors_unchanged)?
        else {
            // This level's candidates are exhausted — backtrack to the
            // parent choice point's next candidate. Everything this frame
            // could have tried has failed, so the candidate that led here
            // (if any — the outermost frame has none) is now a proven dead
            // end for any other backtracking path that reaches it too.
            let popped = stack.pop().expect("frame just borrowed via last_mut");
            if let Some(key) = popped.origin {
                memo.insert(key);
            }
            continue;
        };
        if memo.contains(&(candidate_id, depth)) {
            // A different backtracking path already proved this exact
            // candidate fails at this exact position in the chain — skip
            // straight to this frame's next candidate without redoing the
            // (possibly deep) exploration.
            continue;
        }
        let candidate_iter = frame.iter.clone();
        let Some(mut matched_iter) = match_from_element(
            ctx,
            candidate_id,
            candidate_ancestors,
            candidate_iter,
            relative_anchor,
        )?
        else {
            // Candidate's compound didn't match — try this frame's next
            // candidate (loop back without push/pop). Immediate failure,
            // same as an exhausted pushed frame would record. Skipped at
            // `depth == 1`: that's the outermost frame, visited exactly
            // once per call (nothing ever pushes a second frame back down
            // to `stack.len() == 1`), so a depth-1 entry can provably never
            // be read back — recording it would just be a wasted `insert`
            // (and, on an otherwise retry-free failure, the first heap
            // allocation this memo would ever make).
            if depth != 1 {
                memo.insert((candidate_id, depth));
            }
            continue;
        };
        match matched_iter.next_sequence() {
            // No further combinator to the left: the whole complex
            // selector matched. Short-circuits immediately — nothing to
            // memoize, there is no later query this result could serve.
            None => {
                record_later_sibling_matches(ctx, stack.iter().map(|frame| &frame.candidates));
                return Ok(true);
            }
            Some(next_combinator) => {
                // Compound matched and more remains further left — descend
                // one level (push a new choice point) rather than recurse.
                ctx.caches.work.charge(1)?;
                stack.push(Frame {
                    candidates: pending_candidates_for(
                        ctx,
                        next_combinator,
                        candidate_id,
                        candidate_ancestors,
                        selector,
                        &matched_iter,
                        relative_anchor,
                    )?,
                    ancestors_unchanged: candidate_ancestors,
                    iter: matched_iter,
                    origin: Some((candidate_id, depth)),
                });
            }
        }
    }
}

/// Not-yet-tried candidates for one [`match_combinator_chain`] choice point
/// — the iterative counterpart of that function's four `match combinator`
/// arms' candidate-generation logic. Each variant
/// corresponds 1:1 to a [`Combinator`] arm; see [`pending_candidates_for`]
/// for the construction side and [`match_combinator_chain`]'s "Implementation"
/// doc for why this needs to be a resumable cursor rather than a one-shot
/// iterator (backtracking may resume a frame after a deeper level failed).
enum PendingCandidates<'a, D: StyleDom + 'a> {
    /// [`Combinator::Child`]: exactly one candidate
    /// (`ancestors.split_last()`'s parent, paired with the remaining
    /// ancestors above it) — `None` once taken, or if there was no parent
    /// to begin with. No backtracking past this single candidate, matching
    /// the pre-fix code's non-looping `match ancestors.split_last() { .. }`.
    Child(Option<(StyleNodeId, &'a [StyleNodeId])>),
    /// [`Combinator::Descendant`]: remaining ancestors to try, closest-first
    /// — mirrors the pre-fix code's `while let Some((&id, further)) =
    /// remaining.split_last()` loop. Each candidate is handed the *further*
    /// ancestors (everything above it) both as its own matching context and
    /// as the next resume point.
    Descendant(&'a [StyleNodeId]),
    /// [`Combinator::NextSibling`]: exactly one candidate (the immediate
    /// preceding sibling, if any), evaluated against the frame's unchanged
    /// `ancestors_unchanged`.
    NextSibling(Option<StyleNodeId>),
    /// [`Combinator::LaterSibling`]: children of the shared parent up to
    /// (excluding) `stop_at`, in document order — mirrors the pre-fix
    /// code's single-pass `for candidate_id in dom.child_ids(parent_id) {
    /// if == current_id { break } .. }` loop. Holds a *live* `D::ChildIter`
    /// (not a re-derived one) so resuming this frame after a deeper level
    /// fails continues exactly where the previous attempt left off — same
    /// single left-to-right pass as the original, no re-scan, no throwaway
    /// `Vec` (same convention [`immediate_preceding_sibling`]'s doc
    /// establishes).
    LaterSibling {
        child_iter: D::ChildIter<'a>,
        stop_at: StyleNodeId,
    },
    /// A `~` frame over a wide parent: candidates `info.elements[next..end]`,
    /// with progress shared through [`LaterSiblingCache`] under `key`.
    IndexedLaterSibling {
        info: Rc<SiblingInfo>,
        key: LaterSiblingKey,
        next: usize,
        end: usize,
    },
    /// A `~` frame that [`LaterSiblingCache`] already knows is satisfied.
    Satisfied,
}

/// Records, for every `~` frame on a successful path, that its current
/// candidate satisfies the frame's left side. Each frame's current candidate
/// is the one it yielded last, which is on the path.
fn record_later_sibling_matches<'f, 'a: 'f, D: StyleDom + 'a>(
    ctx: MatchContext<'_, D>,
    frames: impl Iterator<Item = &'f PendingCandidates<'a, D>>,
) {
    for candidates in frames {
        if let PendingCandidates::IndexedLaterSibling { key, next, .. } = candidates
            && let Some(current) = next.checked_sub(1)
        {
            later_sibling::record_match(ctx.caches, key, current);
        }
    }
}

impl<'a, D: StyleDom + 'a> PendingCandidates<'a, D> {
    /// Advances to (and returns) the next untried candidate, paired with
    /// the ancestors it should be evaluated against, or `None` once this
    /// choice point is exhausted. `ancestors_unchanged` is the frame's own
    /// field (not stored on `Self` — only the [`Combinator::NextSibling`]/
    /// [`Combinator::LaterSibling`] variants need it, and every candidate
    /// within a frame needs the *same* value, so the caller threads it
    /// through rather than duplicating it per variant).
    fn next(
        &mut self,
        ctx: MatchContext<'_, D>,
        ancestors_unchanged: &'a [StyleNodeId],
    ) -> Result<Option<(StyleNodeId, &'a [StyleNodeId])>, CascadeError> {
        ctx.caches.work.charge(1)?;
        Ok(match self {
            Self::Child(slot) => slot.take(),
            Self::Descendant(remaining) => {
                let Some((&candidate_id, further)) = remaining.split_last() else {
                    return Ok(None);
                };
                *remaining = further;
                Some((candidate_id, further))
            }
            Self::NextSibling(slot) => slot.take().map(|id| (id, ancestors_unchanged)),
            Self::IndexedLaterSibling {
                info,
                key,
                next,
                end,
            } => {
                // Asked for another candidate, so every one yielded so far
                // failed the left side. Candidates are already filtered to
                // `is_candidate_element`.
                later_sibling::record_scanned(ctx.caches, key, *next);
                if *next >= *end {
                    return Ok(None);
                }
                let candidate_id = info.elements[*next];
                *next += 1;
                Some((candidate_id, ancestors_unchanged))
            }
            // cov:ignore: `match_combinator_chain` returns as soon as a
            // satisfied frame is on top, before asking it for a candidate.
            Self::Satisfied => None,
            Self::LaterSibling {
                child_iter,
                stop_at,
            } => {
                for candidate_id in child_iter.by_ref() {
                    ctx.caches.work.charge(1)?;
                    if candidate_id == *stop_at {
                        // Reached `current_id` itself: no more candidates
                        // are ever valid past this point (mirrors the
                        // pre-fix code's `break`). Not resetting the
                        // iterator is fine — a choice point that returned
                        // `None` once is never queried again by
                        // `match_combinator_chain`'s driving loop.
                        return Ok(None);
                    }
                    if is_candidate_element(ctx.dom, candidate_id, ctx.allow_detached) {
                        return Ok(Some((candidate_id, ancestors_unchanged)));
                    }
                }
                // cov:ignore: same invariant as `immediate_preceding_sibling`'s
                // own trailing `None` — `stop_at` (`current_id`) is always one
                // of `parent_id`'s own children (it is `pending_candidates_for`'s
                // own `current_id` argument, and `parent_id` is derived from
                // it via `ancestors.last()`), so the loop above always returns
                // via the `*stop_at` branch before `child_iter` is exhausted.
                // Would need a `StyleDom` impl whose `child_ids(parent_id)`
                // omits an id it itself supplied as `current_id` to exercise.
                None
            }
        })
    }
}

/// Builds the [`PendingCandidates`] cursor for one combinator, mirroring
/// [`match_combinator_chain`]'s pre-fix per-combinator candidate-generation
/// logic exactly — this function does no matching
/// itself, only candidate enumeration setup. The `_ => ..` safety-net arm
/// (unsupported combinators, see this module's "Other combinators" doc note)
/// yields an already-exhausted `Child(None)` cursor, the same "no candidate
/// ever succeeds" outcome the pre-fix `_ => false` arm produced.
fn pending_candidates_for<'a, D: StyleDom + 'a>(
    ctx: MatchContext<'a, D>,
    combinator: Combinator,
    current_id: StyleNodeId,
    ancestors: &'a [StyleNodeId],
    selector: &Selector<RaikiriSelectorImpl>,
    iter: &SelectorIter<'_, RaikiriSelectorImpl>,
    relative_anchor: Option<StyleNodeId>,
) -> Result<PendingCandidates<'a, D>, CascadeError> {
    let dom = ctx.dom;
    Ok(match combinator {
        Combinator::Child => PendingCandidates::Child(
            ancestors
                .split_last()
                .map(|(&parent_id, rest)| (parent_id, rest)),
        ),
        Combinator::Descendant => PendingCandidates::Descendant(ancestors),
        Combinator::NextSibling => {
            let Some(parent_id) = ancestors
                .last()
                .copied()
                .or_else(|| dom.parent_id(current_id))
            else {
                return Ok(PendingCandidates::Child(None));
            };
            PendingCandidates::NextSibling(immediate_preceding_sibling(ctx, parent_id, current_id)?)
        }
        Combinator::LaterSibling => {
            let Some(parent_id) = ancestors
                .last()
                .copied()
                .or_else(|| dom.parent_id(current_id))
            else {
                return Ok(PendingCandidates::Child(None));
            };
            match later_sibling::plan(ctx, parent_id, current_id, selector, iter, relative_anchor)?
            {
                Some(LaterSiblingPlan::Known(true)) => return Ok(PendingCandidates::Satisfied),
                Some(LaterSiblingPlan::Known(false)) => return Ok(PendingCandidates::Child(None)),
                Some(LaterSiblingPlan::Scan {
                    info,
                    key,
                    start,
                    end,
                }) => {
                    return Ok(PendingCandidates::IndexedLaterSibling {
                        info,
                        key,
                        next: start,
                        end,
                    });
                }
                None => {}
            }
            PendingCandidates::LaterSibling {
                child_iter: dom.child_ids(parent_id),
                stop_at: current_id,
            }
        }
        // cov:ignore: `Combinator::SlotAssignment`/`Part` are structurally
        // unconstructible here, and `Combinator::PseudoElement` is
        // constructible in a `SelectorList` but never reaches this function
        // — each for a different reason:
        //   - `Part`: gated by `Parser::parse_part()`, default `false`,
        //     `RaikiriSelectorParser` doesn't override it, so `::part()`
        //     never parses at all.
        //   - `SlotAssignment`: same, gated by `Parser::parse_slotted()`.
        //   - `PseudoElement`: `RaikiriSelectorParser` *does* override
        //     `parse_pseudo_element` (accepts `::before`/`::after`, see
        //     `crate::PseudoElem` doc) — this combinator is real and does
        //     appear in successfully-parsed `Selector`s now. It never
        //     reaches `match_combinator_chain` (and so never reaches this
        //     function) from either of `match_combinator_chain`'s two call
        //     sites: `selector_matches`'s real-element path never gets
        //     past `compound_matches`'s own `_ => false` arm on the
        //     rightmost `Component::PseudoElement` compound (matching a
        //     real element against `.foo::before` fails right there,
        //     before any `next_sequence()`/combinator crossing happens);
        //     `selector_matches_pseudo_element`'s own dedicated path does
        //     cross this exact combinator, but does so itself (its own
        //     `iter.next_sequence()`, asserted via `debug_assert_eq!`)
        //     *before* calling `match_combinator_chain` — by then the
        //     iterator is already positioned past it, and a `Selector` has
        //     at most one `Component::PseudoElement`/`Combinator::
        //     PseudoElement` pair (see that function's doc), so it cannot
        //     appear a second time further down the chain either.
        // See this module's "Other combinators" doc note, above
        // `match_combinator_chain`, for the fuller argument. Yields an
        // already-exhausted `Child(None)` cursor — same "no candidate ever
        // succeeds" outcome the pre-fix `_ => false` arm produced.
        _ => PendingCandidates::Child(None),
    })
}

/// Shared predicate: whether `id` is an `Element` candidate for sibling and
/// structural matching (sibling combinators, `:first-child` etc., `:has()`
/// regions).
///
/// When `allow_detached` is false (stylesheet cascade), both the element kind
/// and [`StyleNode::is_in_document`] are required, so inert siblings (e.g. a
/// `set_in_document(false)` mock, or any detached node) are ignored — this is
/// what keeps `li:nth-child(2 of .featured)` ignoring inert siblings and what
/// keeps template-contents inertness in the cascade alongside
/// [`super::inherit::walk_from`]'s top-level `!is_in_document` skip
/// (inert subtrees are never visited as subjects) and the structural fact that
/// a `<template>` element's contents live in a separate detached fragment
/// (never in the template element's own `child_ids`).
///
/// When true (DOM query entry points via [`crate::SelectorQuery`]), only the
/// element kind is required. Candidates are enumerated from the subject's own
/// parent (`parent_id` derived from `ancestors` or [`StyleDom::parent_id`]), so
/// they are by construction in the same tree as the subject; detached and
/// `DocumentFragment` trees therefore match correctly.
fn is_candidate_element<D: StyleDom>(dom: &D, id: StyleNodeId, allow_detached: bool) -> bool {
    dom.node(id).is_some_and(|node| {
        node.kind() == StyleNodeKind::Element && (allow_detached || node.is_in_document())
    })
}

/// Whether `elem_id` is the document element for `:root` (CSS Selectors L4
/// §13.1, "root of the document"; in HTML documents the `html` element).
///
/// Requires all three: no element ancestor (`ancestors.is_empty()`),
/// flat-tree membership (`is_in_document`), and an immediate parent that is
/// the `Document` node itself ([`StyleDom::parent_id`] == [`StyleDom::root_id`]).
/// Any disconnected root or `DocumentFragment` top-level child fails at least
/// one of the last two: detached nodes are not in-document, and fragment
/// children parent to the fragment rather than the `Document` node.
fn is_document_root_element<D: StyleDom>(
    dom: &D,
    elem_id: StyleNodeId,
    ancestors: &[StyleNodeId],
) -> bool {
    if !ancestors.is_empty() {
        return false;
    }
    let in_doc = dom.node(elem_id).is_some_and(|node| node.is_in_document());
    in_doc && dom.parent_id(elem_id) == Some(dom.root_id())
}

/// Returns the element id immediately preceding `current_id` among the
/// direct children of `parent_id` (for [`Combinator::NextSibling`]).
///
/// A wide parent answers from its cached [`SiblingInfo`]. Otherwise, scan
/// [`StyleDom::child_ids`] once from the start; upon reaching `current_id`,
/// return the last element candidate seen. The direct scan does not allocate
/// a `Vec`, following the other helpers' policy of avoiding disposable
/// vectors.
///
/// The two paths differ only when `current_id` is not itself a candidate:
/// the cache then has no position for it and yields `None`, while the scan
/// yields the last candidate before it. That case is unreachable. In a
/// stylesheet cascade every subject is in-document, and every other
/// `current_id` comes from an already-filtered candidate source (ancestors,
/// sibling candidates, `:has()` regions); DOM queries pass
/// `allow_detached = true`, under which every element is a candidate.
///
/// Exclude non-element nodes (such as text), as CSS Selectors L4 says of the
/// next-sibling combinator (verbatim): "Non-element nodes (e.g. text
/// between elements) are ignored when considering the adjacency of
/// elements" (<https://www.w3.org/TR/selectors-4/#adjacent-sibling-combinators>).
fn immediate_preceding_sibling<D: StyleDom>(
    ctx: MatchContext<'_, D>,
    parent_id: StyleNodeId,
    current_id: StyleNodeId,
) -> Result<Option<StyleNodeId>, CascadeError> {
    let dom = ctx.dom;
    if let Some(info) = ctx
        .caches
        .sibling_info(dom, parent_id, ctx.allow_detached)?
    {
        // A missing position means `current_id` is not a candidate; see the
        // doc above for why that yields `None` here.
        let Some(&index) = info.index_of.get(&current_id) else {
            return Ok(None);
        };
        return Ok(index.checked_sub(1).map(|prev| info.elements[prev]));
    }
    let mut last_element = None;
    for candidate_id in dom.child_ids(parent_id) {
        ctx.caches.work.charge(1)?;
        if candidate_id == current_id {
            return Ok(last_element);
        }
        if is_candidate_element(dom, candidate_id, ctx.allow_detached) {
            last_element = Some(candidate_id);
        }
    }
    // cov:ignore: `current_id` is always one of `parent_id`'s own children
    // when this helper is called — `parent_id` is derived from `current_id`
    // itself (either `current_id`'s own parent via `ancestors.last()`, or —
    // when `current_id` was reached through a prior sibling/ancestor jump —
    // the parent shared with the node that produced it, see
    // `match_combinator_chain`'s callers). Would need a `StyleDom` impl
    // whose `child_ids(parent_id)` omits an id it itself supplied as
    // `ancestors.last()` / a sibling candidate to exercise this branch.
    Ok(None)
}

/// Resolve the element identified by `elem_id` and match the compound at
/// `iter` against it using [`compound_matches`]. Ancestor (`Child` /
/// `Descendant`) and sibling (`NextSibling` / `LaterSibling`) candidates share
/// this helper: resolving an id and checking a compound does not depend on
/// the combinator that produced the candidate. Sibling jumps keep the same
/// `ancestors` because siblings have the same parent; ancestor jumps pass the
/// remaining `ancestors` after `split_last` or backtracking truncates it.
/// Formerly named `match_from_ancestor`, it was renamed `match_from_element`
/// when sibling candidates began using it too.
///
/// Compound matching returns the advanced iterator to
/// [`match_combinator_chain`], which drives the remaining selector with an
/// explicit stack. This keeps the selector walk bounded by the selector and
/// ancestor-chain lengths rather than the native call stack.
///
/// The element is resolved from its [`StyleNodeId`] for each candidate; the
/// same helper serves ancestor and sibling combinators.
///
/// Returns `Some` with `iter` advanced beyond the matching compound so the
/// caller can check any remaining compounds to the left, or `None` if the
/// compound does not match.
fn match_from_element<'s, D: StyleDom>(
    ctx: MatchContext<'_, D>,
    elem_id: StyleNodeId,
    ancestors: &[StyleNodeId],
    mut iter: SelectorIter<'s, RaikiriSelectorImpl>,
    relative_anchor: Option<StyleNodeId>,
) -> Result<Option<SelectorIter<'s, RaikiriSelectorImpl>>, CascadeError> {
    // Both guards below are defensive and not reachable via the real
    // `Collector::collect` → `match_complex_selector_list` call path: every
    // `elem_id` this function is ever invoked with comes from one of two
    // sources, both already filtered to Element-kind + in-document ids —
    // `ancestors` (built from the cascade walk's `ancestor_path`, which only
    // ever pushes an id inside its `node.kind() == StyleNodeKind::Element`
    // branch after the `!node.is_in_document() => continue` gate — see that
    // function's doc), or a sibling candidate already passed through
    // `is_in_document_element` (`immediate_preceding_sibling` /
    // `PendingCandidates::LaterSibling`). So `dom.node(elem_id)` is always
    // `Some`, and its `as_element()` is always `Some` too. Kept as an
    // explicit safety net rather than `.unwrap()`/`unreachable!()` — same
    // defensive posture as `compound_matches`'s own `_ => false` arm for
    // unsupported `Component` variants — because `StyleDom`/`StyleElement`
    // are generic traits not owned by this crate; a future non-test
    // implementation could theoretically violate the invariant.
    // cov:ignore: unreachable given the construction invariants above;
    // would need a `StyleDom` impl that returns `None`/non-Element for an id
    // it itself supplied as an ancestor or a filtered sibling candidate to
    // exercise.
    let Some(node) = ctx.dom.node(elem_id) else {
        return Ok(None);
    };
    // cov:ignore: see the guard immediately above — same invariant.
    let Some(elem) = node.as_element() else {
        return Ok(None);
    };
    // `ancestors` here is *this* element's own remaining ancestor chain
    // (root-most first) — `pending_candidates_for`'s `Child`/`Descendant`
    // arms hand out `rest`/`further` (everything left after popping
    // `elem_id` itself off the end), so `ancestors.last()` is `elem_id`'s
    // parent, exactly mirroring `match_complex_selector_list`'s own use of
    // `ancestors` for the rightmost compound —
    // needed so a structural pseudo-class in a non-rightmost compound
    // (e.g. `body > div:only-child p`) resolves against the right parent,
    // not `elem`'s (the search's original caller's) parent. Sibling jumps
    // pass `ancestors` through unchanged (siblings
    // share a parent), so this holds for those candidates too.
    if !compound_matches(ctx, &mut iter, &elem, elem_id, ancestors, relative_anchor)? {
        return Ok(None);
    }
    Ok(Some(iter))
}

// ---------------------------------------------------------------------------
// `:lang()` / `:dir()`.
//
// Both pseudo-classes resolve a property of the element that is NOT a plain
// own-attribute lookup — CSS Selectors L4 explicitly distinguishes them from
// the attribute-selector equivalent (`[lang|=C]` / `[dir=C]`) precisely
// because they consult "the UA's knowledge of the document's semantics"
// (`:dir()`'s own wording, quoted on `resolve_directionality`'s doc) —
// concretely, ancestor inheritance. Both therefore reuse the same
// `ancestors: &[StyleNodeId]` (root-first, immediate-parent-last) that
// `compound_matches` already threads through for descendant/child combinator
// matching — self is checked first, then
// `ancestors` is walked from `.last()` (immediate parent) toward `.first()`
// (document root).
// ---------------------------------------------------------------------------

/// [`attribute_value_matches`], with an upper bound on the byte comparisons
/// it makes, which selector work charges for.
///
/// `~=` reads the attribute's whitespace-separated parts up to the first
/// one equal to the value, as a class selector does, and is answered by the
/// same scan so it pays only for the bytes it read. `*=` reads the whole
/// attribute; a case-insensitive short value is compared at every position.
/// The other operators compare at most the shorter of the two values.
fn attribute_value_compare(
    operator: AttrSelectorOperator,
    attribute: &str,
    value: &str,
    case: CaseSensitivity,
) -> (bool, usize) {
    let compared = match (operator, case) {
        (AttrSelectorOperator::Includes, _) => {
            let folded = case == CaseSensitivity::AsciiCaseInsensitive;
            return class_index::scan_matches(attribute, value, folded);
        }
        (AttrSelectorOperator::Substring, _) if value.is_empty() => 0,
        (AttrSelectorOperator::Substring, CaseSensitivity::AsciiCaseInsensitive)
            if value.len() <= SHORT_NEEDLE =>
        {
            attribute.len().saturating_mul(value.len())
        }
        (AttrSelectorOperator::Substring, _) => attribute.len().saturating_add(value.len()),
        _ => attribute.len().min(value.len()),
    };
    (
        attribute_value_matches(operator, attribute, value, case),
        compared,
    )
}

/// Whether an attribute value matches an attribute selector's `operator` and
/// `value`, as `AttrSelectorOperator::eval_str` decides.
///
/// The `selectors` crate searches for a case-insensitive substring by
/// comparing the whole selector value at every position of the attribute
/// whose byte matches its first, so `[a*="…" i]` costs the product of the two
/// lengths, which one unit of selector work does not cover. That search is
/// done here by [`contains_ignore_ascii_case`] instead, in time linear in
/// both lengths. Every other operator compares at most one slice per position
/// or per whitespace-separated part and stays with the crate.
fn attribute_value_matches(
    operator: AttrSelectorOperator,
    attribute: &str,
    value: &str,
    case: CaseSensitivity,
) -> bool {
    match (operator, case) {
        (AttrSelectorOperator::Substring, CaseSensitivity::AsciiCaseInsensitive) => {
            !value.is_empty() && contains_ignore_ascii_case(attribute.as_bytes(), value.as_bytes())
        }
        _ => operator.eval_str(attribute, value, case),
    }
}

/// Longest needle searched by comparing it at every position: that costs at
/// most this many byte comparisons per byte of the haystack.
const SHORT_NEEDLE: usize = 32;

/// Whether `haystack` holds `needle`, with ASCII letters compared without
/// regard to case, the folding `eq_ignore_ascii_case` applies. A short needle
/// is compared at every position; a longer one is searched with the
/// Knuth-Morris-Pratt automaton, so the time stays linear in both lengths
/// and nothing as long as the haystack is allocated.
fn contains_ignore_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.len() > haystack.len() {
        return false;
    }
    if needle.len() <= SHORT_NEEDLE {
        return haystack
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle));
    }
    let fold = |byte: u8| byte.to_ascii_lowercase();
    // `border[i]`: the length of the longest proper border of the first
    // `i + 1` bytes of the needle.
    let mut border = vec![0_usize; needle.len()];
    let mut length = 0;
    for i in 1..needle.len() {
        while length > 0 && fold(needle[i]) != fold(needle[length]) {
            length = border[length - 1];
        }
        if fold(needle[i]) == fold(needle[length]) {
            length += 1;
        }
        border[i] = length;
    }
    let mut matched = 0;
    for &byte in haystack {
        while matched > 0 && fold(byte) != fold(needle[matched]) {
            matched = border[matched - 1];
        }
        if fold(byte) == fold(needle[matched]) {
            matched += 1;
            if matched == needle.len() {
                return true;
            }
        }
    }
    false
}

/// Resolve `Component::AttributeInNoNamespace`'s `ParsedCaseSensitivity`
/// (a spec-level "language depends on this" placeholder for the
/// `AsciiCaseInsensitiveIfInHtmlElementInHtmlDocument` case) to a
/// `CaseSensitivity` suitable for `AttrSelectorOperator::eval_str`.
///
/// This models the same three-way branch as upstream
/// `selectors::matching::to_unconditional_case_sensitivity`, but cannot call
/// that function: it requires the full tree-walking `selectors::Element`
/// trait, while raikiri's `StyleElement` is a reduced trait for single-element
/// matching. This private helper reimplements the branch without crossing
/// the `wall/traits` boundary. Raikiri currently supports only HTML documents
/// (not XML/XHTML), so "in html document" is always true. It uses the existing
/// [`StyleElement::namespace_uri`] contract (style_dom.rs: "HTML default
/// namespace returns None (optimized path)") as a proxy for "is html
/// element"; SVG and other non-HTML namespaces remain case-sensitive.
///
/// # "In html document" differs from quirks mode
///
/// Here, "in html document" concerns the document **language** (HTML versus
/// XML) under CSS Selectors L4 §3.7/§6.3. This differs from the quirks-mode
/// axis (`StyleQuirksMode`, CSS Selectors L4 §6.6/§6.7) used for id/class
/// matching. Do not conflate them. `raikiri-html` uses only an HTML5 tree
/// builder and cannot produce an XML document, so this axis is currently
/// unconditionally true. XML document parsing would require passing the
/// document language to this function.
fn resolve_case_sensitivity<E: StyleElement>(
    parsed: ParsedCaseSensitivity,
    elem: &E,
) -> CaseSensitivity {
    match parsed {
        ParsedCaseSensitivity::CaseSensitive | ParsedCaseSensitivity::ExplicitCaseSensitive => {
            CaseSensitivity::CaseSensitive
        }
        ParsedCaseSensitivity::AsciiCaseInsensitive => CaseSensitivity::AsciiCaseInsensitive,
        ParsedCaseSensitivity::AsciiCaseInsensitiveIfInHtmlElementInHtmlDocument => {
            if elem.namespace_uri().is_none() {
                CaseSensitivity::AsciiCaseInsensitive
            } else {
                CaseSensitivity::CaseSensitive
            }
        }
    }
}

// cov:ignore: pure test-code relocation (no logic changed). patch-coverage's git-diff-based line classifier treats every moved
// line as newly added, and cargo-llvm-cov does not record hits for
// multi-line string-literal continuation lines inside assert!/panic!
// messages even though the containing statement executes in a
// passing test. Verified against every flagged line in this move:
// all are string-literal fragments or trivial format-arg
// expressions inside already-passing tests, none of them
// production code.
#[cfg(test)]
mod tests;
