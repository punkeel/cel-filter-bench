# CEL Filter Bench

Reproducible benchmarks for CEL expression optimization — comparing cel-rust's AST interpreter, filter tree compiler, and Cloudflare's wirefilter on ARM64 and x86-64.

## Quick start

```bash
cargo run --release --example comprehensive_bench
```

Takes ~30 seconds. Output includes:

- **Table 1**: Full results — AST vs FilterTree (no schema) vs Schema vs Wirefilter
- **Table 2**: Speedup vs AST
- **Table 3**: Optimization layer breakdown (dispatch cost, typed arrays, closures)
- **Cost-benefit analysis**: compile time, code size, unsafe blocks
- **Verdict**: winner per expression pattern

## Requirements

- Rust 1.75+ (tested with 1.97 nightly)
- No external dependencies — wirefilter is fetched and compiled automatically

## Optimizations benchmarked

| # | Optimization | API change? | Impact |
|:-:|:-------------|:-----------:|:-------|
| 1 | Regex cache | No | 3000× on regex queries |
| 2 | Aho-Corasick merge | No | 2-4× multi-pattern contains |
| 3 | FilterNode enum | No | Prerequisite (0% perf, -600 lines) |
| 4 | Closure dispatch | No | 2× on hot path |
| 5 | Typed arrays | Internal | Prerequisite for closures |
| 6 | Schema API | **Yes** | **25× overall** |

## Architecture

Results on two architectures:

| Metric | ARM64 Neoverse N1 | x86-64 Ryzen 9900X |
|:-------|:-----------------:|:------------------:|
| AST weighted | 74.7 ns | 51.6 ns |
| Schema+closure | **4.5 ns** | **2.0 ns** |
| Wirefilter | 6.7 ns | 2.9 ns |
| Speedup vs AST | 16.6× | 25.4× |

## Charts

```bash
pip install matplotlib numpy
python3 examples/generate_charts.py
python3 examples/generate_charts.py --dark   # dark mode
```

## Reproducibility

- Cargo.lock pins exact dependency versions
- Hardware info printed at top of each run
- Same LTO settings used for all crates
- Both eval-only and full-API results shown
- Weighted composite using real-world filter rule frequencies

## Related

- [cel-rust](https://github.com/cel-rust/cel-rust) — the upstream CEL implementation
- [wirefilter](https://github.com/cloudflare/wirefilter) — Cloudflare's filter engine
- [Blog post](https://punkeel.com/posts/making-cel-22x-faster/) — full analysis
