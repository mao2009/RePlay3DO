#!/usr/bin/env python3
"""Cross-language token similarity audit for RePlay3DO.

Compares every RePlay3DO Rust source against the reference C sources of
opera-libretro using token n-grams. Two normalizations are reported:

* ``raw``       - comments/strings removed, identifiers lowercased
* ``structure`` - identifiers become ID and numbers NUM, keywords kept

Containment (share of the candidate's n-grams that also occur in a reference
file) is reported per candidate/reference pair. This is a screening tool for
human review, not proof of copying or of independence.
"""

from __future__ import annotations

import collections
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
REF_DIR = pathlib.Path("/home/loach/src/opera-libretro/libopera")

KEYWORDS = {
    # C
    "if", "else", "for", "while", "do", "switch", "case", "default", "break",
    "continue", "return", "goto", "sizeof", "struct", "union", "enum", "typedef",
    "static", "const", "extern", "inline", "void", "int", "char", "unsigned",
    "signed", "long", "short", "float", "double", "uint8_t", "uint16_t",
    "uint32_t", "int8_t", "int16_t", "int32_t", "bool", "true", "false",
    # Rust
    "fn", "let", "mut", "match", "loop", "impl", "trait", "struct", "enum",
    "pub", "use", "mod", "crate", "self", "Self", "as", "in", "ref", "move",
    "where", "unsafe", "extern", "return", "if", "else", "while", "for",
    "break", "continue", "true", "false", "u8", "u16", "u32", "u64", "i32",
    "i64", "usize", "isize", "Option", "Some", "None", "Result", "Ok", "Err",
}

TOKEN_RE = re.compile(
    r"""
    (?P<comment>//[^\n]*|/\*.*?\*/)
  | (?P<string>"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')
  | (?P<number>0[xX][0-9a-fA-F]+|\d+(?:\.\d+)?)
  | (?P<ident>[A-Za-z_][A-Za-z0-9_]*)
  | (?P<op><<=|>>=|<<|>>|<=|>=|==|!=|&&|\|\||\+\+|--|->|::|\.\.|[-+*/%&|^~!<>=?:;,.(){}\[\]])
  | (?P<space>\s+)
    """,
    re.VERBOSE | re.DOTALL,
)


def tokenize(text: str, structure: bool) -> list[str]:
    out: list[str] = []
    for m in TOKEN_RE.finditer(text):
        kind = m.lastgroup
        value = m.group()
        if kind in ("comment", "string", "space"):
            continue
        if kind == "number":
            out.append("NUM" if structure else "num")
        elif kind == "ident":
            lowered = value.lower()
            if structure:
                out.append(lowered if lowered in KEYWORDS else "ID")
            else:
                out.append(lowered)
        else:
            out.append(value)
    return out


def ngrams(tokens: list[str], k: int) -> collections.Counter:
    return collections.Counter(tuple(tokens[i : i + k]) for i in range(len(tokens) - k + 1))


def containment(candidate: collections.Counter, reference: collections.Counter) -> float:
    if not candidate:
        return 0.0
    hit = sum(min(count, reference.get(gram, 0)) for gram, count in candidate.items())
    total = sum(candidate.values())
    return hit / total


def files(base: pathlib.Path, pattern: str) -> list[pathlib.Path]:
    return sorted(p for p in base.rglob(pattern) if p.is_file())


def main() -> int:
    k_raw = 10
    k_struct = 8
    refs = files(REF_DIR, "*.c")
    candidates = files(ROOT / "crates", "*.rs")
    if not refs or not candidates:
        print("no input files", file=sys.stderr)
        return 1

    ref_raw = {p: ngrams(tokenize(p.read_text(errors="replace"), False), k_raw) for p in refs}
    ref_struct = {p: ngrams(tokenize(p.read_text(errors="replace"), True), k_struct) for p in refs}

    rows = []
    for cand in candidates:
        text = cand.read_text(errors="replace")
        cand_raw = ngrams(tokenize(text, False), k_raw)
        cand_struct = ngrams(tokenize(text, True), k_struct)
        best_raw = max(ref_raw.items(), key=lambda kv: containment(cand_raw, kv[1]))
        best_struct = max(ref_struct.items(), key=lambda kv: containment(cand_struct, kv[1]))
        rows.append(
            {
                "file": str(cand.relative_to(ROOT)),
                "lines": text.count("\n") + 1,
                "raw_score": round(containment(cand_raw, best_raw[1]), 4),
                "raw_ref": str(best_raw[0].relative_to(REF_DIR)),
                "struct_score": round(containment(cand_struct, best_struct[1]), 4),
                "struct_ref": str(best_struct[0].relative_to(REF_DIR)),
            }
        )

    rows.sort(key=lambda r: r["struct_score"], reverse=True)
    total_lines = sum(r["lines"] for r in rows)
    print(f"reference C files: {len(refs)}")
    print(f"candidate Rust files: {len(candidates)} ({total_lines} lines)")
    print(f"{'file':48} {'struct':>7} {'raw':>7}  best structural reference")
    for r in rows:
        print(
            f"{r['file']:48} {r['struct_score']:7.3f} {r['raw_score']:7.3f}  {r['struct_ref']}"
        )
    flagged = [r for r in rows if r["struct_score"] >= 0.30]
    print(f"\nflagged for manual review (structure containment >= 0.30): {len(flagged)}")
    (ROOT / "docs" / "code-similarity.json").write_text(json.dumps(rows, indent=2) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
