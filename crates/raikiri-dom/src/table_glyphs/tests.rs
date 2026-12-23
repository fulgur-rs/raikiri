use super::*;

use crate::TableGlyphRecorder;
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Debug, Default)]
struct TestStore(Mutex<HashMap<usize, Vec<u8>>>);

impl TableGlyphRecorder for TestStore {
    fn can_write(&self, id: usize, _len: usize) -> bool {
        !self.0.lock().unwrap().contains_key(&id)
    }

    fn write(&self, id: usize, bytes: &[u8]) {
        self.0.lock().unwrap().insert(id, bytes.to_vec());
    }
}

impl TestStore {
    fn read(&self, id: usize, text: &str) -> Option<MeasuredTableCell> {
        MeasuredTableCell::from_record(text, |buffer| {
            let entries = self.0.lock().unwrap();
            let Some(bytes) = entries.get(&id).filter(|entry| entry.len() == buffer.len()) else {
                return false;
            };
            buffer.copy_from_slice(bytes);
            true
        })
    }
}

fn test_fonts() -> shodo::font::FontCollection {
    crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap()
}

#[cfg(feature = "rendering-diagnostics")]
#[test]
fn rendering_diagnostics_counts_only_materialized_table_lines() {
    use crate::rendering_diagnostics::{LayoutWork, replace};
    use shodo::node::{NodeId, TextSource};

    let mut style = shodo::style::ParagraphStyle::default();
    style.root.font_families = vec![shodo::style::FontFamily::Named("Ahem".into())];
    let mut input = shodo::ParagraphBuilder::new(&style, &Default::default());
    input.push_text(
        TextSource::Dom {
            node: NodeId(1),
            offset: 0,
        },
        "123",
    );
    let paragraph = input
        .build(&mut shodo::LayoutContext::new(), &test_fonts())
        .unwrap();
    let store = TestStore::default();
    let mut cx = None;
    let previous = replace(Some(LayoutWork::default()));
    // The first request lacks shaping data. The last uses an existing record.
    for shaping in [
        None,
        Some(TableGlyphStyle::default()),
        Some(TableGlyphStyle::default()),
    ] {
        capture(
            &store,
            1,
            "123",
            &paragraph,
            &Default::default(),
            || shaping,
            &mut cx,
        );
    }
    let work = replace(previous).unwrap();
    assert!(store.read(1, "123").is_some());
    assert_eq!(work.line_calls, 1);
    assert_eq!(work.prebreak_calls, 0);
}

#[test]
fn measured_glyphs_match_projected_text_and_require_compatible_sample() {
    let mut document = crate::Document::new();
    let body = document.append_element(
        Some(0),
        "body",
        Some("display:block;font:10px Ahem;text-decoration:underline;color:maroon;text-shadow:1px 2px red"),
    );
    document.append_text(body, "123");
    let fonts = test_fonts();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    let page = raikiri_traits::PageBox::A4;
    crate::layout_single_page(&mut document, &cascade, page).unwrap();
    document
        .project_pages(
            &cascade,
            page,
            &[crate::PageSlice {
                page_index: 0,
                content_origin_y: 0.0,
                page_name: None,
            }],
            &[],
        )
        .unwrap();
    let store = TestStore::default();
    let paragraph = &document
        .get_node(body)
        .unwrap()
        .ifc
        .as_ref()
        .unwrap()
        .paragraph;
    let mut cx = None;
    let options = shodo::style::LineOptions::default();
    capture(
        &store,
        body,
        " 123 ",
        paragraph,
        &options,
        || Some(TableGlyphStyle::default()),
        &mut cx,
    );
    assert!(store.read(body, "123").is_none());
    let justify = shodo::style::LineOptions {
        text_align_last: shodo::style::TextAlignLast::Justify,
        ..options
    };
    capture(
        &store,
        body,
        "123",
        paragraph,
        &justify,
        || Some(TableGlyphStyle::default()),
        &mut cx,
    );
    assert!(store.read(body, "123").is_none());
    assert!(cx.is_none());
    capture(
        &store,
        body,
        "123",
        paragraph,
        &options,
        || Some(TableGlyphStyle::default()),
        &mut cx,
    );
    assert!(store.read(body, "124").is_none());
    let record = store.read(body, "123").unwrap();
    let mut sample = document.page_text_runs(&cascade, 0).pop().unwrap();
    let debug = format!("{sample:?}");
    assert!(debug.contains("TableGlyphInputs"));
    assert!(!debug.contains("ComputedValues"));
    let reference = sample.glyphs.clone();
    let width = sample.advance;
    let color = sample.color;
    let shadows = sample.shadows.clone();
    assert_eq!(shadows.len(), 1);
    let transform = Some(raikiri_traits::PaintTransform::translate(3.0, 7.0));
    sample.transform = transform;
    let target_origin = (17.125, 43.25);
    sample.origin = target_origin;
    assert!(!sample.decorations.is_empty());
    assert!(!record.apply(&mut sample, "123", width));
    sample.decorations.clear();
    sample.text = "abc";
    sample.glyphs.clear();
    assert!(!record.apply(&mut sample, "124", width));
    assert!(!record.apply(&mut sample, "123", width - 1.0));
    assert!(!record.apply(&mut sample, "123", f32::NAN));
    let face = sample.font.id;
    sample.font.id = FontId::from_blob_index(u64::MAX, 1);
    assert!(!record.apply(&mut sample, "123", width));
    sample.font.id = face;
    let size = sample.font_size;
    sample.font_size = size + 1.0;
    assert!(!record.apply(&mut sample, "123", width));
    sample.font_size = size;
    sample.variations.push(crate::FontVariation {
        tag: crate::Tag(*b"wght"),
        value: 550.0,
    });
    assert!(!record.apply(&mut sample, "123", width));
    sample.variations.clear();
    sample.synthesis.embolden = true;
    assert!(!record.apply(&mut sample, "123", width));
    sample.synthesis.embolden = false;
    sample.normalized_coords.push(1);
    assert!(!record.apply(&mut sample, "123", width));
    sample.normalized_coords.clear();
    sample.text_offset = 1;
    assert!(!record.apply(&mut sample, "123", width));
    sample.text_offset = 0;
    assert_eq!(sample.text, "abc");
    assert!(sample.glyphs.is_empty());
    assert!(record.apply(&mut sample, "123", width));
    assert_eq!(sample.text, "123");
    assert_eq!(sample.glyphs, reference);
    assert_eq!(sample.color, color);
    assert_eq!(sample.shadows, shadows);
    assert_eq!(sample.transform, transform);
    assert_eq!(sample.origin, target_origin);
}

#[test]
fn read_accepts_short_printable_ascii_and_japanese_text() {
    let store = TestStore::default();
    for (id, (text, readable)) in [
        ("", false),
        ("日", true),
        ("カレー42", true),
        ("か\u{3099}", false),
        ("漢\u{fe00}", false),
        ("日本語日本語日", false),
        ("a\tb", false),
        ("a\nb", false),
        ("01234567890123456789", true),
    ]
    .into_iter()
    .enumerate()
    {
        let mut record = vec![0; record_len(text)];
        record[28] = text.len() as u8;
        record[HEADER..HEADER + text.len()].copy_from_slice(text.as_bytes());
        store.write(id, &record);
        assert_eq!(store.read(id, text).is_some(), readable, "{text:?}");
    }
    assert!(store.read(0, "012345678901234567890").is_none());
}

#[test]
fn malformed_glyph_advances_decline_a_record() {
    let mut record = vec![0; record_len("x")];
    record[28] = 1;
    record[HEADER] = b'x';
    let start = HEADER + 5;
    for advance in [-1.0_f32, 1.0, f32::NAN, f32::INFINITY] {
        record[start..].copy_from_slice(&advance.to_le_bytes());
        assert!(decode(&record, "x").is_none());
        assert!(
            MeasuredTableCell::advance_from_record("x", |buffer| {
                buffer.copy_from_slice(&record);
                true
            })
            .is_none()
        );
    }
}

#[test]
fn capture_declines_paragraphs_that_need_full_line_projection() {
    use shodo::geometry::Direction;
    use shodo::node::{InlineEdges, NodeId, Sides, TextSource};
    use shodo::style::ParagraphStyle;

    let fonts = test_fonts();
    let store = TestStore::default();
    let mut cx = shodo::LayoutContext::new();
    let style = ParagraphStyle::default();
    let builder = |style: &ParagraphStyle| shodo::ParagraphBuilder::new(style, &Default::default());
    let source = TextSource::Dom {
        node: NodeId(1),
        offset: 0,
    };

    let empty = builder(&style).build(&mut cx, &fonts).unwrap();
    let result = empty.next_line(
        &mut cx,
        empty.start_token(),
        &Default::default(),
        &shodo::LineConstraint::new(100.0),
        &shodo::AtomicSizes::EMPTY,
    );
    assert!(matches!(result, shodo::LineResult::Done));
    capture_line(&store, 0, empty.text(), result, TableGlyphStyle::default());
    assert!(store.0.lock().unwrap().is_empty());

    let mut rtl = builder(&ParagraphStyle {
        direction: Direction::Rtl,
        ..style.clone()
    });
    rtl.push_text(source, "a");

    let mut boxed = builder(&style);
    let edges = InlineEdges {
        padding: Sides {
            inline_start: 4.0,
            ..Default::default()
        },
        ..Default::default()
    };
    boxed
        .open_inline(NodeId(2), &style.root, edges)
        .push_text(source, "a")
        .close_inline();

    let mut multi = builder(&style);
    multi.push_text(source, "a");
    let larger = shodo::style::InlineStyle {
        font_size: 32.0,
        ..style.root.clone()
    };
    multi
        .open_inline(NodeId(2), &larger, Default::default())
        .push_text(
            TextSource::Dom {
                node: NodeId(3),
                offset: 0,
            },
            "b",
        )
        .close_inline();

    let mut capture_cx = None;
    for (name, input) in [
        ("RTL", rtl),
        ("inline box", boxed),
        ("multiple runs", multi),
    ] {
        let paragraph = input.build(&mut cx, &fonts).unwrap();
        let text = paragraph.text();
        assert!(eligible_text(text), "{name}");
        capture(
            &store,
            0,
            text,
            &paragraph,
            &Default::default(),
            || Some(TableGlyphStyle::default()),
            &mut capture_cx,
        );
        assert!(store.read(0, text).is_none(), "{name}");
    }
}

#[test]
fn capture_stores_glyph_positions_relative_to_the_run() {
    use shodo::node::{NodeId, TextSource};
    use shodo::style::{LineOptions, ParagraphStyle, TextAlign, TextIndent};

    let fonts = test_fonts();
    let store = TestStore::default();
    let mut cx = shodo::LayoutContext::new();
    let mut capture_cx = None;
    let paragraph = |spacing, cx: &mut shodo::LayoutContext| {
        let mut style = ParagraphStyle::default();
        style.root.font_families = vec![shodo::style::FontFamily::Named("Ahem".into())];
        style.root.font_size = 10.25;
        style.root.letter_spacing = spacing;
        let mut input = shodo::ParagraphBuilder::new(&style, &Default::default());
        input.push_text(
            TextSource::Dom {
                node: NodeId(1),
                offset: 0,
            },
            "123",
        );
        input.build(cx, &fonts).unwrap()
    };
    let plain = paragraph(0.0, &mut cx);
    let options = [
        LineOptions::default(),
        LineOptions {
            text_align: TextAlign::Right,
            ..Default::default()
        },
        LineOptions {
            text_align: TextAlign::Center,
            ..Default::default()
        },
        LineOptions {
            text_indent: TextIndent {
                length: 4.375,
                ..Default::default()
            },
            ..Default::default()
        },
    ];
    for (id, options) in options.iter().enumerate() {
        capture(
            &store,
            id,
            "123",
            &plain,
            options,
            || Some(TableGlyphStyle::default()),
            &mut capture_cx,
        );
        let measured = store.read(id, "123").unwrap();
        let reference = store.read(0, "123").unwrap();
        assert_eq!(measured.glyphs, reference.glyphs);
        assert_eq!(measured.advance, 30.75);
    }

    let spaced = paragraph(1.5, &mut cx);
    capture(
        &store,
        4,
        "123",
        &spaced,
        &options[1],
        || Some(TableGlyphStyle::default()),
        &mut capture_cx,
    );
    assert!(store.read(4, "123").is_none());

    let negative = paragraph(-20.0, &mut cx);
    let result = negative.next_line(
        &mut cx,
        negative.start_token(),
        &options[0],
        &shodo::LineConstraint::new(100_000.0),
        &shodo::AtomicSizes::EMPTY,
    );
    let shodo::LineResult::Line(line) = result else {
        panic!("expected a line")
    };
    assert!(
        line.fragments()
            .any(|fragment| matches!(fragment, shodo::Fragment::GlyphRun(run)
        if run.glyphs().any(|glyph| glyph.advance < 0.0)))
    );

    capture(
        &store,
        9,
        "123",
        &negative,
        &options[0],
        || Some(TableGlyphStyle::default()),
        &mut capture_cx,
    );
    assert!(!store.0.lock().unwrap().contains_key(&9));

    let large_indent = LineOptions {
        text_indent: TextIndent {
            length: 1_000_000.0,
            ..Default::default()
        },
        ..Default::default()
    };
    capture(
        &store,
        5,
        "123",
        &plain,
        &large_indent,
        || Some(TableGlyphStyle::default()),
        &mut capture_cx,
    );
    assert!(store.read(5, "123").is_none());

    let mut unavailable_cx = None;
    capture(
        &store,
        0,
        "123",
        &plain,
        &options[0],
        || panic!("an unavailable recorder must skip style resolution"),
        &mut unavailable_cx,
    );
    assert!(unavailable_cx.is_none());
}

#[test]
fn apply_compares_shaping_inputs_from_the_measured_and_projected_cells() {
    let mut doc = crate::Document::new();
    let body = doc.append_element(Some(0), "body", Some("display:block;font:10px Ahem"));
    let mut add = |css| {
        let paragraph = doc.append_element(Some(body), "p", Some(&format!("display:block;{css}")));
        let text = doc.append_text(paragraph, "123");
        (paragraph, text)
    };
    let (measured, _) = add("word-spacing:2.5px;font-variant-numeric:tabular-nums");
    let foreign = add("word-spacing:2.5px;font-variant-numeric:tabular-nums");
    let explicit_features =
        add("word-spacing:2.5px;font-variant-numeric:tabular-nums;font-feature-settings:'kern' 0");
    let long_language = add("word-spacing:2.5px;font-variant-numeric:tabular-nums");
    let rows = [
        (long_language, false),
        (foreign, false),
        (
            add("word-spacing:25%;font-variant-numeric:tabular-nums"),
            true,
        ),
        (
            add("word-spacing:2px;font-variant-numeric:tabular-nums"),
            false,
        ),
        (
            add("word-spacing:2.5px;font-variant-numeric:proportional-nums"),
            false,
        ),
        (
            add("word-spacing:2.5px;letter-spacing:1px;font-variant-numeric:tabular-nums"),
            false,
        ),
        (explicit_features, false),
        (
            add("word-spacing:2.5px;font-variant-numeric:tabular-nums;font-variant-ligatures:none"),
            false,
        ),
    ];
    let split = doc.append_element(
        Some(body),
        "p",
        Some("display:block;word-spacing:2.5px;font-variant-numeric:tabular-nums"),
    );
    doc.append_text(split, "12");
    let span = doc.append_element(Some(split), "span", Some("color:red"));
    doc.append_text(span, "3");
    doc.set_element_attribute(body, "lang", "ja").unwrap();
    doc.set_element_attribute(foreign.0, "lang", "en").unwrap();
    doc.set_element_attribute(long_language.0, "lang", "zh-Hant-TW")
        .unwrap();
    doc.set_font_collection(test_fonts());
    let store = std::sync::Arc::new(TestStore::default());
    crate::layout::TableColumnMeasurements::default()
        .measure_window_with_recorder(&mut doc, store.clone());
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    let page = raikiri_traits::PageBox::A4;
    crate::layout_single_page(&mut doc, &cascade, page).unwrap();
    doc.project_pages(
        &cascade,
        page,
        &[crate::PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: None,
        }],
        &[],
    )
    .unwrap();

    assert!(store.read(explicit_features.0, "123").is_none());
    assert!(store.read(long_language.0, "123").is_none());
    let record = store.read(measured, "123").unwrap();
    let mut runs = doc.page_text_runs(&cascade, 0);
    let mut split_runs = runs
        .iter_mut()
        .filter(|run| run.line.root.0 == split as u64);
    let first = split_runs.next().unwrap();
    assert_eq!((first.text, first.text_offset), ("12", 0));
    assert!(!record.apply(first, "123", 1000.0));
    assert_eq!(first.text, "12");
    assert_eq!(split_runs.next().unwrap().text, "3");
    for ((_, text), compatible) in rows {
        let sample = runs
            .iter_mut()
            .find(|run| {
                run.source == crate::RunSource::Text(raikiri_traits::NodeId::new(text as u64))
            })
            .unwrap();
        assert_eq!(
            Some(record.shaping) == sample.table_glyph_style(),
            compatible,
            "measured {:?}, projected {:?}, sampled node {text}",
            record.shaping,
            sample.table_glyph_style()
        );
        let original = sample.glyphs.clone();
        assert!(record.advance < 1000.0 && sample.advance < 1000.0);
        assert_eq!(record.apply(sample, "123", 1000.0), compatible);
        assert_eq!(sample.glyphs, original);
    }
}

#[test]
fn shaping_language_preserves_bounded_tags_without_truncation() {
    let style = TableGlyphStyle::default();
    assert_eq!(style.with_language(None).unwrap(), style);
    let tag = style.with_language(Some("fil-Latn")).unwrap();
    assert_eq!(&tag.language, b"fil-Latn");
    for unsupported in ["", "en\0US", "en--US", "en US", "zh-Hant-TW"] {
        assert!(style.with_language(Some(unsupported)).is_none());
    }
}

#[test]
fn japanese_glyphs_keep_utf8_ranges_and_decline_font_fallback() {
    use shodo::node::{NodeId, TextSource};
    use shodo::style::{FontFamily, ParagraphStyle};

    let fonts = test_fonts();
    let mut style = ParagraphStyle::default();
    style.root.font_families = vec![
        FontFamily::Named("IcTestFullWidth".into()),
        FontFamily::Named("Ahem".into()),
    ];
    let store = TestStore::default();
    let mut cx = shodo::LayoutContext::new();
    for text in ["水水", "水A"] {
        let mut builder = shodo::ParagraphBuilder::new(&style, &Default::default());
        builder.push_text(
            TextSource::Dom {
                node: NodeId(1),
                offset: 0,
            },
            text,
        );
        let paragraph = builder.build(&mut cx, &fonts).unwrap();
        capture(
            &store,
            text.len(),
            text,
            &paragraph,
            &Default::default(),
            || Some(TableGlyphStyle::default()),
            &mut None,
        );
    }
    let record = store.read(6, "水水").unwrap();
    assert_eq!(
        record
            .glyphs
            .iter()
            .map(|g| g.text_range.clone())
            .collect::<Vec<_>>(),
        [0..3, 3..6]
    );
    assert!(store.read(4, "水A").is_none());
}
