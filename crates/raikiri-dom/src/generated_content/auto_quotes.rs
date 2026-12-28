//! Quotation marks for `quotes: auto` by content language, from the CLDR
//! `delimiters` data (Unicode CLDR, `quotationStart`, `quotationEnd`,
//! `alternateQuotationStart`, `alternateQuotationEnd`).
//!
//! A tag is looked up by dropping its last subtag until a listed tag
//! matches, and a language not listed uses the root marks. Only locales that
//! this lookup would otherwise resolve to other marks are listed, keyed by
//! lowercase BCP 47 tag, so every CLDR locale resolves to its own marks.
//!
//! The table is derived from Unicode CLDR 49 data (the `cldr-misc-full`
//! `delimiters` and `cldr-core` `availableLocales` and `parentLocales`
//! files of the `cldr-json` 49.0.0 release), under the Unicode License v3
//! (see `LICENSE-UNICODE` in this directory). Every lookup goes through
//! `quote_marks_for`, so the table can be replaced by another source of
//! locale data without touching its callers.

/// Outer open, outer close, inner open and inner close marks.
pub(crate) type QuoteMarks = [&'static str; 4];

/// The root locale's marks, for languages CLDR does not list.
const ROOT_QUOTE_MARKS: QuoteMarks = ["\u{201C}", "\u{201D}", "\u{2018}", "\u{2019}"];

/// Listed locales, sorted by tag.
static QUOTE_MARKS: &[(&str, QuoteMarks)] = &[
    ("ady", ["\u{AB}", "\u{BB}", "\u{2018}", "\u{2019}"]),
    ("agq", ["\u{201E}", "\u{201D}", "\u{201A}", "\u{2019}"]),
    ("am", ["\u{AB}", "\u{BB}", "\u{2039}", "\u{203A}"]),
    ("ar", ["\u{201D}", "\u{201C}", "\u{2019}", "\u{2018}"]),
    ("ast", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("az-cyrl", ["\u{AB}", "\u{BB}", "\u{2039}", "\u{203A}"]),
    ("bas", ["\u{AB}", "\u{BB}", "\u{201E}", "\u{201C}"]),
    ("be", ["\u{AB}", "\u{BB}", "\u{201E}", "\u{201C}"]),
    ("bg", ["\u{201E}", "\u{201C}", "\u{201E}", "\u{201C}"]),
    ("blo", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("bm", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("br", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("bs", ["\u{201E}", "\u{201D}", "\u{2018}", "\u{2019}"]),
    ("bs-cyrl", ["\u{201E}", "\u{201C}", "\u{201A}", "\u{2018}"]),
    ("bua", ["\u{AB}", "\u{BB}", "\u{201E}", "\u{201C}"]),
    ("ca", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("cs", ["\u{201E}", "\u{201C}", "\u{201A}", "\u{2018}"]),
    ("cv", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("de", ["\u{201E}", "\u{201C}", "\u{201A}", "\u{2018}"]),
    ("dsb", ["\u{201E}", "\u{201C}", "\u{201A}", "\u{2018}"]),
    ("dua", ["\u{AB}", "\u{BB}", "\u{2018}", "\u{2019}"]),
    ("dyo", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("el", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("el-polyton", ["\u{AB}", "\u{BB}", "\u{2018}", "\u{2019}"]),
    ("eo", ["\u{201C}", "\u{201D}", "\u{AB}", "\u{BB}"]),
    ("es-us", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("et", ["\u{201E}", "\u{201C}", "\u{201A}", "\u{2018}"]),
    ("eu", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("ewo", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("fa", ["\u{AB}", "\u{BB}", "\u{2039}", "\u{203A}"]),
    ("ff", ["\u{201E}", "\u{201D}", "\u{201A}", "\u{2019}"]),
    ("ff-adlm", ["\u{201C}", "\u{201D}", "\u{2018}", "\u{2019}"]),
    ("fi", ["\u{201D}", "\u{201D}", "\u{2019}", "\u{2019}"]),
    ("fr", ["\u{AB}", "\u{BB}", "\u{AB}", "\u{BB}"]),
    ("fr-ca", ["\u{AB}", "\u{BB}", "\u{201D}", "\u{201C}"]),
    ("fr-ch", ["\u{AB}", "\u{BB}", "\u{2039}", "\u{203A}"]),
    ("fur", ["\u{2018}", "\u{2019}", "\u{201C}", "\u{201D}"]),
    ("gsw", ["\u{AB}", "\u{BB}", "\u{2039}", "\u{203A}"]),
    ("he", ["\u{201D}", "\u{201D}", "\u{2019}", "\u{2019}"]),
    ("hr", ["\u{201E}", "\u{201C}", "\u{201A}", "\u{2018}"]),
    ("hsb", ["\u{201E}", "\u{201C}", "\u{201A}", "\u{2018}"]),
    ("hu", ["\u{201E}", "\u{201D}", "\u{BB}", "\u{AB}"]),
    ("hy", ["\u{AB}", "\u{BB}", "\u{AB}", "\u{BB}"]),
    ("ia", ["\u{2018}", "\u{2019}", "\u{201C}", "\u{201D}"]),
    ("ie", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("is", ["\u{201E}", "\u{201C}", "\u{201A}", "\u{2018}"]),
    ("it", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("ja", ["\u{300C}", "\u{300D}", "\u{300E}", "\u{300F}"]),
    ("jgo", ["\u{AB}", "\u{BB}", "\u{2039}", "\u{203A}"]),
    ("ka", ["\u{201E}", "\u{201C}", "\u{AB}", "\u{BB}"]),
    ("kab", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("kbd", ["\u{AB}", "\u{BB}", "\u{2018}", "\u{2019}"]),
    ("kk", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("kk-arab", ["\u{BB}", "\u{AB}", "\u{203A}", "\u{2039}"]),
    ("kkj", ["\u{AB}", "\u{BB}", "\u{2039}", "\u{203A}"]),
    ("ksf", ["\u{AB}", "\u{BB}", "\u{2018}", "\u{2019}"]),
    ("ksh", ["\u{201E}", "\u{201C}", "\u{201A}", "\u{2018}"]),
    ("ky", ["\u{AB}", "\u{BB}", "\u{201E}", "\u{201C}"]),
    ("lag", ["\u{201D}", "\u{201D}", "\u{2019}", "\u{2019}"]),
    ("lb", ["\u{201E}", "\u{201C}", "\u{201A}", "\u{2018}"]),
    ("lij", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("lld", ["\u{201D}", "\u{201C}", "\u{2019}", "\u{2018}"]),
    ("lt", ["\u{201E}", "\u{201C}", "\u{201E}", "\u{201C}"]),
    ("luy", ["\u{201E}", "\u{201C}", "\u{201A}", "\u{2018}"]),
    ("mg", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("mk", ["\u{201E}", "\u{201C}", "\u{201A}", "\u{2018}"]),
    ("mua", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("mzn", ["\u{AB}", "\u{BB}", "\u{2039}", "\u{203A}"]),
    ("nb", ["\u{AB}", "\u{BB}", "\u{2018}", "\u{2019}"]),
    ("nds", ["\u{201E}", "\u{201C}", "\u{201A}", "\u{2018}"]),
    ("nl", ["\u{2018}", "\u{2019}", "\u{2018}", "\u{2019}"]),
    ("nmg", ["\u{201E}", "\u{201D}", "\u{AB}", "\u{BB}"]),
    ("nn", ["\u{AB}", "\u{BB}", "\u{2018}", "\u{2019}"]),
    ("nnh", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("no", ["\u{AB}", "\u{BB}", "\u{2018}", "\u{2019}"]),
    ("oc", ["\u{AB}", "\u{BB}", "\u{AB}", "\u{BB}"]),
    ("os", ["\u{AB}", "\u{BB}", "\u{201E}", "\u{201C}"]),
    ("pl", ["\u{201E}", "\u{201D}", "\u{AB}", "\u{BB}"]),
    ("pms", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("prg", ["\u{201E}", "\u{201C}", "\u{201E}", "\u{201C}"]),
    ("pt-ao", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("pt-ch", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("pt-cv", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("pt-gq", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("pt-gw", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("pt-lu", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("pt-mo", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("pt-mz", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("pt-pt", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("pt-st", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("pt-tl", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("rm", ["\u{AB}", "\u{BB}", "\u{2039}", "\u{203A}"]),
    ("rn", ["\u{201D}", "\u{201D}", "\u{2019}", "\u{2019}"]),
    ("ro", ["\u{201E}", "\u{201D}", "\u{AB}", "\u{BB}"]),
    ("ru", ["\u{AB}", "\u{BB}", "\u{201E}", "\u{201C}"]),
    ("rw", ["\u{AB}", "\u{BB}", "\u{2018}", "\u{2019}"]),
    ("sah", ["\u{AB}", "\u{BB}", "\u{201E}", "\u{201C}"]),
    ("sc", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("se", ["\u{201D}", "\u{201D}", "\u{2019}", "\u{2019}"]),
    ("sg", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("shi", ["\u{AB}", "\u{BB}", "\u{201E}", "\u{201D}"]),
    ("sk", ["\u{201E}", "\u{201C}", "\u{201A}", "\u{2018}"]),
    ("sl", ["\u{201E}", "\u{201C}", "\u{201A}", "\u{2018}"]),
    ("sn", ["\u{201D}", "\u{201D}", "\u{2019}", "\u{2019}"]),
    ("sr", ["\u{201E}", "\u{201D}", "\u{2019}", "\u{2019}"]),
    ("st", ["\u{201C}", "\u{2019}", "\u{201C}", "\u{201D}"]),
    ("sv", ["\u{201D}", "\u{201D}", "\u{2019}", "\u{2019}"]),
    ("syr", ["\u{201D}", "\u{201C}", "\u{2019}", "\u{2018}"]),
    ("szl", ["\u{201E}", "\u{201D}", "\u{BB}", "\u{AB}"]),
    ("ti", ["\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}"]),
    ("ti-er", ["\u{2018}", "\u{2019}", "\u{201C}", "\u{201D}"]),
    ("tk", ["\u{201C}", "\u{201D}", "\u{201C}", "\u{201D}"]),
    ("tn", ["\u{201C}", "\u{201D}", "\u{201C}", "\u{201D}"]),
    ("tyv", ["\u{AB}", "\u{BB}", "\u{201E}", "\u{201C}"]),
    ("ug", ["\u{BB}", "\u{AB}", "\u{203A}", "\u{2039}"]),
    ("uk", ["\u{AB}", "\u{BB}", "\u{201E}", "\u{201C}"]),
    ("ur", ["\u{201D}", "\u{201C}", "\u{2019}", "\u{2018}"]),
    ("uz", ["\u{201C}", "\u{201D}", "\u{2019}", "\u{2018}"]),
    ("uz-arab", ["\u{201C}", "\u{201D}", "\u{2018}", "\u{2019}"]),
    ("uz-cyrl", ["\u{201C}", "\u{201D}", "\u{2018}", "\u{2019}"]),
    ("wae", ["\u{AB}", "\u{BB}", "\u{2039}", "\u{203A}"]),
    ("yav", ["\u{AB}", "\u{BB}", "\u{AB}", "\u{BB}"]),
    ("yi", ["\u{201D}", "\u{201D}", "\u{2019}", "\u{2019}"]),
    ("yue", ["\u{300C}", "\u{300D}", "\u{300E}", "\u{300F}"]),
    ("zgh", ["\u{AB}", "\u{BB}", "\u{201E}", "\u{201D}"]),
    ("zh-hant", ["\u{300C}", "\u{300D}", "\u{300E}", "\u{300F}"]),
];

/// The marks `quotes: auto` uses for the quotes of `element`'s generated
/// content: those of the content language of its parent, or of the element
/// itself when it has none. Quotes take the language of the text around
/// them, so a `q` with a `lang` of its own is quoted in its parent's
/// language.
pub(crate) fn auto_quote_marks(document: &crate::Document, element: usize) -> &'static QuoteMarks {
    // The document node has no language: the document element speaks for
    // itself.
    let parent = document
        .inclusive_ancestors(element)
        .nth(1)
        .filter(|&parent| {
            document
                .get_node(parent)
                .is_some_and(|node| node.tag_name().is_some())
        })
        .unwrap_or(element);
    quote_marks_for(crate::layout::ifc::projection::language_of(document, parent).as_deref())
}

/// The marks `quotes: auto` uses for page-margin content, which is outside
/// the document's text: those of the document element's language.
pub(crate) fn page_quote_marks(document: &crate::Document) -> &'static QuoteMarks {
    let language = document
        .document_element_index()
        .and_then(|root| crate::layout::ifc::projection::language_of(document, root));
    quote_marks_for(language.as_deref())
}

/// The marks for the lowercase language tag `language`: the longest listed
/// prefix of whole subtags, or the root marks. Chinese tagged only by a
/// region that writes Traditional Chinese takes that script first, as CLDR's
/// likely subtags give it.
pub(super) fn quote_marks_for(language: Option<&str>) -> &'static QuoteMarks {
    let language = language.unwrap_or_default();
    let traditional = matches!(language, "zh-tw" | "zh-hk" | "zh-mo")
        || ["zh-tw-", "zh-hk-", "zh-mo-"]
            .iter()
            .any(|prefix| language.starts_with(prefix));
    let mut tag = if traditional { "zh-hant" } else { language };
    while !tag.is_empty() {
        if let Ok(index) = QUOTE_MARKS.binary_search_by(|(key, _)| (*key).cmp(tag)) {
            return &QUOTE_MARKS[index].1;
        }
        tag = tag.rsplit_once('-').map_or("", |(head, _)| head);
    }
    &ROOT_QUOTE_MARKS
}

#[cfg(test)]
mod tests;
