//! Inline style, computed style, `CSS.supports`, and geometry members.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use boa_engine::object::builtins::JsFunction;
use boa_engine::object::{JsObject, ObjectInitializer};
use boa_engine::property::{Attribute, PropertyDescriptor};
use boa_engine::{
    Context, JsError, JsNativeError, JsResult, JsString, JsValue, NativeFunction, js_string,
};
use cssparser::{Parser, ParserInput};
use raikiri_dom::NodeKind;
use smol_str::SmolStr;

use super::indexed::{IndexedSource, indexed_object_with_retention, this_indexed};
use super::interfaces::{Members, closure_function, function, protos};
use super::node::mark_dirty;
use super::node_gc::NodeObject;
use super::stylesheet::RuleSlot;
use super::webidl::{
    arg_node, arg_unsigned_long, dom_string, host_failure, host_failure_with_message, this_element,
    throw_dom_exception, with_state,
};

mod shorthand;

// ---- inline style text ---------------------------------------------------

/// One declaration of a `style` attribute or rule body as written: the
/// decoded property name, the value text with surrounding whitespace and
/// comments removed, and whether a trailing `!important` was present.
struct RawDeclaration {
    name: String,
    value: String,
    important: bool,
}

#[derive(Default)]
struct RawStyleDeclarationParser;

impl<'i> cssparser::DeclarationParser<'i> for RawStyleDeclarationParser {
    type Declaration = RawDeclaration;
    type Error = ();
    fn parse_value<'t>(
        &mut self,
        name: cssparser::CowRcStr<'i>,
        input: &mut cssparser::Parser<'i, 't>,
        _declaration_start: &cssparser::ParserState,
    ) -> Result<Self::Declaration, cssparser::ParseError<'i, Self::Error>> {
        let (value, important) = parse_value_and_priority(input)?;
        Ok(RawDeclaration {
            name: name.to_string(),
            value,
            important,
        })
    }
}

impl<'i> cssparser::AtRuleParser<'i> for RawStyleDeclarationParser {
    type Prelude = ();
    type AtRule = RawDeclaration;
    type Error = ();
}

impl<'i> cssparser::QualifiedRuleParser<'i> for RawStyleDeclarationParser {
    type Prelude = ();
    type QualifiedRule = RawDeclaration;
    type Error = ();
}

impl<'i> cssparser::RuleBodyItemParser<'i, RawDeclaration, ()> for RawStyleDeclarationParser {
    fn parse_qualified(&self) -> bool {
        false
    }

    fn parse_declarations(&self) -> bool {
        true
    }
}

/// A declaration value up to an optional trailing `!important` (CSS Syntax
/// "consume a declaration"): the value text without leading or trailing
/// whitespace and comments, and whether `!important` followed it. A `!`
/// that does not start a final `!important` makes the declaration invalid,
/// matching the cascade's own declaration parser.
fn parse_value_and_priority<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<(String, bool), cssparser::ParseError<'i, ()>> {
    let value = input.parse_until_before(cssparser::Delimiter::Bang, |value| {
        Ok::<_, cssparser::ParseError<'i, ()>>(trimmed_component_values(value))
    })?;
    let important = input.try_parse(cssparser::parse_important).is_ok();
    input.expect_exhausted()?;
    Ok((value, important))
}

/// The remaining component values of `input` as source text, excluding
/// leading and trailing whitespace and comments.
fn trimmed_component_values(input: &mut Parser<'_, '_>) -> String {
    let mut range = None;
    loop {
        let start = input.position();
        let Ok(token) = input.next_including_whitespace_and_comments() else {
            break;
        };
        let insignificant = matches!(
            token,
            cssparser::Token::WhiteSpace(_) | cssparser::Token::Comment(_)
        );
        if matches!(
            token,
            cssparser::Token::Function(_)
                | cssparser::Token::ParenthesisBlock
                | cssparser::Token::SquareBracketBlock
                | cssparser::Token::CurlyBracketBlock
        ) {
            // Consume the block body now so `position()` lands after its
            // closing token rather than right after the opening one.
            let _ = input.parse_nested_block(|block| {
                while block.next_including_whitespace_and_comments().is_ok() {}
                Ok::<_, cssparser::ParseError<'_, ()>>(())
            });
        }
        if !insignificant {
            range = Some((range.map_or(start, |(first, _)| first), input.position()));
        }
    }
    range.map_or_else(String::new, |(start, end)| {
        input.slice(start..end).to_owned()
    })
}

fn parse_inline_style(source: &str) -> Vec<RawDeclaration> {
    let mut input = ParserInput::new(source);
    let mut parser = Parser::new(&mut input);
    let mut declarations = RawStyleDeclarationParser;
    cssparser::RuleBodyParser::new(&mut parser, &mut declarations)
        .flatten()
        .collect()
}

/// `value` split into its value text and `!important` flag with the same
/// rules as a declaration in a block, or `None` when it is not a valid
/// declaration value (for example, a stray `!`, or a top-level `;` that
/// would end the declaration inside a block).
fn split_important(value: &str) -> Option<(String, bool)> {
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    let start = parser.state();
    while let Ok(token) = parser.next() {
        if matches!(token, cssparser::Token::Semicolon) {
            return None;
        }
    }
    parser.reset(&start);
    parse_value_and_priority(&mut parser).ok()
}

fn same_property(declared: &str, property: &str) -> bool {
    if property.starts_with("--") {
        declared == property
    } else {
        declared.eq_ignore_ascii_case(property)
    }
}

/// CSSOM §6.7 step 2.1 validated name: `None` for an empty name or an
/// unsupported non-custom name (which the caller drops); otherwise the name
/// to store and enumerate -- ASCII-lowercased for non-custom names, exactly
/// as given (trimmed) for custom names.
fn validated_property_name(raw_name: &str, page: bool) -> Option<String> {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("--") {
        if trimmed.len() <= 2 {
            return None;
        }
        return Some(trimmed.to_owned());
    }
    let lower = trimmed.to_ascii_lowercase();
    if !is_known_name(&lower, page) {
        return None;
    }
    Some(lower)
}

/// Whether the lowercased non-custom `name` is a supported property, or,
/// in an `@page` rule's declarations (`page`), one of its descriptors.
fn is_known_name(name: &str, page: bool) -> bool {
    raikiri_style::property::is_supported_property_name(name)
        || (page && raikiri_style::PAGE_DESCRIPTOR_NAMES.contains(&name))
}

/// Whether `name` is an `@page` descriptor that is not also a property.
fn is_page_descriptor(name: &str) -> bool {
    raikiri_style::PAGE_DESCRIPTOR_NAMES
        .iter()
        .any(|descriptor| descriptor.eq_ignore_ascii_case(name))
}

/// The declaration text a declaration object reads -- a margin rule's
/// block, its rule's block, or the element's `style` attribute -- and
/// whether that text belongs to an `@page` rule, whose descriptors are valid
/// alongside its properties. A rule detached from its sheet keeps reading
/// its own text.
fn declared_text(state: &mut super::State, source: &StyleSource) -> (Option<String>, bool) {
    let Some(slot) = &source.rule else {
        return (
            state
                .host
                .document()
                .element_attribute(source.index, "style")
                .map(str::to_owned),
            false,
        );
    };
    let (sheet, rule, margin) = slot.location(state);
    super::stylesheet::declared_rule_text(state, sheet, rule, margin)
}

/// One validated inline declaration: `value` without any trailing
/// `!important`, `important` carrying that flag separately.
struct ValidatedDeclaration {
    name: String,
    value: String,
    important: bool,
}

/// The validated view of a `style` attribute (CSSOM §6.7): raw declarations
/// parsed with [`parse_inline_style`], then each dropped when its name is
/// empty or unsupported, its value is empty, or its value does not parse
/// for its name (via [`declaration_value`]; a trailing `!important` in the
/// raw text becomes `important`, not part of `value`). Duplicates collapse
/// to the last occurrence (removed then re-pushed, so the survivor sits at
/// the last position), matching [`with_inline_style_property`]'s write path.
/// A shorthand that [`shorthand::expand`] splits becomes its longhands,
/// in place; other shorthands are kept as specified (a single entry);
/// expanding `margin: 0` into four longhands for reads remains future work.
///
/// In an `@page` rule's block (`page`), its descriptors are kept as well.
fn validated_inline_declarations(
    style_attr: Option<&str>,
    page: bool,
) -> Vec<ValidatedDeclaration> {
    #[cfg(any(test, feature = "css-declaration-diagnostics"))]
    if crate::css_declaration_diagnostics::enabled() {
        return validated_inline_declarations_impl::<true>(style_attr, page);
    }
    validated_inline_declarations_impl::<false>(style_attr, page)
}

fn validated_inline_declarations_impl<const COUNT: bool>(
    style_attr: Option<&str>,
    page: bool,
) -> Vec<ValidatedDeclaration> {
    let Some(style) = style_attr else {
        return Vec::new();
    };
    #[cfg(any(test, feature = "css-declaration-diagnostics"))]
    let mut work = crate::css_declaration_diagnostics::Work {
        validation_calls: 1,
        ..Default::default()
    };
    // Canonical normal names and case-sensitive custom names share this index.
    // Slots preserve last-occurrence order; replacements drop old values now.
    let mut slots: Vec<Option<ValidatedDeclaration>> = Vec::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for raw in parse_inline_style(style) {
        #[cfg(any(test, feature = "css-declaration-diagnostics"))]
        if COUNT {
            work.raw_declarations += 1;
        }
        let Some(name) = validated_property_name(&raw.name, page) else {
            continue;
        };
        let important = raw.important;
        if raw.value.is_empty() {
            continue;
        }
        let Some(stored) = declaration_value(&name, &raw.value, page) else {
            continue;
        };
        if stored.trim().is_empty() {
            continue;
        }
        if let Some(longhands) = shorthand::longhands_of(&name) {
            for removed in std::iter::once(name.as_str()).chain(longhands.iter().copied()) {
                #[cfg(any(test, feature = "css-declaration-diagnostics"))]
                if COUNT {
                    work.index_removals += 1;
                }
                if let Some(old) = by_name.remove(removed) {
                    slots[old] = None;
                }
            }
        }
        let declarations =
            shorthand::expand(&name, &stored, page).unwrap_or_else(|| vec![(name, stored)]);
        for (name, value) in declarations {
            #[cfg(any(test, feature = "css-declaration-diagnostics"))]
            if COUNT {
                work.index_insertions += 1;
            }
            if let Some(old) = by_name.insert(name.clone(), slots.len()) {
                slots[old] = None;
            }
            slots.push(Some(ValidatedDeclaration {
                name,
                value,
                important,
            }));
        }
    }
    // Do not let a duplicate-heavy input retain its temporary tombstone slots.
    let mut out = Vec::with_capacity(by_name.len());
    drop(by_name);
    for declaration in slots.into_iter().flatten() {
        out.push(declaration);
    }

    #[cfg(any(test, feature = "css-declaration-diagnostics"))]
    if COUNT {
        crate::css_declaration_diagnostics::record(work);
    }
    out
}

/// The declaration of `property` in `declarations`, the validated view of a
/// block. A shorthand the block holds as its longhands is assembled from
/// them when they are all declared with the same priority.
fn find_declaration(
    declarations: &[ValidatedDeclaration],
    property: &str,
) -> Option<(String, bool)> {
    if let Some(d) = declarations
        .iter()
        .rev()
        .find(|d| same_property(&d.name, property))
    {
        return Some((d.value.clone(), d.important));
    }
    assembled_shorthand(declarations, property)
}

/// The shorthand `property` assembled from its longhands in
/// `declarations`, when the block holds it as longhands and they are all
/// declared with the same priority.
fn assembled_shorthand(
    declarations: &[ValidatedDeclaration],
    property: &str,
) -> Option<(String, bool)> {
    let longhands = shorthand::longhands_of(property)?;
    let found: Vec<&ValidatedDeclaration> = longhands
        .iter()
        .map(|longhand| declarations.iter().find(|d| d.name == *longhand))
        .collect::<Option<_>>()?;
    let important = found[0].important;
    if found.iter().any(|d| d.important != important) {
        return None;
    }
    let values: Vec<&str> = found.iter().map(|d| d.value.as_str()).collect();
    shorthand::assemble(property, &values).map(|value| (value, important))
}

/// CSSOM shorthand names among
/// [`raikiri_style::property::supported_property_names`]: excluded from the
/// computed `length`/`item` view (longhands only, lexicographic). Kept as a
/// plain list (rather than derived from `expand_shorthand_into`, which is
/// `pub(crate)` to `raikiri-style`) so the computed view stays a pure
/// name filter over the already-sorted supported list.
pub(crate) fn is_computed_shorthand(name: &str) -> bool {
    matches!(
        name,
        "background"
            | "border"
            | "border-color"
            | "border-style"
            | "border-width"
            | "border-top"
            | "border-right"
            | "border-bottom"
            | "border-left"
            | "border-radius"
            | "columns"
            | "flex"
            | "flex-flow"
            | "font"
            | "gap"
            | "grid"
            | "grid-area"
            | "grid-template"
            | "grid-column"
            | "grid-row"
            | "grid-gap"
            | "margin"
            | "margin-inline"
            | "margin-block"
            | "inset"
            | "inset-inline"
            | "inset-block"
            | "padding"
            | "padding-inline"
            | "padding-block"
            | "overflow"
            | "outline"
            | "text-decoration"
            | "text-emphasis"
            | "text-box"
            | "text-spacing"
            | "place-content"
            | "place-items"
            | "place-self"
            | "column-rule"
            | "column-rule-edge-inset"
            | "column-rule-inset"
            | "column-rule-inset-end"
            | "column-rule-inset-start"
            | "column-rule-interior-inset"
            | "row-rule"
            | "row-rule-edge-inset"
            | "row-rule-inset"
            | "row-rule-inset-end"
            | "row-rule-inset-start"
            | "row-rule-interior-inset"
            | "rule"
            | "rule-break"
            | "rule-color"
            | "rule-edge-inset"
            | "rule-inset"
            | "rule-inset-end"
            | "rule-inset-start"
            | "rule-interior-inset"
            | "rule-style"
            | "rule-visibility-items"
            | "rule-width"
    )
}

/// The computed `length`/`item` view (CSSOM §6.7): supported longhands only,
/// lexicographic, with the vendor-prefixed names after the others as in
/// Chromium. [`raikiri_style::property::supported_property_names`] is already
/// lowercase and sorted, so filtering out [`is_computed_shorthand`] and a
/// stable sort on the prefix keep that order.
pub(crate) fn computed_longhand_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = raikiri_style::property::supported_property_names()
        .iter()
        .copied()
        .filter(|name| !is_computed_shorthand(name))
        .collect();
    // Vendor-prefixed names follow the standard ones, as in Chromium.
    names.sort_by_key(|name| name.starts_with('-'));
    names
}

fn declaration_lookup_name(property: &str) -> Option<String> {
    let trimmed = property.trim();
    if trimmed.is_empty() || (trimmed.starts_with("--") && trimmed.len() <= 2) {
        return None;
    }
    Some(if trimmed.starts_with("--") {
        trimmed.to_owned()
    } else {
        trimmed.to_ascii_lowercase()
    })
}

/// Serializes `declarations` back to `style` attribute text (`"prop:
/// value;"` per declaration, space-joined) -- the inverse of
/// [`parse_inline_style`], and CSSOM's "serialize a CSS declaration
/// block". Shared by [`with_inline_style_property`]'s raw-preserving
/// "replace one declaration" and the validated `cssText` getter/serializer
/// below.
///
/// Names are written as escaped identifiers, so a decoded name such as
/// `--a;b` cannot end its declaration early, and every value has any
/// string, URL, comment, or block it leaves open at its end closed, so it
/// cannot swallow the declarations after it. A declaration whose value
/// nests blocks deeper than [`MAX_VALUE_NESTING_DEPTH`] is dropped, since
/// its open blocks cannot be closed without unbounded recursion.
fn serialize_declarations<'a>(
    declarations: impl IntoIterator<Item = (&'a str, &'a str, bool)>,
) -> String {
    declarations
        .into_iter()
        .filter_map(|(name, value, important)| {
            let suffix = unclosed_value_suffix(value)?;
            let mut text = String::new();
            // Writing into a `String` cannot fail.
            let _ = cssparser::serialize_identifier(name, &mut text);
            text.push_str(": ");
            text.push_str(value);
            text.push_str(&suffix);
            if important {
                text.push_str(" !important");
            }
            text.push(';');
            Some(text)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The text that closes whatever `value` leaves open when it is read to the
/// end (CSS Syntax: an unterminated string, URL, comment, or block simply
/// ends at EOF), so `value` followed by this suffix tokenizes the same way
/// in a longer declaration block. Empty when nothing is left open; `None`
/// when `value` nests blocks deeper than [`MAX_VALUE_NESTING_DEPTH`].
fn unclosed_value_suffix(value: &str) -> Option<String> {
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    unclosed_suffix_in(&mut parser, value, 0).map(|(suffix, _)| suffix)
}

/// How deeply [`unclosed_value_suffix`] follows nested blocks. Each level
/// is a native stack frame, so the limit keeps hostile input such as
/// `f(f(f(...` from overflowing the stack; it matches the nesting the style
/// engine itself accepts in deferred values.
const MAX_VALUE_NESTING_DEPTH: usize = 128;

/// [`unclosed_value_suffix`] for the rest of `input`, `depth` blocks deep,
/// also returning the byte offset right after its last token.
fn unclosed_suffix_in(
    input: &mut Parser<'_, '_>,
    source: &str,
    depth: usize,
) -> Option<(String, usize)> {
    use cssparser::Token;

    let mut last_end = input.position().byte_index();
    loop {
        let start = input.position().byte_index();
        let token = match input.next_including_whitespace_and_comments() {
            Ok(token) => token.clone(),
            Err(_) => return Some((String::new(), last_end)),
        };
        let closer = match token {
            Token::Function(_) | Token::ParenthesisBlock => Some(')'),
            Token::SquareBracketBlock => Some(']'),
            Token::CurlyBracketBlock => Some('}'),
            _ => None,
        };
        if let Some(closer) = closer {
            if depth >= MAX_VALUE_NESTING_DEPTH {
                return None;
            }
            let inner = input
                .parse_nested_block(|block| {
                    let inner = unclosed_suffix_in(block, source, depth + 1);
                    // A nested block must be consumed to its end.
                    while block.next_including_whitespace_and_comments().is_ok() {}
                    Ok::<_, cssparser::ParseError<'_, ()>>(inner)
                })
                .unwrap_or(Some(Default::default()))?;
            let end = input.position().byte_index();
            // A closed block ends one byte (its closing token) after its
            // last inner token; a block cut off by EOF ends right there.
            if !inner.0.is_empty() || end == inner.1 {
                let mut suffix = inner.0;
                suffix.push(closer);
                return Some((suffix, end));
            }
            last_end = end;
            continue;
        }
        let end = input.position().byte_index();
        last_end = end;
        if end < source.len() {
            continue;
        }
        let text = &source[start..end];
        let odd_backslashes =
            |text: &str| text.bytes().rev().take_while(|&byte| byte == b'\\').count() % 2 == 1;
        let closed_by = |close: &str| {
            text.len() > close.len()
                && text.ends_with(close)
                && !odd_backslashes(&text[..text.len() - close.len()])
        };
        let suffix = match token {
            Token::QuotedString(_) => {
                let quote = &text[..1];
                if closed_by(quote) {
                    String::new()
                } else if odd_backslashes(text) {
                    // A backslash before EOF in a string is dropped; an
                    // escaped newline is likewise dropped, so the quote can
                    // follow it.
                    format!("\n{quote}")
                } else {
                    quote.to_owned()
                }
            }
            // A bad URL (for example one with a quote inside) also runs to
            // its `)` or EOF, so it is closed the same way.
            Token::UnquotedUrl(_) | Token::BadUrl(_) => {
                if closed_by(")") {
                    String::new()
                } else if odd_backslashes(text) {
                    // A backslash before EOF in a URL escapes U+FFFD.
                    "\u{FFFD})".to_owned()
                } else {
                    ")".to_owned()
                }
            }
            Token::Comment(_) => {
                if text.len() >= 4 && text.ends_with("*/") {
                    String::new()
                } else {
                    "*/".to_owned()
                }
            }
            // A backslash before EOF elsewhere escapes U+FFFD.
            _ if odd_backslashes(text) => "\u{FFFD}".to_owned(),
            _ => String::new(),
        };
        return Some((suffix, end));
    }
}

/// A `style` attribute with `property` replaced by `value` (removed when
/// blank), marked `!important` when `important` is set.
pub(crate) fn with_inline_style_property(
    style_attr: Option<&str>,
    property: &str,
    value: &str,
    important: bool,
) -> String {
    with_style_property(style_attr, property, value, important, false)
}

/// [`with_inline_style_property`] for a declaration block that belongs to
/// an `@page` rule when `page` is set, which keeps a shorthand split and
/// rejoined under the same validation the block is read with.
fn with_style_property(
    style_attr: Option<&str>,
    property: &str,
    value: &str,
    important: bool,
    page: bool,
) -> String {
    let property = property.trim();
    let mut declarations = style_attr.map(parse_inline_style).unwrap_or_default();
    let shorthand = shorthand::shorthand_of(property);
    if let Some(shorthand) = shorthand {
        split_raw_shorthand(&mut declarations, shorthand, page);
    }
    if let Some(longhands) = shorthand::longhands_of(property) {
        declarations.retain(|d| {
            !longhands
                .iter()
                .any(|longhand| same_property(&d.name, longhand))
        });
    }
    if !property.is_empty() {
        declarations.retain(|d| !same_property(&d.name, property));
        if !value.trim().is_empty() {
            declarations.push(RawDeclaration {
                name: property.to_owned(),
                value: value.trim().to_owned(),
                important,
            });
        }
    }
    if let Some(shorthand) = shorthand {
        join_raw_shorthand(&mut declarations, shorthand, page);
    }
    serialize_raw(&declarations)
}

fn serialize_raw(declarations: &[RawDeclaration]) -> String {
    serialize_declarations(
        declarations
            .iter()
            .map(|d| (d.name.as_str(), d.value.as_str(), d.important)),
    )
}

/// Writes the longhands of `shorthand` in `declarations` back as one
/// declaration of it, where the first of them was, when they make it up,
/// so a block a script edited one longhand at a time reads as written.
fn join_raw_shorthand(declarations: &mut Vec<RawDeclaration>, shorthand: &str, page: bool) {
    let validated = validated_inline_declarations(Some(&serialize_raw(declarations)), page);
    let Some((value, important)) = assembled_shorthand(&validated, shorthand) else {
        return;
    };
    let is_longhand = |d: &RawDeclaration| shorthand::shorthand_of(&d.name) == Some(shorthand);
    let first = declarations
        .iter()
        .position(is_longhand)
        .unwrap_or_default();
    declarations.retain(|d| !is_longhand(d));
    declarations.insert(
        first,
        RawDeclaration {
            name: shorthand.to_owned(),
            value,
            important,
        },
    );
}

/// Replaces each declaration of `shorthand` in `declarations` with the
/// longhand declarations it sets, so one of them can change on its own. A
/// value the block would not split stays as written. Each longhand replaces
/// any earlier declaration of it, as setting a declaration does, so the
/// longhands stay where the declaration that sets them is.
fn split_raw_shorthand(declarations: &mut Vec<RawDeclaration>, shorthand: &str, page: bool) {
    let mut split = Vec::with_capacity(declarations.len());
    for d in std::mem::take(declarations) {
        let longhands = same_property(&d.name, shorthand)
            .then(|| declaration_value(shorthand, &d.value, page))
            .flatten()
            .and_then(|value| shorthand::expand(shorthand, &value, page));
        let Some(longhands) = longhands else {
            split.push(d);
            continue;
        };
        for (name, value) in longhands {
            split.retain(|earlier: &RawDeclaration| !same_property(&earlier.name, &name));
            split.push(RawDeclaration {
                name,
                value,
                important: d.important,
            });
        }
    }
    *declarations = split;
}

/// `getPropertyPriority`'s return value (CSSOM): `"important"` when the
/// validated declaration for `property` carries `!important`, otherwise
/// `""` -- including when `property` is not declared at all, is unsupported,
/// or holds an unparseable value (all dropped from the validated view).
fn property_priority(declarations: &[ValidatedDeclaration], property: &str) -> &'static str {
    match find_declaration(declarations, property) {
        Some((_, true)) => "important",
        _ => "",
    }
}

// ---- flush and geometry ---------------------------------------------------

/// Flush the host when a mutation happened since the last successful flush.
pub(crate) fn ensure_flushed(context: &mut Context) -> JsResult<()> {
    let result = with_state(context, |s| {
        if !s.dirty {
            return Ok(());
        }
        let result = s.host.flush();
        if result.is_ok() {
            s.dirty = false;
        }
        result
    })?;
    result.map_err(|error| host_failure(context, error))
}

/// `Element.getBoundingClientRect` (CSSOM View §5): the border box relative
/// to the viewport, as a real `DOMRect`, or an empty one without a box.
/// There is still no transform to account for.
pub(crate) fn get_bounding_client_rect(
    this: &JsValue,
    _: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let index = this_element(this, context)?;
    let rect = client_border_box(context, index)?.unwrap_or_default();
    Ok(super::geometry::new_dom_rect(context, rect)?.into())
}

/// `Element.getClientRects` (CSSOM View §5): one `DOMRect` per box
/// fragment, relative to the viewport, or none for an element without a
/// box. The host reports one box per element, so the list holds that
/// box's border box.
pub(crate) fn get_client_rects(
    this: &JsValue,
    _: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let index = this_element(this, context)?;
    let rects = client_border_box(context, index)?.into_iter().collect();
    Ok(super::geometry::dom_rect_list(context, rects)?.into())
}

/// `index`'s border box relative to the viewport, or `None` without a box.
/// The host reports boxes relative to the initial containing block, so
/// the viewport offset is subtracted, except for fixed-position boxes,
/// which are already viewport-relative.
fn client_border_box(
    context: &mut Context,
    index: usize,
) -> JsResult<Option<super::host::DomRect>> {
    let Some(g) = super::geometry::box_geometry(context, index)? else {
        return Ok(None);
    };
    let mut r = g.border_box;
    if g.position != super::host::PositionKind::Fixed {
        let (scroll_x, scroll_y) =
            with_state(context, |s| (s.viewport_scroll_x, s.viewport_scroll_y))?;
        r.left -= scroll_x;
        r.right -= scroll_x;
        r.top -= scroll_y;
        r.bottom -= scroll_y;
    }
    Ok(Some(r))
}

// ---- CSSStyleDeclaration ---------------------------------------------------

/// The current declaration source, compared before reusing a validated view.
#[derive(PartialEq, Eq)]
enum DeclarationText {
    Inline(Option<SmolStr>),
    Rule { body: Option<String>, page: bool },
}

impl DeclarationText {
    fn parts(&self) -> (Option<&str>, bool) {
        match self {
            Self::Inline(text) => (text.as_deref(), false),
            Self::Rule { body, page } => (body.as_deref(), *page),
        }
    }
}

struct DeclarationCache {
    text: DeclarationText,
    declarations: Box<[ValidatedDeclaration]>,
}

/// Native data behind one `CSSStyleDeclaration` instance: the arena index
/// of the element it reads/writes, and whether it is `getComputedStyle`'s
/// read-only view or an element's own (writable) inline `style`.
struct StyleSource {
    index: usize,
    computed: bool,
    /// The rule (or margin rule) whose block this object reads and writes;
    /// `None` for an element's `style` attribute.
    rule: Option<Rc<RuleSlot>>,
    // Retain only the last read source and its compact validated survivors.
    declarations: RefCell<Option<DeclarationCache>>,
}

impl StyleSource {
    fn with_declarations<R>(
        &self,
        state: &mut super::State,
        read: impl FnOnce(&[ValidatedDeclaration]) -> R,
    ) -> R {
        let text = if self.rule.is_none() {
            DeclarationText::Inline(
                state
                    .host
                    .document()
                    .element_inline_style_snapshot(self.index),
            )
        } else {
            // Synchronization and rule detachment must precede cache comparison.
            let (body, page) = declared_text(state, self);
            DeclarationText::Rule { body, page }
        };
        let mut cache = self.declarations.borrow_mut();
        if let Some(entry) = cache.as_mut()
            && entry.text == text
        {
            // Adopt the latest snapshot even for an equal-content replacement,
            // so subsequent inline reads use SmolStr's shared-pointer fast path.
            entry.text = text;
            #[cfg(any(test, feature = "css-declaration-diagnostics"))]
            crate::css_declaration_diagnostics::record(crate::css_declaration_diagnostics::Work {
                cache_hits: 1,
                max_cached_declarations: entry.declarations.len(),
                max_cached_source_bytes: entry.text.parts().0.map_or(0, str::len),
                ..Default::default()
            });
            return read(&entry.declarations);
        }
        let (source, page) = text.parts();
        let declarations = validated_inline_declarations(source, page).into_boxed_slice();
        #[cfg(any(test, feature = "css-declaration-diagnostics"))]
        crate::css_declaration_diagnostics::record(crate::css_declaration_diagnostics::Work {
            cache_misses: 1,
            max_cached_declarations: declarations.len(),
            max_cached_source_bytes: source.map_or(0, str::len),
            ..Default::default()
        });
        let entry = cache.insert(DeclarationCache { text, declarations });
        read(&entry.declarations)
    }

    /// Whether this declaration object belongs to an `@page` rule.
    fn is_page_rule(&self, context: &mut Context) -> JsResult<bool> {
        let Some(slot) = &self.rule else {
            return Ok(false);
        };
        with_state(context, |s| match slot.location(s) {
            (sheet, rule, None) => super::stylesheet::sheet_rule_is_page(s, sheet, rule),
            _ => false,
        })
    }

    /// The declared property name at `index` -- the WebIDL "supported
    /// property indices" this object exposes (CSSOM §6.7's `item()` and
    /// indexed access).
    ///
    /// An inline declaration enumerates its validated declarations
    /// ([`validated_inline_declarations`]) in declaration order (last
    /// occurrence wins, survivor at the last position): unsupported names
    /// and unparseable values are dropped, duplicates collapse to one.
    /// `background` enumerates as its longhands ([`shorthand`]); other
    /// shorthands are kept as specified (not expanded into longhands).
    ///
    /// A computed declaration enumerates supported longhands only (see
    /// [`is_computed_shorthand`]), in the sorted order
    /// [`raikiri_style::property::supported_property_names`] already
    /// returns. A computed read here never has to flush the host, unlike
    /// [`read_property_value`]'s per-name lookup.
    fn declared_name_at(&self, index: usize, context: &mut Context) -> JsResult<Option<String>> {
        if self.computed {
            return Ok(computed_longhand_names()
                .get(index)
                .map(|name| (*name).to_owned()));
        }
        with_state(context, |s| {
            self.with_declarations(s, |declarations| {
                declarations.get(index).map(|d| d.name.clone())
            })
        })
    }

    fn declared_len(&self, context: &mut Context) -> JsResult<usize> {
        if self.computed {
            return Ok(computed_longhand_names().len());
        }
        with_state(context, |s| {
            self.with_declarations(s, |declarations| declarations.len())
        })
    }
}

impl IndexedSource for StyleSource {
    fn length(&self, context: &mut Context) -> JsResult<usize> {
        self.declared_len(context)
    }

    fn item(&self, index: usize, context: &mut Context) -> JsResult<Option<JsValue>> {
        Ok(self
            .declared_name_at(index, context)?
            .map(|name| JsValue::from(JsString::from(name))))
    }
}

/// Brand check for `CSSStyleDeclaration` members.
fn this_style(this: &JsValue, context: &mut Context) -> JsResult<Rc<StyleSource>> {
    this_indexed::<StyleSource>(this, context, "CSSStyleDeclaration")
}

fn read_declared(context: &mut Context, source: &StyleSource, property: &str) -> JsResult<String> {
    let Some(lookup) = declaration_lookup_name(property) else {
        return Ok(String::new());
    };
    with_state(context, |s| {
        source.with_declarations(s, |declarations| {
            find_declaration(declarations, &lookup)
                .map(|(value, _)| value)
                .unwrap_or_default()
        })
    })
}

/// `value` parsed as `property` with the same grammar the cascade uses, or
/// `None` when it does not parse.
pub(crate) fn parse_property_value(
    property: &str,
    value: &str,
) -> Option<raikiri_style::property::PropertyValue> {
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    parser
        .parse_entirely(
            |input| -> Result<raikiri_style::property::PropertyValue, cssparser::ParseError<'_, ()>> {
                raikiri_style::property::parse_value(property, input)
                    .ok_or_else(|| input.new_custom_error(()))
            },
        )
        .ok()
}

/// CSSOM `setProperty`/`removeProperty`/`getPropertyPriority` step 2.1: a
/// non-custom `property` name is used ASCII-lowercased; a custom property
/// name (`--`-prefixed) is used exactly as given.
fn ascii_lowercase_property_name(property: String) -> String {
    if property.starts_with("--") {
        property
    } else {
        property.to_ascii_lowercase()
    }
}

/// The CSS-wide keyword `value` consists of (ignoring whitespace and
/// comments), ASCII-lowercased, or `None` when it is anything else.
fn css_wide_keyword(value: &str) -> Option<&'static str> {
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    let ident = parser
        .parse_entirely(|input| {
            input
                .expect_ident_cloned()
                .map_err(cssparser::ParseError::<()>::from)
        })
        .ok()?;
    ["inherit", "initial", "unset", "revert", "revert-layer"]
        .into_iter()
        .find(|keyword| ident.eq_ignore_ascii_case(keyword))
}

/// CSSOM `setProperty` steps 2-6 ("parse a CSS value"): the text to store
/// for a non-empty `value` of `property`, or `None` when the value does
/// not parse and the declaration must be left untouched.
///
/// A non-custom `property` outside
/// [`raikiri_style::property::supported_property_names`] is unsupported
/// (CSSOM step 2.2): the caller must return without a write. This helper
/// reports that the same way as an unparseable value (`None`), so both
/// paths leave the existing declaration untouched.
///
/// A `value` with a trailing `!important` is invalid here (CSSOM keeps
/// `value` and `priority` separate; `red !important` as a `value` must not
/// become a priority). Callers that parse a full declaration block
/// (`cssText`, the inline `length`/`item` view) strip that suffix before
/// calling, and re-attach it as the declaration's priority.
///
/// A parsed value is stored in its canonical serialization where
/// `raikiri_style` can produce one, and as given otherwise. CSS-wide
/// keywords serialize ASCII-lowercased. Outside a custom property, each
/// `<url>` then reads back as `url("...")` (CSSOM "serialize a URL") at any
/// nesting depth, except in a value with a substitution function; see
/// [`raikiri_style::property::serialize_urls`].
fn declaration_value(property: &str, value: &str, page: bool) -> Option<String> {
    let stored = canonical_declaration_value(property, value, page)?;
    if property.starts_with("--") {
        return Some(stored);
    }
    Some(raikiri_style::property::serialize_urls(&stored).unwrap_or(stored))
}

/// [`declaration_value`] before its `url()`s are canonicalized.
fn canonical_declaration_value(property: &str, value: &str, page: bool) -> Option<String> {
    let is_custom = property.starts_with("--");
    if page && is_page_descriptor(property) {
        // Descriptors take neither CSS-wide keywords nor `!important` in
        // the value; they are stored as given once their grammar accepts them.
        return raikiri_style::is_valid_page_descriptor(property, value)
            .then(|| value.trim().to_owned());
    }
    if !is_custom && !raikiri_style::property::is_supported_property_name(property) {
        return None;
    }
    if page && raikiri_style::page_rule_drops_value(property, value) {
        return None;
    }
    if split_important(value)?.1 {
        return None;
    }
    if !is_custom && let Some(keyword) = css_wide_keyword(value) {
        return Some(keyword.to_owned());
    }
    let parsed = parse_property_value(property, value)?;
    Some(
        raikiri_style::property::serialize_value(&parsed)
            .map(|serialized| keep_math_function_wrapper(value, serialized))
            .or_else(|| {
                raikiri_style::property::serialize_color_value(
                    &property.to_ascii_lowercase(),
                    value,
                )
            })
            .or_else(|| {
                raikiri_style::property::serialize_gap_rule_value(
                    &property.to_ascii_lowercase(),
                    value,
                )
            })
            .or_else(|| {
                raikiri_style::property::serialize_position_value(
                    &property.to_ascii_lowercase(),
                    value,
                )
            })
            .or_else(|| {
                raikiri_style::property::serialize_alpha_value(
                    &property.to_ascii_lowercase(),
                    value,
                )
            })
            .or_else(|| {
                raikiri_style::property::serialize_content_value(
                    &property.to_ascii_lowercase(),
                    value,
                )
            })
            // A custom property keeps its tokens as written.
            .or_else(|| {
                (!is_custom)
                    .then(|| raikiri_style::property::serialize_math_sums(value))
                    .flatten()
            })
            .unwrap_or_else(|| value.trim().to_owned()),
    )
}

/// A specified value written as one math function keeps a `calc()` wrapper
/// when it folds to a single number or dimension (CSS Values 4 §10.13), so
/// `calc(10px + 20px)` reads back as `calc(30px)`, not `30px`.
fn keep_math_function_wrapper(value: &str, serialized: String) -> String {
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    let is_math_function = parser
        .parse_entirely(|input| {
            let name = input.expect_function()?.clone();
            input.parse_nested_block(|block| {
                while block.next().is_ok() {}
                Ok::<_, cssparser::ParseError<'_, ()>>(())
            })?;
            Ok::<_, cssparser::ParseError<'_, ()>>(name)
        })
        .is_ok_and(|name| {
            [
                "calc", "min", "max", "clamp", "round", "mod", "rem", "abs", "sign",
            ]
            .iter()
            .any(|function| name.eq_ignore_ascii_case(function))
        });
    if is_math_function && !serialized.contains([' ', '(']) {
        format!("calc({serialized})")
    } else {
        serialized
    }
}

/// Set (or, for an empty or whitespace-only `value`, remove) one inline
/// declaration, dropping a non-empty `value` that does not parse for
/// `property` (including an unsupported non-custom name, reported as `None`
/// by [`declaration_value`).
fn set_declaration(
    context: &mut Context,
    source: &StyleSource,
    property: &str,
    value: &str,
    important: bool,
) -> JsResult<()> {
    if value.trim().is_empty() {
        return write_declared(context, source, property, "", false);
    }
    let page = source.is_page_rule(context)?;
    let Some(stored) = declaration_value(property.trim(), value, page) else {
        return Ok(());
    };
    write_declared(context, source, property, &stored, important)
}

fn write_declared(
    context: &mut Context,
    source: &StyleSource,
    property: &str,
    value: &str,
    important: bool,
) -> JsResult<()> {
    if property.trim().is_empty() {
        return Ok(());
    }
    if let Some(slot) = &source.rule {
        let text = with_state(context, |s| declared_text(s, source).0.unwrap_or_default())?;
        let page = source.is_page_rule(context)?;
        let next = with_style_property(Some(&text), property, value, important, page);
        return write_rule_body(context, slot, &next);
    }
    with_state(context, |s| {
        let next = with_inline_style_property(
            s.host.document().element_attribute(source.index, "style"),
            property,
            value,
            important,
        );
        s.host
            .document_mut()
            .set_element_inline_style(source.index, Some(next.into()));
    })?;
    mark_dirty(context)
}

/// Replaces the declarations of the rule (or margin rule) `slot` points at.
/// A detached rule's declarations change its own text, not its former
/// sheet.
fn write_rule_body(context: &mut Context, slot: &RuleSlot, body: &str) -> JsResult<()> {
    match with_state(context, |s| slot.location(s))? {
        (sheet, rule, Some(margin)) => {
            super::stylesheet::write_margin_rule_body(context, sheet, rule, margin, body)
        }
        (sheet, rule, None) => super::stylesheet::write_rule_body(context, sheet, rule, body),
    }
}

/// The computed value of `property`, or `None` for an unsupported property
/// name (checked before any flush, so an unsupported name never triggers
/// one). A host's own `computed_value` failure message can name the arena
/// index it failed on -- an implementation detail that must never be
/// observable from script -- so the exception thrown into script carries a
/// fixed message instead, while the harness-facing host failure keeps the
/// original, more specific one (the same shape `node.rs`'s `inner_html`
/// getter uses for its own host-failure path).
pub(crate) fn read_computed(
    context: &mut Context,
    index: usize,
    property: &str,
) -> JsResult<Option<String>> {
    if raikiri_style::ComputedProperty::from_name(property).is_none() {
        return Ok(None);
    }
    ensure_flushed(context)?;
    let value = with_state(context, |s| s.host.computed_value(index, property))?;
    value.map_err(|error| host_failure_with_message(context, error, "computed style lookup failed"))
}

/// `getPropertyValue`/an attribute accessor's shared read: the raw declared
/// value for an inline declaration, or the resolved value (`""` when
/// unsupported) for a computed one.
fn read_property_value(
    context: &mut Context,
    source: &StyleSource,
    name: &str,
) -> JsResult<String> {
    if source.computed {
        Ok(read_computed(context, source.index, name)?.unwrap_or_default())
    } else {
        read_declared(context, source, name)
    }
}

/// `NoModificationAllowedError` for a write attempted on a computed
/// (read-only) `CSSStyleDeclaration` (CSSOM's "readonly flag").
fn no_modification_allowed(context: &mut Context) -> JsError {
    throw_dom_exception(
        context,
        "NoModificationAllowedError",
        "computed style is read-only",
    )
}

/// `DOMString` conversion of an *optional* argument that defaults to `""`:
/// a genuinely missing trailing argument, or one explicitly passed as
/// `undefined` or `null` (`setProperty`'s `priority` is
/// `[LegacyNullToEmptyString]`), takes `""` directly; anything else runs
/// `ToString` as usual.
fn optional_string(args: &[JsValue], i: usize, context: &mut Context) -> JsResult<String> {
    match args.get(i) {
        None => Ok(String::new()),
        Some(v) if v.is_undefined() || v.is_null() => Ok(String::new()),
        Some(_) => dom_string(args, i, context),
    }
}

/// `DOMString` conversion of a `[LegacyNullToEmptyString]` argument (CSSOM:
/// `setProperty`'s `value`, `cssFloat`, and every generated camel/dashed/
/// webkit-cased attribute setter): an explicit `null` converts to `""`
/// directly; anything else -- including a missing argument or an explicit
/// `undefined` -- runs the ordinary `ToString` conversion via
/// [`dom_string`] as usual. Unlike [`optional_string`] (an *optional*
/// argument with a default), a required `[LegacyNullToEmptyString]`
/// argument does not also treat `undefined` as `""`: only `null` gets the
/// special conversion; `s.color = undefined` stores the literal string
/// `"undefined"`, the same as any other required `DOMString` argument.
fn legacy_null_to_empty_string(
    args: &[JsValue],
    i: usize,
    context: &mut Context,
) -> JsResult<String> {
    match args.get(i) {
        Some(v) if v.is_null() => Ok(String::new()),
        _ => dom_string(args, i, context),
    }
}

fn style_length(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let source = this_style(this, context)?;
    Ok(JsValue::from(source.length(context)? as u32))
}

fn style_item(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let source = this_style(this, context)?;
    let index = arg_unsigned_long(args, 0, context)?;
    let name = source.declared_name_at(index, context)?.unwrap_or_default();
    Ok(JsValue::from(JsString::from(name)))
}

/// `parentRule` for a declaration from a rule, or `null` for inline style.
fn style_parent_rule(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let source = this_style(this, context)?;
    match &source.rule {
        Some(slot) => super::stylesheet::parent_rule(context, slot),
        None => Ok(JsValue::null()),
    }
}

fn style_get_property_value(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let source = this_style(this, context)?;
    let name = dom_string(args, 0, context)?;
    let value = read_property_value(context, &source, &name)?;
    Ok(JsValue::from(JsString::from(value)))
}

fn style_get_property_priority(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let source = this_style(this, context)?;
    let name = ascii_lowercase_property_name(dom_string(args, 0, context)?);
    let priority = if source.computed {
        String::new()
    } else if let Some(lookup) = declaration_lookup_name(&name) {
        with_state(context, |s| {
            source.with_declarations(s, |declarations| {
                property_priority(declarations, &lookup).to_owned()
            })
        })?
    } else {
        String::new()
    };
    Ok(JsValue::from(JsString::from(priority)))
}

/// `setProperty(property, value, priority = "")` (CSSOM §6.7). `value` and
/// `priority` are both converted before either is inspected (WebIDL
/// converts every argument before an operation's own algorithm runs, so a
/// `priority` whose conversion throws must abort the call even when
/// `value` is empty) -- but the empty-`value` check itself still runs
/// *before* validating `priority`, so `setProperty(name, "", "important")`
/// removes the declaration rather than storing a lone `" !important"`. A
/// `priority` that is neither `""` nor an ASCII case-insensitive match for
/// `"important"` is spec-silent (return, no error, no write) rather than
/// rejected as an argument error.
///
/// A non-custom `property` outside
/// [`raikiri_style::property::supported_property_names`] makes the method
/// return without a write (CSSOM step 2.2); the name is ASCII-lowercased
/// per step 2.1 before that check, and custom names (`--`-prefixed) are
/// used exactly as given. Only the per-property accessors
/// (`s.marginTop = …`) stay scoped to the supported list, becoming ordinary
/// expandos otherwise.
///
/// A `value` with a trailing `!important` never becomes a priority here:
/// [`declaration_value`] reports it as invalid, so the declaration is left
/// untouched (the `!important` suffix only becomes a priority when parsing
/// a full block such as `cssText`). A whitespace-only `value` counts as
/// empty and removes the declaration.
fn style_set_property(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let source = this_style(this, context)?;
    if source.computed {
        return Err(no_modification_allowed(context));
    }
    let raw_name = dom_string(args, 0, context)?;
    let name = ascii_lowercase_property_name(raw_name);
    let trimmed_name = name.trim().to_owned();
    let value = legacy_null_to_empty_string(args, 1, context)?;
    let priority = optional_string(args, 2, context)?;
    let value_is_empty = value.trim().is_empty();
    if !value_is_empty && !priority.is_empty() && !priority.eq_ignore_ascii_case("important") {
        return Ok(JsValue::undefined());
    }
    if !trimmed_name.is_empty()
        && !trimmed_name.starts_with("--")
        && !is_known_name(&trimmed_name, source.is_page_rule(context)?)
    {
        return Ok(JsValue::undefined());
    }
    set_declaration(
        context,
        &source,
        &trimmed_name,
        &value,
        !priority.is_empty(),
    )?;
    Ok(JsValue::undefined())
}

fn style_remove_property(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let source = this_style(this, context)?;
    if source.computed {
        return Err(no_modification_allowed(context));
    }
    let name = ascii_lowercase_property_name(dom_string(args, 0, context)?);
    let previous = read_declared(context, &source, &name)?;
    write_declared(context, &source, &name, "", false)?;
    Ok(JsValue::from(JsString::from(previous)))
}

/// Serialize validated declarations, re-attaching `!important` when the
/// raw block carried it. Longhands that make up a whole shorthand are
/// written as that shorthand, where the first of them was (CSSOM "serialize
/// a CSS declaration block").
fn serialize_validated(declarations: &[ValidatedDeclaration]) -> String {
    let mut entries: Vec<(&str, String, bool)> = Vec::with_capacity(declarations.len());
    // Each shorthand is assembled once: `Some` once written, `None` when
    // its longhands do not make it up.
    let mut assembled: Vec<(&str, Option<(String, bool)>)> = Vec::new();
    for d in declarations {
        if let Some(shorthand) = shorthand::shorthand_of(&d.name) {
            let index = assembled
                .iter()
                .position(|(name, _)| *name == shorthand)
                .unwrap_or_else(|| {
                    let value = assembled_shorthand(declarations, shorthand);
                    entries.extend(
                        value
                            .clone()
                            .map(|(value, important)| (shorthand, value, important)),
                    );
                    assembled.push((shorthand, value));
                    assembled.len() - 1
                });
            if assembled[index].1.is_some() {
                continue;
            }
        }
        entries.push((d.name.as_str(), d.value.clone(), d.important));
    }
    serialize_declarations(
        entries
            .iter()
            .map(|(name, value, important)| (*name, value.as_str(), *important)),
    )
}

/// `cssText`, on getting: `""` for a computed declaration (CSSOM); the
/// validated inline declarations serialized otherwise (unsupported names
/// and unparseable values dropped, non-custom names lowercased, values in
/// canonical serialization, CSS-wide keywords lowercased).
fn style_css_text_get(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let source = this_style(this, context)?;
    if source.computed {
        return Ok(JsValue::from(JsString::from("")));
    }
    let text = with_state(context, |s| {
        source.with_declarations(s, serialize_validated)
    })?;
    Ok(JsValue::from(JsString::from(text)))
}

/// `cssText`, on setting (CSSOM): parse the given text as a declaration
/// block, dropping invalid declarations (empty or unsupported names,
/// empty or unparseable values), then replace the whole inline `style`
/// attribute with that validated serialization. Unlike
/// `setAttribute("style", …)` (which stores verbatim), an invalid
/// declaration here never reaches storage.
fn style_css_text_set(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let source = this_style(this, context)?;
    if source.computed {
        return Err(no_modification_allowed(context));
    }
    let text = dom_string(args, 0, context)?;
    let page = source.is_page_rule(context)?;
    let validated = serialize_validated(&validated_inline_declarations(Some(&text), page));
    if let Some(slot) = &source.rule {
        write_rule_body(context, slot, &validated)?;
    } else {
        with_state(context, |s| {
            s.host
                .document_mut()
                .set_element_inline_style(source.index, Some(validated.into()));
        })?;
        mark_dirty(context)?;
    }
    Ok(JsValue::undefined())
}

/// `cssFloat` (CSSOM `CSSStyleProperties`): a fixed alias for the `float`
/// property, kept separate from the generated per-property accessors
/// because `float` is a JavaScript reserved word in older engines --
/// `getPropertyValue`/`setProperty` with `"float"` as the property name
/// still works.
fn style_css_float_get(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let source = this_style(this, context)?;
    let value = read_property_value(context, &source, "float")?;
    Ok(JsValue::from(JsString::from(value)))
}

fn style_css_float_set(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let source = this_style(this, context)?;
    if source.computed {
        return Err(no_modification_allowed(context));
    }
    let value = legacy_null_to_empty_string(args, 0, context)?;
    set_declaration(context, &source, "float", &value, false)?;
    Ok(JsValue::undefined())
}

pub(crate) const CSS_STYLE_DECLARATION_MEMBERS: Members = Members {
    getters: &[("length", style_length), ("parentRule", style_parent_rule)],
    accessors: &[
        ("cssText", style_css_text_get, style_css_text_set),
        ("cssFloat", style_css_float_get, style_css_float_set),
    ],
    methods: &[
        ("item", 1, style_item),
        ("getPropertyValue", 1, style_get_property_value),
        ("getPropertyPriority", 1, style_get_property_priority),
        ("setProperty", 2, style_set_property),
        ("removeProperty", 1, style_remove_property),
    ],
};

/// CSSOM §6.7.1 "CSS property to IDL attribute": every `-` (U+002D)
/// triggers uppercasing the character right after it. `lowercase_first`
/// additionally drops `property`'s own first character before that loop
/// runs -- used only for the `-webkit-` prefix's lowercase-`w`
/// "webkit-cased attribute" (its ordinary, non-dropped camel-cased form
/// already yields the capital-`W` form, "Webkit...", for the same reason:
/// the leading `-` itself triggers uppercasing the `w` right after it).
fn css_property_to_idl_attribute(property: &str, lowercase_first: bool) -> String {
    let mut chars = property.chars();
    if lowercase_first {
        chars.next();
    }
    let mut output = String::with_capacity(property.len());
    let mut uppercase_next = false;
    for c in chars {
        if c == '-' {
            uppercase_next = true;
        } else if uppercase_next {
            output.push(c.to_ascii_uppercase());
            uppercase_next = false;
        } else {
            output.push(c);
        }
    }
    output
}

/// The CSSOM §6.7.1 attribute names generated for `property`: its dashed
/// form (`property` itself) always; its camel-cased form, only when that
/// differs from the dashed form (a property with no `-` camel-cases to
/// itself, so CSSOM does not generate a second, redundant attribute for
/// it); and, only when `property` begins with `-webkit-`, its
/// webkit-cased form too (the matching capital-`W` "Webkit..." form is
/// already produced by the camel-cased step above, applied to the leading
/// `-` itself).
fn attribute_names(property: &str) -> Vec<String> {
    let mut names = vec![property.to_owned()];
    let camel = css_property_to_idl_attribute(property, false);
    if camel != property {
        names.push(camel);
    }
    if property.starts_with("-webkit-") {
        names.push(css_property_to_idl_attribute(property, true));
    }
    names
}

/// One `property` attribute's getter/setter pair, named after `key` (the
/// attribute spelling it is about to be installed under).
fn property_accessor_pair(
    context: &mut Context,
    property: &'static str,
    key: &str,
) -> JsResult<(JsFunction, JsFunction)> {
    let getter = NativeFunction::from_copy_closure(move |this, _args, ctx| {
        let source = this_style(this, ctx)?;
        let value = read_property_value(ctx, &source, property)?;
        Ok(JsValue::from(JsString::from(value)))
    });
    let getter = closure_function(context, &format!("get {key}"), 0, getter)?;
    let setter = NativeFunction::from_copy_closure(move |this, args, ctx| {
        let source = this_style(this, ctx)?;
        if source.computed {
            return Err(no_modification_allowed(ctx));
        }
        let value = legacy_null_to_empty_string(args, 0, ctx)?;
        set_declaration(ctx, &source, property, &value, false)?;
        Ok(JsValue::undefined())
    });
    let setter = closure_function(context, &format!("set {key}"), 1, setter)?;
    Ok((getter, setter))
}

fn define_accessor(
    prototype: &JsObject,
    key: &str,
    getter: JsFunction,
    setter: JsFunction,
    context: &mut Context,
) -> JsResult<()> {
    let descriptor = PropertyDescriptor::builder()
        .get(getter)
        .set(setter)
        .enumerable(true)
        .configurable(true)
        .build();
    prototype.define_property_or_throw(JsString::from(key), descriptor, context)?;
    Ok(())
}

/// Define, on `prototype`, every dashed / camelCase / (for `-webkit-`
/// names) webkit-cased attribute CSSOM §6.7.1 generates for each of
/// [`raikiri_style::property::supported_property_names`]. `cssFloat` is
/// not generated by that algorithm -- it is its own fixed member, defined
/// through [`CSS_STYLE_DECLARATION_MEMBERS`] instead.
pub(crate) fn install_property_accessors(
    context: &mut Context,
    prototype: &JsObject,
) -> JsResult<()> {
    for &property in raikiri_style::property::supported_property_names() {
        for key in attribute_names(property) {
            let (getter, setter) = property_accessor_pair(context, property, &key)?;
            define_accessor(prototype, &key, getter, setter, context)?;
        }
    }
    Ok(())
}

fn style_object(
    context: &mut Context,
    index: usize,
    computed: bool,
    rule: Option<Rc<RuleSlot>>,
    parent_rule: Option<JsObject>,
) -> JsResult<JsObject> {
    let prototype = protos(context).css_style_declaration.clone();
    let owners = if rule.is_none() {
        vec![with_state(context, |state| state.node_record(index))?]
    } else {
        Vec::new()
    };
    indexed_object_with_retention(
        context,
        prototype,
        StyleSource {
            index,
            computed,
            rule,
            declarations: RefCell::new(None),
        },
        parent_rule.into_iter().collect(),
        owners,
    )
}

fn style(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = this_element(this, context)?;
    if let Some(existing) = with_state(context, |s| s.node_object(index, NodeObject::Style))? {
        return Ok(existing.into());
    }
    let object = style_object(context, index, false, None, None)?;
    with_state(context, |s| {
        s.set_node_object(index, NodeObject::Style, object.clone())
    })?;
    Ok(object.into())
}

fn style_set(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let declaration = style(this, &[], context)?;
    style_css_text_set(&declaration, args, context)
}

fn get_computed_style(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let index = arg_node(args, 0, context)?;
    let is_element = with_state(context, |s| {
        s.host.document().get_node(index).map(|n| n.kind()) == Some(NodeKind::Element)
    })?;
    if !is_element {
        return Err(JsNativeError::typ()
            .with_message("argument is not an Element")
            .into());
    }
    if let Some(existing) =
        with_state(context, |s| s.node_object(index, NodeObject::ComputedStyle))?
    {
        return Ok(existing.into());
    }
    let object = style_object(context, index, true, None, None)?;
    with_state(context, |s| {
        s.set_node_object(index, NodeObject::ComputedStyle, object.clone())
    })?;
    Ok(object.into())
}

/// The declaration object over the block of the rule (or margin rule)
/// `slot` points at.
pub(crate) fn rule_style_object(
    context: &mut Context,
    slot: Rc<RuleSlot>,
    parent: JsObject,
) -> JsResult<JsObject> {
    // A rule's declarations are found through `slot`, not an element.
    style_object(context, 0, false, Some(slot), Some(parent))
}

/// Defines on an `@page` rule's declaration object the attributes of its
/// descriptors (CSSOM §6.4.3,
/// `CSSPageDescriptors`): `size`, `pageOrientation` / `page-orientation`,
/// `marks`, and `bleed`. They are own properties so the shared
/// `CSSStyleDeclaration` prototype does not gain them.
pub(crate) fn install_page_descriptor_accessors(
    context: &mut Context,
    style: &JsObject,
) -> JsResult<()> {
    for descriptor in raikiri_style::PAGE_DESCRIPTOR_NAMES {
        for key in attribute_names(descriptor) {
            let (getter, setter) = property_accessor_pair(context, descriptor, &key)?;
            define_accessor(style, &key, getter, setter, context)?;
        }
    }
    Ok(())
}

fn css_supports(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let property = dom_string(args, 0, context)?;
    let value = dom_string(args, 1, context)?;
    let parsed = parse_property_value(&property, &value).is_some();
    let wide = css_wide_keyword(&value).is_some();
    Ok(JsValue::from(
        parsed || (wide && raikiri_style::property::is_supported_property_name(&property)),
    ))
}

pub(crate) const HTML_ELEMENT_MEMBERS: Members = Members {
    getters: &[],
    accessors: &[("style", style, style_set)],
    methods: &[],
};

/// `getComputedStyle` and the `CSS` namespace object.
pub(crate) fn install_globals(context: &mut Context) -> JsResult<()> {
    let attr = Attribute::WRITABLE | Attribute::CONFIGURABLE;
    let gcs = function(context, "getComputedStyle", 1, get_computed_style)?;
    context.register_global_property(js_string!("getComputedStyle"), gcs, attr)?;
    let supports = function(context, "supports", 2, css_supports)?;
    let css = ObjectInitializer::new(context)
        .property(js_string!("supports"), supports, attr)
        .build();
    context.register_global_property(js_string!("CSS"), css, attr)?;
    Ok(())
}

#[cfg(test)]
mod tests;
