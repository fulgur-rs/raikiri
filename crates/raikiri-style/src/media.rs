//! Media-query context, and the Media Queries 4 parser and evaluator used by
//! the cascade.

use std::sync::Arc;

use cssparser::{Delimiter, Parser, ParserInput, Token, match_ignore_ascii_case};

use crate::cascade::custom_property::parse_relative_calc_function;
use crate::computed::INITIAL_FONT_SIZE_PX;
use crate::condition::{Condition, Outcomes, kleene_and, kleene_not};
use crate::grammar::{PResult, first_of, keyword, optional, parens, zero_or_more};
use crate::property::{Length, parse_length_allow_negative};
use crate::resolve::{ComputedLength, ResolveContext, relative_calc_length_px, resolve_length};

/// The media type selected for a cascade evaluation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum MediaType {
    /// Paged output, the renderer's default.
    #[default]
    Print,
    /// Screen output.
    Screen,
}

/// The environment in which a stylesheet is evaluated.
///
/// The initial context is [`MediaContext::print`], matching the renderer's
/// paged-output default. Callers rendering a screen context should pass
/// [`MediaContext::screen`] to `cascade_with_media_context`.
///
/// Width and height describe the externally selected viewport for screen media
/// and the page box, including margins, for print media (Media Queries 4 §4.1–4.2).
/// The environment stays fixed while evaluating a document: authored `@page`
/// sizes, margins, and named-page geometry do not change these dimensions.
/// CSS Paged Media 3 §7.1 defines the media-query basis as the paper selected
/// without authored `@page` rules.
///
/// The default print environment is a nominal 5in × 3in page box (480 × 288 CSS
/// pixels). Consumers selecting another paper size should supply its dimensions
/// with [`MediaContext::with_viewport`] or [`MediaContext::with_fractional_viewport`].
/// Layout page defaults are independent.
/// See <https://www.w3.org/TR/mediaqueries-4/#width> and
/// <https://www.w3.org/TR/css-page-3/#page-size>.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaContext {
    media_type: MediaType,
    viewport_width: f64,
    viewport_height: f64,
}

// Private, finite dimensions keep equality reflexive. f64 also represents
// every u32 from the integer constructor exactly.
impl Eq for MediaContext {}

impl MediaContext {
    /// Create a context for the given media type with its default viewport.
    pub const fn new(media_type: MediaType) -> Self {
        let (viewport_width, viewport_height) = match media_type {
            // WPT's nominal print sheet is 5in × 3in. Media queries include
            // page margins rather than using the smaller page area.
            MediaType::Print => (480, 288),
            MediaType::Screen => (800, 600),
        };
        Self::with_viewport(media_type, viewport_width, viewport_height)
    }

    /// Create a context with explicit output dimensions in CSS pixels.
    ///
    /// For print media, pass the externally selected page-box size before
    /// subtracting margins. For screen media, pass the viewport size.
    pub const fn with_viewport(media_type: MediaType, width: u32, height: u32) -> Self {
        Self {
            media_type,
            viewport_width: width as f64,
            viewport_height: height as f64,
        }
    }

    /// Set dimensions in CSS pixels without rounding a physical sheet to whole pixels.
    /// Negative or non-finite dimensions are treated as zero.
    pub fn with_fractional_viewport(media_type: MediaType, width: f32, height: f32) -> Self {
        let dimension = |px: f32| {
            if px.is_finite() && px > 0.0 {
                f64::from(px)
            } else {
                0.0
            }
        };
        Self {
            media_type,
            viewport_width: dimension(width),
            viewport_height: dimension(height),
        }
    }

    /// Return the viewport width in CSS pixels, including fractional pixels.
    pub const fn viewport_width_px(self) -> f32 {
        self.viewport_width as f32
    }

    /// Return the viewport height in CSS pixels, including fractional pixels.
    pub const fn viewport_height_px(self) -> f32 {
        self.viewport_height as f32
    }

    /// Return the default paged-output context.
    pub const fn print() -> Self {
        Self::new(MediaType::Print)
    }

    /// Return a screen-output context.
    pub const fn screen() -> Self {
        Self::new(MediaType::Screen)
    }

    /// Return the selected media type.
    pub const fn media_type(self) -> MediaType {
        self.media_type
    }

    /// Return the viewport or print page-box width rounded to whole CSS pixels.
    pub const fn viewport_width(self) -> u32 {
        (self.viewport_width + 0.5) as u32
    }

    /// Return the viewport or print page-box height rounded to whole CSS pixels.
    pub const fn viewport_height(self) -> u32 {
        (self.viewport_height + 0.5) as u32
    }
}

impl Default for MediaContext {
    fn default() -> Self {
        Self::print()
    }
}

const PRINT_MEDIA: u8 = 1;
const SCREEN_MEDIA: u8 = 2;
const ALL_MEDIA: u8 = PRINT_MEDIA | SCREEN_MEDIA;

const fn media_bit(media_type: MediaType) -> u8 {
    match media_type {
        MediaType::Print => PRINT_MEDIA,
        MediaType::Screen => SCREEN_MEDIA,
    }
}

// ---------------------------------------------------------------------------
// Syntax tree and evaluation
// ---------------------------------------------------------------------------

/// The viewport dimension a range feature tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    Width,
    Height,
}

/// A range comparison, read as `<viewport value> <cmp> <px>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cmp {
    Lt,
    Le,
    Eq,
    Ge,
    Gt,
}

impl Cmp {
    /// The same comparison with its operands swapped: `a < b` is `b > a`.
    const fn flipped(self) -> Self {
        match self {
            Self::Lt => Self::Gt,
            Self::Le => Self::Ge,
            Self::Eq => Self::Eq,
            Self::Ge => Self::Le,
            Self::Gt => Self::Lt,
        }
    }
}

/// A `width` / `height` test, normalised from the plain, boolean, and range
/// forms of MQ4 §4.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ViewportFeature {
    axis: Axis,
    cmp: Cmp,
    threshold: MediaLength,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct MediaLength {
    px: f32,
    physical: bool,
}

impl ViewportFeature {
    fn matches(self, context: &MediaContext) -> bool {
        let value = match self.axis {
            Axis::Width => context.viewport_width_px(),
            Axis::Height => context.viewport_height_px(),
        };
        let MediaLength { px, physical } = self.threshold;
        // Independent physical-unit conversions can round in opposite directions.
        // Snap only positive physical thresholds, including both ends of a range.
        let px = if physical
            && px.is_finite()
            && value > 0.0
            && px > 0.0
            && value.to_bits().abs_diff(px.to_bits()) <= 2
        {
            value
        } else {
            px
        };
        match self.cmp {
            Cmp::Lt => value < px,
            Cmp::Le => value <= px,
            Cmp::Eq => value == px,
            Cmp::Ge => value >= px,
            Cmp::Gt => value > px,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum MediaFeature {
    Viewport(ViewportFeature),
    // Valid paper-feature syntax whose value this evaluator cannot resolve.
    UnsupportedPaper,
}

type FeatureCondition = Condition<MediaFeature>;

fn viewport_condition(feature: ViewportFeature) -> FeatureCondition {
    Condition::Leaf(MediaFeature::Viewport(feature))
}

/// One entry of a `<media-query-list>`.
#[derive(Clone, Debug, PartialEq)]
enum MediaQuery {
    /// `<media-condition>`
    Condition(FeatureCondition),
    /// `[ not | only ]? <media-type> [ and <media-condition-without-or> ]?`
    Typed {
        negated: bool,
        media_mask: u8,
        condition: Option<FeatureCondition>,
    },
}

impl MediaQuery {
    /// Evaluate the query. An unknown result is `not all` (MQ4 §3.2).
    fn matches(&self, context: &MediaContext) -> bool {
        let feature = |feature: &MediaFeature| match feature {
            MediaFeature::Viewport(feature) => Some(feature.matches(context)),
            MediaFeature::UnsupportedPaper => None,
        };
        let value = match self {
            Self::Condition(condition) => condition.eval(&feature),
            Self::Typed {
                negated,
                media_mask,
                condition,
            } => {
                let type_matches = Some(media_mask & media_bit(context.media_type) != 0);
                let condition = condition.as_ref().map_or(Some(true), |c| c.eval(&feature));
                let value = kleene_and(type_matches, condition);
                if *negated { kleene_not(value) } else { value }
            }
        };
        value == Some(true)
    }

    fn depends_on_paper_size(&self) -> bool {
        fn dependent(condition: &FeatureCondition) -> bool {
            match condition {
                Condition::Leaf(_) => true,
                Condition::Unknown => false,
                Condition::Not(inner) => dependent(inner),
                Condition::And(terms) | Condition::Or(terms) => terms.iter().any(dependent),
            }
        }
        match self {
            Self::Condition(condition) => dependent(condition),
            Self::Typed { condition, .. } => condition.as_ref().is_some_and(dependent),
        }
    }

    fn can_match(&self) -> bool {
        let outcomes = match self {
            Self::Condition(condition) => condition.outcomes(),
            Self::Typed {
                negated,
                media_mask,
                condition,
            } => {
                let type_outcomes = match *media_mask {
                    0 => Outcomes::FALSE,
                    ALL_MEDIA => Outcomes::TRUE,
                    _ => Outcomes::EITHER,
                };
                let condition = condition
                    .as_ref()
                    .map_or(Outcomes::TRUE, Condition::outcomes);
                let outcomes = type_outcomes.zip(condition, kleene_and);
                if *negated {
                    outcomes.map(kleene_not)
                } else {
                    outcomes
                }
            }
        };
        outcomes.contains(Some(true))
    }
}

/// The condition guarding a rule: every nested `@media` list must match.
///
/// Each list holds queries that can match in some context, including valid
/// paper features not yet evaluated by this implementation. Queries that are
/// malformed or always `not all` are dropped while parsing.
///
/// A nested condition links to the condition around it instead of copying
/// its lists, so nesting a group costs the same at any depth. Comparing,
/// formatting and dropping walk the links in a loop, so a long chain needs
/// no deep recursion.
#[derive(Clone)]
pub(crate) struct MediaCondition {
    /// The innermost list, linked to the lists around it.
    lists: Arc<MediaLists>,
    /// Whether any of the lists qualifies by paper dimensions.
    paper_dependent: bool,
}

struct MediaLists {
    queries: Arc<[MediaQuery]>,
    /// Whether these queries qualify by paper dimensions.
    paper_dependent: bool,
    outer: Option<Arc<MediaLists>>,
}

impl Drop for MediaLists {
    fn drop(&mut self) {
        // Unlink each list this one solely owns before it is dropped, so that
        // dropping it recurses no further.
        let mut outer = self.outer.take();
        while let Some(lists) = outer {
            outer = Arc::into_inner(lists).and_then(|mut lists| lists.outer.take());
        }
    }
}

impl MediaLists {
    /// What two lists compare by.
    fn key(&self) -> (&[MediaQuery], bool) {
        (&self.queries, self.paper_dependent)
    }
}

impl PartialEq for MediaCondition {
    fn eq(&self, other: &Self) -> bool {
        self.paper_dependent == other.paper_dependent
            && self
                .lists()
                .map(MediaLists::key)
                .eq(other.lists().map(MediaLists::key))
    }
}

impl std::fmt::Debug for MediaCondition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut lists: Vec<&[MediaQuery]> = self.lists().map(|lists| &*lists.queries).collect();
        lists.reverse();
        f.debug_struct("MediaCondition")
            .field("lists", &lists)
            .field("paper_dependent", &self.paper_dependent)
            .finish()
    }
}

/// A parsed qualified rule that is guarded by a media condition.
///
/// Kept separate from `RuleTree::style_rules` so the historical direct-rule
/// view and its indexes remain unchanged when a stylesheet gains `@media`.
pub(crate) struct MediaRule {
    pub(crate) rule: crate::rule::StyleRule,
    pub(crate) condition: MediaCondition,
}

impl MediaCondition {
    /// Whether a containing query qualifies declarations by paper dimensions.
    /// CSS Paged Media 3 §7.1 excludes only `size` under these conditions.
    pub(crate) fn depends_on_paper_size(&self) -> bool {
        self.paper_dependent
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.lists().any(|lists| lists.queries.is_empty())
    }

    pub(crate) fn matches(&self, context: &MediaContext) -> bool {
        self.lists()
            .all(|lists| lists.queries.iter().any(|query| query.matches(context)))
    }

    /// The condition where `other` applies inside `self`. Each of `other`'s
    /// lists, outermost first, is linked onto `self`; the queries are shared.
    pub(crate) fn intersect(&self, other: &Self) -> Self {
        let mut inner: Vec<&MediaLists> = other.lists().collect();
        inner.reverse();
        let lists = inner
            .into_iter()
            .fold(Arc::clone(&self.lists), |outer, lists| {
                Arc::new(MediaLists {
                    queries: Arc::clone(&lists.queries),
                    paper_dependent: lists.paper_dependent,
                    outer: Some(outer),
                })
            });
        Self {
            lists,
            paper_dependent: self.paper_dependent || other.paper_dependent,
        }
    }

    /// The lists, innermost first.
    fn lists(&self) -> impl Iterator<Item = &MediaLists> {
        std::iter::successors(Some(&*self.lists), |lists| lists.outer.as_deref())
    }
}

/// Parse an `@media` prelude.
///
/// Returns `None` when the list is invalid as a whole (an empty entry or a
/// tokenizer error token) or when none of its queries can match.
pub(crate) fn parse_media_prelude(source: &str) -> Option<MediaCondition> {
    let mut input = ParserInput::new(source);
    let mut parser = Parser::new(&mut input);
    let (list, paper_dependent) = parse_media_query_list(&mut parser).ok()?;
    (!list.is_empty()).then(|| MediaCondition {
        lists: Arc::new(MediaLists {
            queries: Arc::from(list),
            paper_dependent,
            outer: None,
        }),
        paper_dependent,
    })
}

/// Whether the media query list `source` matches `context`, as the `media`
/// attribute of an HTML `<source>` element is checked: a list with nothing in
/// it matches every environment, and one that is invalid as a whole matches
/// none.
///
/// Spec: <https://html.spec.whatwg.org/multipage/common-microsyntaxes.html#matches-the-environment>
#[doc(hidden)]
pub fn media_list_matches(source: &str, context: &MediaContext) -> bool {
    source.trim_ascii().is_empty()
        || parse_media_prelude(source).is_some_and(|condition| condition.matches(context))
}

/// The width in CSS px that the `sizes` attribute `source` gives an image in
/// `context`: the size of the first entry whose media condition matches, or
/// that has none. An entry that does not parse is skipped, and without a
/// matching entry the width is `100vw`.
///
/// Lengths resolve as in media queries: font-relative units against the
/// initial font size, viewport units against the width and height of
/// `context`.
///
/// Spec: <https://html.spec.whatwg.org/multipage/images.html#parse-a-sizes-attribute>
#[doc(hidden)]
pub fn source_size(source: &str, context: &MediaContext) -> f32 {
    let mut input = ParserInput::new(source);
    let mut parser = Parser::new(&mut input);
    loop {
        let size = parser
            .parse_until_before(Delimiter::Comma, |entry| {
                Ok::<_, cssparser::ParseError<'_, ()>>(source_size_entry(entry, context))
            })
            .ok()
            .flatten();
        if let Some(size) = size {
            return size;
        }
        if parser.next().is_err() {
            return context.viewport_width as f32;
        }
    }
}

/// `<media-condition>? <source-size-value>`: the size of one entry of a
/// `sizes` attribute when it parses and its condition, if any, matches.
///
/// The size is the entry's last component value, so an entry that is one
/// `calc()` is a size, not a condition of unknown meaning.
fn source_size_entry(input: &mut Parser<'_, '_>, context: &MediaContext) -> Option<f32> {
    let size = |input: &mut Parser<'_, '_>| -> Option<f32> {
        let size = source_size_value(input, context)?;
        input.expect_exhausted().ok()?;
        (size >= 0.0).then_some(size)
    };
    if let Ok(size) = input.try_parse(|input| size(input).ok_or(())) {
        return Some(size);
    }
    let condition = parse_media_condition(input).ok()?;
    let size = size(input)?;
    MediaQuery::Condition(condition)
        .matches(context)
        .then_some(size)
}

/// `<source-size-value>`: a `<length>` or a `calc()` without percentages, in
/// CSS px. `lh` has no basis here.
fn source_size_value(input: &mut Parser<'_, '_>, context: &MediaContext) -> Option<f32> {
    let initial = ComputedLength(INITIAL_FONT_SIZE_PX);
    let resolve = ResolveContext::new(initial).with_viewport(
        context.viewport_width as f32,
        context.viewport_height as f32,
    );
    if let Some(calc) = parse_relative_calc_function(input) {
        return (calc.percent == 0.0)
            .then(|| relative_calc_length_px(calc, initial, None, &resolve, |_, _| None))
            .flatten();
    }
    parse_length_allow_negative(input)
        .filter(|length| !matches!(length, Length::Lh(_) | Length::Rlh(_)))
        .map(|length| resolve_length(length, initial, None, &resolve).0)
}

// ---------------------------------------------------------------------------
// Grammar (Media Queries 4 §3)
//
// One function per production; each quotes the production it parses. The
// shared grammar helpers stand for the grammar's combinators: `first_of` is `|`,
// `optional` is `?`, `zero_or_more` is `*`, and `parens` is `( ... )`.
// ---------------------------------------------------------------------------

/// `<media-query-list> = <media-query>#`
///
/// A malformed `<media-query>` becomes `not all` (MQ4 §3.2) and is dropped
/// together with queries that can never match. An empty entry or a tokenizer
/// error token invalidates the whole list instead.
fn parse_media_query_list<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, (Vec<MediaQuery>, bool)> {
    let queries = input.parse_comma_separated(|input| {
        if input.is_exhausted() {
            return Err(input.new_custom_error(()));
        }
        let query = optional(input, parse_media_query);
        // Whatever the query did not consume, including all of it when it
        // failed, is skipped here; an error token anywhere invalidates the
        // list. A parsed query can only have consumed error tokens inside
        // `<general-enclosed>`, which rejects them as well.
        input.expect_no_error_token()?;
        Ok(query)
    })?;
    let list: Vec<_> = queries
        .into_iter()
        .flatten()
        .filter(MediaQuery::can_match)
        .collect();
    let paper_dependent = list.iter().any(MediaQuery::depends_on_paper_size);
    Ok((list, paper_dependent))
}

/// `<media-query> = <media-condition>
///                | [ not | only ]? <media-type> [ and <media-condition-without-or> ]?`
///
/// The typed form is tried first because it is the common case. No input
/// matches both: the typed form starts with an identifier that is not
/// followed by a parenthesis, a condition with a parenthesis or `not (`.
fn parse_media_query<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, MediaQuery> {
    first_of(
        input,
        &[
            &|input| input.parse_entirely(parse_typed_media_query),
            &|input| {
                input
                    .parse_entirely(parse_media_condition)
                    .map(MediaQuery::Condition)
            },
        ],
    )
}

/// `[ not | only ]? <media-type> [ and <media-condition-without-or> ]?`
fn parse_typed_media_query<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, MediaQuery> {
    let negated = optional(input, |input| {
        first_of(
            input,
            &[&|input| keyword(input, "not").map(|()| true), &|input| {
                keyword(input, "only").map(|()| false)
            }],
        )
    });
    let media_mask = parse_media_type(input)?;
    let condition = optional(input, |input| {
        keyword(input, "and")?;
        parse_media_condition_without_or(input)
    });
    Ok(MediaQuery::Typed {
        negated: negated == Some(true),
        media_mask,
        condition,
    })
}

/// `<media-type> = <ident>`, excluding `only`, `not`, `and`, `or`, and
/// `layer` (MQ4 §3). An unknown media type is valid but matches nothing.
fn parse_media_type<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, u8> {
    let location = input.current_source_location();
    let name = input.expect_ident()?;
    match_ignore_ascii_case! { name,
        "all" => Ok(ALL_MEDIA),
        "print" => Ok(PRINT_MEDIA),
        "screen" => Ok(SCREEN_MEDIA),
        "only" | "not" | "and" | "or" | "layer" => Err(location.new_custom_error(())),
        _ => Ok(0),
    }
}

/// `<media-condition> = <media-not> | <media-in-parens> [ <media-and>* | <media-or>* ]`
fn parse_media_condition<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, FeatureCondition> {
    first_of(
        input,
        &[&parse_media_not, &|input| {
            let head = parse_media_in_parens(input)?;
            let and = zero_or_more(input, parse_media_and);
            if !and.is_empty() {
                return Ok(Condition::all(head, and));
            }
            Ok(Condition::any(head, zero_or_more(input, parse_media_or)))
        }],
    )
}

/// `<media-condition-without-or> = <media-not> | <media-in-parens> <media-and>*`
fn parse_media_condition_without_or<'i>(
    input: &mut Parser<'i, '_>,
) -> PResult<'i, FeatureCondition> {
    first_of(
        input,
        &[&parse_media_not, &|input| {
            let head = parse_media_in_parens(input)?;
            Ok(Condition::all(head, zero_or_more(input, parse_media_and)))
        }],
    )
}

/// `<media-not> = not <media-in-parens>`
fn parse_media_not<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, FeatureCondition> {
    keyword(input, "not")?;
    Ok(Condition::Not(Box::new(parse_media_in_parens(input)?)))
}

/// `<media-and> = and <media-in-parens>`
fn parse_media_and<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, FeatureCondition> {
    keyword(input, "and")?;
    parse_media_in_parens(input)
}

/// `<media-or> = or <media-in-parens>`
fn parse_media_or<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, FeatureCondition> {
    keyword(input, "or")?;
    parse_media_in_parens(input)
}

/// `<media-in-parens> = ( <media-condition> ) | ( <media-feature> ) | <general-enclosed>`
///
/// `( <media-feature> )` is tried first because it is the common case. No
/// input matches both parenthesised forms: a feature starts with a feature
/// name or a value, a condition with `not` or another parenthesis.
fn parse_media_in_parens<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, FeatureCondition> {
    first_of(
        input,
        &[
            &|input| parens(input, parse_media_feature),
            &|input| parens(input, parse_media_condition),
            &|input| parse_general_enclosed(input).map(|()| Condition::Unknown),
        ],
    )
}

/// `<general-enclosed> = [ <function-token> <any-value>? ) ] | [ ( <any-value>? ) ]`
///
/// `<any-value>` excludes tokenizer error tokens, so the block contents are
/// rejected if they hold one at any depth.
fn parse_general_enclosed<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, ()> {
    let location = input.current_source_location();
    match input.next()? {
        Token::Function(_) | Token::ParenthesisBlock => {}
        _ => return Err(location.new_custom_error(())),
    }
    input.parse_nested_block(|input| Ok(input.expect_no_error_token()?))
}

/// `<media-feature> = [ <mf-plain> | <mf-boolean> | <mf-range> ]`
///
/// Boolean forms require complete input because they prefix the other forms.
/// Only `width` and `height` with resolvable lengths are evaluated. Valid
/// unsupported paper features retain their identity; invalid values and other
/// features fall through to `<general-enclosed>` and are unknown.
fn parse_media_feature<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, FeatureCondition> {
    first_of(
        input,
        &[
            &|input| parse_mf_plain(input).map(viewport_condition),
            &|input| parse_mf_range(input),
            &|input| {
                input
                    .parse_entirely(parse_mf_boolean)
                    .map(viewport_condition)
            },
            &|input| {
                parse_valid_paper_feature(input)
                    .map(|()| Condition::Leaf(MediaFeature::UnsupportedPaper))
            },
        ],
    )
}

#[derive(Clone, Copy, PartialEq)]
enum PaperFeatureKind {
    Length,
    Ratio,
    Orientation,
}

fn parse_paper_feature_name<'i>(
    input: &mut Parser<'i, '_>,
) -> PResult<'i, (PaperFeatureKind, bool)> {
    let name = input.expect_ident()?.to_ascii_lowercase();
    let (name, prefixed) = name
        .strip_prefix("min-")
        .or_else(|| name.strip_prefix("max-"))
        .map_or((name.as_str(), false), |name| (name, true));
    let kind = match name {
        "width" | "height" | "device-width" | "device-height" => PaperFeatureKind::Length,
        "aspect-ratio" | "device-aspect-ratio" => PaperFeatureKind::Ratio,
        "orientation" if !prefixed => PaperFeatureKind::Orientation,
        _ => return Err(input.new_custom_error(())),
    };
    Ok((kind, prefixed))
}

// Skip one feature value, including a ratio's second component, before the
// name that types it is known.
fn skip_paper_component<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, ()> {
    match input.next()? {
        Token::Number { .. }
        | Token::Dimension { .. }
        | Token::Percentage { .. }
        | Token::Ident(_) => {}
        Token::Function(_) => {
            input.parse_nested_block(|input| Ok(input.expect_no_error_token()?))?
        }
        _ => return Err(input.new_custom_error(())),
    }
    Ok(())
}

fn skip_paper_value<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, ()> {
    skip_paper_component(input)?;
    let _ = input.try_parse(|input| {
        input.expect_delim('/')?;
        skip_paper_component(input)
    });
    Ok(())
}

/// One math function whose source has the numeric type `ty` and no `var()`.
fn parse_paper_math<'i>(
    input: &mut Parser<'i, '_>,
    ty: crate::property::MediaNumericType,
) -> PResult<'i, ()> {
    let start = input.position();
    input.expect_function()?;
    input.parse_nested_block(|input| Ok(input.expect_no_error_token()?))?;
    let source = input.slice_from(start);
    if !crate::property::contains_function_in_source(source, "var")
        && crate::property::math_value_has_type(source, ty)
    {
        Ok(())
    } else {
        Err(input.new_custom_error(()))
    }
}

fn parse_ratio_number<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, ()> {
    if let Ok(number) = input.try_parse(|input| input.expect_number()) {
        return if number >= 0.0 {
            Ok(())
        } else {
            Err(input.new_custom_error(()))
        };
    }
    parse_paper_math(input, crate::property::MediaNumericType::Number)
}

/// One feature value of `kind`, read in place.
fn parse_paper_value<'i>(input: &mut Parser<'i, '_>, kind: PaperFeatureKind) -> PResult<'i, ()> {
    match kind {
        PaperFeatureKind::Orientation => {
            let value = input.expect_ident()?;
            if value.eq_ignore_ascii_case("portrait") || value.eq_ignore_ascii_case("landscape") {
                Ok(())
            } else {
                Err(input.new_custom_error(()))
            }
        }
        PaperFeatureKind::Ratio => {
            parse_ratio_number(input)?;
            if input.try_parse(|input| input.expect_delim('/')).is_ok() {
                parse_ratio_number(input)?;
            }
            Ok(())
        }
        PaperFeatureKind::Length => {
            if input
                .try_parse(|input| {
                    parse_length_allow_negative(input)
                        .ok_or_else(|| input.new_custom_error::<_, ()>(()))
                })
                .is_ok()
            {
                return Ok(());
            }
            // Viewport lengths are syntactically valid before the adapter
            // resolves them, even though the native feature evaluator cannot.
            if input
                .try_parse(|input| match input.next()? {
                    Token::Dimension { unit, .. }
                        if crate::property::color_math_dimension_type(unit)
                            == crate::property::ColorMathType::Length =>
                    {
                        Ok::<_, cssparser::ParseError<'_, ()>>(())
                    }
                    _ => Err(input.new_custom_error(())),
                })
                .is_ok()
            {
                return Ok(());
            }
            parse_paper_math(input, crate::property::MediaNumericType::Length)
        }
    }
}

fn parse_valid_paper_feature<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, ()> {
    first_of(
        input,
        &[
            &|input| {
                let (kind, _) = parse_paper_feature_name(input)?;
                input.expect_colon()?;
                parse_paper_value(input, kind)
            },
            &|input| {
                let (kind, prefixed) = parse_paper_feature_name(input)?;
                if prefixed || kind == PaperFeatureKind::Orientation {
                    return Err(input.new_custom_error(()));
                }
                parse_mf_comparison(input)?;
                parse_paper_value(input, kind)
            },
            &|input| {
                // The value comes before the name that types it, so it is
                // skipped first and read once the name is known.
                let value = input.state();
                skip_paper_value(input)?;
                let value_end = input.position();
                let comparison = parse_mf_comparison(input)?;
                let (kind, prefixed) = parse_paper_feature_name(input)?;
                if prefixed || kind == PaperFeatureKind::Orientation {
                    return Err(input.new_custom_error(()));
                }
                let after_name = input.state();
                input.reset(&value);
                parse_paper_value(input, kind)?;
                if input.position() != value_end {
                    return Err(input.new_custom_error(()));
                }
                input.reset(&after_name);
                if input.is_exhausted() {
                    return Ok(());
                }
                let second = parse_mf_lt_or_gt(input)?;
                if comparison == Cmp::Eq
                    || matches!(comparison, Cmp::Lt | Cmp::Le)
                        != matches!(second, Cmp::Lt | Cmp::Le)
                {
                    return Err(input.new_custom_error(()));
                }
                parse_paper_value(input, kind)
            },
            &|input| {
                let (_, prefixed) = parse_paper_feature_name(input)?;
                if prefixed {
                    Err(input.new_custom_error(()))
                } else {
                    Ok(())
                }
            },
        ],
    )
}

/// `<mf-plain> = <mf-name> : <mf-value>`, with the `min-` / `max-` prefixes.
fn parse_mf_plain<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, ViewportFeature> {
    let location = input.current_source_location();
    let name = input.expect_ident()?;
    let (cmp, axis) = match_ignore_ascii_case! { name,
        "width" => (Cmp::Eq, Axis::Width),
        "min-width" => (Cmp::Ge, Axis::Width),
        "max-width" => (Cmp::Le, Axis::Width),
        "height" => (Cmp::Eq, Axis::Height),
        "min-height" => (Cmp::Ge, Axis::Height),
        "max-height" => (Cmp::Le, Axis::Height),
        _ => return Err(location.new_custom_error(())),
    };
    input.expect_colon()?;
    let threshold = parse_mf_value(input)?;
    Ok(ViewportFeature {
        axis,
        cmp,
        threshold,
    })
}

/// `<mf-boolean> = <mf-name>`: true when the value is not zero.
fn parse_mf_boolean<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, ViewportFeature> {
    let axis = parse_mf_name(input)?;
    Ok(ViewportFeature {
        axis,
        cmp: Cmp::Gt,
        threshold: MediaLength {
            px: 0.0,
            physical: false,
        },
    })
}

/// `<mf-range> = <mf-name> <mf-comparison> <mf-value>
///             | <mf-value> <mf-comparison> <mf-name>
///             | <mf-value> <mf-lt> <mf-name> <mf-lt> <mf-value>
///             | <mf-value> <mf-gt> <mf-name> <mf-gt> <mf-value>`
///
/// The two-sided forms are tried first because the second form is their
/// prefix.
fn parse_mf_range<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, FeatureCondition> {
    first_of(
        input,
        &[
            &|input| {
                let low = parse_mf_value(input)?;
                let first = parse_mf_lt_or_gt(input)?;
                let axis = parse_mf_name(input)?;
                let second = parse_mf_lt_or_gt(input)?;
                let high = parse_mf_value(input)?;
                if matches!(first, Cmp::Lt | Cmp::Le) != matches!(second, Cmp::Lt | Cmp::Le) {
                    return Err(input.new_custom_error(()));
                }
                Ok(Condition::And(vec![
                    viewport_condition(ViewportFeature {
                        axis,
                        cmp: first.flipped(),
                        threshold: low,
                    }),
                    viewport_condition(ViewportFeature {
                        axis,
                        cmp: second,
                        threshold: high,
                    }),
                ]))
            },
            &|input| {
                let axis = parse_mf_name(input)?;
                let cmp = parse_mf_comparison(input)?;
                let threshold = parse_mf_value(input)?;
                Ok(viewport_condition(ViewportFeature {
                    axis,
                    cmp,
                    threshold,
                }))
            },
            &|input| {
                let threshold = parse_mf_value(input)?;
                let cmp = parse_mf_comparison(input)?;
                let axis = parse_mf_name(input)?;
                Ok(viewport_condition(ViewportFeature {
                    axis,
                    cmp: cmp.flipped(),
                    threshold,
                }))
            },
        ],
    )
}

/// `<mf-name> = <ident>`, limited to the range features evaluated here.
fn parse_mf_name<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, Axis> {
    let location = input.current_source_location();
    let name = input.expect_ident()?;
    match_ignore_ascii_case! { name,
        "width" => Ok(Axis::Width),
        "height" => Ok(Axis::Height),
        _ => Err(location.new_custom_error(())),
    }
}

/// `<mf-value>`, limited to the `<length>` that `width` and `height` take.
///
/// Relative units resolve against the initial font size (MQ4 §1.3); `lh` and
/// `rlh` need a line height that has no initial length, so they are unknown.
/// Viewport-percentage lengths are not evaluated here either: the value is
/// parsed before a media context is known.
fn parse_mf_value<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, MediaLength> {
    let location = input.current_source_location();
    let initial = ComputedLength(INITIAL_FONT_SIZE_PX);
    match parse_length_allow_negative(input) {
        Some(Length::Lh(_) | Length::Rlh(_)) | None => Err(location.new_custom_error(())),
        Some(length) if length.is_viewport_relative() => Err(location.new_custom_error(())),
        Some(length) => Ok(MediaLength {
            physical: matches!(
                length,
                Length::Cm(_)
                    | Length::Mm(_)
                    | Length::In(_)
                    | Length::Pt(_)
                    | Length::Pc(_)
                    | Length::Q(_)
            ),
            px: resolve_length(length, initial, None, &ResolveContext::new(initial)).0,
        }),
    }
}

/// `<mf-comparison> = <mf-lt> | <mf-gt> | <mf-eq>`
fn parse_mf_comparison<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, Cmp> {
    first_of(
        input,
        &[&parse_mf_lt_or_gt, &|input| {
            input.expect_delim('=')?;
            Ok(Cmp::Eq)
        }],
    )
}

/// `<mf-lt> = '<' '='?` and `<mf-gt> = '>' '='?`, with no space before `=`.
fn parse_mf_lt_or_gt<'i>(input: &mut Parser<'i, '_>) -> PResult<'i, Cmp> {
    let location = input.current_source_location();
    let less = match input.next()? {
        Token::Delim('<') => true,
        Token::Delim('>') => false,
        _ => return Err(location.new_custom_error(())),
    };
    let or_equal = input
        .try_parse(|input| match input.next_including_whitespace() {
            Ok(Token::Delim('=')) => Ok(()),
            _ => Err(()),
        })
        .is_ok();
    Ok(match (less, or_equal) {
        (true, false) => Cmp::Lt,
        (true, true) => Cmp::Le,
        (false, false) => Cmp::Gt,
        (false, true) => Cmp::Ge,
    })
}

#[cfg(test)]
mod tests;
