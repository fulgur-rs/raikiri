use super::*;

fn parse_one(source: &str) -> Option<FontFaceRule> {
    let mut rules = parse_font_face_rules(source);
    assert!(
        rules.len() <= 1,
        "test helper expects ≤1 rule, got {}",
        rules.len()
    );
    rules.pop()
}

#[test]
fn ahem_shape_parses() {
    // The exact shape of target/wpt/fonts/ahem.css.
    let rule = parse_one("@font-face { font-family: 'Ahem'; src: url('/fonts/Ahem.ttf'); }")
        .expect("Ahem-shaped rule must parse");
    assert_eq!(rule.family.as_str(), "Ahem");
    assert_eq!(
        rule.src,
        vec![FontFaceSource::Url {
            url: SmolStr::new("/fonts/Ahem.ttf"),
            format: None,
        }]
    );
    assert_eq!(rule.style, FontFaceStyle::Normal);
    assert_eq!(rule.display, FontFaceDisplay::Auto);
    assert!(rule.unicode_range.is_empty());
}

#[test]
fn local_source_parses() {
    let rule = parse_one("@font-face { font-family: Foo; src: local(Times New Roman); }")
        .expect("local() rule must parse");
    assert_eq!(
        rule.src,
        vec![FontFaceSource::Local(SmolStr::new("Times New Roman"))]
    );
}

#[test]
fn multiple_sources_keep_order_with_format_hint() {
    let rule = parse_one(
            "@font-face { font-family: Foo; src: local(\"Foo\"), url(foo.woff2) format(\"woff2\"), url(foo.ttf) format(\"truetype\"); }",
        )
        .expect("multi-source rule must parse");
    assert_eq!(
        rule.src,
        vec![
            FontFaceSource::Local(SmolStr::new("Foo")),
            FontFaceSource::Url {
                url: SmolStr::new("foo.woff2"),
                format: Some(SmolStr::new("woff2")),
            },
            FontFaceSource::Url {
                url: SmolStr::new("foo.ttf"),
                format: Some(SmolStr::new("truetype")),
            },
        ]
    );
}

#[test]
fn tech_hint_is_consumed_not_stored() {
    let rule = parse_one("@font-face { font-family: Foo; src: url(foo.ttf) tech(color-COLRv1); }")
        .expect("tech() must not poison the component");
    assert_eq!(
        rule.src,
        vec![FontFaceSource::Url {
            url: SmolStr::new("foo.ttf"),
            format: None,
        }]
    );
}

#[test]
fn invalid_component_does_not_kill_siblings() {
    let rule = parse_one("@font-face { font-family: Foo; src: bogus-function(1), url(good.ttf); }")
        .expect("rule with one bad component must survive");
    assert_eq!(
        rule.src,
        vec![FontFaceSource::Url {
            url: SmolStr::new("good.ttf"),
            format: None,
        }]
    );
}

#[test]
fn missing_family_or_src_is_invalid() {
    assert!(
        parse_one("@font-face { src: url(a.ttf); }").is_none(),
        "missing font-family must drop the rule"
    );
    assert!(
        parse_one("@font-face { font-family: Foo; }").is_none(),
        "missing src must drop the rule"
    );
    assert!(
        parse_one("@font-face { font-family: ''; src: url(a.ttf); }").is_none(),
        "empty font-family must drop the rule"
    );
    assert!(
        parse_one("@font-face { font-family: Foo; src: bogus(1); }").is_none(),
        "all-invalid src must drop the rule"
    );
}

#[test]
fn statement_form_without_block_is_dropped() {
    assert!(
        parse_one("@font-face;").is_none(),
        "block-less @font-face defines no descriptors"
    );
}

#[test]
fn non_font_face_rules_are_ignored() {
    let rules = parse_font_face_rules(
        "p { color: red; } @media print { p { color: black; } } @page { size: A4; }",
    );
    assert!(rules.is_empty());
}

#[test]
fn prelude_content_invalidates_rule() {
    assert!(
        parse_one("@font-face Foo { font-family: Foo; src: url(a.ttf); }").is_none(),
        "@font-face takes no prelude"
    );
}

#[test]
fn later_descriptors_win() {
    let rule = parse_one(
            "@font-face { font-family: A; font-family: B; src: url(a.ttf); font-style: normal; font-style: italic; font-display: block; font-display: swap; }",
        )
        .expect("rule must parse");
    assert_eq!(rule.family.as_str(), "B");
    assert_eq!(rule.style, FontFaceStyle::Italic);
    assert_eq!(rule.display, FontFaceDisplay::Swap);
}

#[test]
fn weight_forms() {
    let number = parse_one("@font-face { font-family: F; src: url(a.ttf); font-weight: 700; }")
        .expect("number weight must parse");
    assert_eq!(number.weight, FontFaceWeight::Number(700.0));
    let range = parse_one("@font-face { font-family: F; src: url(a.ttf); font-weight: 100 900; }")
        .expect("range weight must parse");
    assert_eq!(range.weight, FontFaceWeight::Range(100.0, 900.0));
    let fallback = parse_one("@font-face { font-family: F; src: url(a.ttf); font-weight: 0; }")
        .expect("out-of-range weight drops the declaration, not the rule");
    assert_eq!(
        fallback.weight,
        FontFaceWeight::Normal,
        "dropped font-weight declaration leaves the default"
    );
}

#[test]
fn unicode_range_parses() {
    let rule = parse_one(
        "@font-face { font-family: F; src: url(a.ttf); unicode-range: U+0025-00FF, U+4??; }",
    )
    .expect("unicode-range must parse");
    assert_eq!(rule.unicode_range, vec![(0x25, 0xFF), (0x400, 0x4FF)]);
}

#[test]
fn registry_origin_precedence() {
    let mut registry = FontFaceRegistry::new();
    let author = FontFaceRule {
        family: SmolStr::new("F"),
        src: vec![FontFaceSource::Url {
            url: SmolStr::new("author.ttf"),
            format: None,
        }],
        style: FontFaceStyle::Normal,
        weight: FontFaceWeight::Normal,
        stretch: FontFaceStretch(SmolStr::new("normal")),
        unicode_range: Vec::new(),
        display: FontFaceDisplay::Auto,
        ascent_override: None,
        descent_override: None,
        line_gap_override: None,
    };
    let mut ua = author.clone();
    ua.src = vec![FontFaceSource::Url {
        url: SmolStr::new("ua.ttf"),
        format: None,
    }];
    registry.insert_with_origin(ua, Origin::UserAgent);
    registry.insert_with_origin(author, Origin::Author);
    assert_eq!(
        registry.get("F").expect("must exist").src,
        vec![FontFaceSource::Url {
            url: SmolStr::new("author.ttf"),
            format: None,
        }]
    );
    // A later UserAgent rule must not clobber the Author entry.
    let mut ua2 = FontFaceRule::new(SmolStr::new("F"));
    ua2.src = vec![FontFaceSource::Url {
        url: SmolStr::new("ua2.ttf"),
        format: None,
    }];
    registry.insert_with_origin(ua2, Origin::UserAgent);
    assert_eq!(
        registry.get("F").expect("must exist").src[0],
        FontFaceSource::Url {
            url: SmolStr::new("author.ttf"),
            format: None,
        }
    );
}

#[test]
fn registry_drops_invalid_on_insert() {
    let mut registry = FontFaceRegistry::new();
    registry.insert(FontFaceRule::new(SmolStr::new("Empty")));
    assert!(registry.is_empty());
}

#[test]
fn unknown_descriptors_are_dropped() {
    let rule = parse_one(
        "@font-face { font-family: F; src: url(a.ttf); size-adjust: 90%; font-feature-settings: 'liga' 0; }",
    )
    .expect("unknown descriptors must not kill the rule");
    assert_eq!(rule.family.as_str(), "F");
    assert_eq!(rule.src.len(), 1);
}

#[test]
fn metric_overrides_parse_as_fractions_of_the_font_size() {
    let rule = parse_one(
        "@font-face { font-family: F; src: url(a.ttf); ascent-override: 80%; \
         descent-override: 0%; line-gap-override: 25%; line-gap-override: normal; }",
    )
    .expect("rule must parse");
    assert_eq!(rule.ascent_override, Some(0.8));
    assert_eq!(rule.descent_override, Some(0.0));
    assert_eq!(rule.line_gap_override, None);
    // A negative percentage, a length or a keyword other than `normal` is
    // invalid and leaves the earlier declaration in place.
    for invalid in ["-10%", "10px", "auto"] {
        let rule = parse_one(&format!(
            "@font-face {{ font-family: F; src: url(a.ttf); ascent-override: 50%; ascent-override: {invalid}; }}"
        ))
        .expect("rule must parse");
        assert_eq!(rule.ascent_override, Some(0.5), "{invalid}");
    }
}

#[test]
fn oblique_accepts_only_angles() {
    let rule = |style: &str| {
        parse_one(&format!(
            "@font-face {{ font-family: F; src: url(a.ttf); font-style: italic; font-style: {style}; }}"
        ))
        .expect("rule must parse")
        .style
    };
    assert_eq!(rule("oblique"), FontFaceStyle::Oblique);
    assert_eq!(rule("oblique 10deg"), FontFaceStyle::Oblique);
    assert_eq!(rule("oblique -5deg 0.1turn"), FontFaceStyle::Oblique);
    // Non-angle trailing tokens invalidate the declaration, so the earlier
    // `italic` survives.
    assert_eq!(rule("oblique 1px"), FontFaceStyle::Italic);
    assert_eq!(rule("oblique foo"), FontFaceStyle::Italic);
    assert_eq!(rule("oblique 10deg 20deg 30deg"), FontFaceStyle::Italic);
}

#[test]
fn stretch_percentage_keeps_authored_value() {
    let stretch = |value: &str| {
        parse_one(&format!(
            "@font-face {{ font-family: F; src: url(a.ttf); font-stretch: {value}; }}"
        ))
        .expect("rule must parse")
        .stretch
    };
    assert_eq!(stretch("75%"), FontFaceStretch(SmolStr::new("75%")));
    assert_eq!(stretch("112.5%"), FontFaceStretch(SmolStr::new("112.5%")));
    assert_eq!(stretch("0%"), FontFaceStretch(SmolStr::new("0%")));
    assert_eq!(
        stretch("Condensed"),
        FontFaceStretch(SmolStr::new("condensed"))
    );
    // Negative percentages are invalid and drop the declaration.
    assert_eq!(stretch("-10%"), FontFaceStretch(SmolStr::new("normal")));
}

#[test]
fn same_family_rules_replace_only_matching_faces() {
    let registry = FontFaceRegistry::from_source(
        "@font-face { font-family: F; src: local(old); font-weight: bold; }
         @font-face { font-family: F; src: local(regular); }
         @font-face { font-family: F; src: local(wide); font-stretch: expanded; }
         @font-face { font-family: F; src: local(subset); unicode-range: U+41; }
         @font-face { font-family: F; src: local(new); font-weight: 700; font-display: swap; }",
    );
    assert_eq!(registry.len(), 4);
    let sources: Vec<_> = registry
        .iter()
        .map(|(_, rule)| rule.src[0].clone())
        .collect();
    assert_eq!(
        sources,
        ["regular", "wide", "subset", "new"].map(|name| FontFaceSource::Local(SmolStr::new(name)))
    );
    assert_eq!(registry.get("F").unwrap().display, FontFaceDisplay::Swap);
}

#[test]
fn same_family_origin_precedence_is_per_face() {
    let mut registry =
        FontFaceRegistry::from_source("@font-face { font-family: F; src: local(author); }");
    for rule in parse_font_face_rules(
        "@font-face { font-family: F; src: local(user); font-weight: 400; }
         @font-face { font-family: F; src: local(heavy); font-weight: 600 900; }",
    ) {
        registry.insert_with_origin(rule, Origin::User);
    }
    assert_eq!(registry.len(), 2);
    assert_eq!(
        registry.get("F").unwrap().src,
        [FontFaceSource::Local("author".into())]
    );
    assert!(
        registry
            .iter()
            .any(|(_, rule)| rule.weight == FontFaceWeight::Range(600.0, 900.0))
    );
}

#[test]
fn equivalent_stretches_compete_by_origin_and_source_order() {
    for (keyword, percentage) in [
        ("normal", "100%"),
        ("ultra-condensed", "50%"),
        ("extra-condensed", "62.5%"),
        ("condensed", "75%"),
        ("semi-condensed", "87.5%"),
        ("semi-expanded", "112.5%"),
        ("expanded", "125%"),
        ("extra-expanded", "150%"),
        ("ultra-expanded", "200%"),
    ] {
        let mut registry = FontFaceRegistry::from_source(&format!(
            "@font-face {{ font-family: F; src: local(first); font-stretch: {keyword}; }}"
        ));
        let later = parse_one(&format!(
            "@font-face {{ font-family: F; src: local(later); font-width: {percentage}; }}"
        ))
        .unwrap();
        registry.insert_with_origin(later.clone(), Origin::User);
        assert_eq!(registry.len(), 1, "{keyword}");
        assert_eq!(registry.get("F").unwrap().stretch.0, keyword);
        registry.insert_with_origin(later.clone(), Origin::Author);
        assert_eq!(registry.len(), 1, "{keyword}");
        assert_eq!(registry.get("F"), Some(&later));
    }
}

#[test]
fn distinct_percentage_stretches_remain_separate() {
    let registry = FontFaceRegistry::from_source(
        "@font-face { font-family: F; src: local(regular); }
         @font-face { font-family: F; src: local(a); font-stretch: 101%; }
         @font-face { font-family: F; src: local(b); font-stretch: 102%; }",
    );
    assert_eq!(registry.len(), 3);
}
