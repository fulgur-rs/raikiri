# raikiri

[![CI](https://github.com/fulgur-rs/raikiri/actions/workflows/ci.yml/badge.svg)](https://github.com/fulgur-rs/raikiri/actions/workflows/ci.yml)

raikiri is a Rust layout engine for paged HTML and XHTML documents. It applies
print CSS, shapes text, and divides content into pages. Applications can inspect
fragments, glyph runs, images, links, and anchors and draw each page with
their own renderer.

The goal is to replace fulgur's layout engine incrementally. Development
focuses on document typesetting, including page margin boxes, running
elements, counters, and cross-references. JavaScript support in this
workspace is for running Web Platform Tests.

Start with [`raikiri-html`](crates/raikiri-html) for the document and layout
API. The [`raikiri`](crates/raikiri) crate contains workspace-only helpers
for rendering previews and testing.

> **Status** — Under active development. The `0.0.x` series can include
> breaking changes in patch releases. See the [public API guide](docs/public-api.md)
> and [release policy](docs/releasing.md).

## For users

### Lay out a document

`parse_html` builds the DOM and applies the CSS cascade. `layout` uses print
media and returns an owned `DocumentLayout` on completion. This example forces
a page break and counts the fragments on each page.

```rust
use raikiri_html::{
    LayoutConfig, LayoutOptions, LayoutStatus, PageDefaults, ParseOptions, layout, parse_html,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let html = r#"
        <style>
            @page { size: A4; margin: 20mm }
            h2 { break-before: page }
        </style>
        <h1>Report</h1>
        <h2>Appendix</h2>
    "#;
    let document = parse_html(html.as_bytes(), &ParseOptions::new())?;
    let status = layout(
        &document,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new(),
    )?;

    let LayoutStatus::Completed(result) = status else {
        return Err("Layout did not complete".into());
    };
    for (i, page) in result.pages().enumerate() {
        println!("Page {} has {} fragments", i + 1, page.fragments().count());
    }
    Ok(())
}
```

Each `Page` and `Fragment` borrows from the result. Use `page.geometry()`
for page dimensions and `fragment.rect()` for a fragment's border box.
An aborted layout returns no partial document.

### Stream pages

For UTF-8 input arriving in chunks, create a `StreamingLayout` with `new` for
HTML or `new_xhtml` for XHTML. Write chunks with `feed` or `std::io::Write`,
then call `finish`. A `PageSink` receives pages as they become final. Selectors
that depend on later content, such as `:last-child`, can delay all pages until
`finish`.

### Fonts, stylesheets, and images

Text layout uses shodo and installed fonts by default. For reproducible
output, build a font set from your own bytes with `FontCollectionBuilder`
and pass it to `RenderResources::fonts`. The same resource configuration can
supply extra stylesheets, a base URL, a network provider, and resource limits.

Pass the resources to `parse_html_with_resources` or `parse_xhtml_with_resources`
and reuse them in `LayoutOptions::new().resources(&resources)`. For SVG images,
see the [vector and raster rendering contract](docs/svg-vector-contract.md).

### Preview the first page as PNG

Inside this workspace, `raikiri::html_to_png` renders only the first page
and defaults to A4 when CSS supplies no page size.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let png = raikiri::html_to_png("<p>Hello, raikiri!</p>".as_bytes())?;
    std::fs::write("output.png", png)?;
    Ok(())
}
```

Use `html_to_png_with_render_fonts` for a custom font set or
`html_to_png_with_resolver` to resolve and paint `<img>` elements.

## For developers

### Crate layout

The document pipeline spans these crates.

| Crate | Role |
| --- | --- |
| [`raikiri-html`](crates/raikiri-html) | HTML and XHTML parsing, cascade orchestration, resource handling, retained and streaming layout APIs |
| [`raikiri-dom`](crates/raikiri-dom) | DOM arena, block, flex, grid and table layout, inline typesetting, pagination and fragmentation |
| [`raikiri-style`](crates/raikiri-style) | CSS parsing, selector matching, rule tree, computed values and page rules |
| [`raikiri-layout-geometry`](crates/raikiri-layout-geometry) | Shared geometry and box layout results |
| [`raikiri-layout-style`](crates/raikiri-layout-style) | Internal views of computed styles for Taffy |
| [`raikiri-traits`](crates/raikiri-traits) | Shared DOM, resource, layout and target resolution contracts |
| [`raikiri-net`](crates/raikiri-net) | Resource providers and image resolvers, with optional HTTP support via `http-ureq` |
| [`raikiri-svg`](crates/raikiri-svg) | Static SVG parsing, vector scenes and rasterization |

The following crates are private to the workspace.

| Crate | Role |
| --- | --- |
| [`raikiri`](crates/raikiri) | API re-exports, page scenes and first-page PNG previews |
| [`raikiri-paint`](crates/raikiri-paint) | Converts page fragments into anyrender scenes |
| [`raikiri-vrt`](crates/raikiri-vrt) | Visual regression testing (VRT) and image comparison |
| [`raikiri-wpt`](crates/raikiri-wpt) | Web Platform Tests (WPT) runner, reference comparisons and expectations checks |
| [`raikiri-js`](crates/raikiri-js) | Boa JavaScript runtime and DOM host for WPT scripts |
| [`raikiri-bench`](crates/raikiri-bench) | Rendering, throughput and memory benchmarks |
| [`raikiri-cascade-diff`](crates/raikiri-cascade-diff) | Compares cascade results across builds |
| [`raikiri-layout-diff`](crates/raikiri-layout-diff) | Compares layout results across builds |

### Setup

Install rustup. The workspace pins Rust **1.101.0** in
[`rust-toolchain.toml`](rust-toolchain.toml) and [`mise.toml`](mise.toml).
On Debian and Ubuntu, install the font configuration development files.

```bash
sudo apt-get update
sudo apt-get install -y libfontconfig1-dev pkg-config
```

From the repository root, check the active toolchain and build the workspace.

```bash
rustup show active-toolchain
rustup component add rustfmt clippy
cargo build --workspace --locked
```

### Tests and quality checks

Run the workspace tests and the optional HTTP suite. The WPT browser tests
and HTTP tests need permission to bind local loopback sockets.

```bash
cargo test --workspace --locked
cargo test --locked -p raikiri-net --features http-ureq
```

Check formatting and run Clippy with warnings treated as errors.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy -p raikiri-net --features http-ureq --all-targets --locked -- -D warnings
```

During development, check the changed crates and their dependents.

```bash
scripts/affected.sh            # clippy + tests for the affected crates
scripts/affected.sh --direct   # only the crates containing changes
scripts/affected.sh --list     # show the selection without building
```

Before merging, commit Rust changes and run the full gate once. The gate
uses Python 3 for script checks and the pinned WPT fixtures for visual tests.
On first use, prepare the coverage tools and fixtures.

```bash
rustup component add llvm-tools
cargo install cargo-llvm-cov --locked
scripts/wpt/fetch.sh
```

Run the gate from the repository root.

```bash
scripts/gate.sh
```

The gate reuses the instrumented test run for patch coverage.
`scripts/gate.sh --skip-coverage` uses plain `cargo test` and skips coverage.

### VRT and WPT

#### VRT

The ignored hello-world VRT uses pinned WPT fonts, such as Ahem, to keep output reproducible across machines.
Fetch the pinned subset before the first run.

```bash
scripts/wpt/fetch.sh
cargo test -p raikiri --test hello_world_vrt -- --ignored
```

Update goldens only when intentionally changing rendering behavior.

```bash
RAIKIRI_UPDATE_GOLDENS=1 \
  cargo test -p raikiri --test hello_world_vrt -- --ignored
```

See [`crates/raikiri/tests/reference/hello-world/README.md`](crates/raikiri/tests/reference/hello-world/README.md) for the fixture details.

#### WPT expectations and dashboard

Check the WPT expectations files.

```bash
cargo run --locked -p raikiri-wpt --bin validate-expectations
```

Use mise to run individual upstream tests. The print runner compares the
page count and the image of each page against the reference.

```bash
mise run wpt:reftest -- css/css-color/background-color-rgb-001.html
mise run wpt:print-reftest -- css/css-page/page-box-001-print.html
```

Run the WPT smoke reftests and regenerate the dashboard. Add `--run-sweep`
to include pass, fail and error counts from a fresh sweep.

```bash
scripts/wpt/update-dashboard.sh
```

The generated page is [`docs/wpt-dashboard.html`](docs/wpt-dashboard.html). See [`scripts/wpt/README.md`](scripts/wpt/README.md) for WPT fetching and pin-update procedures.

### Documentation

- [M0 feasibility report](docs/feasibility-report.md)
- [WPT dashboard](docs/wpt-dashboard.html)
- [WPT workflow](scripts/wpt/README.md)
- [hello-world VRT fixture](crates/raikiri/tests/reference/hello-world/README.md)

### License

Dual-licensed under the MIT License or Apache License 2.0. The `quotes: auto`
table of raikiri-dom is derived from Unicode CLDR data under the
[Unicode License v3](crates/raikiri-dom/src/generated_content/LICENSE-UNICODE),
so that crate is published as `(MIT OR Apache-2.0) AND Unicode-3.0`.
