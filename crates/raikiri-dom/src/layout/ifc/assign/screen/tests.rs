use super::*;
use crate::layout::ifc::test_support::{Fixture, block_fixture_with_ahem};
use shodo::limits::Limits;
use std::collections::HashSet;

fn collect(
    paragraphs: usize,
    spans: usize,
    styles: usize,
    lang: usize,
    with_break: bool,
) -> ScreenPass {
    let mut ids = Vec::new();
    let f = block_fixture_with_ahem("", |doc, root| {
        doc.set_element_attribute(root, "lang", "z".repeat(lang))
            .unwrap();
        for n in 0..paragraphs {
            let css = format!("display:block;word-spacing:{}px", n % 2);
            let p = doc.append_element(Some(root), "p", Some(css.as_str()));
            ids.push(p);
            if with_break {
                doc.append_element(Some(p), "br", None::<&str>);
            }
            for i in 0..spans {
                let css = format!("letter-spacing:{}px;word-spacing:0", i % styles);
                let id = doc.append_element(Some(p), "span", Some(css.as_str()));
                doc.append_text(id, "x");
            }
        }
    });
    project(&f, ids)
}

fn project(f: &Fixture, ids: Vec<usize>) -> ScreenPass {
    let fonts = f.doc.font_collection().unwrap();
    let mut pass = ScreenParagraphs::default().begin(fonts, true).unwrap();
    let mut styles = super::super::TextStyles::default();
    for p in ids {
        if let Some(source) = super::super::SingleText::find(&f.doc, &f.cascade, p) {
            source
                .project(
                    &f.doc,
                    &f.cascade,
                    fonts,
                    &Limits::default(),
                    &mut styles,
                    Some(&mut pass),
                )
                .unwrap();
            continue;
        }
        super::super::project_ifc_builder_with(
            &f.doc,
            &f.cascade,
            p,
            fonts,
            &Limits::default(),
            &super::super::GeneratedCounters::default(),
            Some(&mut pass),
        )
        .unwrap();
    }
    pass
}

#[test]
fn screen_inline_records_leave_single_text_sharing_intact() {
    let mut ids = Vec::new();
    let f = block_fixture_with_ahem("", |doc, root| {
        doc.set_element_attribute(root, "lang", "z".repeat(8192))
            .unwrap();
        for n in 0..8 {
            let p = doc.append_element(Some(root), "p", Some("display:block"));
            ids.push(p);
            if n % 2 == 0 {
                doc.append_text(p, "short");
            } else {
                doc.set_element_attribute(p, "lang", "ja").unwrap();
                let span = doc.append_element(Some(p), "span", None::<&str>);
                doc.append_text(span, "other");
            }
        }
    });
    let pass = project(&f, ids);
    assert_eq!(pass.inputs.keys.len(), 8);
    let singles = pass
        .inputs
        .keys
        .iter()
        .step_by(2)
        .map(|input| {
            assert!(matches!(input.source, Source::Single(_)));
            assert_eq!(input.style.root.lang.as_ref().unwrap().len(), 8192);
            Arc::as_ptr(&input.style)
        })
        .collect::<HashSet<_>>();
    assert_eq!(singles.len(), 1);
}

#[test]
fn screen_inline_shares_alternating_styles_across_paragraphs() {
    let pass = collect(16, 8, 2, 1024, false);
    let mut roots = HashSet::new();
    let mut spans = HashSet::new();
    assert_eq!(pass.inputs.keys.len(), 16);
    for input in &pass.inputs.keys {
        roots.insert(Arc::as_ptr(&input.style));
        let Source::Inline(items) = &input.source else {
            panic!()
        };
        for item in items {
            if let Item::Open { style, .. } = item {
                assert_eq!(style.lang.as_ref().unwrap().len(), 1024);
                spans.insert(Arc::as_ptr(style));
            }
        }
    }
    assert_eq!(spans.len(), 2);
    assert_eq!(roots.len(), 2);
}

#[test]
fn screen_inline_skipped_roots_release_their_style_slots() {
    let mut ids = Vec::new();
    let fixture = block_fixture_with_ahem("", |doc, root| {
        let first = doc.append_element(Some(root), "p", Some("display:block"));
        ids.push(first);
        for n in 0..8 {
            let css = format!("letter-spacing:{n}px");
            let span = doc.append_element(Some(first), "span", Some(css.as_str()));
            doc.append_text(span, "x");
        }
        doc.append_element(Some(first), "br", None::<&str>);
        let next = doc.append_element(Some(root), "p", Some("display:block"));
        ids.push(next);
        let span = doc.append_element(Some(next), "span", Some("letter-spacing:10px"));
        doc.append_text(span, "y");
    });
    let next = ids[1];
    let pass = project(&fixture, ids);
    assert_eq!(pass.inputs.keys.len(), 1);
    assert_eq!(pass.inputs.keys[0].root, next);
    assert_eq!(pass.inline_styles.len(), 1);
}

#[test]
fn screen_inline_limits_only_apply_to_reuse() {
    assert_eq!(collect(1, 32, 8, 256, false).inputs.keys.len(), 1);
    assert!(collect(1, 33, 2, 256, false).inputs.keys.is_empty());
    assert!(collect(1, 10, 9, 256, false).inputs.keys.is_empty());
    assert!(collect(1, 2, 2, 8192, false).inputs.keys.is_empty());
    let skipped = collect(1, 32, 8, 256, true);
    assert!(skipped.inputs.keys.is_empty());
    assert!(skipped.inline_styles.is_empty());
    assert!(skipped.inline_roots.is_empty());
}
