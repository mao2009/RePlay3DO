# Similarity fixtures

Self-authored synthetic sources for `scripts/code-similarity.py`. No
third-party code is copied here; every file was written for this suite.

Run the suite:

```
python3 scripts/code-similarity.py --fixtures
```

Exit status is non-zero if an expected outcome fails. `--json-out PATH` writes
the per-case results. The suite is also the regression test for the lexer and
for number canonicalization.

## Layout

| Path | Purpose |
|---|---|
| `references/` | Reference sources (all languages share one pipeline) |
| `candidates/` | Candidate sources, one or more per expected outcome |
| `lexer/` | Lexer edge cases (Rust lifetimes, chars, raw strings, nested comments, C escapes/octal) |
| `cases.json` | Expected detection, required signals, thresholds and lexer expectations |

## Similarity cases

| Case | Expected | What it measures |
|---|---|---|
| `exact-copy` | detected | Verbatim C copy |
| `renamed-identifiers` | detected | Same code with every identifier renamed |
| `c-to-rust-translation` | detected | C `switch` translated to Rust `match`, cross-language canonicalization |
| `embedded-port` | detected, whole-file <= 0.30 | Small port inside a large unrelated file; local match survives while whole-file stays low |
| `distinctive-constant` | detected (constant) | One magic constant reused |
| `fixed-response-sequence` | detected (table) | 16-byte response table copied |
| `unrelated-code` | not detected | Independent code must stay clean |
| `common-programming-pattern` | not detected | Generic scan loop; a flag here is a false positive |

Detection uses the same defaults as the CLI: a local run of at least
`--min-run` tokens or coverage of at least `--min-coverage` by runs of at least
`--min-strong-run`, a whole-file signal only for files of at least
`--whole-file-min-tokens`, or a numeric table / distinctive constant hit.

## Known limits

* Token matching, not a shared AST: expression rewrites (`x++` vs `x += 1`),
  reordered statements, and renamed fields in a struct may be missed.
* Rust tail expressions have no C `return`, so some cross-language matches are
  shorter than the equivalent C/C++ pair.
* Numeric table comparison only covers runs of numeric literals; string and
  byte-string escaping is not compared as a sequence.
* Distinctive constants are value-based (`0x10` == `16`); shared hardware
  addresses legitimately produce constant signals, hence manual review.
* `--max-occurrences` caps how many reference positions are indexed for a very
  common window; a true match beyond the cap can be missed.
* Preprocessor lines are tokenized rather than expanded.
