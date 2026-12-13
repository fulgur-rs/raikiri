//! Picture references taken out of a source before `usvg` reads it.
//!
//! `usvg` resolves the reference of an `<image>` or an `feImage` each time it
//! converts the element, and it decodes a `data:` URL before it asks for the
//! picture. A filter is converted once for every element that uses it, and a
//! `<use>` converts what it copies once per copy, so a document that repeats a
//! large `data:` picture through either would have the parser decode the same
//! payload once per copy: its size times the number of copies, which no limit
//! on the source bounds.
//!
//! [`take_out`] puts a short name in place of each such reference, and
//! [`resolver`] resolves each name once, the first time `usvg` asks for it,
//! and hands out the same answer for every copy after that. The work is then
//! bounded by the size of the source.
//!
//! The picture of an `feImage` is never asked for. Only the raster draws
//! filters, and it draws no pictures, so such a picture is left out as one
//! the source cannot find, the same as before. Asking would decode a payload
//! nobody draws, or send a URL to the source that the access of the document
//! never covered: only `<image>` references are checked against it.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use crate::{SvgError, XLINK_NAMESPACE};

/// How the name of a reference begins. `usvg` reads it as a URL, not as a
/// fragment or a `data:` URL, so it hands it to the string resolver as it is.
const NAME_PREFIX: &str = "raikiri-picture:";

/// `source` with every picture reference of an `<image>` or `feImage` that
/// is not a fragment replaced by a name, and the references by their names.
/// The references of `feImage` elements all share one name, for no reference.
///
/// Every such reference is replaced, so a name in what `usvg` reads always
/// comes from here: a document that writes a name itself has it replaced too.
/// Elements of every namespace are covered, a superset of those `usvg`
/// converts, and so are both `href` and `xlink:href`, whichever `usvg` keeps.
///
/// A stylesheet may select an element by its `href`, and `usvg` matches the
/// stylesheets against what it reads. When a stylesheet names `href`, the
/// matches are frozen first, with the same selector freezing as an exported
/// source, so they no longer depend on the references.
pub(crate) fn take_out(source: &str) -> Result<(Cow<'_, str>, References<'_>), SvgError> {
    let (named, references, selected) = name_references(source)?;
    if !selected {
        return Ok((named, references));
    }
    let (frozen, _) =
        crate::freeze_svg_stylesheet_selectors(source, &mut crate::SelectorFreezeBudget::new())?;
    let (named, references, _) = name_references(&frozen)?;
    Ok((
        Cow::Owned(named.into_owned()),
        references
            .into_iter()
            .map(|reference| reference.map(|reference| Cow::Owned(reference.into_owned())))
            .collect(),
    ))
}

/// What [`take_out`] makes of `source` as it is, and whether a stylesheet of
/// it names `href` when a reference was replaced.
fn name_references(source: &str) -> Result<(Cow<'_, str>, References<'_>, bool), SvgError> {
    // The elements have this in their names. No entity can supply a name,
    // since a document type other than the inert SVG 1.1 one is refused.
    if !source.contains("mage") {
        return Ok((Cow::Borrowed(source), Vec::new(), false));
    }
    let xml = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
    let mut names: HashMap<Option<&str>, usize> = HashMap::new();
    let mut references = Vec::new();
    let mut replaced = Vec::new();
    for node in xml
        .descendants()
        .filter(|node| matches!(node.tag_name().name(), "image" | "feImage"))
    {
        for attribute in node.attributes().filter(|attribute| {
            attribute.name() == "href"
                && attribute
                    .namespace()
                    .is_none_or(|namespace| namespace == XLINK_NAMESPACE)
        }) {
            let value = attribute.value();
            // Only the white space that `usvg` skips before a fragment.
            if value
                .trim_start_matches([' ', '\t', '\n', '\r'])
                .starts_with('#')
            {
                continue;
            }
            let range = attribute.range_value();
            let drawn = node.tag_name().name() == "image";
            let index = *names.entry(drawn.then_some(value)).or_insert_with(|| {
                // The value is borrowed from the source unless an entity or a
                // line break in it made the parser write it out anew.
                let written = &source[range.clone()];
                references.push(drawn.then(|| {
                    if written == value {
                        Cow::Borrowed(written)
                    } else {
                        Cow::Owned(value.to_owned())
                    }
                }));
                references.len() - 1
            });
            replaced.push((range, index));
        }
    }
    if replaced.is_empty() {
        return Ok((Cow::Borrowed(source), references, false));
    }
    let selected = xml.descendants().any(|node| {
        node.tag_name().name() == "style"
            && node
                .descendants()
                .filter_map(|text| text.text().filter(|_| text.is_text()))
                .any(|text| text.contains("href"))
    });
    // Attributes come in document order, element after element, so the
    // ranges are sorted and apart.
    let name = |index: usize| format!("{NAME_PREFIX}{index}");
    let length = replaced
        .iter()
        .fold(source.len(), |length, (range, index)| {
            length - range.len() + name(*index).len()
        });
    let mut output = String::with_capacity(length);
    let mut copied = 0;
    for (range, index) in replaced {
        output.push_str(&source[copied..range.start]);
        output.push_str(&name(index));
        copied = range.end;
    }
    output.push_str(&source[copied..]);
    Ok((Cow::Owned(output), references, selected))
}

/// The references a source named, by their names: `None` for the name that
/// stands for no reference.
pub(crate) type References<'a> = Vec<Option<Cow<'a, str>>>;

/// A resolver that answers a name from [`take_out`] as `inner` answers the
/// reference it stands for, asking `inner` once per name. The name for no
/// reference finds no picture, and `inner` is not asked.
///
/// A `data:` reference is decoded and its type read as `usvg` does, and
/// anything else goes to `inner` as written. A string that is not a name,
/// such as a fragment, goes to `inner` unchanged.
pub(crate) fn resolver<'a>(
    references: References<'a>,
    inner: usvg::ImageHrefResolver<'a>,
) -> usvg::ImageHrefResolver<'a> {
    let inner = Arc::new(inner);
    let answers: Vec<OnceLock<Option<usvg::ImageKind>>> =
        references.iter().map(|_| OnceLock::new()).collect();
    let data_inner = Arc::clone(&inner);
    usvg::ImageHrefResolver {
        resolve_data: Box::new(move |mime, data, options| {
            (data_inner.resolve_data)(mime, data, options)
        }),
        resolve_string: Box::new(move |href, options| {
            let Some(index) = href
                .strip_prefix(NAME_PREFIX)
                .and_then(|index| index.parse::<usize>().ok())
                .filter(|index| *index < references.len())
            else {
                return (inner.resolve_string)(href, options);
            };
            let reference = references[index].as_deref()?;
            answers[index]
                .get_or_init(|| resolve(&inner, reference, options))
                .clone()
        }),
    }
}

/// What `inner` answers for `href`, read as `usvg` reads it.
fn resolve(
    inner: &usvg::ImageHrefResolver<'_>,
    href: &str,
    options: &usvg::Options<'_>,
) -> Option<usvg::ImageKind> {
    let Ok(url) = data_url::DataUrl::process(href) else {
        return (inner.resolve_string)(href, options);
    };
    let (data, _) = url.decode_to_vec().ok()?;
    let mime = format!(
        "{}/{}",
        url.mime_type().type_.as_str(),
        url.mime_type().subtype.as_str()
    );
    (inner.resolve_data)(&mime, Arc::new(data), options)
}

#[cfg(test)]
mod tests;
