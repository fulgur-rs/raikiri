//! Unified rule tree: an index shared by the cascade and future GCPM resolution.
//! Populates style_rules. Also stores @page at-rules in
//! [`RuleTree::page_rules`] instead of silently skipping them (cascade support is not implemented).
//! The generic at-rule parse view retains raw rules in [`RuleTree::opaque_at_rules`].
//! Supported `@supports` and `@media` blocks also provide executable descendants;
//! media-qualified rules use a dedicated cascade view. `@counter-style`,
//! which also has a dedicated view, is recorded here for raw/source-order inspection;
//! `@page` remains in the existing page view.

use cssparser::{
    DeclarationParser, Delimiter, Parser, ParserInput, RuleBodyItemParser, RuleBodyParser,
    SourceLocation, StyleSheetParser, Token,
};
use selectors::parser::{ParseRelative, Parser as SelectorParser, Selector, SelectorList};
use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::HashMap;
use std::fmt;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

use crate::consumer::ConsumerPropertyRegistration;
use crate::counter_style::{
    CounterStyleRegistry, CounterStyleRule, parse_counter_style_rule, parse_counter_style_rule_name,
};
use crate::error::CascadeError;
use crate::font_face::{FontFaceRegistry, FontFaceRule, parse_font_face_rule};
use crate::layer::{LayerId, LayerName, LayerOrder, LayerTable, parse_layer_names};
use crate::media::{MediaCondition, MediaContext, MediaRule, parse_media_prelude};
use crate::page::{
    PageBlockBody, PageRule, PageSelector, parse_page_declaration_block, parse_page_prelude,
};
use crate::property::{CssColor, PropertyValue};
use crate::rule::{Declaration, StyleRule};
use crate::style_dom::{StyleDom, StyleElement, StyleNode, StyleNodeId, StyleNodeKind};
use crate::supports::supports_condition;
use crate::{Atom, PseudoClass, PseudoElem, RaikiriSelectorImpl, RaikiriSelectorParser};

mod budget;
mod nesting;
mod prepared;

pub use prepared::PreparedStylesheet;

pub(crate) use budget::ParseBudget;
pub use budget::RuleTreeLimits;
use nesting::{SelectorCount, parse_highlight_body, parse_style_body};

/// Cascade origin (CSS Cascading L4 §6.2).
///
/// [`Origin::AuthorPresentationalHint`] corresponds to CSS Cascading L5 §6.5 "Precedence
/// of Non-CSS Presentational Hints"
/// (<https://drafts.csswg.org/css-cascade-5/#preshint>), which defines the "author
/// presentational hint origin" as an independent origin between user and author.
/// See the [`crate::cascade::cascade_rank`] docs for its position
/// among the origin ranks.
///
/// [`Origin::User`] corresponds to CSS Cascading L4 §6.2 at
/// <https://www.w3.org/TR/css-cascade-4/#cascading-origins>, which defines the "user
/// origin". Within raikiri-style the variant itself is fully functional:
/// it participates in the origin and importance ordering of
/// [`crate::cascade::cascade_rank`].
/// Consumer-supplied `extra_stylesheets` are routed here through three crates:
/// the `StylesheetKind::User` variant in raikiri-traits, retagging in
/// raikiri-html, and extension of `stylesheet_kind_to_origin` in the umbrella.
/// Thus `extra_stylesheets` actually reach [`Origin::User`].
///
/// The raikiri umbrella crate maps `StylesheetKind` (the DOM-level tag)
/// as part of cascade orchestration.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    UserAgent,
    /// CSS Cascading L4 §6.2 "user origin"
    /// (<https://www.w3.org/TR/css-cascade-4/#cascading-origins>). Consumer-supplied
    /// CSS through `ParseOptions::extra_stylesheets` is routed here
    /// (via the `StylesheetKind::User` retagging in raikiri-html).
    User,
    /// CSS Cascading L5 §6.5 "author presentational hint origin"
    /// (<https://drafts.csswg.org/css-cascade-5/#preshint>) — HTML
    /// presentational hints (e.g., `<img width>`/`<img height>`),
    /// between the user and author origins.
    AuthorPresentationalHint,
    Author,
    /// Sampled Web Animations declarations, above every normal origin and
    /// below every important origin (CSS Cascading L5 §6.1).
    Animation,
}

/// An owned view of raw block text shared by nested inspection records.
///
/// Clones keep the backing block alive. The view exposes only its own text;
/// source storage and range boundaries cannot be changed by a consumer.
#[derive(Clone)]
pub struct SharedAtRuleBlock {
    source: Arc<str>,
    range: Range<usize>,
}

impl SharedAtRuleBlock {
    fn new(text: &str) -> Self {
        Self {
            source: Arc::from(text),
            range: 0..text.len(),
        }
    }

    fn slice(&self, range: Range<usize>) -> Self {
        // Validate boundaries in this view before translating them to storage.
        let _ = &self.as_str()[range.clone()];
        Self {
            source: self.source.clone(),
            range: self.range.start + range.start..self.range.start + range.end,
        }
    }

    /// Borrow the raw component-value text of this block view.
    pub fn as_str(&self) -> &str {
        &self.source[self.range.clone()]
    }
}

impl fmt::Debug for SharedAtRuleBlock {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), formatter)
    }
}

impl PartialEq for SharedAtRuleBlock {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}
impl Eq for SharedAtRuleBlock {}

/// A syntactically valid at-rule body retained for a consumer that does not
/// yet implement the at-rule's semantics.
///
/// The contents exclude the outer braces. `Statement` represents an at-rule
/// terminated by `;` (or by the end of the stylesheet, which CSS syntax also
/// permits). `Block` and `SharedBlock` retain the raw component-value text
/// inside `{ ... }`. Top-level records keep `Block(String)`; nonempty nested
/// inspection blocks may use `SharedBlock`. Consumers should use
/// [`Self::as_block`] to read either representation.
/// When EOF ends the block, or a block, string, comment or url inside it, the
/// text is completed with what EOF implied, so that it reads as the same tokens
/// on its own and leaves nothing open inside the braces.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub enum AtRuleBody {
    /// The at-rule had no block body.
    Statement,
    /// The raw contents of the at-rule's curly-bracket block.
    Block(String),
    /// Raw nested block contents held in an immutable shared source view.
    SharedBlock(SharedAtRuleBlock),
}

impl PartialEq for AtRuleBody {
    fn eq(&self, other: &Self) -> bool {
        self.as_block() == other.as_block()
    }
}
impl Eq for AtRuleBody {}

impl AtRuleBody {
    /// Return the block contents, or `None` for a statement at-rule.
    pub fn as_block(&self) -> Option<&str> {
        match self {
            Self::Statement => None,
            Self::Block(body) => Some(body),
            Self::SharedBlock(body) => Some(body.as_str()),
        }
    }
}

/// A raw qualified rule found inside an opaque at-rule block.
///
/// The prelude and body are intentionally not interpreted. A later semantic
/// pass can parse them according to that at-rule's grammar, while an
/// inspector can still walk the nested rule list without reparsing bytes.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QualifiedRuleRecord {
    /// Raw component-value text before the nested rule's `{`.
    pub prelude: String,
    /// Raw component-value text inside the nested rule's braces, completed
    /// as EOF closed it like [`AtRuleBody::Block`].
    pub body: String,
    /// Zero-based order among sibling nested rules.
    pub source_order: u32,
    /// The stylesheet origin inherited from the containing at-rule.
    pub origin: Origin,
}

/// A rule node retained inside an opaque at-rule block.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuleNode {
    /// A qualified rule retained without selector/property interpretation.
    Qualified(QualifiedRuleRecord),
    /// A nested at-rule retained recursively.
    AtRule(Box<AtRuleRecord>),
}

/// A valid at-rule that is retained as opaque data.
///
/// This representation owns its text, directly or through shared immutable
/// storage. The parser input belongs to the caller of [`RuleTree::add_stylesheet`]
/// and is never borrowed by retained records. `prelude` includes
/// the source text between the at-rule name and its terminator; comments and
/// whitespace are retained in that text. For a block at-rule, `children` is a
/// best-effort recursive view of nested rules; `body` remains authoritative
/// for declaration lists and arbitrary component-value content.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AtRuleRecord {
    /// The at-rule name without the leading `@`.
    pub name: String,
    /// The raw prelude, including source whitespace/comments after `name`.
    pub prelude: String,
    /// The statement or raw block body.
    pub body: AtRuleBody,
    /// Nested rule nodes in source order, if this is a block at-rule.
    pub children: Vec<RuleNode>,
    /// Zero-based cross-kind source order for this top-level at-rule.
    /// Nested records use sibling-local order instead.
    pub source_order: u32,
    /// The stylesheet origin supplied to [`RuleTree::add_stylesheet`].
    pub origin: Origin,
}

/// The kind of a retained top-level rule in [`RuleTree::rules`].
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CssRuleKind {
    /// Index into [`RuleTree::style_rules`].
    Style { index: usize },
    /// Index into [`RuleTree::page_rules`].
    Page { index: usize },
    /// Index into [`RuleTree::opaque_at_rules`].
    AtRule { index: usize },
}

/// A source-order entry for a retained top-level stylesheet rule.
///
/// The compatibility views keep their historical independent source-order
/// counters. This ordered view supplies the cross-kind order needed when a
/// later semantic pass expands an at-rule into ordinary style rules.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CssRule {
    /// Zero-based order across all retained top-level style, page, and opaque
    /// at-rules in the tree.
    pub source_order: u32,
    /// Cascade origin for this rule.
    pub origin: Origin,
    /// Which compatibility view contains the rule's parsed payload.
    pub kind: CssRuleKind,
}

impl AtRuleRecord {
    /// Return a best-effort CSS serialization of this retained at-rule.
    ///
    /// The name and component-value text are retained, while the outer syntax
    /// is reconstructed. This is intended for inspection and forwarding, not
    /// as a byte-for-byte source-map representation.
    pub fn to_css(&self) -> String {
        match self.body.as_block() {
            None => format!("@{}{};", self.name, self.prelude),
            Some(body) => format!("@{}{}{{{body}}}", self.name, self.prelude),
        }
    }

    /// Return nested rules in source order.
    pub fn children(&self) -> &[RuleNode] {
        &self.children
    }
}

/// Unified rule tree: an index consumed by the cascade and future GCPM resolution.
///
/// Populates `style_rules`. Adds @page at-rules to `page_rules` (parsed
/// but not yet applied in the cascade). `counter_styles`
/// ([`CounterStyleRegistry`]) registers `@counter-style` at-rules and provides
/// a snapshot to the cascade for downstream marker/generated-content painting.
/// `opaque_at_rules` retains at-rule raw data in a generic parse
/// view. Qualified rules under `@media` conditions `all` / `print` /
/// `screen` are expanded into an internal view in addition to the compatibility
/// `style_rules` view; they are evaluated before the cascade. Future fields
/// (font_face_rules / supports_rules / import_rules) can be added later without
/// breaking consumers thanks to `#[non_exhaustive]`.
#[non_exhaustive]
pub struct RuleTree {
    /// Qualified style rules (`selectors { declarations }`), kept in source order.
    pub(crate) style_rules: Vec<StyleRule>,
    highlight_log: Vec<Registration<(Arc<str>, HighlightColor, bool)>>,
    /// `@page` at-rules. `source_order` starts at zero independently of `style_rules`.
    /// `cascade_page` applies the cascade; per-page `PageBox`
    /// derivation and margin-box slot layout are not implemented.
    ///
    /// Unlike `style_rules`, page declarations are exposed for page-context
    /// consumers.
    pub page_rules: Vec<PageRule>,
    /// Registry mapping `@counter-style` names to rules.
    /// Same-name rules follow CSS Counter Styles Level 3's standard cascade
    /// order and are stored as complete rule values. When the tree has
    /// layers, [`RuleTree::counter_styles`] reads the registry rebuilt in
    /// layer order instead.
    pub(crate) counter_styles: CounterStyleRegistry,
    /// Registry mapping `@font-face` family names to rules.
    ///
    /// Stylesheet and conditional group parsing passes each valid
    /// [`crate::font_face::FontFaceRule`] with its origin to
    /// [`FontFaceRegistry::insert_with_origin`]. The registry resolves same-name
    /// precedence by origin, then layer and source order, using
    /// [`crate::cascade::cascade_rank`].
    /// Only rules without a media condition populate this view. Use
    /// [`RuleTree::font_faces_for`] to include matching conditional rules.
    /// When the tree has layers, [`RuleTree::font_faces`] reads the registry
    /// rebuilt in layer order instead.
    pub(crate) font_faces: FontFaceRegistry,
    /// Every `@counter-style` and `@font-face` registration in insertion order,
    /// including those from stylesheets and groups with a media condition, so the
    /// registries can be rebuilt for one media context.
    counter_style_log: Vec<Registration<CounterStyleRule>>,
    font_face_log: Vec<Registration<FontFaceRule>>,
    layers: LayerTable,
    /// Generic records for at-rules that do not use the `@page` compatibility
    /// view.
    ///
    /// This includes valid statement and block at-rules such as `@media`,
    /// `@supports`, `@import`, and `@counter-style`. The records are
    /// intentionally separate from `style_rules` and `page_rules`: retaining
    /// an at-rule must not make its declarations execute accidentally.
    pub(crate) opaque_at_rules: Vec<AtRuleRecord>,
    /// Executable qualified rules parsed from `@media`, kept apart from the
    /// historical direct-rule compatibility view.
    pub(crate) media_rules: Vec<MediaRule>,
    /// Next source order shared by direct and media-qualified style rules.
    next_style_order: u32,
    /// Cross-kind source-order index. The individual compatibility views keep
    /// their historical counters; this vector records their retained order.
    pub(crate) rules: Vec<CssRule>,
    /// What nested opaque inspection may still retain.
    opaque_budget: OpaqueBudget,
    /// What the parsers may still spend: the cumulative bytes for contextual
    /// selector reparsing, and the rules, selectors and declarations they
    /// may still count under the tree's [`RuleTreeLimits`].
    budget: ParseBudget,
    /// Consumer-owned CSS property registrations used while parsing declarations.
    /// Empty in the compatibility/default path.
    consumer_properties: Vec<ConsumerPropertyRegistration>,
    /// The views derived from every stylesheet added so far. They are built
    /// the first time one is read and dropped when a stylesheet is added, so
    /// adding many stylesheets does not rebuild them once per stylesheet.
    derived: OnceLock<DerivedViews>,
}

/// What [`RuleTree`] derives from all of its stylesheets at once.
struct DerivedViews {
    /// Winning unconditional custom-highlight background colors.
    custom_highlight_styles: HashMap<String, CssColor>,
    custom_highlight_sources: HashMap<String, smol_str::SmolStr>,
    /// The registries rebuilt in layer order, when the tree has layers.
    /// Without layers the registries built while parsing are the answer.
    layered_registries: Option<(FontFaceRegistry, CounterStyleRegistry)>,
}

fn selects_only_tags(rule: &StyleRule, tags: &[&str]) -> bool {
    use selectors::parser::Component;
    rule.selectors.slice().iter().all(|selector| {
        let mut parts = selector.iter_raw_match_order();
        matches!(parts.next(), Some(Component::LocalName(name)) if tags.contains(&name.lower_name.0.as_str()))
            && parts.next().is_none()
    })
}

impl RuleTree {
    /// Whether a style rule's selector can stop or start matching an element
    /// once more of the document after it is parsed.
    ///
    /// True for `:has()`, `:empty`, `:last-child`, `:only-child`,
    /// `:last-of-type`, `:only-of-type` and `:nth-last-*()`, including inside
    /// `:not()`, `:is()`, `:where()` and `:nth-*(of ...)`. Every other
    /// supported selector depends only on an element's ancestors, earlier
    /// siblings and attributes, so its result is final once the element is
    /// parsed. Rules inside `@media` count whatever the media context, so
    /// the answer holds for every context the document may be laid out in.
    pub fn has_forward_dependent_selectors(&self) -> bool {
        self.style_rules
            .iter()
            .chain(self.media_rules.iter().map(|media| &media.rule))
            .any(|rule| rule.selectors.slice().iter().any(is_forward_dependent))
    }

    /// Whether a `content` declaration may read counters at other elements
    /// with `target-counter()` or `target-counters()`: content laid out later
    /// can change what it shows. A value that waits for `var()` substitution,
    /// and a custom property that can supply one, count when their text names
    /// either function.
    pub fn looks_up_target_counters(&self) -> bool {
        use crate::property::{ContentComponent, PropertyValue};
        self.style_rules
            .iter()
            .chain(self.media_rules.iter().map(|media| &media.rule))
            .flat_map(|rule| &rule.declarations)
            .any(|decl| match decl.value() {
                PropertyValue::Content(content) => content.iter().any(|component| {
                    matches!(
                        component,
                        ContentComponent::TargetCounter { .. }
                            | ContentComponent::TargetCounters { .. }
                    )
                }),
                PropertyValue::CustomProperty(custom) => names_target_counter(&custom.value),
                PropertyValue::Deferred(deferred) => names_target_counter(&deferred.value),
                _ => false,
            })
    }

    /// Screen author and user rules for dependencies on sibling rows or
    /// document-wide page state before laying out separate table windows.
    pub fn permits_table_window_styles(&self) -> bool {
        self.permits_window_styles(false)
    }

    /// Whether every applicable table has a definite fixed width across page windows.
    /// Unconditional table rules may specify positive pixel or percentage widths.
    /// The window shell places the table directly in the body. Uniform page
    /// geometry and the absence of ancestor width overrides keep the basis
    /// of the percentage the same for each window.
    /// Geometry that can depend on the height of the complete row group requires replay.
    pub fn permits_fixed_table_windows(&self) -> bool {
        use crate::property::{Length, LengthOrAuto, PropertyKey, PropertyValue, TableLayoutValue};

        let mut fixed = false;
        let mut definite = false;
        for (rule, conditional) in self
            .style_rules
            .iter()
            .map(|rule| (rule, false))
            .chain(self.media_rules.iter().map(|media| (&media.rule, true)))
            .filter(|(rule, _)| rule.origin != Origin::UserAgent)
        {
            for decl in &rule.declarations {
                if !matches!(decl.key, PropertyKey::Width | PropertyKey::TableLayout) {
                    continue;
                }
                if conditional || !selects_only_tags(rule, &["table"]) {
                    return false;
                }
                match decl.value() {
                    PropertyValue::Width(LengthOrAuto::Length(
                        Length::Px(value) | Length::Percent(value),
                    )) if *value > 0.0 && value.is_finite() => definite = true,
                    PropertyValue::TableLayout(TableLayoutValue::Fixed) => fixed = true,
                    _ => return false,
                }
            }
        }
        fixed && definite && self.permits_window_styles(true) && self.permits_page_geometry(true)
    }

    fn permits_window_styles(&self, fixed: bool) -> bool {
        use crate::property::{ContentComponent, PropertyKey, PropertyValue, TableLayoutValue};
        use selectors::parser::{Combinator, Component};

        fn local_selector(selector: &Selector<RaikiriSelectorImpl>) -> bool {
            selector
                .iter_raw_match_order()
                .all(|component| match component {
                    Component::Where(list) | Component::Is(list) | Component::Negation(list) => {
                        list.slice().iter().all(local_selector)
                    }
                    Component::LocalName(_)
                    | Component::ExplicitUniversalType
                    | Component::Class(_)
                    | Component::ID(_)
                    | Component::Root
                    | Component::AttributeInNoNamespaceExists { .. }
                    | Component::AttributeInNoNamespace { .. }
                    | Component::Combinator(Combinator::Child | Combinator::Descendant) => true,
                    _ => false,
                })
        }

        let uniform_pages = self.page_rules.iter().all(|rule| {
            rule.selector
                .entries
                .iter()
                .all(|entry| entry.ident.is_none() && entry.pseudos.is_empty())
                && rule.declarations.iter().all(|decl| {
                    matches!(
                        decl.key,
                        PropertyKey::MarginTop
                            | PropertyKey::MarginRight
                            | PropertyKey::MarginBottom
                            | PropertyKey::MarginLeft
                    )
                })
                && rule.margin_box_rules.iter().all(|slot| {
                    slot.declarations.iter().all(|decl| {
                        let PropertyValue::Content(content) = decl.value() else {
                            return false;
                        };
                        content.alt().is_none()
                            && content.iter().all(|part| match part {
                                ContentComponent::Literal(_) => true,
                                ContentComponent::Counter { name, .. } => {
                                    matches!(name.as_str(), "page" | "pages")
                                }
                                _ => false,
                            })
                    })
                })
        });
        uniform_pages
            && self
                .style_rules
                .iter()
                .chain(self.media_rules.iter().map(|media| &media.rule))
                .filter(|rule| rule.origin != Origin::UserAgent)
                .all(|rule| {
                    let local_values = rule.declarations.iter().all(|decl| {
                        if decl.key == PropertyKey::TableLayout {
                            return fixed
                                || matches!(
                                    decl.value(),
                                    PropertyValue::TableLayout(TableLayoutValue::Auto)
                                );
                        }
                        // The border shorthand resets border-image as well as the four edges.
                        if let PropertyValue::BorderImageSource(image) = decl.value() {
                            return matches!(image, crate::property::BackgroundImage::None);
                        }
                        if let PropertyValue::CustomProperty(property) = decl.value() {
                            return self
                                .consumer_properties
                                .iter()
                                .any(|registration| registration.storage_name() == property.name);
                        }
                        matches!(
                            decl.key,
                            PropertyKey::Color
                                | PropertyKey::BackgroundColor
                                | PropertyKey::FontFamily
                                | PropertyKey::FontSize
                                | PropertyKey::FontWeight
                                | PropertyKey::LineHeight
                                | PropertyKey::TextAlign
                                | PropertyKey::Width
                                | PropertyKey::Height
                                | PropertyKey::BorderSpacing
                                | PropertyKey::BorderCollapse
                                | PropertyKey::BreakInside
                                | PropertyKey::PaddingTop
                                | PropertyKey::PaddingRight
                                | PropertyKey::PaddingBottom
                                | PropertyKey::PaddingLeft
                                | PropertyKey::MarginTop
                                | PropertyKey::MarginRight
                                | PropertyKey::MarginBottom
                                | PropertyKey::MarginLeft
                                | PropertyKey::BorderImageSlice
                                | PropertyKey::BorderImageWidth
                                | PropertyKey::BorderImageRepeat
                                | PropertyKey::BorderImageOutset
                                | PropertyKey::BorderTopWidth
                                | PropertyKey::BorderRightWidth
                                | PropertyKey::BorderBottomWidth
                                | PropertyKey::BorderLeftWidth
                                | PropertyKey::BorderTopStyle
                                | PropertyKey::BorderRightStyle
                                | PropertyKey::BorderBottomStyle
                                | PropertyKey::BorderLeftStyle
                                | PropertyKey::BorderTopColor
                                | PropertyKey::BorderRightColor
                                | PropertyKey::BorderBottomColor
                                | PropertyKey::BorderLeftColor
                        )
                    });
                    local_values && rule.selectors.slice().iter().all(local_selector)
                })
    }

    /// Additional restrictions for reusing page geometry across table windows.
    /// Call after checking [`Self::permits_table_window_styles`].
    pub fn permits_table_page_templates(&self) -> bool {
        self.permits_page_geometry(false)
    }

    fn permits_page_geometry(&self, allow_zero_body_margin: bool) -> bool {
        use crate::property::{Length, LengthOrAuto, PropertyKey::*, PropertyValue};

        self.page_rules
            .iter()
            .all(|rule| rule.margin_box_rules.is_empty())
            && self
                .style_rules
                .iter()
                .chain(self.media_rules.iter().map(|media| &media.rule))
                .filter(|rule| rule.origin != Origin::UserAgent)
                .all(|rule| {
                    rule.declarations.iter().all(|decl| {
                        let tags: &[&str] = match decl.key {
                            Height | PaddingTop | PaddingBottom | PaddingLeft | PaddingRight => {
                                &["td", "th"]
                            }
                            Width => &["table", "td", "th"],
                            BreakInside => &["tr"],
                            MarginTop | MarginLeft | MarginRight | MarginBottom => {
                                let is_zero = matches!(
                                    decl.value(),
                                    PropertyValue::MarginTop(v)
                                    | PropertyValue::MarginRight(v)
                                    | PropertyValue::MarginBottom(v)
                                    | PropertyValue::MarginLeft(v)
                                        if matches!(v, LengthOrAuto::Length(Length::Px(0.0)))
                                );
                                if !allow_zero_body_margin || !is_zero {
                                    return false;
                                }
                                &["body"]
                            }
                            _ => return true,
                        };
                        selects_only_tags(rule, tags)
                    })
                })
    }

    /// Whether both contexts activate the same rules. This does not
    /// account for viewport units in the declarations themselves.
    #[doc(hidden)]
    pub fn same_active_rules(&self, a: &MediaContext, b: &MediaContext) -> bool {
        // Conditional layer declarations can reorder otherwise identical rules.
        let pages = self
            .page_rules
            .iter()
            .filter_map(|r| r.media_condition.as_ref());
        let fonts = self
            .font_face_log
            .iter()
            .filter_map(|r| r.condition.as_ref());
        let counters = self
            .counter_style_log
            .iter()
            .filter_map(|r| r.condition.as_ref());
        self.media_rules
            .iter()
            .map(|r| &r.condition)
            .chain(self.layers.media_conditions())
            .chain(pages)
            .chain(fonts)
            .chain(counters)
            .all(|condition| condition.matches(a) == condition.matches(b))
    }

    pub(crate) fn layer_order(&self, context: &MediaContext) -> LayerOrder<'_> {
        self.layers.order(Some(context))
    }

    /// Read-only accessor for qualified style rules (in source order).
    ///
    /// For **qualified style rules**, [`RuleTree::add_stylesheet`] is now the only
    /// write path. `page_rules` remains `pub`; see that field's docs.
    ///
    ///
    /// # Inaccessibility of the `style_rules` field itself
    ///
    /// The `style_rules` field is `pub(crate)`: external crates can reach only
    /// this accessor. `RuleTree` is `#[non_exhaustive]` and does not derive
    /// `Clone`, so external crates cannot construct a struct literal or use
    /// functional update, nor can they clone an owned value. The following
    /// compile-fail check verifies that the field name itself is private:
    /// making it `pub` would make the example compile.
    ///
    /// ```compile_fail
    /// use raikiri_style::RuleTree;
    ///
    /// let tree = RuleTree::empty();
    /// let _ = &tree.style_rules;
    /// ```
    pub fn style_rules(&self) -> &[StyleRule] {
        &self.style_rules
    }

    /// Return the winning background color for each parsed `::highlight(name)` rule.
    /// Contextual expressions use initial black for this inspection view;
    /// [`crate::CascadeResult::custom_highlight_background`] resolves them with
    /// the foreground of the highlighted text.
    pub fn custom_highlight_styles(&self) -> &HashMap<String, CssColor> {
        &self.derived().custom_highlight_styles
    }

    pub(crate) fn custom_highlight_sources(&self) -> &HashMap<String, smol_str::SmolStr> {
        &self.derived().custom_highlight_sources
    }

    /// Read-only accessor for the `@counter-style` registry.
    ///
    /// Each call to [`RuleTree::add_stylesheet`] populates this regardless of origin.
    /// The `CounterStyleRegistry` itself resolves same-name rules by origin
    /// (see the field docs). An empty `RuleTree` ([`RuleTree::empty`]) has
    /// [`CounterStyleRegistry::is_empty`] equal to `true`. `raikiri-paint` handles
    /// generating counters (resolving `counter()`/`counters()`) from the cascade
    /// result. Wiring this registry into
    /// `resolve_custom_counter` for markers/generated content
    /// is a consumer-side boundary.
    ///
    /// # Inaccessibility of the `counter_styles` field itself
    ///
    /// As with `style_rules`/[`RuleTree::style_rules`], this is a compile-fail
    /// check: the `counter_styles` field is `pub(crate)`, and external crates
    /// can reach only this accessor. The following checks the privacy of the field
    /// name itself: making it `pub` would make the example compile.
    ///
    /// ```compile_fail
    /// use raikiri_style::RuleTree;
    ///
    /// let tree = RuleTree::empty();
    /// let _ = &tree.counter_styles;
    /// ```
    pub fn counter_styles(&self) -> &CounterStyleRegistry {
        match &self.derived().layered_registries {
            Some((_, counter_styles)) => counter_styles,
            None => &self.counter_styles,
        }
    }

    /// Read-only accessor for the `@font-face` registry.
    ///
    /// Each call to [`RuleTree::add_stylesheet`] populates this regardless of origin.
    /// The `FontFaceRegistry` itself resolves same-name rules by origin
    /// (see the field docs). An empty `RuleTree` ([`RuleTree::empty`]) has
    /// [`FontFaceRegistry::is_empty`] equal to `true`. Fetching `src: url(...)` and
    /// matching faces are the responsibility of consumers reading this registry.
    ///
    /// # Inaccessibility of the `font_faces` field itself
    ///
    /// As with `style_rules`/[`RuleTree::style_rules`], this is a compile-fail
    /// check: the `font_faces` field is `pub(crate)`, and external crates
    /// can reach only this accessor. The following checks the privacy of the field
    /// name itself: making it `pub` would make the example compile.
    ///
    /// ```compile_fail
    /// use raikiri_style::RuleTree;
    ///
    /// let tree = RuleTree::empty();
    /// let _ = &tree.font_faces;
    /// ```
    pub fn font_faces(&self) -> &FontFaceRegistry {
        match &self.derived().layered_registries {
            Some((font_faces, _)) => font_faces,
            None => &self.font_faces,
        }
    }

    /// The `@font-face` registry for one media context.
    ///
    /// Unlike [`RuleTree::font_faces`], which holds only rules from
    /// stylesheets without a media condition, this also includes rules from
    /// stylesheets added through [`RuleTree::add_stylesheet_with_media`] and
    /// rules nested in `@media` whose combined query lists match `context`.
    pub fn font_faces_for(&self, context: &MediaContext) -> FontFaceRegistry {
        if !self.layers.is_empty() {
            return replay_layered(
                &self.font_face_log,
                Some(context),
                &self.layers.order(Some(context)),
                FontFaceRegistry::new,
                FontFaceRegistry::insert_with_origin,
            );
        }
        replay(
            &self.font_face_log,
            &self.font_faces,
            context,
            FontFaceRegistry::new,
            |registry, rule, origin| registry.insert_with_origin(rule, origin),
        )
    }

    /// The `@counter-style` registry for one media context; see
    /// [`RuleTree::font_faces_for`].
    pub fn counter_styles_for(&self, context: &MediaContext) -> CounterStyleRegistry {
        if !self.layers.is_empty() {
            return replay_layered(
                &self.counter_style_log,
                Some(context),
                &self.layers.order(Some(context)),
                CounterStyleRegistry::new,
                CounterStyleRegistry::insert_with_origin,
            );
        }
        replay(
            &self.counter_style_log,
            &self.counter_styles,
            context,
            CounterStyleRegistry::new,
            |registry, rule, origin| registry.insert_with_origin(rule, origin),
        )
    }

    /// Generic retained records for at-rules outside the `@page`
    /// compatibility view.
    ///
    /// The returned records retain their cross-kind source order in the
    /// corresponding [`CssRule`] entries. The raw records are observational;
    /// supported `@media` descendants are separately evaluated by the cascade
    /// and are not inserted into this compatibility view.
    pub fn opaque_at_rules(&self) -> &[AtRuleRecord] {
        &self.opaque_at_rules
    }

    /// Alias for [`RuleTree::opaque_at_rules`] for callers that use the CSSOM
    /// term "at-rules" for the retained opaque records.
    pub fn at_rules(&self) -> &[AtRuleRecord] {
        self.opaque_at_rules()
    }

    /// Retained top-level rules in one cross-kind source-order sequence.
    ///
    /// Use the `index` in [`CssRuleKind`] to access the parsed payload through
    /// [`RuleTree::style_rules`], [`RuleTree::page_rules`], or
    /// [`RuleTree::opaque_at_rules`]. Unsupported selectors are absent from
    /// this sequence because they do not produce a retained rule.
    pub fn rules(&self) -> &[CssRule] {
        &self.rules
    }

    /// An empty RuleTree (zero rules), retaining at most what the default
    /// [`RuleTreeLimits`] allow (see [`RuleTree::with_limits`]).
    pub fn empty() -> Self {
        Self {
            style_rules: Vec::new(),
            highlight_log: Vec::new(),
            page_rules: Vec::new(),
            counter_styles: CounterStyleRegistry::new(),
            font_faces: FontFaceRegistry::new(),
            counter_style_log: Vec::new(),
            font_face_log: Vec::new(),
            layers: LayerTable::default(),
            opaque_at_rules: Vec::new(),
            media_rules: Vec::new(),
            next_style_order: 0,
            rules: Vec::new(),
            opaque_budget: OpaqueBudget::new(),
            budget: ParseBudget::new(
                &RuleTreeLimits::default(),
                nesting::MAX_SELECTOR_REVALIDATION_BYTES,
            ),
            consumer_properties: Vec::new(),
            derived: OnceLock::new(),
        }
    }

    /// The same tree retaining at most what `limits` allow from now on; what
    /// it retained so far counts against them too. A limit the tree has
    /// already passed stays passed, whatever `limits` allow.
    /// [`RuleTree::empty`] uses the default [`RuleTreeLimits`].
    #[must_use]
    pub fn with_limits(mut self, limits: RuleTreeLimits) -> Self {
        self.budget = self.budget.with_limits(&limits);
        self
    }

    /// The limit the tree's stylesheets passed, if any.
    ///
    /// Such a tree adds nothing from later stylesheets. When a stylesheet
    /// passed the limit, the tree kept the top-level rules before the one
    /// that passed it; when [`RuleTree::with_limits`] set limits below what
    /// the tree already held, it keeps all of that. Every element cascade of it
    /// (`cascade_with_options` and the entry points built on it)
    /// fails with this error. [`RuleTree::style_rules`], [`RuleTree::rules`],
    /// the registries and the `@page` cascade
    /// (`cascade_page_with_media_context`) read the retained prefix,
    /// so a caller that reads them checks this first.
    pub fn limit_exceeded(&self) -> Option<CascadeError> {
        self.budget.error()
    }

    /// Empty rule tree configured to retain the supplied consumer-owned
    /// property names while parsing qualified rules and inline declarations.
    pub fn empty_with_consumer_properties(
        consumer_properties: &[ConsumerPropertyRegistration],
    ) -> Self {
        let mut tree = Self::empty();
        tree.consumer_properties = consumer_properties.to_vec();
        tree
    }

    /// Registrations used by this tree's declaration parser.
    pub fn consumer_property_registrations(&self) -> &[ConsumerPropertyRegistration] {
        &self.consumer_properties
    }

    /// Parse a stylesheet string and append its rules.
    ///
    /// - `source_order` starts from the existing rule count and increments by call order
    ///   (`style_rules` and `page_rules` use separate counters; see the docs for
    ///   [`PageRule::source_order`]).
    /// - `origin` propagates to both style and `@page` rules. Origin-based cascade
    ///   ranking (with reversed ordering for `!important`) is not implemented yet.
    ///   Because `PageRule` retains the origin, the cascade will not need to re-index
    ///   rules when the ranking is wired up. CSS Cascading L4 §"cascade-origin"
    ///   (<https://www.w3.org/TR/css-cascade-4/#cascade-origin>)
    /// - Invalid selectors and unsupported properties inherit the existing
    ///   silent-drop behavior.
    /// - Syntactically valid at-rules other than `@page` are retained in
    ///   [`RuleTree::opaque_at_rules`]. Declarations in unsupported at-rules
    ///   are not applied by the cascade. Supported `@supports` descendants
    ///   populate the executable views at their source position, and `@media`
    ///   descendants carry the intersected conditions of their containing groups.
    /// - Valid `@font-face` and `@counter-style` rules are collected while
    ///   parsing top-level and conditional groups. Their media conditions
    ///   are retained for [`RuleTree::font_faces_for`] and
    ///   [`RuleTree::counter_styles_for`]. Each resulting counter rule and
    ///   the call's `origin` are passed to [`CounterStyleRegistry::insert_with_origin`].
    ///
    ///   CSS Counter Styles L3 §3 says same-name `@counter-style` winners are chosen
    ///   "according to standard cascade rules" (origin first; UA always loses to
    ///   other origins). [`CounterStyleRegistry`] itself tracks per-origin entries
    ///   and resolves precedence (see its type docs' resolution table). Thus the
    ///   `add_stylesheet` caller need not filter by origin; it merely propagates it.
    ///   As a result, a standalone `Origin::UserAgent` `@counter-style` with no
    ///   same-name collision from other origins appears in `counter_styles`, whereas
    ///   the former Author-only gate used to drop it unconditionally.
    ///
    /// CSS nesting is parsed directly from the stylesheet. Style and supported
    /// group bodies share a cumulative nesting limit of 75 levels. Nested
    /// selector lists are limited to 32,768 weighted components, counting repeated
    /// parent references. Token nesting is limited to 32 levels before recursive
    /// nested-selector parsing or contextual revalidation. Contextual revalidation
    /// also limits cumulative serialized selector bytes to 64 MiB for this tree,
    /// shared across rules and stylesheet additions, before appending bytes.
    /// Only rules requiring contextual revalidation spend this budget.
    /// Failed attempts also spend the bytes already serialized.
    ///
    /// An over-limit nested rule is skipped with its descendants; valid ancestor
    /// declarations and sibling rules remain. Opaque inspection uses independent
    /// body-byte, node and nesting budgets.
    ///
    /// The tree retains at most what its [`RuleTreeLimits`] allow, counted
    /// over every stylesheet added to it. When a stylesheet passes a limit,
    /// the tree keeps the top-level rules before the one that passed it,
    /// adds nothing more from this or any later stylesheet, and reports the
    /// limit through [`RuleTree::limit_exceeded`]; every element cascade of
    /// the tree then fails.
    pub fn add_stylesheet(&mut self, source: &str, origin: Origin) {
        self.add_conditional_stylesheet(source, origin, None);
    }

    /// Parse a stylesheet that applies only where its media query list matches,
    /// such as the `media` attribute of `<link rel=stylesheet>` or `<style>`.
    ///
    /// `None`, an empty string, or whitespace means the stylesheet always
    /// applies (HTML Standard: an omitted or empty `media` attribute is `all`).
    /// Otherwise every rule in the stylesheet, including `@page`,
    /// `@font-face`, and `@counter-style`, is guarded by the list, as if the
    /// whole stylesheet were nested in `@media`. A list that matches in no
    /// context adds nothing.
    ///
    /// Style rules from a guarded stylesheet live in the media-guarded view,
    /// like rules nested in `@media`, so they are absent from
    /// [`RuleTree::style_rules`] and [`RuleTree::rules`]. Use
    /// [`RuleTree::font_faces_for`] and [`RuleTree::counter_styles_for`] to
    /// read the registries for one media context.
    pub fn add_stylesheet_with_media(&mut self, source: &str, origin: Origin, media: Option<&str>) {
        self.add_stylesheet_with_media_conditions(source, origin, media.as_slice());
    }

    /// Add a stylesheet guarded by the conjunction of independent media lists.
    ///
    /// Each nonempty list must match; commas within one list remain alternatives.
    /// This preserves nested import conditions without changing sheet-level
    /// constructs such as `@namespace` into group rules. Empty lists mean `all`.
    pub fn add_stylesheet_with_media_conditions(
        &mut self,
        source: &str,
        origin: Origin,
        media: &[&str],
    ) {
        // A tree past one of its limits retains nothing more, so its guards
        // are not parsed either.
        if self.budget.exceeded() {
            return;
        }
        let mut condition: Option<MediaCondition> = None;
        for list in media
            .iter()
            .map(|list| list.trim())
            .filter(|list| !list.is_empty())
        {
            let Some(next) = parse_media_prelude(list) else {
                return;
            };
            condition = Some(match condition {
                Some(previous) => previous.intersect(&next),
                None => next,
            });
        }
        self.add_conditional_stylesheet(source, origin, condition.as_ref());
    }

    fn add_conditional_stylesheet(
        &mut self,
        source: &str,
        origin: Origin,
        condition: Option<&MediaCondition>,
    ) {
        // A tree past one of its limits retains nothing more.
        if self.budget.exceeded() {
            return;
        }
        let consumer_properties = self.consumer_properties.clone();
        let supports_context = SupportsContext::new(source, &consumer_properties);
        self.add_parsed_stylesheet(source, origin, condition, &supports_context);
        // The views derived from every stylesheet are rebuilt when next read.
        self.derived = OnceLock::new();
    }

    fn derived(&self) -> &DerivedViews {
        self.derived.get_or_init(|| self.derive_views())
    }

    /// Selects the winning custom highlights, and rebuilds the registries in
    /// layer order when the tree has layers.
    fn derive_views(&self) -> DerivedViews {
        let order = self.layers.order(None);
        let mut highlights: HashMap<&str, Vec<_>> = HashMap::new();
        for (index, registration) in self.highlight_log.iter().enumerate() {
            highlights
                .entry(&registration.rule.0)
                .or_default()
                .push((index, registration));
        }
        let winning_highlights: Vec<_> = highlights
            .into_iter()
            .filter_map(|(name, registrations)| {
                let winner = crate::cascade::rollback::select_layered_winner(
                    &registrations,
                    |_, (index, registration)| {
                        let (_, color, important) = &registration.rule;
                        let layer = crate::layer::LayerPosition {
                            attached: false,
                            rank: order.rank(registration.layer, registration.origin),
                        };
                        Some((
                            (
                                crate::cascade::cascade_rank(registration.origin, *important),
                                layer.priority(*important),
                                *index,
                            ),
                            registration.origin,
                            layer,
                            *important,
                            color.rollback(),
                        ))
                    },
                )?;
                match &registrations[winner].1.rule.1 {
                    HighlightColor::Paint(color, source) => {
                        Some((name.to_owned(), *color, source.clone()))
                    }
                    _ => None,
                }
            })
            .collect();
        let custom_highlight_styles = winning_highlights
            .iter()
            .map(|(name, color, _)| (name.clone(), *color))
            .collect();
        let custom_highlight_sources = winning_highlights
            .into_iter()
            .filter_map(|(name, _, source)| source.map(|source| (name, source)))
            .collect();
        let layered_registries = (!self.layers.is_empty()).then(|| {
            (
                replay_layered(
                    &self.font_face_log,
                    None,
                    &order,
                    FontFaceRegistry::new,
                    FontFaceRegistry::insert_with_origin,
                ),
                replay_layered(
                    &self.counter_style_log,
                    None,
                    &order,
                    CounterStyleRegistry::new,
                    CounterStyleRegistry::insert_with_origin,
                ),
            )
        });
        DerivedViews {
            custom_highlight_styles,
            custom_highlight_sources,
            layered_registries,
        }
    }

    fn add_parsed_stylesheet(
        &mut self,
        source: &str,
        origin: Origin,
        condition: Option<&MediaCondition>,
        supports_context: &SupportsContext<'_>,
    ) {
        let leading_charset = leading_charset(source);
        // A leading `@charset` is a rule of its own, so with no rule left it
        // is not kept.
        if leading_charset.is_some() && !self.budget.rule_fits() {
            return;
        }
        let charset = leading_charset.flatten();
        if charset.is_some() {
            // The room checked above holds its record.
            self.budget.rules(1);
        }
        let mut input = ParserInput::new(source);
        let mut parser = Parser::new(&mut input);
        let mut namespaces = NamespaceMap::new();
        let mut rule_parser = StyleRuleParser {
            source,
            opaque_budget: &mut self.opaque_budget,
            budget: &mut self.budget,
            namespaces: &mut namespaces,
            namespaces_open: true,
            supports_context,
        };
        let mut style_order = self.next_style_order;
        let mut page_order = self.page_rules.len() as u32;
        let mut rule_order = self.rules.len() as u32;
        let mut registrations = DescriptorSink {
            font_faces: &mut self.font_faces,
            counter_styles: &mut self.counter_styles,
            font_face_log: &mut self.font_face_log,
            counter_style_log: &mut self.counter_style_log,
        };
        if let Some(prelude) = charset {
            let index = self.opaque_at_rules.len();
            self.opaque_at_rules.push(AtRuleRecord {
                name: "charset".to_owned(),
                prelude,
                body: AtRuleBody::Statement,
                children: Vec::new(),
                source_order: rule_order,
                origin,
            });
            self.rules.push(CssRule {
                source_order: rule_order,
                origin,
                kind: CssRuleKind::AtRule { index },
            });
            rule_order = rule_order.wrapping_add(1);
        }
        let mut sheet = StyleSheetParser::new(&mut parser, &mut rule_parser);
        while let Some(rule) = sheet.next() {
            // Once a limit is passed the rule that passed it is dropped, and
            // the rest of the stylesheet is never parsed.
            if sheet.parser.budget.exceeded() {
                break;
            }
            let Ok(rule) = rule else {
                continue;
            };
            if matches!(
                rule,
                ParsedRule::Style(_)
                    | ParsedRule::Page(..)
                    | ParsedRule::Group(..)
                    | ParsedRule::Descriptor { .. }
            ) {
                sheet.parser.namespaces_open = false;
            }
            match rule {
                ParsedRule::Style(items) => {
                    let mut sink = GroupSink {
                        style_rules: &mut self.style_rules,
                        media_rules: &mut self.media_rules,
                        highlight_log: &mut self.highlight_log,
                        rules: &mut self.rules,
                        style_order: &mut style_order,
                        rule_order: &mut rule_order,
                        page_rules: &mut self.page_rules,
                        page_order: &mut page_order,
                        layer: None,
                        layers: &mut self.layers,
                        origin,
                        registrations: &mut registrations,
                    };
                    add_group_items(items, condition, false, &mut sink);
                }
                ParsedRule::Page(selector, body) => {
                    let PageBlockBody {
                        declarations,
                        size_declarations,
                        marks_declarations,
                        bleed_declarations,
                        page_orientation_declarations,
                        margin_box_rules,
                    } = body;
                    let index = self.page_rules.len();
                    self.page_rules.push(PageRule {
                        selector,
                        declarations,
                        size_declarations,
                        marks_declarations,
                        bleed_declarations,
                        page_orientation_declarations,
                        margin_box_rules,
                        source_order: page_order,
                        layer: None,
                        origin,
                        media_condition: condition.cloned(),
                    });
                    self.rules.push(CssRule {
                        source_order: rule_order,
                        origin,
                        kind: CssRuleKind::Page { index },
                    });
                    page_order = page_order.wrapping_add(1);
                    rule_order = rule_order.wrapping_add(1);
                }
                ParsedRule::Group(record, local_condition, items) => {
                    let mut sink = GroupSink {
                        style_rules: &mut self.style_rules,
                        media_rules: &mut self.media_rules,
                        highlight_log: &mut self.highlight_log,
                        rules: &mut self.rules,
                        style_order: &mut style_order,
                        rule_order: &mut rule_order,
                        page_rules: &mut self.page_rules,
                        page_order: &mut page_order,
                        layer: None,
                        layers: &mut self.layers,
                        origin,
                        registrations: &mut registrations,
                    };
                    add_group(local_condition, items, condition, false, &mut sink);
                    if let Some(record) = record {
                        push_at_rule(
                            &mut self.opaque_at_rules,
                            &mut self.rules,
                            record,
                            origin,
                            &mut rule_order,
                        );
                    }
                }
                ParsedRule::LayerStatement(record, names) => {
                    for name in names {
                        self.layers.declare(None, Some(&name), origin, condition);
                    }
                    push_at_rule(
                        &mut self.opaque_at_rules,
                        &mut self.rules,
                        record,
                        origin,
                        &mut rule_order,
                    );
                }
                ParsedRule::OpaqueAtRule(record) => {
                    push_at_rule(
                        &mut self.opaque_at_rules,
                        &mut self.rules,
                        record,
                        origin,
                        &mut rule_order,
                    );
                }
                ParsedRule::Descriptor { record, rule } => {
                    if let Some(rule) = rule {
                        registrations.register(*rule, origin, condition, None);
                    }
                    if let Some(record) = record {
                        push_at_rule(
                            &mut self.opaque_at_rules,
                            &mut self.rules,
                            record,
                            origin,
                            &mut rule_order,
                        );
                    }
                }
            }
        }
        self.next_style_order = style_order;
    }
}

struct DescriptorSink<'a> {
    font_faces: &'a mut FontFaceRegistry,
    counter_styles: &'a mut CounterStyleRegistry,
    font_face_log: &'a mut Vec<Registration<FontFaceRule>>,
    counter_style_log: &'a mut Vec<Registration<CounterStyleRule>>,
}

impl DescriptorSink<'_> {
    fn register(
        &mut self,
        rule: DescriptorRule,
        origin: Origin,
        condition: Option<&MediaCondition>,
        layer: Option<LayerId>,
    ) {
        match rule {
            DescriptorRule::FontFace(rule) => register_rule(
                rule,
                origin,
                condition,
                layer,
                self.font_faces,
                self.font_face_log,
                FontFaceRegistry::insert_with_origin,
            ),
            DescriptorRule::CounterStyle(rule) => register_rule(
                rule,
                origin,
                condition,
                layer,
                self.counter_styles,
                self.counter_style_log,
                CounterStyleRegistry::insert_with_origin,
            ),
        }
    }
}

fn register_rule<R: Clone, Registry>(
    rule: R,
    origin: Origin,
    condition: Option<&MediaCondition>,
    layer: Option<LayerId>,
    registry: &mut Registry,
    log: &mut Vec<Registration<R>>,
    insert: fn(&mut Registry, R, Origin),
) {
    if condition.is_none() {
        insert(registry, rule.clone(), origin);
    }
    log.push(Registration::new(rule, origin, condition, layer));
}

/// One registry insertion, kept so a registry can be rebuilt for a media
/// context.
struct Registration<R> {
    rule: R,
    origin: Origin,
    condition: Option<MediaCondition>,
    layer: Option<LayerId>,
}

impl<R> Registration<R> {
    fn new(
        rule: R,
        origin: Origin,
        condition: Option<&MediaCondition>,
        layer: Option<LayerId>,
    ) -> Self {
        Self {
            rule,
            origin,
            condition: condition.cloned(),
            layer,
        }
    }
}

/// Rebuild a registry from `log`, keeping the registrations whose condition
/// matches `context`. Replaying in insertion order preserves the registry's
/// same-name precedence. When no registration is conditional, the
/// unconditional registry is already the answer.
fn replay<R: Clone, Registry: Clone>(
    log: &[Registration<R>],
    unconditional: &Registry,
    context: &MediaContext,
    new: fn() -> Registry,
    insert: fn(&mut Registry, R, Origin),
) -> Registry {
    if log
        .iter()
        .all(|registration| registration.condition.is_none())
    {
        return unconditional.clone();
    }
    let mut registry = new();
    for registration in log {
        if registration
            .condition
            .as_ref()
            .is_none_or(|condition| condition.matches(context))
        {
            insert(
                &mut registry,
                registration.rule.clone(),
                registration.origin,
            );
        }
    }
    registry
}

fn replay_layered<R: Clone, Registry>(
    log: &[Registration<R>],
    context: Option<&MediaContext>,
    order: &LayerOrder<'_>,
    new: fn() -> Registry,
    insert: fn(&mut Registry, R, Origin),
) -> Registry {
    let mut active: Vec<_> = log
        .iter()
        .filter(|registration| match (&registration.condition, context) {
            (None, _) => true,
            (Some(condition), Some(context)) => condition.matches(context),
            (Some(_), None) => false,
        })
        .collect();
    active.sort_by_key(|registration| order.rank(registration.layer, registration.origin));
    let mut registry = new();
    for registration in active {
        insert(
            &mut registry,
            registration.rule.clone(),
            registration.origin,
        );
    }
    registry
}

/// Walk the DOM via DFS and gather text from all `<style>` elements as Author
/// stylesheets. Excludes UA CSS: `raikiri-html::parse` already injects it via
/// Document.add_stylesheet, and the umbrella passes `Document.stylesheets()`
/// to RuleTree.
#[doc(hidden)]
pub fn build_rule_tree<D: StyleDom>(dom: &D) -> RuleTree {
    let mut tree = RuleTree::empty();
    walk_and_collect(dom, dom.root_id(), &mut |source| {
        tree.add_stylesheet(source, Origin::Author);
    });
    tree
}

/// Walk the DOM via DFS from the root and pass each `<style>` element's text to a callback.
///
/// Excludes UA CSS: `raikiri-html::parse` injects it via `Document::add_stylesheet`,
/// and the umbrella consumes it separately through `Document::stylesheets()`.
/// This walker gathers text only from DOM `<style>` elements.
///
/// Call order follows document order under `walk_and_collect`'s iterative DFS.
/// Shares `walk_and_collect`'s protection against stack overflow.
#[doc(hidden)]
pub fn walk_style_elements<D: StyleDom, F: FnMut(&str)>(dom: &D, mut on_style_text: F) {
    walk_and_collect(dom, dom.root_id(), &mut on_style_text);
}

/// DOM walk implementation. Iterative DFS with an explicit `Vec` stack avoids
/// stack overflow on deep nesting. Children are reverse-pushed and then
/// popped LIFO (see the stack push below), preserving the same sibling visitation
/// order as naive recursion. Document order matters for correctness, not only
/// compatibility: [`RuleTree::add_stylesheet`] monotonically numbers `source_order`
/// in call order, and `build_rule_tree` calls it from this walk's callback.
fn walk_and_collect<D: StyleDom, F: FnMut(&str)>(dom: &D, id: StyleNodeId, on_style_text: &mut F) {
    let mut stack: Vec<StyleNodeId> = vec![id];
    while let Some(id) = stack.pop() {
        if let Some(node) = dom.node(id) {
            // Skip `<template>` descendants and future inert subtrees consistently.
            // In a real Document (populated through the sink), the `is_in_document()` bit
            // is the primary skip path.
            if !node.is_in_document() {
                continue;
            }
            if node.kind() == StyleNodeKind::Element
                && let Some(elem) = node.as_element()
            {
                let tag = elem.tag_name();
                // NOTE: The normal path (a Document populated through the sink)
                // is already handled by the `is_in_document()` gate above. This arm
                // is a safety net for calls from Node implementations such as TestDoc,
                // whose default `is_in_document()` returns true: it prevents `<style>` inside
                // templates from reaching the cascade. The production "single aggregation point"
                // contract uses the sink check as primary; retain this explicit second defense.
                //
                // Check the namespace too, so this applies only to HTML
                // `<template>` (SVG has no defined `<template>` element, but raw parsing
                // may yield local="template"). Matches the sink's `namespace.is_none()` check.
                //
                if tag.eq_ignore_ascii_case("template") && elem.namespace_uri().is_none() {
                    continue;
                }
                if tag.eq_ignore_ascii_case("style") {
                    if let Some(source) = elem.stylesheet_source() {
                        if !source.is_empty() {
                            on_style_text(source);
                        }
                    } else {
                        // Concatenate child Text nodes.
                        let mut concat = String::new();
                        for child_id in dom.child_ids(id) {
                            if let Some(child) = dom.node(child_id)
                                && let Some(t) = child.text_content()
                            {
                                concat.push_str(t);
                            }
                        }
                        if !concat.is_empty() {
                            on_style_text(&concat);
                        }
                    }
                }
            }
            // Push children of every kind onto the stack. Because the stack is LIFO,
            // reverse-push to preserve document order. Extend `stack` directly from the
            // `child_ids` iterator, then reverse only the appended tail slice in place;
            // do not allocate a throwaway intermediate `Vec` each time (as in cascade.rs).
            // `stack` capacity still grows with the same amortized pattern as
            // `for .. { stack.push(..) }`; this avoids only the temporary `Vec`
            // allocated for this iteration.
            //
            // Why document order matters for correctness here: as noted above,
            // `RuleTree::add_stylesheet` assigns monotonically increasing
            // source_order by call order. `build_rule_tree` calls it for each `<style>`
            // element in visit order from this walk. Thus visitation order determines
            // source_order and the cascade tie-break.
            // The cascade walk (`crate::cascade::walk_from`) visits in the same
            // order, but its results only depend on ancestors coming first.
            // Flat sibling order alone does not distinguish depth-first from
            // breadth-first traversal; mixed depths make the document-order
            // requirement observable.
            let start = stack.len();
            stack.extend(dom.child_ids(id));
            stack[start..].reverse();
        }
    }
}

/// The leading `@charset` of a stylesheet, which `StyleSheetParser` drops.
///
/// `None` when the first rule is not `@charset`. Otherwise the prelude of its
/// statement, or `None` within when it is not a statement whose prelude is
/// balanced component values. The source is read with the tokenization
/// `StyleSheetParser` uses, so both agree on which rule is a `@charset`.
fn leading_charset(source: &str) -> Option<Option<String>> {
    let mut input = ParserInput::new(source);
    let mut parser = Parser::new(&mut input);
    // `StyleSheetParser` skips whitespace, comments, `<!--` and `-->`
    // before each rule.
    loop {
        match parser.next_including_whitespace_and_comments() {
            Ok(Token::WhiteSpace(_) | Token::Comment(_) | Token::CDO | Token::CDC) => {}
            Ok(Token::AtKeyword(name)) if name.eq_ignore_ascii_case("charset") => break,
            _ => return None,
        }
    }
    let start = parser.position();
    let _ = parser.parse_until_before(
        Delimiter::Semicolon | Delimiter::CurlyBracketBlock,
        |input| -> Result<(), cssparser::ParseError<'_, ()>> {
            while input.next_including_whitespace_and_comments().is_ok() {}
            Ok(())
        },
    );
    let prelude = parser.slice_from(start);
    let statement = matches!(parser.next(), Ok(Token::Semicolon));
    Some((statement && css_component_values_are_balanced(prelude)).then(|| prelude.to_owned()))
}

/// Consume the rest of `input` as raw component values and return their
/// text, completed as EOF closed them.
///
/// `source` is the string `input` was created from. A tokenizer error token
/// rejects the values. CSS Syntax 3 closes whatever EOF leaves open, in a
/// prelude as in a block's contents; see [`complete_raw_block`] for the
/// completion. The walk enters nested blocks directly, so the values are
/// tokenized once.
fn consume_raw_component_values<'i, 't>(
    input: &mut Parser<'i, 't>,
    source: &str,
) -> Result<String, cssparser::ParseError<'i, ()>> {
    consume_raw_component_values_view(input, source).map(Cow::into_owned)
}

/// Borrow raw values when EOF completion leaves their text unchanged.
fn consume_raw_component_values_view<'i, 't>(
    input: &mut Parser<'i, 't>,
    source: &str,
) -> Result<Cow<'i, str>, cssparser::ParseError<'i, ()>> {
    let start = input.position();
    let mut walk = ComponentWalk::completing(source, true);
    if !walk.values(input, None, 0) {
        return Err(input.new_custom_error(()));
    }
    let unchanged = walk
        .eof
        .as_ref()
        .is_some_and(|eof| eof.escape.is_none() && eof.terminators.is_empty());
    if unchanged {
        return Ok(Cow::Borrowed(input.slice_from(start)));
    }
    let mut values = input.slice_from(start).to_owned();
    walk.complete(&mut values);
    Ok(Cow::Owned(values))
}

/// Complete the contents of a block as EOF closed them.
///
/// CSS Syntax 3 ends a block, string, comment or url that is still open at
/// EOF as if it had been closed ("consume a simple block" and the tokenizer's
/// EOF rules). The returned text spells out what EOF implied, so that on its
/// own it reads as the same tokens, and between a pair of braces it leaves
/// nothing open. Contents that a block closed are returned unchanged.
///
/// `None` when `reject_error_tokens` is set and the contents hold a tokenizer
/// error token, or when EOF falls in content past the nesting bound, whose
/// open blocks are not tracked.
fn complete_raw_block(contents: &str, reject_error_tokens: bool) -> Option<String> {
    let mut input = ParserInput::new(contents);
    let mut parser = Parser::new(&mut input);
    let mut walk = ComponentWalk::completing(contents, reject_error_tokens);
    if !walk.values(&mut parser, None, 0) {
        return None;
    }
    let mut completed = contents.to_owned();
    walk.complete(&mut completed);
    Some(completed)
}

/// The contents of a group block that `input` has consumed since `start`,
/// completed as EOF closed them if EOF ended the block.
///
/// Unlike other at-rule bodies, a group's contents are kept when they hold a
/// tokenizer error token, because its executable rules come straight from the
/// block rather than from this text.
fn group_block_contents(
    input: &Parser<'_, '_>,
    start: cssparser::SourcePosition,
    source: &str,
) -> Option<String> {
    let contents = input.slice_from(start);
    if input.position().byte_index() < source.len() {
        // The block's own `}` ended it.
        return Some(contents.to_owned());
    }
    complete_raw_block(contents, false)
}

/// Validate one component-value list with cssparser's own tokenization.
///
/// The recursive walk is deliberately bounded. Once the bound is reached,
/// cssparser still consumes the remaining nested block iteratively, while the
/// caller only relies on this pass to keep malformed input out of the
/// executable views. The raw data itself remains available for inspection.
fn css_component_values_are_balanced(source: &str) -> bool {
    let mut input = ParserInput::new(source);
    let mut parser = Parser::new(&mut input);
    ComponentWalk::strict(source).values(&mut parser, None, 0)
}

/// A walk over component values with cssparser's own tokenization.
///
/// cssparser reports the end of a nested block the same way whether its
/// closing delimiter or EOF ended it. A block ends at EOF exactly when the
/// walk has reached the end of `source`, the string the parser reads.
struct ComponentWalk<'s> {
    source: &'s str,
    reject_error_tokens: bool,
    /// What EOF implied so far, or `None` when content EOF ends is rejected.
    eof: Option<EofCompletion>,
}

/// The text that turns content EOF ended into content that closes itself.
#[derive(Default)]
struct EofCompletion {
    /// What replaces an escaping `\` that ends the source, if one does.
    escape: Option<&'static str>,
    /// Closing text in the order EOF implied it, innermost first.
    terminators: String,
}

/// The last token of a component-value list, as far as EOF can leave it open.
#[derive(Clone, Copy)]
enum TailToken {
    Block,
    Comment,
    QuotedString(char),
    Url,
    Other,
}

/// Whether `text` ends with a `\` that escapes whatever follows it.
fn ends_with_escape(text: &str) -> bool {
    text.bytes().rev().take_while(|&byte| byte == b'\\').count() % 2 == 1
}

impl<'s> ComponentWalk<'s> {
    fn strict(source: &'s str) -> Self {
        Self {
            source,
            reject_error_tokens: true,
            eof: None,
        }
    }

    fn completing(source: &'s str, reject_error_tokens: bool) -> Self {
        Self {
            source,
            reject_error_tokens,
            eof: Some(EofCompletion::default()),
        }
    }

    /// Append what EOF implied to `text`, the source of a completing walk.
    fn complete(self, text: &mut String) {
        let Some(eof) = self.eof else {
            return;
        };
        if let Some(replacement) = eof.escape {
            text.pop();
            text.push_str(replacement);
        }
        text.push_str(&eof.terminators);
    }

    fn values<'i, 't>(
        &mut self,
        parser: &mut Parser<'i, 't>,
        expected_close: Option<char>,
        depth: usize,
    ) -> bool {
        let mut tail = None;
        loop {
            let start = parser.position().byte_index();
            let token = match parser.next_including_whitespace_and_comments() {
                Ok(token) => token,
                Err(_) => return self.end(parser, tail, expected_close),
            };

            if self.reject_error_tokens && token.is_parse_error() {
                return false;
            }
            let (kind, closing_delimiter) = match token {
                Token::Function(_) | Token::ParenthesisBlock => (TailToken::Block, Some(')')),
                Token::SquareBracketBlock => (TailToken::Block, Some(']')),
                Token::CurlyBracketBlock => (TailToken::Block, Some('}')),
                Token::Comment(_) => (TailToken::Comment, None),
                Token::QuotedString(_) => {
                    let quote = self.source[start..].chars().next().unwrap_or('"');
                    (TailToken::QuotedString(quote), None)
                }
                Token::UnquotedUrl(_) | Token::BadUrl(_) => (TailToken::Url, None),
                _ => (TailToken::Other, None),
            };
            tail = Some((start, kind));
            let Some(closing_delimiter) = closing_delimiter else {
                continue;
            };

            if depth >= MAX_OPAQUE_RULE_NESTING_DEPTH {
                // Past the bound cssparser skips nested blocks itself, so a
                // block that EOF ends here cannot be completed either.
                let source_len = self.source.len();
                let reject_error_tokens = self.reject_error_tokens;
                let mut closed = false;
                let result = parser.parse_nested_block(
                    |nested| -> Result<(), cssparser::ParseError<'i, ()>> {
                        loop {
                            match nested.next_including_whitespace_and_comments() {
                                Ok(token) => {
                                    if reject_error_tokens && token.is_parse_error() {
                                        return Err(nested.new_custom_error(()));
                                    }
                                }
                                Err(_) => {
                                    closed = nested.position().byte_index() < source_len;
                                    return Ok(());
                                }
                            }
                        }
                    },
                );
                if result.is_err() || !closed {
                    return false;
                }
                continue;
            }

            let result =
                parser.parse_nested_block(|nested| -> Result<(), cssparser::ParseError<'i, ()>> {
                    if self.values(nested, Some(closing_delimiter), depth + 1) {
                        Ok(())
                    } else {
                        Err(nested.new_custom_error(()))
                    }
                });
            if result.is_err() {
                return false;
            }
        }
    }

    /// End a component-value list whose last token, if any, is `tail`.
    fn end(
        &mut self,
        parser: &Parser<'_, '_>,
        tail: Option<(usize, TailToken)>,
        expected_close: Option<char>,
    ) -> bool {
        if parser.position().byte_index() < self.source.len() {
            // The list stopped before its closing delimiter.
            return true;
        }
        let Some(eof) = self.eof.as_mut() else {
            return expected_close.is_none();
        };
        if let Some((start, kind)) = tail {
            let text = &self.source[start..];
            let unterminated = |close: char| {
                text.len() < 2
                    || !text.ends_with(close)
                    || ends_with_escape(&text[..text.len() - 1])
            };
            match kind {
                TailToken::Block => {}
                TailToken::Comment => {
                    if text.len() < 4 || !text.ends_with("*/") {
                        eof.terminators.push_str("*/");
                    }
                }
                TailToken::QuotedString(quote) => {
                    if unterminated(quote) {
                        // An escape at EOF adds nothing to a string.
                        if ends_with_escape(text) {
                            eof.escape = Some("");
                        }
                        eof.terminators.push(quote);
                    }
                }
                TailToken::Url => {
                    if unterminated(')') {
                        if ends_with_escape(text) {
                            eof.escape = Some("\u{FFFD}");
                        }
                        eof.terminators.push(')');
                    }
                }
                TailToken::Other => {
                    // An escape at EOF is U+FFFD in any other token.
                    if ends_with_escape(text) {
                        eof.escape = Some("\u{FFFD}");
                    }
                }
            }
        }
        if let Some(close) = expected_close {
            eof.terminators.push(close);
        }
        true
    }
}

/// A raw rule list used to expose nested structure without assigning semantics
/// to an unknown at-rule body.
enum NestedParsedRule {
    AtRule(AtRuleRecord),
    Qualified(QualifiedRuleRecord),
}

const MAX_OPAQUE_RULE_NESTING_DEPTH: usize = crate::MAX_CSS_NESTING_DEPTH;
// Descendant views overlap their ancestors, so cap their aggregate logical lengths.
const MAX_CUMULATIVE_NESTED_OPAQUE_BODY_BYTES: usize = 8 * 1024 * 1024;
// Statements and empty blocks copy no body, so cap the nodes too. As many as the
// rules a tree counts by default, so that under the default limits the node
// count alone never cuts short the inspection of rules the tree also counts.
// Content the tree does not count, such as statements inside an unknown
// at-rule, is cut at this many nodes.
const MAX_NESTED_OPAQUE_NODES: usize = 1 << 19;

/// What nested opaque inspection may still retain, over every stylesheet of a
/// tree. A node past either budget is left out of the inspection view.
#[derive(Clone)]
struct OpaqueBudget {
    body_bytes: usize,
    nodes: usize,
}

impl OpaqueBudget {
    fn new() -> Self {
        Self {
            body_bytes: MAX_CUMULATIVE_NESTED_OPAQUE_BODY_BYTES,
            nodes: MAX_NESTED_OPAQUE_NODES,
        }
    }

    /// Spends one node with a logical body length of `body_bytes`, or `false` when
    /// too little is left, in which case the node is not retained.
    fn spend(&mut self, body_bytes: usize) -> bool {
        if self.nodes == 0 || body_bytes > self.body_bytes {
            return false;
        }
        self.nodes -= 1;
        self.body_bytes -= body_bytes;
        true
    }
}

/// Whether the qualified-rule prelude `input` has consumed is followed by
/// the block that makes it a rule. cssparser ends a prelude at `{`, or at
/// `;` when it retries a failed declaration as a nested rule, or at the end
/// of the input; without a block the rule is invalid whatever the prelude.
fn prelude_opens_block(source: &str, input: &Parser<'_, '_>) -> bool {
    source
        .get(input.position().byte_index()..)
        .is_some_and(|rest| rest.starts_with('{'))
}

/// The parser reads exactly this source view, preserving local coordinates.
#[derive(Clone, Copy)]
enum RawRuleSource<'s> {
    Unshared(&'s str),
    Shared(&'s SharedAtRuleBlock),
}

impl<'s> RawRuleSource<'s> {
    fn as_str(self) -> &'s str {
        match self {
            Self::Unshared(source) => source,
            Self::Shared(block) => block.as_str(),
        }
    }

    fn block(self, text: Cow<'_, str>, range: Range<usize>) -> SharedAtRuleBlock {
        match (self, text) {
            (Self::Shared(parent), Cow::Borrowed(_)) => parent.slice(range),
            (_, text) => SharedAtRuleBlock::new(text.as_ref()),
        }
    }
}

struct RawRuleParser<'s, 'b> {
    depth: usize,
    source: RawRuleSource<'s>,
    budget: &'b mut OpaqueBudget,
}

impl<'i, 's, 'b> cssparser::AtRuleParser<'i> for RawRuleParser<'s, 'b> {
    type Prelude = (String, String);
    type AtRule = NestedParsedRule;
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        name: cssparser::CowRcStr<'i>,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::Prelude, cssparser::ParseError<'i, Self::Error>> {
        Ok((
            name.to_string(),
            consume_raw_component_values(input, self.source.as_str())?,
        ))
    }

    fn rule_without_block(
        &mut self,
        (name, prelude): Self::Prelude,
        _start: &cssparser::ParserState,
    ) -> Result<Self::AtRule, ()> {
        if !self.budget.spend(0) {
            return Err(());
        }
        Ok(NestedParsedRule::AtRule(AtRuleRecord {
            name,
            prelude,
            body: AtRuleBody::Statement,
            children: Vec::new(),
            source_order: 0,
            origin: Origin::Author,
        }))
    }

    fn parse_block<'t>(
        &mut self,
        (name, prelude): Self::Prelude,
        _start: &cssparser::ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::AtRule, cssparser::ParseError<'i, Self::Error>> {
        let start = input.position().byte_index();
        let body = consume_raw_component_values_view(input, self.source.as_str())?;
        if !self.budget.spend(body.len()) {
            return Err(input.new_custom_error(()));
        }
        let (body, children) = if body.is_empty() {
            (AtRuleBody::Block(String::new()), Vec::new())
        } else {
            let body = self
                .source
                .block(body, start..input.position().byte_index());
            let children = if self.depth < MAX_OPAQUE_RULE_NESTING_DEPTH {
                parse_nested_rule_nodes_from(
                    RawRuleSource::Shared(&body),
                    self.depth + 1,
                    self.budget,
                )
            } else {
                Vec::new()
            };
            (AtRuleBody::SharedBlock(body), children)
        };
        Ok(NestedParsedRule::AtRule(AtRuleRecord {
            name,
            prelude,
            body,
            children,
            source_order: 0,
            origin: Origin::Author,
        }))
    }
}

impl<'i, 's, 'b> cssparser::QualifiedRuleParser<'i> for RawRuleParser<'s, 'b> {
    type Prelude = String;
    type QualifiedRule = NestedParsedRule;
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::Prelude, cssparser::ParseError<'i, Self::Error>> {
        consume_raw_component_values(input, self.source.as_str())
    }

    fn parse_block<'t>(
        &mut self,
        prelude: Self::Prelude,
        _start: &cssparser::ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::QualifiedRule, cssparser::ParseError<'i, Self::Error>> {
        let body = consume_raw_component_values(input, self.source.as_str())?;
        if !self.budget.spend(body.len()) {
            return Err(input.new_custom_error(()));
        }
        Ok(NestedParsedRule::Qualified(QualifiedRuleRecord {
            prelude,
            body,
            source_order: 0,
            origin: Origin::Author,
        }))
    }
}

/// A rule list holds no declarations, so none is parsed.
impl<'i> DeclarationParser<'i> for RawRuleParser<'_, '_> {
    type Declaration = NestedParsedRule;
    type Error = ();
}

impl<'i> RuleBodyItemParser<'i, NestedParsedRule, ()> for RawRuleParser<'_, '_> {
    fn parse_qualified(&self) -> bool {
        true
    }
    fn parse_declarations(&self) -> bool {
        false
    }
}

fn parse_nested_rule_nodes(source: &str, budget: &mut OpaqueBudget) -> Vec<RuleNode> {
    parse_nested_rule_nodes_at_depth(source, 0, budget)
}

fn parse_nested_rule_nodes_at_depth(
    source: &str,
    depth: usize,
    budget: &mut OpaqueBudget,
) -> Vec<RuleNode> {
    parse_nested_rule_nodes_from(RawRuleSource::Unshared(source), depth, budget)
}

fn parse_nested_rule_nodes_from(
    source: RawRuleSource<'_>,
    depth: usize,
    budget: &mut OpaqueBudget,
) -> Vec<RuleNode> {
    let mut input = ParserInput::new(source.as_str());
    let mut parser = Parser::new(&mut input);
    let mut rule_parser = RawRuleParser {
        depth,
        source,
        budget,
    };
    let mut nodes = Vec::new();
    // A block's contents are a rule list, read without the top-level-only
    // handling of `<!--`, `-->` and a leading `@charset` (CSS Syntax 3
    // "consume a block's contents").
    let mut rules = RuleBodyParser::new(&mut parser, &mut rule_parser);
    while let Some(rule) = rules.next() {
        if let Ok(rule) = rule {
            let source_order = nodes.len() as u32;
            nodes.push(match rule {
                NestedParsedRule::AtRule(mut record) => {
                    record.source_order = source_order;
                    RuleNode::AtRule(Box::new(record))
                }
                NestedParsedRule::Qualified(mut record) => {
                    record.source_order = source_order;
                    RuleNode::Qualified(record)
                }
            });
        }
        // No node is retained once they are used up, so the rest is not parsed.
        if rules.parser.budget.nodes == 0 {
            break;
        }
    }
    nodes
}

fn set_at_rule_origin(record: &mut AtRuleRecord, origin: Origin) {
    record.origin = origin;
    for node in &mut record.children {
        match node {
            RuleNode::Qualified(qualified) => qualified.origin = origin,
            RuleNode::AtRule(nested) => set_at_rule_origin(nested, origin),
        }
    }
}

/// Retain a top-level at-rule in the opaque view and the cross-kind order.
fn push_at_rule(
    opaque_at_rules: &mut Vec<AtRuleRecord>,
    rules: &mut Vec<CssRule>,
    mut record: AtRuleRecord,
    origin: Origin,
    rule_order: &mut u32,
) {
    record.source_order = *rule_order;
    set_at_rule_origin(&mut record, origin);
    let index = opaque_at_rules.len();
    opaque_at_rules.push(record);
    rules.push(CssRule {
        source_order: *rule_order,
        origin,
        kind: CssRuleKind::AtRule { index },
    });
    *rule_order = rule_order.wrapping_add(1);
}

/// Conditions attached to an executable rule group.
enum GroupCondition {
    Media(Option<MediaCondition>),
    Supports(bool),
    Layer(Vec<LayerName>),
}

/// Executable group content, parsed with top-level rule error recovery.
enum GroupItem {
    Style(StyleRule),
    Sequence(Vec<GroupItem>),
    CustomHighlight {
        name: Arc<str>,
        color: Option<(HighlightColor, bool)>,
    },
    Page(PageSelector, PageBlockBody),
    Group(GroupCondition, Vec<GroupItem>),
    Descriptor(Box<DescriptorRule>),
    LayerStatement(Vec<LayerName>),
}

enum GroupItemPrelude {
    Group(GroupCondition),
    Page(PageSelector),
    Descriptor(DescriptorPrelude),
    Layer(Vec<LayerName>),
}

enum DescriptorPrelude {
    FontFace,
    CounterStyle(smol_str::SmolStr),
}

enum DescriptorRule {
    FontFace(FontFaceRule),
    CounterStyle(CounterStyleRule),
}

fn parse_descriptor_prelude<'i>(
    name: &str,
    input: &mut Parser<'i, '_>,
) -> Result<Option<DescriptorPrelude>, cssparser::ParseError<'i, ()>> {
    if name.eq_ignore_ascii_case("font-face") {
        input.expect_exhausted()?;
        Ok(Some(DescriptorPrelude::FontFace))
    } else if name.eq_ignore_ascii_case("counter-style") {
        parse_counter_style_rule_name(input).map(|name| Some(DescriptorPrelude::CounterStyle(name)))
    } else {
        Ok(None)
    }
}

fn parse_descriptor_block(
    prelude: DescriptorPrelude,
    input: &mut Parser<'_, '_>,
    budget: &mut ParseBudget,
) -> Option<Box<DescriptorRule>> {
    match prelude {
        DescriptorPrelude::FontFace => {
            parse_font_face_rule(input, budget).map(DescriptorRule::FontFace)
        }
        DescriptorPrelude::CounterStyle(name) => {
            parse_counter_style_rule(name, input, budget).map(DescriptorRule::CounterStyle)
        }
    }
    .map(Box::new)
}

/// Parse the conditional preludes shared by top-level and nested groups.
fn parse_group_prelude<'i>(
    name: &str,
    input: &mut Parser<'i, '_>,
    source: &str,
    context: &SupportsContext<'_>,
    budget: &mut ParseBudget,
) -> Result<Option<(String, GroupCondition)>, cssparser::ParseError<'i, ()>> {
    if !name.eq_ignore_ascii_case("media") && !name.eq_ignore_ascii_case("supports") {
        return Ok(None);
    }
    // A group is a rule of its own, so with no rule left its prelude is not
    // parsed.
    if !budget.rule_fits() {
        return Err(input.new_custom_error(()));
    }
    let prelude = consume_raw_component_values(input, source)?;
    let condition = if name.eq_ignore_ascii_case("media") {
        GroupCondition::Media(parse_media_prelude(&prelude))
    } else {
        GroupCondition::Supports(supports_condition(&prelude, context))
    };
    Ok(Some((prelude, condition)))
}

/// Parse only recognized rule grammars; unknown wrappers never execute.
struct GroupRuleParser<'s, 'b> {
    depth: usize,
    source: &'s str,
    namespaces: &'b NamespaceMap,
    supports_context: &'b SupportsContext<'b>,
    budget: &'b mut ParseBudget,
}

fn parse_group_items(
    input: &mut Parser<'_, '_>,
    source: &str,
    depth: usize,
    namespaces: &NamespaceMap,
    supports_context: &SupportsContext<'_>,
    budget: &mut ParseBudget,
) -> Vec<GroupItem> {
    let mut rule_parser = GroupRuleParser {
        depth,
        source,
        namespaces,
        supports_context,
        budget,
    };
    let mut items = Vec::new();
    // A group's block holds a rule list, read without the top-level-only
    // handling of `<!--`, `-->` and a leading `@charset` (CSS Syntax 3
    // "consume a block's contents").
    let mut group = RuleBodyParser::new(input, &mut rule_parser);
    while let Some(item) = group.next() {
        // Past a limit the tree retains nothing more, so the rest of the
        // group is skipped without being parsed.
        if group.parser.budget.exceeded() {
            break;
        }
        items.extend(item);
    }
    items
}

impl<'i> cssparser::AtRuleParser<'i> for GroupRuleParser<'_, '_> {
    type Prelude = GroupItemPrelude;
    type AtRule = GroupItem;
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        name: cssparser::CowRcStr<'i>,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::Prelude, cssparser::ParseError<'i, ()>> {
        if let Some((_, condition)) = parse_group_prelude(
            &name,
            input,
            self.source,
            self.supports_context,
            self.budget,
        )? {
            return Ok(GroupItemPrelude::Group(condition));
        }
        if name.eq_ignore_ascii_case("layer") {
            return parse_layer_names(input, self.budget).map(GroupItemPrelude::Layer);
        }
        if name.eq_ignore_ascii_case("page") {
            return parse_page_prelude(input, self.budget).map(GroupItemPrelude::Page);
        }
        if let Some(prelude) = parse_descriptor_prelude(&name, input)? {
            return Ok(GroupItemPrelude::Descriptor(prelude));
        }
        Err(input.new_custom_error(()))
    }

    fn rule_without_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &cssparser::ParserState,
    ) -> Result<Self::AtRule, ()> {
        // The prelude counted the layers a statement declares.
        match prelude {
            GroupItemPrelude::Layer(names) if !names.is_empty() => {
                Ok(GroupItem::LayerStatement(names))
            }
            _ => Err(()),
        }
    }

    fn parse_block<'t>(
        &mut self,
        prelude: Self::Prelude,
        _start: &cssparser::ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::AtRule, cssparser::ParseError<'i, ()>> {
        // A nested group, a descriptor block and a page are rules of their
        // own. A named layer block's layers were counted with its prelude,
        // and an anonymous one declares a layer of its own.
        let rules = match &prelude {
            GroupItemPrelude::Layer(names) => usize::from(names.is_empty()),
            _ => 1,
        };
        if !self.budget.rules(rules) {
            return Err(input.new_custom_error(()));
        }
        let item = match prelude {
            GroupItemPrelude::Layer(names) => {
                if names.len() > 1 {
                    return Err(input.new_custom_error(()));
                }
                let items = if self.depth < MAX_OPAQUE_RULE_NESTING_DEPTH {
                    parse_group_items(
                        input,
                        self.source,
                        self.depth + 1,
                        self.namespaces,
                        self.supports_context,
                        self.budget,
                    )
                } else {
                    Vec::new()
                };
                GroupItem::Group(GroupCondition::Layer(names), items)
            }
            GroupItemPrelude::Group(condition) => {
                let items = if self.depth < MAX_OPAQUE_RULE_NESTING_DEPTH {
                    parse_group_items(
                        input,
                        self.source,
                        self.depth + 1,
                        self.namespaces,
                        self.supports_context,
                        self.budget,
                    )
                } else {
                    Vec::new()
                };
                GroupItem::Group(condition, items)
            }
            GroupItemPrelude::Page(selector) => {
                GroupItem::Page(selector, parse_page_declaration_block(input, self.budget))
            }
            GroupItemPrelude::Descriptor(prelude) => GroupItem::Descriptor(
                parse_descriptor_block(prelude, input, self.budget)
                    .ok_or_else(|| input.new_custom_error(()))?,
            ),
        };
        Ok(item)
    }
}

/// A group's rule list holds no declarations, so none is parsed.
impl<'i> DeclarationParser<'i> for GroupRuleParser<'_, '_> {
    type Declaration = GroupItem;
    type Error = ();
}

impl<'i> RuleBodyItemParser<'i, GroupItem, ()> for GroupRuleParser<'_, '_> {
    fn parse_qualified(&self) -> bool {
        true
    }
    fn parse_declarations(&self) -> bool {
        false
    }
}

fn parse_qualified_prelude<'i>(
    input: &mut Parser<'i, '_>,
    source: &str,
    namespaces: &NamespaceMap,
    budget: &mut ParseBudget,
) -> Result<QualifiedPrelude, cssparser::ParseError<'i, ()>> {
    let start = input.state();
    let selectors = crate::selector_depth::check_selector_token_depth(input, 0)?;
    // A rule with a block makes at least one rule, so with no rule left it
    // is not parsed.
    if !prelude_opens_block(source, input) || !budget.rule_fits() {
        return Err(input.new_custom_error(()));
    }
    input.reset(&start);
    if let Ok(name) = input.try_parse(parse_custom_highlight_prelude) {
        return Ok(QualifiedPrelude::CustomHighlight(name));
    }
    // The prelude counts its selectors, for the first rule the body makes,
    // from its tokens, so a list of more selectors than the tree may still
    // retain is not parsed.
    if !budget.selectors(selectors) {
        return Err(input.new_custom_error(()));
    }
    SelectorList::parse(
        &NamespacedSelectorParser::new(namespaces),
        input,
        ParseRelative::No,
    )
    .map(QualifiedPrelude::Style)
    .map_err(|_| input.new_custom_error(()))
}

/// What a `::highlight()` rule says about the background paint of its name.
#[derive(Clone)]
enum HighlightColor {
    /// A background color, with the expression that depends on the highlighted
    /// text's foreground when there is one.
    Paint(CssColor, Option<smol_str::SmolStr>),
    /// No paint, which still replaces the paint of earlier declarations and of
    /// lower layers. A highlight has no parent paint to inherit, so `inherit`
    /// gives the initial value as well.
    Unpainted,
    /// `revert-layer`: the rule hands the paint back to the layers below it.
    RevertLayer,
    /// `revert`: the rule hands the paint back to the origins below it.
    Revert,
}

impl HighlightColor {
    fn rollback(&self) -> crate::cascade::rollback::Rollback {
        use crate::cascade::rollback::Rollback;
        match self {
            Self::Paint(..) | Self::Unpainted => Rollback::None,
            Self::RevertLayer => Rollback::Layer,
            Self::Revert => Rollback::Origin,
        }
    }

    fn from_keyword(keyword: crate::property::CssWideKeyword) -> Self {
        use crate::property::CssWideKeyword;
        match keyword {
            CssWideKeyword::RevertLayer => Self::RevertLayer,
            CssWideKeyword::Revert => Self::Revert,
            _ => Self::Unpainted,
        }
    }
}

fn custom_highlight_color(declarations: &[Declaration]) -> Option<(HighlightColor, bool)> {
    declarations
        .iter()
        .enumerate()
        .filter_map(|(index, declaration)| match declaration.value() {
            PropertyValue::BackgroundColor(color) => Some((
                declaration.important,
                index,
                HighlightColor::Paint(*color, None),
            )),
            PropertyValue::ContextualColor(value)
                if value.key == crate::property::PropertyKey::BackgroundColor =>
            {
                let color =
                    crate::property::resolve_contextual_color(&value.source, CssColor::BLACK)?;
                Some((
                    declaration.important,
                    index,
                    HighlightColor::Paint(color, Some(value.source.clone())),
                ))
            }
            PropertyValue::Deferred(value)
                if value.key == crate::property::PropertyKey::BackgroundColor =>
            {
                let keyword = value.css_wide_keyword()?;
                Some((
                    declaration.important,
                    index,
                    HighlightColor::from_keyword(keyword),
                ))
            }
            PropertyValue::All(keyword) => Some((
                declaration.important,
                index,
                HighlightColor::from_keyword(*keyword),
            )),
            _ => None,
        })
        .max_by_key(|(important, index, _)| (*important, *index))
        .map(|(important, _, color)| (color, important))
}

impl<'i> cssparser::QualifiedRuleParser<'i> for GroupRuleParser<'_, '_> {
    type Prelude = QualifiedPrelude;
    type QualifiedRule = GroupItem;
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::Prelude, cssparser::ParseError<'i, ()>> {
        parse_qualified_prelude(input, self.source, self.namespaces, self.budget)
    }

    fn parse_block<'t>(
        &mut self,
        prelude: Self::Prelude,
        _start: &cssparser::ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::QualifiedRule, cssparser::ParseError<'i, ()>> {
        let item = match prelude {
            QualifiedPrelude::Style(selectors) => {
                let count = SelectorCount::top_level(&selectors);
                GroupItem::Sequence(parse_style_body(
                    input,
                    selectors,
                    count,
                    self.source,
                    self.depth + 1,
                    self.namespaces,
                    self.supports_context,
                    self.budget,
                ))
            }
            QualifiedPrelude::CustomHighlight(name) => GroupItem::Sequence(parse_highlight_body(
                input,
                name,
                self.source,
                self.depth + 1,
                self.namespaces,
                self.supports_context,
                self.budget,
            )),
        };
        Ok(item)
    }
}

/// Output views and shared ordering counters for executable group content.
struct GroupSink<'a, 'r> {
    style_rules: &'a mut Vec<StyleRule>,
    media_rules: &'a mut Vec<MediaRule>,
    highlight_log: &'a mut Vec<Registration<(Arc<str>, HighlightColor, bool)>>,
    rules: &'a mut Vec<CssRule>,
    style_order: &'a mut u32,
    rule_order: &'a mut u32,
    page_rules: &'a mut Vec<PageRule>,
    page_order: &'a mut u32,
    layer: Option<LayerId>,
    layers: &'a mut LayerTable,
    origin: Origin,
    registrations: &'a mut DescriptorSink<'r>,
}

fn add_group(
    local: GroupCondition,
    items: Vec<GroupItem>,
    condition: Option<&MediaCondition>,
    in_media: bool,
    sink: &mut GroupSink<'_, '_>,
) {
    match local {
        GroupCondition::Layer(names) => {
            let parent = sink.layer;
            sink.layer = Some(
                sink.layers
                    .declare(parent, names.first(), sink.origin, condition),
            );
            add_group_items(items, condition, in_media, sink);
            sink.layer = parent;
        }
        GroupCondition::Supports(true) => add_group_items(items, condition, in_media, sink),
        GroupCondition::Supports(false) | GroupCondition::Media(None) => {}
        GroupCondition::Media(Some(local)) => {
            let combined = match condition {
                Some(parent) => parent.intersect(&local),
                None => local,
            };
            if !combined.is_empty() {
                add_group_items(items, Some(&combined), true, sink);
            }
        }
    }
}

/// Register descendants only where every containing condition matches.
fn add_group_items(
    items: Vec<GroupItem>,
    condition: Option<&MediaCondition>,
    in_media: bool,
    sink: &mut GroupSink<'_, '_>,
) {
    for item in items {
        match item {
            GroupItem::Sequence(items) => add_group_items(items, condition, in_media, sink),
            GroupItem::Style(mut rule) => {
                if !is_supported_selector_list(&rule.selectors) {
                    continue;
                }
                rule.source_order = *sink.style_order;
                rule.origin = sink.origin;
                rule.layer = sink.layer;
                *sink.style_order = sink.style_order.wrapping_add(1);
                if let Some(condition) = condition {
                    sink.media_rules.push(MediaRule {
                        rule,
                        condition: condition.clone(),
                    });
                } else {
                    let index = sink.style_rules.len();
                    sink.style_rules.push(rule);
                    sink.rules.push(CssRule {
                        source_order: *sink.rule_order,
                        origin: sink.origin,
                        kind: CssRuleKind::Style { index },
                    });
                    *sink.rule_order = sink.rule_order.wrapping_add(1);
                }
            }
            GroupItem::CustomHighlight { name, color } => {
                // The highlight map has no media-qualified view yet.
                if condition.is_none()
                    && let Some((color, important)) = color
                {
                    sink.highlight_log.push(Registration::new(
                        (name, color, important),
                        sink.origin,
                        None,
                        sink.layer,
                    ));
                }
            }
            GroupItem::Group(local, items) => add_group(local, items, condition, in_media, sink),
            GroupItem::Descriptor(rule) => {
                sink.registrations
                    .register(*rule, sink.origin, condition, sink.layer)
            }
            GroupItem::LayerStatement(names) => {
                for name in names {
                    sink.layers
                        .declare(sink.layer, Some(&name), sink.origin, condition);
                }
            }
            GroupItem::Page(selector, body) => {
                let PageBlockBody {
                    declarations,
                    size_declarations,
                    marks_declarations,
                    bleed_declarations,
                    page_orientation_declarations,
                    margin_box_rules,
                } = body;
                let index = sink.page_rules.len();
                sink.page_rules.push(PageRule {
                    selector,
                    declarations,
                    size_declarations,
                    marks_declarations,
                    bleed_declarations,
                    page_orientation_declarations,
                    margin_box_rules,
                    source_order: *sink.page_order,
                    layer: sink.layer,
                    origin: sink.origin,
                    media_condition: condition.cloned(),
                });
                *sink.page_order = sink.page_order.wrapping_add(1);
                if !in_media {
                    sink.rules.push(CssRule {
                        source_order: *sink.rule_order,
                        origin: sink.origin,
                        kind: CssRuleKind::Page { index },
                    });
                    *sink.rule_order = sink.rule_order.wrapping_add(1);
                }
            }
        }
    }
}

/// Intermediate at-rule prelude emitted by [`StyleRuleParser`].
///
/// `@page` keeps its structured selector for the existing page compatibility
/// view. Every other syntactically valid at-rule is retained with its raw
/// component-value prelude so a later semantic pass can reinterpret it.
enum ParsedAtRulePrelude {
    Page(PageSelector),
    Layer {
        name: String,
        prelude: String,
        names: Vec<LayerName>,
    },
    Namespace {
        prefix: Option<Atom>,
        uri: Atom,
        prelude: String,
    },
    Opaque {
        name: String,
        prelude: String,
    },
    /// A conditional group, with its prelude evaluated or parsed once.
    Group {
        name: String,
        prelude: String,
        condition: GroupCondition,
    },
    Descriptor {
        name: String,
        prelude: String,
        descriptor: DescriptorPrelude,
    },
}

/// Top-level parsed rule shape emitted by [`StyleRuleParser`].
///
/// cssparser requires `AtRuleParser::AtRule` and `QualifiedRuleParser::QualifiedRule`
/// to be the same type, so both feed into this enum
/// (due to the `Item = R` constraint on `StyleSheetParser::next`).
enum ParsedRule {
    Style(Vec<GroupItem>),
    Page(PageSelector, PageBlockBody),
    OpaqueAtRule(AtRuleRecord),
    LayerStatement(AtRuleRecord, Vec<LayerName>),
    /// A conditional group: its inspection record, condition, and executable
    /// content. The record is `None` when EOF ends the block in content past
    /// the nesting bound, which cannot be completed.
    Group(Option<AtRuleRecord>, GroupCondition, Vec<GroupItem>),
    Descriptor {
        record: Option<AtRuleRecord>,
        rule: Option<Box<DescriptorRule>>,
    },
}

enum QualifiedPrelude {
    Style(SelectorList<RaikiriSelectorImpl>),
    CustomHighlight(String),
}

/// `StyleSheetParser` implementation. Accepts qualified rules and `@page`;
/// retains other at-rules as opaque records without applying their semantics.
pub(crate) type NamespaceMap = HashMap<Atom, Atom>;

/// Stylesheet inputs for feature queries, with namespace lookup populated on demand.
pub(crate) struct SupportsContext<'s> {
    source: &'s str,
    pub(crate) consumer_properties: &'s [ConsumerPropertyRegistration],
    namespaces: OnceCell<NamespaceMap>,
}

impl<'s> SupportsContext<'s> {
    pub(crate) fn new(
        source: &'s str,
        consumer_properties: &'s [ConsumerPropertyRegistration],
    ) -> Self {
        Self {
            source,
            consumer_properties,
            namespaces: OnceCell::new(),
        }
    }

    pub(crate) fn get(&self) -> &NamespaceMap {
        self.namespaces
            .get_or_init(|| parse_stylesheet_namespaces(self.source))
    }
}

/// Whether `prelude`, the text after the at-keyword of an `@name` rule
/// with (`has_block`) or without a block, follows that at-rule's grammar.
/// Only the at-rules the cascade gives meaning to are valid; it keeps any
/// other at-rule, or one whose prelude it cannot parse, as an opaque
/// record without effect.
#[doc(hidden)]
pub fn is_valid_at_rule_prelude(name: &str, prelude: &str, has_block: bool) -> bool {
    let mut input = ParserInput::new(prelude);
    let mut parser = Parser::new(&mut input);
    match name.to_ascii_lowercase().as_str() {
        "import" => !has_block && parser.expect_url_or_string().is_ok(),
        "namespace" => {
            !has_block
                && parser
                    .parse_entirely(|input| parse_namespace_prelude(input))
                    .is_ok()
        }
        "layer" => crate::layer::is_valid_layer_prelude(prelude, has_block),
        "media" => has_block,
        "supports" => {
            has_block
                && crate::supports::is_valid_supports_condition(
                    prelude,
                    &SupportsContext::new("", &[]),
                )
        }
        "page" => has_block && crate::page::is_valid_page_selector(prelude),
        "font-face" | "counter-style" => {
            has_block
                && parser
                    .parse_entirely(|input| parse_descriptor_prelude(name, input))
                    .is_ok()
        }
        _ => false,
    }
}

/// Parse the namespace syntax shared by rule parsing and feature queries.
fn parse_namespace_prelude<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<(Option<Atom>, Atom), cssparser::ParseError<'i, ()>> {
    let prefix = input
        .try_parse(|input| input.expect_ident_cloned())
        .ok()
        .map(|prefix| Atom::from(prefix.as_ref()));
    let uri = input
        .expect_url_or_string()
        .map(|uri| Atom::from(uri.as_ref()))
        .map_err(|_| input.new_custom_error(()))?;
    Ok((prefix, uri))
}

/// Retain only top-level namespace declarations for the feature-query context.
fn parse_stylesheet_namespaces(source: &str) -> NamespaceMap {
    enum Prelude {
        Namespace(Option<Atom>, Atom),
        Header,
        Layer,
        Group,
    }
    struct NamespaceParser {
        namespaces: NamespaceMap,
    }
    impl<'i> cssparser::AtRuleParser<'i> for NamespaceParser {
        type Prelude = Prelude;
        type AtRule = bool;
        type Error = ();
        fn parse_prelude<'t>(
            &mut self,
            name: cssparser::CowRcStr<'i>,
            input: &mut Parser<'i, 't>,
        ) -> Result<Self::Prelude, cssparser::ParseError<'i, ()>> {
            if name.eq_ignore_ascii_case("namespace") {
                let (prefix, uri) = parse_namespace_prelude(input)?;
                return Ok(Prelude::Namespace(prefix, uri));
            }
            let prelude = match name.to_ascii_lowercase().as_str() {
                "charset" | "import" => Prelude::Header,
                "layer" => Prelude::Layer,
                "media" | "supports" | "page" | "font-face" | "counter-style" => Prelude::Group,
                _ => return Err(input.new_custom_error(())),
            };
            while input.next().is_ok() {}
            Ok(prelude)
        }
        fn rule_without_block(
            &mut self,
            prelude: Self::Prelude,
            _start: &cssparser::ParserState,
        ) -> Result<bool, ()> {
            match prelude {
                Prelude::Namespace(prefix, uri) => {
                    self.namespaces
                        .insert(prefix.unwrap_or_else(|| Atom::from("")), uri);
                    Ok(true)
                }
                Prelude::Header | Prelude::Layer => Ok(true),
                Prelude::Group => Err(()),
            }
        }
        fn parse_block<'t>(
            &mut self,
            prelude: Self::Prelude,
            _start: &cssparser::ParserState,
            input: &mut Parser<'i, 't>,
        ) -> Result<bool, cssparser::ParseError<'i, ()>> {
            match prelude {
                Prelude::Group | Prelude::Layer => {
                    while input.next().is_ok() {}
                    Ok(false)
                }
                Prelude::Namespace(..) | Prelude::Header => Err(input.new_custom_error(())),
            }
        }
    }
    impl<'i> cssparser::QualifiedRuleParser<'i> for NamespaceParser {
        type Prelude = ();
        type QualifiedRule = bool;
        type Error = ();
        fn parse_prelude<'t>(
            &mut self,
            input: &mut Parser<'i, 't>,
        ) -> Result<(), cssparser::ParseError<'i, ()>> {
            let start = input.state();
            if crate::selector_depth::check_selector_token_depth(input, 0).is_err() {
                // A depth-limited qualified rule still ends the namespace header.
                // Consume its prelude without entering the recursive selector parser.
                input.reset(&start);
                while input.next().is_ok() {}
                return Ok(());
            }
            input.reset(&start);
            if input.try_parse(parse_custom_highlight_prelude).is_ok() {
                return Ok(());
            }
            SelectorList::parse(
                &NamespacedSelectorParser::new(&self.namespaces),
                input,
                ParseRelative::No,
            )
            .map(|_| ())
            .map_err(|_| input.new_custom_error(()))
        }
        fn parse_block<'t>(
            &mut self,
            _prelude: (),
            _start: &cssparser::ParserState,
            input: &mut Parser<'i, 't>,
        ) -> Result<bool, cssparser::ParseError<'i, ()>> {
            while input.next().is_ok() {}
            Ok(false)
        }
    }
    let mut input = ParserInput::new(source);
    let mut parser = Parser::new(&mut input);
    let mut rule_parser = NamespaceParser {
        namespaces: NamespaceMap::new(),
    };
    for item in StyleSheetParser::new(&mut parser, &mut rule_parser) {
        if matches!(item, Ok(false)) {
            break;
        }
    }
    rule_parser.namespaces
}

pub(crate) struct NamespacedSelectorParser<'a> {
    namespaces: &'a NamespaceMap,
    nesting: bool,
}

impl<'a> NamespacedSelectorParser<'a> {
    pub(crate) fn new(namespaces: &'a NamespaceMap) -> Self {
        Self {
            namespaces,
            nesting: false,
        }
    }

    pub(crate) fn for_nesting(namespaces: &'a NamespaceMap) -> Self {
        Self {
            namespaces,
            nesting: true,
        }
    }
}

impl<'i, 'a> SelectorParser<'i> for NamespacedSelectorParser<'a> {
    type Impl = RaikiriSelectorImpl;
    type Error = selectors::parser::SelectorParseErrorKind<'i>;

    fn parse_parent_selector(&self) -> bool {
        self.nesting
    }

    fn parse_nth_child_of(&self) -> bool {
        true
    }

    fn parse_is_and_where(&self) -> bool {
        true
    }

    fn parse_has(&self) -> bool {
        true
    }

    fn parse_non_ts_pseudo_class(
        &self,
        location: SourceLocation,
        name: cssparser::CowRcStr<'i>,
    ) -> Result<PseudoClass, cssparser::ParseError<'i, Self::Error>> {
        RaikiriSelectorParser.parse_non_ts_pseudo_class(location, name)
    }

    fn parse_non_ts_functional_pseudo_class<'t>(
        &self,
        name: cssparser::CowRcStr<'i>,
        parser: &mut Parser<'i, 't>,
        after_part: bool,
    ) -> Result<PseudoClass, cssparser::ParseError<'i, Self::Error>> {
        RaikiriSelectorParser.parse_non_ts_functional_pseudo_class(name, parser, after_part)
    }

    fn parse_pseudo_element(
        &self,
        location: SourceLocation,
        name: cssparser::CowRcStr<'i>,
    ) -> Result<PseudoElem, cssparser::ParseError<'i, Self::Error>> {
        RaikiriSelectorParser.parse_pseudo_element(location, name)
    }

    fn default_namespace(&self) -> Option<Atom> {
        self.namespaces.get(&Atom::from("")).cloned()
    }

    fn namespace_for_prefix(&self, prefix: &Atom) -> Option<Atom> {
        self.namespaces.get(prefix).cloned()
    }
}

struct StyleRuleParser<'s, 'b> {
    source: &'s str,
    opaque_budget: &'b mut OpaqueBudget,
    namespaces: &'b mut NamespaceMap,
    /// Whether an `@namespace` may still follow. CSS Namespaces 3 section 3
    /// ignores one after any non-ignored rule other than `@charset`,
    /// `@import` and `@namespace`; CSS Cascade 5 lets `@layer` statements
    /// precede it as well.
    namespaces_open: bool,
    supports_context: &'b SupportsContext<'b>,
    budget: &'b mut ParseBudget,
}

impl<'i, 's, 'b> cssparser::AtRuleParser<'i> for StyleRuleParser<'s, 'b> {
    type Prelude = ParsedAtRulePrelude;
    type AtRule = ParsedRule;
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        name: cssparser::CowRcStr<'i>,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::Prelude, cssparser::ParseError<'i, Self::Error>> {
        // Every top-level at-rule leaves a record, so with no rule left its
        // prelude is not parsed.
        if !self.budget.rule_fits() {
            return Err(input.new_custom_error(()));
        }
        if name.eq_ignore_ascii_case("page") {
            return parse_page_prelude(input, self.budget).map(ParsedAtRulePrelude::Page);
        }
        if name.eq_ignore_ascii_case("layer") {
            let start = input.state();
            if let Ok(names) = input.try_parse(|input| parse_layer_names(input, self.budget)) {
                // The record keeps the whole prelude as raw text.
                input.reset(&start);
                return Ok(ParsedAtRulePrelude::Layer {
                    name: name.to_string(),
                    prelude: consume_raw_component_values(input, self.source)?,
                    names,
                });
            }
            // Names past a limit are not read again as an opaque prelude.
            if self.budget.exceeded() {
                return Err(input.new_custom_error(()));
            }
        }
        if name.eq_ignore_ascii_case("namespace") {
            let start = input.state();
            let (prefix, uri) = parse_namespace_prelude(input)?;
            input.expect_exhausted()?;
            input.reset(&start);
            let prelude = consume_raw_component_values(input, self.source)?;
            return Ok(ParsedAtRulePrelude::Namespace {
                prefix,
                uri,
                prelude,
            });
        }

        // cssparser gives this closure a parser delimited at `;`, `{`, or the
        // end of the current rule list. Consume component values rather than
        // rejecting the at-rule, retaining comments and whitespace from the
        // original source through `slice`.
        if let Some((prelude, condition)) = parse_group_prelude(
            &name,
            input,
            self.source,
            self.supports_context,
            self.budget,
        )? {
            return Ok(ParsedAtRulePrelude::Group {
                name: name.to_string(),
                prelude,
                condition,
            });
        }
        let start = input.state();
        if let Ok(Some(descriptor)) =
            input.try_parse(|input| parse_descriptor_prelude(&name, input))
        {
            input.reset(&start);
            return Ok(ParsedAtRulePrelude::Descriptor {
                name: name.to_string(),
                prelude: consume_raw_component_values(input, self.source)?,
                descriptor,
            });
        }
        Ok(ParsedAtRulePrelude::Opaque {
            name: name.to_string(),
            prelude: consume_raw_component_values(input, self.source)?,
        })
    }

    fn rule_without_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &cssparser::ParserState,
    ) -> Result<Self::AtRule, ()> {
        // The record; the prelude counted the layers a statement declares.
        if !self.budget.rules(1) {
            return Err(());
        }
        match prelude {
            ParsedAtRulePrelude::Page(_) => Err(()),
            ParsedAtRulePrelude::Layer {
                name,
                prelude,
                names,
            } => {
                if names.is_empty() {
                    return Err(());
                }
                Ok(ParsedRule::LayerStatement(
                    AtRuleRecord {
                        name,
                        prelude,
                        body: AtRuleBody::Statement,
                        children: Vec::new(),
                        source_order: 0,
                        origin: Origin::Author,
                    },
                    names,
                ))
            }
            ParsedAtRulePrelude::Namespace {
                prefix,
                uri,
                prelude,
            } => {
                // A late one is still listed, as other ignored at-rules are,
                // but declares nothing.
                if self.namespaces_open {
                    self.namespaces
                        .insert(prefix.unwrap_or_else(|| Atom::from("")), uri);
                }
                Ok(ParsedRule::OpaqueAtRule(AtRuleRecord {
                    name: "namespace".to_owned(),
                    prelude,
                    body: AtRuleBody::Statement,
                    children: Vec::new(),
                    source_order: 0,
                    origin: Origin::Author,
                }))
            }
            ParsedAtRulePrelude::Opaque { name, prelude }
            | ParsedAtRulePrelude::Group { name, prelude, .. }
            | ParsedAtRulePrelude::Descriptor { name, prelude, .. } => {
                Ok(ParsedRule::OpaqueAtRule(AtRuleRecord {
                    name,
                    prelude,
                    body: AtRuleBody::Statement,
                    children: Vec::new(),
                    source_order: 0,
                    origin: Origin::Author,
                }))
            }
        }
    }

    fn parse_block<'t>(
        &mut self,
        prelude: Self::Prelude,
        _start: &cssparser::ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::AtRule, cssparser::ParseError<'i, Self::Error>> {
        // Every block at-rule leaves a record or a page rule. A named layer
        // block's layers were counted with its prelude, and an anonymous
        // one declares a layer of its own.
        let rules = match &prelude {
            ParsedAtRulePrelude::Layer { names, .. } => 1 + usize::from(names.is_empty()),
            _ => 1,
        };
        if !self.budget.rules(rules) {
            return Err(input.new_custom_error(()));
        }
        match prelude {
            ParsedAtRulePrelude::Layer {
                name,
                prelude,
                names,
            } => {
                if names.len() > 1 {
                    return Err(input.new_custom_error(()));
                }
                let start = input.position();
                let items = parse_group_items(
                    input,
                    self.source,
                    0,
                    self.namespaces,
                    self.supports_context,
                    self.budget,
                );
                let record = group_block_contents(input, start, self.source).map(|body| {
                    let children = parse_nested_rule_nodes(&body, self.opaque_budget);
                    AtRuleRecord {
                        name,
                        prelude,
                        body: AtRuleBody::Block(body),
                        children,
                        source_order: 0,
                        origin: Origin::Author,
                    }
                });
                Ok(ParsedRule::Group(
                    record,
                    GroupCondition::Layer(names),
                    items,
                ))
            }
            ParsedAtRulePrelude::Page(selector) => {
                // `@page` body = declaration list + `size` / `marks` / `bleed`
                // descriptors + nested margin-box at-rules — parsed by a
                // dedicated `crate::page::parse_page_declaration_block` (not
                // the declaration parser of style rule bodies).
                // Unsupported properties/descriptors retain the existing
                // silent-drop behavior.
                // cssparser ends a block at EOF as CSS Syntax 3 "consume a
                // simple block" does, so declarations and margin boxes survive
                // a missing final brace.
                let body = parse_page_declaration_block(input, self.budget);
                Ok(ParsedRule::Page(selector, body))
            }
            ParsedAtRulePrelude::Namespace { prelude, .. } => {
                let body = consume_raw_component_values(input, self.source)?;
                Ok(ParsedRule::OpaqueAtRule(AtRuleRecord {
                    name: "namespace".to_owned(),
                    prelude,
                    body: AtRuleBody::Block(body),
                    children: Vec::new(),
                    source_order: 0,
                    origin: Origin::Author,
                }))
            }
            ParsedAtRulePrelude::Group {
                name,
                prelude,
                condition,
            } => {
                // The executable rules come straight from the block, with
                // the error recovery of top-level rules. The inspection view
                // is built from the block text as for other at-rules, but the
                // block is retained even when its text holds a tokenizer
                // error token, because its executable rules no longer depend
                // on that view.
                let start = input.position();
                let items = parse_group_items(
                    input,
                    self.source,
                    0,
                    self.namespaces,
                    self.supports_context,
                    self.budget,
                );
                let record = group_block_contents(input, start, self.source).map(|body| {
                    let children = parse_nested_rule_nodes(&body, self.opaque_budget);
                    AtRuleRecord {
                        name,
                        prelude,
                        body: AtRuleBody::Block(body),
                        children,
                        source_order: 0,
                        origin: Origin::Author,
                    }
                });
                Ok(ParsedRule::Group(record, condition, items))
            }
            ParsedAtRulePrelude::Opaque { name, prelude } => {
                let body = consume_raw_component_values(input, self.source)?;
                let children = parse_nested_rule_nodes(&body, self.opaque_budget);
                Ok(ParsedRule::OpaqueAtRule(AtRuleRecord {
                    name,
                    prelude,
                    body: AtRuleBody::Block(body),
                    children,
                    source_order: 0,
                    origin: Origin::Author,
                }))
            }
            ParsedAtRulePrelude::Descriptor {
                name,
                prelude,
                descriptor,
            } => {
                // Descriptor recovery can still produce a valid registration
                // when malformed raw values or EOF prevent an inspection record.
                let start = input.position();
                let rule = parse_descriptor_block(descriptor, input, self.budget);
                let record = complete_raw_block(input.slice_from(start), true).map(|body| {
                    let children = parse_nested_rule_nodes(&body, self.opaque_budget);
                    AtRuleRecord {
                        name,
                        prelude,
                        body: AtRuleBody::Block(body),
                        children,
                        source_order: 0,
                        origin: Origin::Author,
                    }
                });
                Ok(ParsedRule::Descriptor { record, rule })
            }
        }
    }
}

impl<'i, 's, 'b> cssparser::QualifiedRuleParser<'i> for StyleRuleParser<'s, 'b> {
    type Prelude = QualifiedPrelude;
    type QualifiedRule = ParsedRule;
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::Prelude, cssparser::ParseError<'i, Self::Error>> {
        parse_qualified_prelude(input, self.source, self.namespaces, self.budget)
    }

    fn parse_block<'t>(
        &mut self,
        prelude: Self::Prelude,
        _start: &cssparser::ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::QualifiedRule, cssparser::ParseError<'i, Self::Error>> {
        let rule = match prelude {
            QualifiedPrelude::Style(selectors) => {
                let count = SelectorCount::top_level(&selectors);
                ParsedRule::Style(parse_style_body(
                    input,
                    selectors,
                    count,
                    self.source,
                    0,
                    self.namespaces,
                    self.supports_context,
                    self.budget,
                ))
            }
            QualifiedPrelude::CustomHighlight(name) => ParsedRule::Style(parse_highlight_body(
                input,
                name,
                self.source,
                0,
                self.namespaces,
                self.supports_context,
                self.budget,
            )),
        };
        Ok(rule)
    }
}

/// Parse the standalone custom-highlight selector supported by style rules.
pub(crate) fn parse_custom_highlight_prelude<'i, 't>(
    input: &mut Parser<'i, 't>,
) -> Result<String, cssparser::ParseError<'i, ()>> {
    input.expect_colon()?;
    input.expect_colon()?;
    input.expect_function_matching("highlight")?;
    let name = input.parse_nested_block(|input| {
        let name = input.expect_ident_cloned()?.to_string();
        input.expect_exhausted()?;
        Ok(name)
    })?;
    input.expect_exhausted()?;
    Ok(name)
}

/// Determine whether every selector in the SelectorList contains only currently
/// supported components. Accepts type / universal / class / id / null-namespace
/// attribute selectors (`[foo]` existence and all `[foo=bar]` value forms),
/// descendant (space) / child (`>`) and next-sibling (`+`) / general-sibling
/// (`~`) combinators, and
/// `Component::NonTSPseudoClass(PseudoClass::Lang(_) | PseudoClass::Dir(_))`
/// (`:lang()` / `:dir()`) as well. But `PseudoClass::Hover` /
/// `PseudoClass::Active` (`:hover` / `:active`), which share the same
/// `Component` variant, remain unsupported.
/// `Component::Negation` (`:not()`), `Component::Is` (`:is()`),
/// `Component::Where` (`:where()`) and `Component::Has` (`:has()`) recursively
/// check their selector lists / relative selector lists using the same gate.
/// Forgiving invalid branches in `:is()`/`:where()` are accepted as
/// `Component::Invalid`, but the matcher ignores those branches.
/// Any other pseudo-class or attribute selector form returns false, dropping
/// the entire rule.
/// The "other attribute selector forms" are the two patterns grouped under
/// `Component::AttributeOther`, but they are not symmetric (confirmed from the
/// actual parse branches in selectors crate v0.39.0 `parser.rs`): namespaced
/// selectors (`[ns|foo]`) always become `AttributeOther`, for both existence
/// and value checks. Local names that are not ASCII-lowercase (e.g., `[Data-Foo]`)
/// without a namespace become `AttributeOther` **only for value checks**.
/// Existence checks with no namespace remain
/// `Component::AttributeInNoNamespaceExists` and are accepted. The asymmetry
/// comes from value checks: the selector's `local_name` is guaranteed to be
/// ASCII-lowercase at parse time (otherwise it becomes `AttributeOther`).
/// This guarantee suffices; the element's namespace does not affect which
/// lookup key to use for the attribute *name*. Resolving the case sensitivity
/// of the **value string** is separate: it happens at match time in
/// `cascade.rs::resolve_case_sensitivity`. By contrast, existence checks
/// have no value to compare, and retain the local name's original case
/// in the selector. Thus the element's namespace determines whether to use
/// `local_name` or `local_name_lower` as the attribute-name lookup key
/// (see the corresponding arm in `cascade.rs::compound_matches`).
///
/// Originally this function accepted only type/universal selectors (formerly
/// `is_type_or_universal_only`). It was later extended to class/id/attribute selectors,
/// `Component::Combinator(Combinator::Descendant | Combinator::Child)`,
/// `Component::Combinator(Combinator::NextSibling | Combinator::LaterSibling)`,
/// `Component::NonTSPseudoClass(PseudoClass::Lang(_) | PseudoClass::Dir(_))`
/// (`:lang()`/`:dir()`), `Component::Root` / `Component::Empty` /
/// `Component::Nth(_)` (`:root` / `:empty` /
/// `:first-child`/`:last-child`/`:only-child`/`:nth-child()`/`:nth-last-child()`
/// / `:first-of-type`/`:last-of-type`/`:only-of-type`/`:nth-of-type()`/
/// `:nth-last-of-type()`), `Component::PseudoElement(PseudoElem::Before |
/// PseudoElem::After)` and their bridge,
/// `Component::Combinator(Combinator::PseudoElement)` (`::before`/`::after`)
/// were added incrementally, making the type/universal-only name no longer
/// accurate, so the function was renamed. `PseudoElem::Marker` (`::marker`)
/// and `PseudoElem::FirstLine` (`::first-line`) joined the same
/// `Component::PseudoElement` arm later, under the same bridge. Other combinators
/// (`Combinator::SlotAssignment` / `Combinator::Part`) and `:hover`/`:active`
/// remain out of scope (see the `cascade.rs::match_combinator_chain` docs).
/// The two combinators' pseudo syntax (`::slotted()`/`::part()`) cannot occur:
/// `RaikiriSelectorParser` does not override `parse_slotted`/`parse_part`,
/// leaving their default `false`, so this crate's
/// `parse_selector_list` rejects them before this gate.
///
/// `::before`/`::after` are never passed as isolated `Component::PseudoElement`
/// components to the cascade's `compound_matches`/`match_combinator_chain`
/// (see the exception under "Invariant" below). For direct matches against
/// real elements, `cascade.rs::compound_matches` retains its `_ => false`
/// safety net, rejecting a compound containing only `Component::PseudoElement`.
/// This keeps `.foo::before { .. }` from applying directly to the real
/// `.foo` element. A separate matcher,
/// `cascade.rs::selector_matches_pseudo_element`, handles matching the
/// `::before`/`::after` pseudo-elements themselves.
///
/// **All four combinators may mix freely**: a complex selector may combine
/// ancestor (`>`/space) and sibling (`+`/`~`) combinators in any order,
/// any number of times. Both `.x > .y ~ .z` and `.x ~ .y > .z` are accepted.
/// This follows from mutual recursion between `cascade.rs`'s
/// `match_combinator_chain` and `match_from_element`: sibling transitions
/// preserve `ancestors` (siblings share a parent), so ancestor combinators
/// can follow. An ancestor transition correctly truncates the target's own
/// ancestor chain, making `.last()` point to the target's parent, so sibling
/// combinators can also follow it. Neither composition direction needs
/// additional state (see the "resolving the parent" note in
/// the `match_combinator_chain` docs).
///
/// `:root`/`:empty`/`:first-child`, etc., are parsed directly into their
/// dedicated `Component` variants by the `selectors` crate's own
/// `parse_simple_pseudo_class`/`parse_functional_pseudo_class` (verified by
/// reading the published parse branches in selectors 0.39.0 `parser.rs`, not Stylo).
/// They do not go through
/// `RaikiriSelectorParser::parse_non_ts_pseudo_class`/
/// `parse_non_ts_functional_pseudo_class` into `Component::NonTSPseudoClass`:
/// only non-tree-structural pseudo-classes such as `:hover`/`:active`/`:lang()`/
/// `:dir()` use that path. In contrast, `:nth-child(An+B of
/// S)` / `:nth-last-child(An+B of S)` (Selectors Level 4 §13.3.1/§13.3.2)
/// are parsed into `Component::NthOf` by the `selectors` crate
/// because `RaikiriSelectorParser::parse_nth_child_of()` enables that syntax.
/// `is_supported_selector` recursively inspects the selector list stored in
/// `Component::NthOf`; if it contains only supported components, as an ordinary
/// selector would, the rule enters the tree. The cascade considers only matching
/// siblings in its one-based `An+B` sequence; `:nth-last-child()` counts backward
/// through the same filtered list. Thus `of S` is not silently widened to the
/// default sequence of all element siblings, and unsupported components still
/// cause the entire rule to drop. Nested `Component::Nth` / `Component::NthOf`
/// inside `S` are intentionally unsupported. Selectors L4 grammar permits a
/// complex-real-selector-list in `S` (Selectors L4 §13.3.1,
/// <https://www.w3.org/TR/selectors-4/#the-nth-child-pseudo> /
/// §13.3.2 <https://www.w3.org/TR/selectors-4/#the-nth-last-child-pseudo>)
/// but this is a known bounded-support restriction deliberately imposed here.
/// The cascade matcher evaluates `S` for each sibling; allowing nested nth
/// components would amplify sibling scanning recursively. Thus
/// `is_supported_selector` accepts nth components only in the outer selector
/// and rejects nested nth while checking `S`, before any scan. Flat `S`
/// containing ordinary type/class/id/attribute selectors and supported
/// combinators remains accepted.
///
/// spec: CSS Selectors Level 4 — class selector
/// <https://www.w3.org/TR/selectors-4/#class-html>, ID selector
/// <https://www.w3.org/TR/selectors-4/#id-selectors>, attribute selector
/// <https://www.w3.org/TR/selectors-4/#attribute-selectors>, descendant
/// combinator <https://www.w3.org/TR/selectors-4/#descendant-combinators>,
/// child combinator <https://www.w3.org/TR/selectors-4/#child-combinators>,
/// next-sibling combinator
/// <https://www.w3.org/TR/selectors-4/#adjacent-sibling-combinators>,
/// general-sibling combinator
/// <https://www.w3.org/TR/selectors-4/#general-sibling-combinators>,
/// `:lang()` <https://www.w3.org/TR/selectors-4/#the-lang-pseudo>, `:dir()`
/// <https://www.w3.org/TR/selectors-4/#the-dir-pseudo>.
///
/// # Invariant with `cascade.rs::compound_matches` / `match_combinator_chain`
///
/// Every `Component` variant accepted here **must** have a matching arm on the
/// `cascade.rs` side (`compound_matches` for simple selector components and
/// `match_combinator_chain` for combinators). Otherwise, a rule could silently
/// enter the rule tree yet never match in the cascade because it falls through
/// the `_ => false` safety net. The reverse pointer from the
/// `compound_matches` docs to this function already exists in `cascade.rs`.
/// These are independent enumerations; a shared helper was deferred as
/// premature abstraction. Instead, the docs state the invariant explicitly.
/// Changes to combinators or pseudo-classes require editing both this gate and
/// the matching arms in `cascade.rs`, so preserve this relationship on each
/// change.
///
/// **Exception (`Component::PseudoElement` / `Component::Combinator(Combinator::
/// PseudoElement)`)**: only these two are exempt from the invariant.
/// Instead of adding matching arms to `compound_matches`/`match_combinator_chain`,
/// the separate `cascade.rs::selector_matches_pseudo_element` matcher handles
/// them completely. For direct matches against real elements,
/// `compound_matches`'s `_ => false` safety net still rejects isolated
/// `Component::PseudoElement` safely (see the `::before`/`::after` section above
/// and the docs of `selector_matches_pseudo_element` itself).
pub(crate) fn is_supported_selector_list(list: &SelectorList<RaikiriSelectorImpl>) -> bool {
    list.slice()
        .iter()
        .all(|selector| is_supported_selector(selector, true))
}

/// Whether unparsed value text names `target-counter()` or
/// `target-counters()`, in any ASCII case.
fn names_target_counter(text: &str) -> bool {
    text.to_ascii_lowercase().contains("target-counter")
}

/// Whether `selector` can stop or start matching an element once more of the
/// document after it is parsed. See
/// [`RuleTree::has_forward_dependent_selectors`].
fn is_forward_dependent(selector: &Selector<RaikiriSelectorImpl>) -> bool {
    use selectors::parser::{Component, NthType};

    selector
        .iter_raw_match_order()
        .any(|component| match component {
            Component::Has(_) | Component::Empty => true,
            Component::Nth(data) => !matches!(data.ty, NthType::Child | NthType::OfType),
            Component::NthOf(data) => {
                !matches!(data.nth_data().ty, NthType::Child | NthType::OfType)
                    || data.selectors().iter().any(is_forward_dependent)
            }
            Component::Negation(list) | Component::Is(list) | Component::Where(list) => {
                list.slice().iter().any(is_forward_dependent)
            }
            _ => false,
        })
}

/// As the name suggests, `allow_nth` gates `Component::Nth`/`NthOf`.
/// It also indicates whether this call checks the **outer** (top-level candidate)
/// selector or the **inner** `S` of `:nth-child(An+B of S)`.
/// The same flag gates `Component::PseudoElement`/`Combinator::PseudoElement`
/// rather than adding a second parameter: CSS Selectors Level 4 also forbids
/// pseudo-elements inside the `S` of `:nth-child(of S)`.
/// The `selectors` crate already enforces this **in its grammar**.
/// Empirically, `p:nth-child(2 of .x::before)` yields `InvalidState` from
/// `selectors` v0.39.0, so a `SelectorList` containing
/// `Component::PseudoElement` cannot be constructed as `S` (see the `lib.rs` test
/// named
/// `parse_pseudo_element_rejected_inside_nth_child_of_selector_list`).
/// Calls with `allow_nth == false` still reject it recursively
/// as defense in depth: we add a safety net even when upstream should
/// prevent the component.
fn is_supported_selector(selector: &Selector<RaikiriSelectorImpl>, allow_nth: bool) -> bool {
    is_supported_selector_with_relative_anchor(selector, allow_nth, false, false)
}

/// Same support check as [`is_supported_selector`], with an explicit allowance
/// for the anchor component that `selectors` inserts into a `:has()` relative
/// selector. The anchor is not a selector that can appear in ordinary CSS
/// input; it is an internal marker and must stay rejected outside that one
/// parser-produced context. `allow_invalid` is restricted to the selector
/// arguments of forgiving `:is()`/`:where()` lists, where `selectors` stores a
/// syntactically invalid branch as `Component::Invalid` for the matcher to
/// ignore.
fn is_supported_selector_with_relative_anchor(
    selector: &Selector<RaikiriSelectorImpl>,
    allow_nth: bool,
    allow_relative_anchor: bool,
    allow_invalid: bool,
) -> bool {
    use selectors::parser::{Combinator, Component};

    selector
        .iter_raw_match_order()
        .all(|component| match component {
            Component::LocalName(_)
            | Component::ExplicitUniversalType
            | Component::ExplicitAnyNamespace
            | Component::ExplicitNoNamespace
            | Component::DefaultNamespace(_)
            | Component::Namespace(_, _)
            | Component::ID(_)
            | Component::Class(_)
            | Component::AttributeInNoNamespaceExists { .. }
            | Component::AttributeInNoNamespace { .. }
            | Component::Combinator(
                Combinator::Descendant
                | Combinator::Child
                | Combinator::NextSibling
                | Combinator::LaterSibling,
            )
            | Component::Root
            | Component::Empty => true,
            Component::Negation(selectors) => selectors.slice().iter().all(|selector| {
                // `:not()` is non-forgiving. A nested `:is()`/`:where()` still
                // applies its own forgiving handling when this recursion sees
                // that component.
                is_supported_selector_with_relative_anchor(selector, allow_nth, false, false)
            }),
            Component::Is(selectors) | Component::Where(selectors) => {
                selectors.slice().iter().all(|selector| {
                    // A nested logical selector matches an ordinary element;
                    // only the outer relative selector owns the `:has()`
                    // anchor marker. Invalid branches are legal here and are
                    // ignored by `selector_slice_matches_with_anchor`.
                    is_supported_selector_with_relative_anchor(selector, allow_nth, false, true)
                })
            }
            // cov:ignore: nested :has() is rejected by `selectors`; this is a future-parser safety net
            Component::Has(_) if allow_relative_anchor => false,
            Component::Has(relative_selectors) => relative_selectors.iter().all(|relative| {
                is_supported_selector_with_relative_anchor(
                    &relative.selector,
                    allow_nth,
                    true,
                    false,
                )
            }),
            Component::Nth(_) => allow_nth,
            Component::NthOf(data) => {
                allow_nth
                    && data.selectors().iter().all(|selector| {
                        is_supported_selector_with_relative_anchor(selector, false, false, false)
                    })
            }
            Component::NonTSPseudoClass(
                PseudoClass::Lang(_)
                | PseudoClass::Dir(_)
                | PseudoClass::Link
                | PseudoClass::AnyLink
                | PseudoClass::Visited
                | PseudoClass::Focus
                | PseudoClass::FocusWithin
                | PseudoClass::FocusVisible,
            ) => true,
            Component::Combinator(Combinator::PseudoElement) => allow_nth,
            Component::PseudoElement(
                PseudoElem::Before
                | PseudoElem::After
                | PseudoElem::Marker
                | PseudoElem::FirstLine
                | PseudoElem::FirstLetter
                | PseudoElem::Backdrop
                | PseudoElem::FileSelectorButton,
            ) => allow_nth,
            Component::RelativeSelectorAnchor => allow_relative_anchor,
            Component::Invalid(_) => allow_invalid,
            _ => false,
        })
}

#[cfg(test)]
mod tests;
