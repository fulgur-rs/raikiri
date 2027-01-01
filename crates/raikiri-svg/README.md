# raikiri-svg

Static SVG parsing, size-bounded rasterization and vector scenes. References that could read local files, issue requests or recursively load data URLs are rejected.

raikiri is a Rust HTML/CSS paged layout and rendering foundation, developed to
replace the layout engine of [Fulgur](https://github.com/fulgur-rs/fulgur).
`raikiri-svg` is one of the crates that Fulgur builds on. The 0.0.x releases make no
promise of API stability: any release may change the public API.

- Repository: <https://github.com/fulgur-rs/raikiri>
- License: MIT OR Apache-2.0

## Rendering limits

Rasterization allows 128 MiB of simultaneous drawing layers and tiles.
Drawing and filtering each have a separate limit of 134,217,728 estimated
pixel operations per picture. Callers should bound concurrent renders.

With `panic = "abort"`, the backend cannot recover from invalid bounding
box mappings. This build rejects SVG masks, patterns and filters, including
unused definitions and CSS filter declarations. Use the default unwinding
build for these features.
