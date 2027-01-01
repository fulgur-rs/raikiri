use super::*;

/// Lay `doc` out with the WPT fonts plus a Noto Sans subset as `Liga`.
fn lay_out_with_liga(doc: &mut Document, cascade: &raikiri_style::CascadeResult) {
    let fonts = raikiri_dom::build_wpt_font_collection(std::path::Path::new(FONT_DIR)).unwrap();
    fonts
        .register_face(
            include_bytes!("../../../tests/data/noto-sans-latin/NotoSans-LatinSubset.ttf").to_vec(),
            0,
            shodo::font::FontFaceDescriptor {
                family: "Liga".into(),
                ..Default::default()
            },
        )
        .unwrap();
    doc.set_font_collection(fonts);
    layout_single_page(doc, cascade, PageBox::A4).unwrap();
}

fn fixture(css: &str) -> (Document, raikiri_style::CascadeResult, usize) {
    let (mut doc, cascade, root) = paragraph(
        &format!(
            "font-family:Liga;line-height:40px;text-emphasis:dot;text-emphasis-color:rgb(255,0,0);white-space:pre;{css}"
        ),
        |doc, root| {
            doc.append_text(root, "a\u{301}\u{301}, ");
            let rtl = doc.append_element(
                Some(root),
                "span",
                Some("display:inline;direction:rtl;unicode-bidi:bidi-override"),
            );
            doc.append_text(rtl, "ffi");
            doc.append_text(root, " abc אבג \u{200b}\u{200d}\u{00ad} ");
            let ruby = doc.append_element(Some(root), "ruby", Some("display:ruby"));
            let base = doc.append_element(Some(ruby), "rb", Some("display:ruby-base"));
            doc.append_text(base, "ffi");
            let annotation =
                doc.append_element(Some(ruby), "rt", Some("display:ruby-text;font-size:5px"));
            doc.append_text(annotation, "bb");
        },
    );
    lay_out_with_liga(&mut doc, &cascade);
    (doc, cascade, root)
}

#[test]
fn horizontal_emphasis_paint_matches_the_previous_scan_with_complex_clusters() {
    let mut ligature = false;
    let mut multiple_glyphs = false;
    let mut excluded = false;
    let mut rtl = false;
    let mut annotation = false;
    for direction in ["ltr", "rtl"] {
        for side in ["over", "under"] {
            for shadow in ["none", "1px 2px rgb(0,0,255), 3px 4px rgb(0,255,0)"] {
                let (doc, cascade, root) = fixture(&format!(
                    "direction:{direction};text-emphasis-position:{side} right;text-shadow:{shadow}"
                ));
                for line in doc.get_node(root).unwrap().ifc_lines().unwrap() {
                    for fragment in line.fragments() {
                        let Fragment::GlyphRun(run) = fragment else {
                            continue;
                        };
                        rtl |= run.bidi_level() % 2 == 1;
                        for cluster in run.clusters() {
                            let slots = run.emphasis_slots(&cluster).count();
                            ligature |= slots > 1;
                            excluded |= slots == 0;
                            multiple_glyphs |= run
                                .glyphs()
                                .filter(|glyph| {
                                    cluster.text_range.contains(&(glyph.cluster as usize))
                                })
                                .count()
                                > 1;
                        }
                    }
                }
                let actual = painted(&doc, &cascade);
                let reference =
                    crate::emphasis::with_reference_horizontal(|| painted(&doc, &cascade));
                annotation |= actual.commands.iter().any(|command| matches!(command, RenderCommand::GlyphRun(run) if run.font_size == 5.0));
                let drawn = glyphs(&actual);
                assert!(drawn.iter().any(|glyph| glyph.3 == solid(255, 0, 0)));
                assert_eq!(drawn, glyphs(&reference), "{direction}/{side}/{shadow}");
            }
        }
    }
    assert!(ligature, "the fixture must shape a multi-slot ligature");
    assert!(
        multiple_glyphs,
        "the fixture must shape multiple glyphs in one cluster"
    );
    assert!(
        excluded,
        "the fixture must contain characters that take no mark"
    );
    assert!(rtl, "the fixture must shape an odd-level bidi run");
    assert!(annotation, "the fixture must paint the ruby annotation");
}

#[test]
fn horizontal_emphasis_does_not_place_marks_for_missing_input_glyphs() {
    let (mut doc, cascade, root) = paragraph("text-emphasis:dot", |doc, root| {
        doc.append_text(root, "a");
    });
    lay_out(&mut doc, &cascade);
    let line = &doc.get_node(root).unwrap().ifc_lines().unwrap()[0];
    let run = line
        .fragments()
        .find_map(|fragment| match fragment {
            Fragment::GlyphRun(run) => Some(run),
            _ => None,
        })
        .unwrap();
    assert!(run.emphasis_mark().is_some());
    let mut scene = Scene::new();
    crate::emphasis::draw_marks_in(
        &mut scene,
        &doc,
        &run,
        &[],
        (0.0, 0.0),
        &cascade.computed[root],
        peniko::Color::from_rgb8(255, 0, 0),
    );
    assert!(scene.commands.is_empty());
}

#[test]
fn horizontal_emphasis_marks_rest_their_em_box_on_the_edge() {
    // A mark rests on the edge by its em box, as a ruby annotation does.
    // Ahem sets the dot, which the primary face lacks: its em box is its
    // 16px ascent and 4px descent at the 20px mark size. Liga sets a string
    // mark of its own, whose em box (16px over and 5px under the baseline)
    // is shallower than the face's 21px ascent and 6px descent.
    for (style, side, edge) in [
        ("dot", "over", -4.0),
        ("dot", "under", 16.0),
        ("'X'", "over", -5.0),
        ("'X'", "under", 16.0),
    ] {
        let (mut doc, cascade, root) = paragraph(
            &format!(
                "font-family:Liga, Ahem;font-size:40px;line-height:80px;text-emphasis:{style};\
                 text-emphasis-position:{side} right"
            ),
            |doc, root| {
                doc.append_text(root, "X");
            },
        );
        lay_out_with_liga(&mut doc, &cascade);
        let line = &doc.get_node(root).unwrap().ifc_lines().unwrap()[0];
        let mark = line
            .fragments()
            .find_map(|fragment| match fragment {
                Fragment::GlyphRun(run) => run.emphasis_mark(),
                _ => None,
            })
            .unwrap();
        let offset = if mark.line_over {
            -mark.offset
        } else {
            mark.offset
        };
        let scene = painted(&doc, &cascade);
        let baseline = |size: f32| {
            scene
                .commands
                .iter()
                .find_map(|command| match command {
                    RenderCommand::GlyphRun(run) if run.font_size == size => {
                        Some(run.transform.translation().y + f64::from(run.glyphs[0].y))
                    }
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(
            baseline(20.0),
            baseline(40.0) + f64::from(offset) + edge,
            "{style} {side}"
        );
    }
}
