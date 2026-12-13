//! Resolution of relative `url()` values against their stylesheet's URL.
//!
//! CSS Values 4 §4.5.1 resolves a relative URL in a stylesheet against the
//! stylesheet's own URL, so `url(bg.png)` in `/css/print.css` names
//! `/css/bg.png`. Computed values keep the authored text, and resource
//! loading later resolves what is still relative against the document base
//! URL. Rewriting the relative values of each stylesheet part to absolute
//! URLs when the part is created keeps that per-stylesheet base.

use std::borrow::Cow;

use cssparser::{ParseError, Parser, ParserInput, Token};
use url::Url;

/// Deepest block nesting whose URLs are rewritten. Each level costs a few
/// stack frames, so the bound keeps stack use fixed however deeply a
/// stylesheet nests. The style engine accepts at most 75 levels of rule
/// nesting and 75 of component values, so a URL nested deeper than this is
/// never used and its block is skipped as written.
const MAX_URL_BLOCK_DEPTH: usize = 256;

/// `source` with every relative `url()` resolved against `base`.
///
/// The URLs of `src()` and the bare `<string>` URLs of `image-set()` resolve
/// the same way. Absolute URLs, fragment-only references (`url(#id)`, which
/// name an element of the document) and empty URLs are left as written, as
/// is the `@namespace` prelude, whose URL is a name rather than a resource.
///
/// Resolving can make a URL as long as `base`, so a short relative URL grows
/// by up to the length of the base. `allowance` is the number of bytes the
/// rewritten text may grow by; each rewrite is charged against it before the
/// URL is copied into the output. When a URL does not fit, the allowance is
/// spent, [`Absolutized::overflow`] is set, and that URL and every relative
/// URL after it are emptied: left relative they would later resolve against
/// the document rather than this stylesheet, and could load another resource.
pub(crate) fn absolutize_urls<'s>(
    source: &'s str,
    base: &Url,
    allowance: &mut usize,
) -> Absolutized<'s> {
    let mut input = ParserInput::new(source);
    let mut parser = Parser::new(&mut input);
    let mut edits = Edits {
        base,
        list: Vec::new(),
        allowance,
        spent: 0,
        overflow: None,
        depth: 0,
    };
    collect(&mut parser, &mut edits, false);
    let overflow = edits.overflow;
    if edits.list.is_empty() {
        return Absolutized {
            text: Cow::Borrowed(source),
            overflow,
        };
    }
    let mut out = String::with_capacity(source.len());
    let mut cursor = 0;
    for (start, end, replacement) in edits.list {
        out.push_str(&source[cursor..start]);
        out.push_str(&replacement);
        cursor = end;
    }
    out.push_str(&source[cursor..]);
    Absolutized {
        text: Cow::Owned(out),
        overflow,
    }
}

/// The result of [`absolutize_urls`].
pub(crate) struct Absolutized<'s> {
    /// The stylesheet text with its relative URLs resolved or emptied.
    pub(crate) text: Cow<'s, str>,
    /// When a URL did not fit the allowance, the growth this call would have
    /// reached with it: the growth charged before it plus its own.
    pub(crate) overflow: Option<usize>,
}

/// The rewrites collected for one stylesheet and the growth they may add.
struct Edits<'a> {
    base: &'a Url,
    /// Byte range of the source and its replacement, in source order.
    list: Vec<(usize, usize, String)>,
    allowance: &'a mut usize,
    /// Growth charged by this call.
    spent: usize,
    /// Set once a rewrite did not fit `allowance`; see
    /// [`Absolutized::overflow`].
    overflow: Option<usize>,
    /// Number of blocks `collect` is inside.
    depth: usize,
}

impl Edits<'_> {
    /// Rewrite the relative URL `value` at `start..end`: `wrap` turns its
    /// absolute form, serialized as a CSS string, into the replacement, and
    /// `empty` replaces it once the allowance is spent.
    fn rewrite(
        &mut self,
        start: usize,
        end: usize,
        value: &str,
        wrap: impl FnOnce(String) -> String,
        empty: &str,
    ) {
        // The URL parser strips leading and trailing C0 controls and spaces.
        let value = value.trim_matches(|c: char| c <= ' ');
        if value.is_empty() || value.starts_with('#') || Url::parse(value).is_ok() {
            return;
        }
        if self.overflow.is_none() {
            let Some(string) = absolute_string(value, self.base) else {
                return;
            };
            let replacement = wrap(string);
            let growth = replacement.len().saturating_sub(end - start);
            if growth <= *self.allowance {
                *self.allowance -= growth;
                self.spent += growth;
                self.list.push((start, end, replacement));
                return;
            }
            self.overflow = Some(self.spent.saturating_add(growth));
            *self.allowance = 0;
        }
        self.list.push((start, end, empty.to_owned()));
    }
}

/// Collect the edits for the URLs in `parser`.
///
/// `in_image_set` is true directly inside `image-set()` or
/// `-webkit-image-set()`, whose bare `<string>` arguments are URLs
/// (CSS Images 4 §2.2).
fn collect(parser: &mut Parser<'_, '_>, edits: &mut Edits<'_>, in_image_set: bool) {
    let mut in_namespace = false;
    loop {
        let start = parser.position().byte_index();
        let Ok(token) = parser.next_including_whitespace_and_comments().cloned() else {
            break;
        };
        match token.clone() {
            Token::AtKeyword(name) => in_namespace = name.eq_ignore_ascii_case("namespace"),
            Token::Semicolon | Token::CurlyBracketBlock if in_namespace => {
                in_namespace = false;
                if matches!(token, Token::CurlyBracketBlock) {
                    nested(parser, edits, false);
                }
            }
            _ if in_namespace => skip_block(parser, &token),
            Token::UnquotedUrl(value) => {
                let end = parser.position().byte_index();
                push_url(edits, start, end, &value);
            }
            Token::QuotedString(value) if in_image_set => {
                let end = parser.position().byte_index();
                push_string(edits, start, end, &value);
            }
            Token::Function(name)
                if name.eq_ignore_ascii_case("url") || name.eq_ignore_ascii_case("src") =>
            {
                let Ok(argument) = parser.parse_nested_block(url_argument) else {
                    continue;
                };
                if name.eq_ignore_ascii_case("url") && !argument.has_modifiers {
                    let end = parser.position().byte_index();
                    push_url(edits, start, end, &argument.value);
                } else {
                    // Rewrite only the string so the function name and any
                    // `<url-modifier>`s stay as written.
                    push_string(edits, argument.start, argument.end, &argument.value);
                }
            }
            Token::Function(name) => {
                let image_set = name.eq_ignore_ascii_case("image-set")
                    || name.eq_ignore_ascii_case("-webkit-image-set");
                nested(parser, edits, image_set);
            }
            Token::ParenthesisBlock | Token::SquareBracketBlock | Token::CurlyBracketBlock => {
                nested(parser, edits, false)
            }
            _ => {}
        }
    }
}

/// The `<string>` argument of a `url()` or `src()` function.
struct UrlArgument {
    value: String,
    /// Byte range of the string token in the stylesheet source.
    start: usize,
    end: usize,
    has_modifiers: bool,
}

/// Parse `<string> <url-modifier>*`, the arguments of `url()` and `src()`
/// (CSS Values 4 §4.5), where a `<url-modifier>` is an `<ident>` or a
/// function.
fn url_argument<'i>(input: &mut Parser<'i, '_>) -> Result<UrlArgument, ParseError<'i, ()>> {
    input.skip_whitespace();
    let start = input.position().byte_index();
    let value = input.expect_string()?.as_ref().to_owned();
    let end = input.position().byte_index();
    let mut has_modifiers = false;
    while !input.is_exhausted() {
        has_modifiers = true;
        match input.next()? {
            Token::Ident(_) => {}
            Token::Function(_) => input.parse_nested_block(|modifier| {
                while modifier.next().is_ok() {}
                Ok(())
            })?,
            token => {
                let token = token.clone();
                return Err(input.new_unexpected_token_error(token));
            }
        }
    }
    Ok(UrlArgument {
        value,
        start,
        end,
        has_modifiers,
    })
}

/// Collect the edits inside the block `parser` has just returned, unless it
/// is nested deeper than [`MAX_URL_BLOCK_DEPTH`]: the block is then consumed
/// as written, without recursion.
fn nested(parser: &mut Parser<'_, '_>, edits: &mut Edits<'_>, in_image_set: bool) {
    if edits.depth >= MAX_URL_BLOCK_DEPTH {
        // Leaving a nested block skips the rest of it iteratively. The block
        // must be consumed here: left pending, it would be skipped inside the
        // next token, and an edit starting before that token would take the
        // block with it.
        let _ = parser.parse_nested_block(|_| Ok::<_, ParseError<'_, ()>>(()));
        return;
    }
    edits.depth += 1;
    let _ = parser.parse_nested_block(|input| {
        collect(input, edits, in_image_set);
        Ok::<_, ParseError<'_, ()>>(())
    });
    edits.depth -= 1;
}

/// Consume the contents of a block token without rewriting them.
fn skip_block(parser: &mut Parser<'_, '_>, token: &Token<'_>) {
    if matches!(
        token,
        Token::Function(_)
            | Token::ParenthesisBlock
            | Token::SquareBracketBlock
            | Token::CurlyBracketBlock
    ) {
        let _ = parser.parse_nested_block(|input| {
            while input.next_including_whitespace_and_comments().is_ok() {}
            Ok::<_, ParseError<'_, ()>>(())
        });
    }
}

/// Replace `start..end` with `url("<absolute>")`.
fn push_url(edits: &mut Edits<'_>, start: usize, end: usize, value: &str) {
    edits.rewrite(
        start,
        end,
        value,
        |string| format!("url({string})"),
        "url()",
    );
}

/// Replace the string token at `start..end` with `"<absolute>"`.
fn push_string(edits: &mut Edits<'_>, start: usize, end: usize, value: &str) {
    edits.rewrite(start, end, value, |string| string, "\"\"");
}

/// `value`, a relative URL, resolved against `base` and serialized as a CSS
/// string, or `None` when it does not resolve and is kept as written.
fn absolute_string(value: &str, base: &Url) -> Option<String> {
    let absolute = base.join(value).ok()?;
    let mut string = String::new();
    cssparser::serialize_string(absolute.as_str(), &mut string).ok()?;
    Some(string)
}

#[cfg(test)]
mod tests;
