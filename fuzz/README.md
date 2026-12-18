# Fuzzing

cargo-fuzz targets that feed arbitrary bytes to the HTML pipeline with the
default limits. A panic, abort, timeout (`-timeout`), memory use past
`-rss_limit_mb` or leak is a finding; a returned `Err` is not.

| Target | Covers |
|---|---|
| `parse_html` | HTML parsing, CSS parsing and cascade |
| `render_html` | parse, cascade, layout, paint and PNG encoding of one page |

Both use the bundled Ahem font, so results do not depend on system fonts.

```sh
rustup toolchain install nightly
cargo install cargo-fuzz
cd fuzz
export LSAN_OPTIONS=suppressions=$PWD/lsan.supp
mkdir -p corpus/parse_html
cargo +nightly fuzz run -O parse_html corpus/parse_html seeds -- \
    -max_total_time=600 -timeout=30 -rss_limit_mb=4096 -max_len=16384
# Reproduce a finding:
cargo +nightly fuzz run -O parse_html artifacts/parse_html/<file>
```

`lsan.supp` suppresses process-lifetime allocations (rasterizer worker
threads, fontconfig caches) that LeakSanitizer would otherwise report.
`seeds/` holds small starting inputs. `.github/workflows/fuzz.yml` runs both
targets nightly and keeps the corpus in the Actions cache.
