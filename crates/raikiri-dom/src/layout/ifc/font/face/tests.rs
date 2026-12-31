use super::*;
use crate::layout::ifc::font::{BundledFace, bundled_collection};
use shodo::font::{FontOptions, FontQuery};
use shodo::style::FontFamily;
use std::collections::HashMap;

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/text-autospace/Ahem.ttf"
));

const NOTO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/noto-sans-test/NotoSansTest-Regular.ttf"
));

struct MapLoader(HashMap<&'static str, Vec<u8>>);

impl FontFaceLoader for MapLoader {
    fn load(&self, url: &str) -> Option<Vec<u8>> {
        self.0.get(url).cloned()
    }
}

fn named(family: &str) -> FontQuery {
    FontQuery {
        families: vec![FontFamily::Named(family.to_owned())],
        ..FontQuery::default()
    }
}

/// A shared layer with Ahem installed (so `local(Ahem)` can resolve).
fn shared_with_ahem() -> FontCollection {
    let shared = FontCollection::with_options(
        &Limits::default(),
        FontOptions {
            system_fonts: false,
            ..FontOptions::default()
        },
    );
    shared.register(AHEM.to_vec()).expect("register ahem");
    shared
}

fn registry(css: &str) -> FontFaceRegistry {
    FontFaceRegistry::from_source(css)
}

#[test]
fn a_document_layer_is_invisible_to_other_documents() {
    let shared = shared_with_ahem();
    let limits = Limits::default();
    let first = document_layer(&shared, &limits);
    let second = document_layer(&shared, &limits);
    let loader = MapLoader(HashMap::from([("face.ttf", AHEM.to_vec())]));
    let report = register_font_faces(
        &first,
        &registry("@font-face { font-family: Face; src: url(face.ttf); }"),
        &loader,
    );
    assert_eq!(report.applied, vec!["Face"]);

    let in_first = first.match_cluster(&named("Face"), "a").expect("first");
    let in_second = second.match_cluster(&named("Face"), "a").map(|m| m.id);
    assert_eq!(in_first.id.layer(), first.layer_handle().id());
    assert_ne!(in_second, Some(in_first.id));
    assert_eq!(second.generation(), 0);
}

#[test]
fn a_url_source_registers_the_face_under_the_authored_family() {
    let shared = shared_with_ahem();
    let doc = document_layer(&shared, &Limits::default());
    let loader = MapLoader(HashMap::from([("a.ttf", AHEM.to_vec())]));
    let report = register_font_faces(
        &doc,
        &registry("@font-face { font-family: Aliased; src: url(a.ttf); }"),
        &loader,
    );
    assert_eq!(report.applied, vec!["Aliased"]);
    assert!(report.aliased.is_empty() && report.skipped.is_empty());
    assert!(doc.match_cluster(&named("Aliased"), "a").is_some());
}

#[test]
fn a_local_source_resolves_by_full_or_postscript_name() {
    let shared = shared_with_ahem();
    let doc = document_layer(&shared, &Limits::default());
    let loader = MapLoader(HashMap::new());
    let report = register_font_faces(
        &doc,
        &registry("@font-face { font-family: Face; src: local(Ahem); }"),
        &loader,
    );
    assert_eq!(report.aliased, vec![("Face".to_owned(), "Ahem".to_owned())]);
    let matched = doc.match_cluster(&named("Face"), "a").expect("alias face");
    assert_eq!(matched.id.layer(), doc.layer_handle().id());
}

#[test]
fn a_local_source_with_an_unknown_name_is_skipped() {
    let shared = shared_with_ahem();
    let doc = document_layer(&shared, &Limits::default());
    let report = register_font_faces(
        &doc,
        &registry("@font-face { font-family: Face; src: local(NoSuchFont); }"),
        &MapLoader(HashMap::new()),
    );
    assert_eq!(report.skipped, vec!["Face"]);
    assert_eq!(doc.generation(), 0);
}

#[test]
fn sources_are_tried_in_order_and_the_first_success_wins() {
    let shared = shared_with_ahem();
    let doc = document_layer(&shared, &Limits::default());
    let loader = MapLoader(HashMap::from([("second.ttf", AHEM.to_vec())]));
    let report = register_font_faces(
        &doc,
        &registry(
            "@font-face { font-family: Face; src: url(missing.ttf), url(second.ttf), local(Ahem); }",
        ),
        &loader,
    );
    assert_eq!(report.applied, vec!["Face"]);
    assert!(report.aliased.is_empty());
    assert_eq!(doc.generation(), 1);
}

#[test]
fn undecodable_bytes_fall_through() {
    let shared = shared_with_ahem();
    let doc = document_layer(&shared, &Limits::default());
    let loader = MapLoader(HashMap::from([("bad.ttf", b"not a font".to_vec())]));
    let report = register_font_faces(
        &doc,
        &registry("@font-face { font-family: Face; src: url(bad.ttf); }"),
        &loader,
    );
    assert_eq!(report.skipped, vec!["Face"]);
    assert!(report.applied.is_empty());
}

#[test]
fn an_empty_registry_is_a_no_op() {
    let shared = shared_with_ahem();
    let doc = document_layer(&shared, &Limits::default());
    let report = register_font_faces(&doc, &FontFaceRegistry::new(), &MapLoader(HashMap::new()));
    assert_eq!(report, FontFaceApplyReport::default());
    assert_eq!(doc.generation(), 0);
}

#[test]
fn a_bundled_shared_layer_can_back_a_document_layer() {
    let shared = bundled_collection(
        &Limits::default(),
        vec![BundledFace {
            family: "Base".to_owned(),
            bytes: AHEM.to_vec(),
        }],
        false,
    )
    .expect("shared layer");
    let doc = document_layer(&shared, &Limits::default());
    assert!(doc.match_cluster(&named("Base"), "a").is_some());
}

#[test]
fn a_local_source_does_not_see_faces_registered_with_a_descriptor() {
    let shared = bundled_collection(
        &Limits::default(),
        vec![BundledFace {
            family: "Ahem".to_owned(),
            bytes: AHEM.to_vec(),
        }],
        false,
    )
    .expect("shared layer");
    let doc = document_layer(&shared, &Limits::default());
    let report = register_font_faces(
        &doc,
        &registry("@font-face { font-family: Face; src: local(Ahem); }"),
        &MapLoader(HashMap::new()),
    );
    assert_eq!(report.skipped, vec!["Face"]);
}

/// A shared layer with Noto Sans Test installed, whose family name differs
/// from its full and PostScript names.
fn shared_with_noto() -> FontCollection {
    let shared = FontCollection::with_options(
        &Limits::default(),
        FontOptions {
            system_fonts: false,
            ..FontOptions::default()
        },
    );
    shared.register(NOTO.to_vec()).expect("register noto");
    shared
}

fn local_report(name: &str) -> FontFaceApplyReport {
    let shared = shared_with_noto();
    let doc = document_layer(&shared, &Limits::default());
    register_font_faces(
        &doc,
        &registry(&format!(
            "@font-face {{ font-family: Face; src: local(\"{name}\"); }}"
        )),
        &MapLoader(HashMap::new()),
    )
}

#[test]
fn a_local_source_does_not_match_a_bare_family_name() {
    // `local()` resolves full and PostScript names, not families.
    assert_eq!(local_report("Noto Sans Test").skipped, vec!["Face"]);
}

#[test]
fn a_local_source_matches_the_postscript_name() {
    let report = local_report("NotoSansTest-Regular");
    assert!(report.skipped.is_empty(), "{report:?}");
    assert_eq!(report.aliased.len(), 1);
}

#[test]
fn empty_and_fragment_url_sources_are_not_loaded() {
    struct Recording(std::sync::Mutex<Vec<String>>);
    impl FontFaceLoader for Recording {
        fn load(&self, url: &str) -> Option<Vec<u8>> {
            self.0.lock().unwrap().push(url.to_owned());
            (url == "a.ttf").then(|| AHEM.to_vec())
        }
    }

    let shared = shared_with_ahem();
    let doc = document_layer(&shared, &Limits::default());
    let loader = Recording(std::sync::Mutex::new(Vec::new()));
    let report = register_font_faces(
        &doc,
        &registry(r#"@font-face { font-family: F; src: url(""), url(" #f"), url(a.ttf); }"#),
        &loader,
    );
    assert_eq!(report.applied, vec!["F"]);
    assert_eq!(*loader.0.lock().unwrap(), ["a.ttf"]);
}

/// Serves `bytes` for every source and counts the loads.
struct CountingLoader {
    bytes: Vec<u8>,
    loads: std::cell::Cell<usize>,
}

impl FontFaceLoader for CountingLoader {
    fn load(&self, _url: &str) -> Option<Vec<u8>> {
        self.loads.set(self.loads.get() + 1);
        Some(self.bytes.clone())
    }
}

#[test]
fn an_undecodable_source_is_loaded_once_however_many_rules_name_it() {
    let shared = shared_with_ahem();
    let doc = document_layer(&shared, &Limits::default());
    let css: String = (0..200)
        .map(|i| format!("@font-face {{ font-family: F{i}; src: url(bad.woff), url(bad.woff); }}"))
        .collect();
    let loader = CountingLoader {
        bytes: b"wOFF not a font".to_vec(),
        loads: Default::default(),
    };
    let report = register_font_faces(&doc, &registry(&css), &loader);
    assert_eq!(loader.loads.get(), 1);
    assert_eq!(report.skipped.len(), 200);
}

#[test]
fn rejected_sources_stop_loading_once_their_bytes_pass_the_budget() {
    let shared = shared_with_ahem();
    let doc = document_layer(&shared, &Limits::default());
    // Distinct spellings defeat the per-URL memo; the byte budget still
    // bounds the copies.
    let css: String = (0..1000)
        .map(|i| format!("@font-face {{ font-family: F{i}; src: url(junk?{i}); }}"))
        .collect();
    let loader = CountingLoader {
        bytes: vec![0; 1024 * 1024],
        loads: Default::default(),
    };
    let report = register_font_faces(&doc, &registry(&css), &loader);
    assert_eq!(
        loader.loads.get() as u64,
        MAX_FAILED_SOURCE_BYTES / (1024 * 1024)
    );
    assert_eq!(report.skipped.len(), 1000);
    assert!(report.applied.is_empty());
}

#[test]
fn bytes_the_font_library_rejects_are_loaded_once() {
    let shared = shared_with_ahem();
    let doc = document_layer(&shared, &Limits::default());
    let css: String = (0..50)
        .map(|i| format!("@font-face {{ font-family: F{i}; src: url(junk), url(face.ttf); }}"))
        .collect();
    let loads = std::cell::RefCell::new(Vec::new());
    struct Loader<'a>(&'a std::cell::RefCell<Vec<String>>);
    impl FontFaceLoader for Loader<'_> {
        fn load(&self, url: &str) -> Option<Vec<u8>> {
            self.0.borrow_mut().push(url.to_owned());
            Some(if url == "junk" {
                vec![0; 64]
            } else {
                AHEM.to_vec()
            })
        }
    }
    let report = register_font_faces(&doc, &registry(&css), &Loader(&loads));
    assert_eq!(report.applied.len(), 50);
    let loads = loads.into_inner();
    assert_eq!(loads.iter().filter(|url| *url == "junk").count(), 1);
    assert_eq!(loads.len(), 51);
}

#[test]
fn a_full_layer_stops_loading_url_sources() {
    let shared = shared_with_ahem();
    // A layer that takes one face: the second rule's registration is
    // rejected by the layer, not by the font.
    let limits = Limits {
        max_faces_per_layer: Some(1),
        ..Limits::default()
    };
    let doc = document_layer(&shared, &limits);
    let loader = CountingLoader {
        bytes: AHEM.to_vec(),
        loads: Default::default(),
    };
    let report = register_font_faces(
        &doc,
        &registry(
            "@font-face { font-family: A; src: url(face.ttf); }
             @font-face { font-family: B; src: url(face.ttf); }
             @font-face { font-family: C; src: url(face.ttf); }",
        ),
        &loader,
    );
    assert_eq!(report.applied, ["A"]);
    assert_eq!(report.skipped, ["B", "C"]);
    assert_eq!(loader.loads.get(), 2);
}

#[test]
fn a_descriptor_the_layer_refuses_ends_its_rule_but_not_the_url() {
    let shared = shared_with_ahem();
    // B's long family name makes its descriptor too large on its own.
    let limits = Limits {
        max_font_descriptor_bytes: Some(64),
        ..Limits::default()
    };
    let doc = document_layer(&shared, &limits);
    let long = "B".repeat(200);
    let loader = CountingLoader {
        bytes: AHEM.to_vec(),
        loads: Default::default(),
    };
    let report = register_font_faces(
        &doc,
        &registry(&format!(
            "@font-face {{ font-family: A; src: url(face.ttf); }}
             @font-face {{ font-family: {long}; src: url(face.ttf), url(other.ttf); }}
             @font-face {{ font-family: C; src: url(face.ttf); }}"
        )),
        &loader,
    );
    assert_eq!(report.applied, ["A", "C"]);
    assert_eq!(report.skipped, [long]);
    assert_eq!(loader.loads.get(), 3);
}

#[test]
fn an_oversized_source_is_loaded_once() {
    struct Once(std::cell::Cell<usize>);
    impl FontFaceLoader for Once {
        fn load(&self, _url: &str) -> Option<Vec<u8>> {
            self.0.set(self.0.get() + 1);
            (self.0.get() == 1).then(|| vec![0; FONT_SIZE_CAP as usize + 1])
        }
    }
    let shared = shared_with_ahem();
    let doc = document_layer(&shared, &Limits::default());
    let loader = Once(Default::default());
    let report = register_font_faces(
        &doc,
        &registry(
            "@font-face { font-family: A; src: url(big); }
             @font-face { font-family: B; src: url(big); }",
        ),
        &loader,
    );
    assert_eq!(loader.0.get(), 1);
    assert_eq!(report.skipped, ["A", "B"]);
}

#[test]
fn a_container_is_charged_its_declared_size() {
    let mut woff = b"wOF2".to_vec();
    woff.resize(16, 0);
    woff.extend_from_slice(&4096u32.to_be_bytes());
    assert_eq!(web_font_decode_bound(&woff), 4096);
    woff[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(web_font_decode_bound(&woff), FONT_SIZE_CAP);
    assert_eq!(web_font_decode_bound(b"wOFF"), 0);
    assert_eq!(web_font_decode_bound(AHEM), 0);
}

#[test]
fn the_descriptor_message_matches_the_font_library() {
    let shared = shared_with_ahem();
    let doc = document_layer(&shared, &Limits::default());
    let error = doc
        .register_face(
            AHEM.to_vec(),
            0,
            FontFaceDescriptor {
                family: " ".into(),
                ..FontFaceDescriptor::default()
            },
        )
        .unwrap_err();
    assert!(matches!(rejection(&error), Rejection::Descriptor));
}

#[test]
fn rejections_are_classified_by_what_they_refuse() {
    let limit = |kind| {
        FontError::Limit(shodo::limits::LimitExceeded {
            kind,
            limit: 1,
            actual: 2,
        })
    };
    assert!(matches!(
        rejection(&FontError::Malformed(INVALID_DESCRIPTOR)),
        Rejection::Descriptor
    ));
    assert!(matches!(
        rejection(&FontError::Malformed("truncated or out of bounds")),
        Rejection::Bytes
    ));
    assert!(matches!(
        rejection(&limit(LimitKind::FontDescriptorBytes)),
        Rejection::Descriptor
    ));
    assert!(matches!(
        rejection(&limit(LimitKind::LayerDescriptorBytes)),
        Rejection::Descriptor
    ));
    assert!(matches!(
        rejection(&limit(LimitKind::FacesPerLayer)),
        Rejection::Layer
    ));
    assert!(matches!(
        rejection(&limit(LimitKind::LayerBlobBytes)),
        Rejection::Bytes
    ));
}

#[test]
fn same_family_faces_match_weight_and_style_independently() {
    // Both fixtures cover the capital A used in the matching query.
    const CANVAS_TEST: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace/CanvasTest-nospace.ttf"
    ));
    let doc = document_layer(&shared_with_ahem(), &Limits::default());
    let loader = MapLoader(HashMap::from([
        ("regular.ttf", AHEM.to_vec()),
        ("bold.ttf", CANVAS_TEST.to_vec()),
        ("italic.ttf", AHEM.to_vec()),
    ]));
    let faces = registry(
        "@font-face { font-family: Custom; src: url(regular.ttf); }
         @font-face { font-family: Custom; font-weight: bold; src: url(bold.ttf); }
         @font-face { font-family: Custom; font-style: italic; src: url(italic.ttf); }",
    );
    let report = register_font_faces(&doc, &faces, &loader);
    let mut query = named("Custom");
    for (weight, style) in [
        (400.0, FontStyle::Normal),
        (700.0, FontStyle::Normal),
        (400.0, FontStyle::Italic),
    ] {
        query.weight = weight;
        query.style = style;
        let id = doc.match_cluster(&query, "A").unwrap().id;
        let face = doc.face_descriptor(id).unwrap();
        assert_eq!(face.weight, (weight, weight));
        assert_eq!(face.style, style);
    }
    assert_eq!(report.applied, vec!["Custom"]);
}
