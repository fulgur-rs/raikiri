use super::*;

#[test]
fn the_table_is_sorted_lowercase_and_holds_no_duplicates() {
    assert!(QUOTE_MARKS.windows(2).all(|pair| pair[0].0 < pair[1].0));
    assert!(
        QUOTE_MARKS
            .iter()
            .all(|(tag, _)| *tag == tag.to_ascii_lowercase())
    );
}

#[test]
fn a_tag_falls_back_one_subtag_at_a_time() {
    assert_eq!(quote_marks_for(Some("ja")), &["「", "」", "『", "』"]);
    assert_eq!(quote_marks_for(Some("fr")), &["«", "»", "«", "»"]);
    // A region with marks of its own wins over its language.
    assert_eq!(quote_marks_for(Some("fr-ch")), &["«", "»", "‹", "›"]);
    // Unknown regions and scripts fall back to the language.
    assert_eq!(quote_marks_for(Some("de-latn-de")), &["„", "“", "‚", "‘"]);
    assert_eq!(quote_marks_for(Some("ja-ja")), quote_marks_for(Some("ja")));
    // A script with marks of its own is listed with the language.
    assert_eq!(quote_marks_for(Some("zh-hant")), &["「", "」", "『", "』"]);
    assert_eq!(quote_marks_for(Some("zh")), &["“", "”", "‘", "’"]);
    // Traditional Chinese regions imply the script.
    for tag in ["zh-tw", "zh-hk", "zh-mo-x-private"] {
        assert_eq!(quote_marks_for(Some(tag))[0], "「", "{tag}");
    }
}

#[test]
fn locales_take_the_marks_of_their_cldr_parent() {
    // Norwegian Bokmål and Nynorsk inherit from Norwegian, and African
    // Portuguese from European Portuguese, not from their language subtag.
    assert_eq!(quote_marks_for(Some("nb"))[0], "«");
    assert_eq!(quote_marks_for(Some("nn-no"))[0], "«");
    assert_eq!(quote_marks_for(Some("pt-ao"))[0], "«");
    assert_eq!(quote_marks_for(Some("pt-br"))[0], "“");
}

#[test]
fn unknown_and_missing_languages_use_the_root_marks() {
    assert_eq!(quote_marks_for(None), &ROOT_QUOTE_MARKS);
    assert_eq!(quote_marks_for(Some("zz")), &ROOT_QUOTE_MARKS);
    assert_eq!(quote_marks_for(Some("en-us")), &ROOT_QUOTE_MARKS);
}

#[test]
fn an_element_is_quoted_in_its_parents_language() {
    let mut document = crate::Document::new();
    let root = document.root_index();
    let html = document.append_element(Some(root), "html", None::<&str>);
    document.set_element_attributes(html, vec![("lang".into(), "fr".into())]);
    let outer = document.append_element(Some(html), "q", None::<&str>);
    let inner = document.append_element(Some(outer), "q", None::<&str>);
    document.set_element_attributes(inner, vec![("lang".into(), "JA".into())]);
    let nested = document.append_element(Some(inner), "q", None::<&str>);
    assert_eq!(auto_quote_marks(&document, outer)[0], "«");
    // Its own `lang` does not change the marks around it...
    assert_eq!(auto_quote_marks(&document, inner)[0], "«");
    // ...but does for its children.
    assert_eq!(auto_quote_marks(&document, nested)[0], "「");
    assert_eq!(page_quote_marks(&document)[0], "«");
    // The document element is quoted in its own language.
    assert_eq!(auto_quote_marks(&document, html)[0], "«");
}

#[test]
fn page_content_without_a_document_element_uses_the_root_marks() {
    assert_eq!(page_quote_marks(&crate::Document::new()), &ROOT_QUOTE_MARKS);
}
