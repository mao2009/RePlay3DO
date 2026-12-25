#!/usr/bin/env python3
"""Cross-language code-similarity screening for the RePlay3DO license audit.

This is a *screening aid*, not proof of copying or of independence.  It
compares a set of candidate sources against a set of reference sources using
token n-grams (whole-file containment) and a sliding token window (local
matches with positions).

Normalization modes
-------------------
``raw``       comments/strings removed, identifiers lowercased
``structure`` identifiers become ``ID``, numbers ``NUM``, keywords kept and
              canonicalized across C/C++/C#/Rust (``switch``/``match`` ->
              ``SWITCH``, ``case`` labels dropped, ``=>`` -> ``:``,
              ``;``/``,`` -> ``SEP``, ``->``/``::`` -> ``.``, ...)
``numbers``   like ``structure`` but numeric literals are kept as canonical
              values (``0x10`` and ``16`` both become ``N:16``)

Besides matching, the tool extracts numeric tables (runs of numeric literals)
and distinctive numeric constants, and reports where they occur in both the
candidate and the reference.  These catch copied tables, fixed response
sequences and characteristic magic numbers even when the surrounding code was
rewritten.

CLI (v2)
--------
The reference checkout is supplied at runtime via ``OPERA_REFERENCE_DIR`` or
``--reference``; the default target is ``crates/**/*.rs``. Without a reference
the script exits 1 with a hint.  The JSON schema of the default
``docs/code-similarity.json`` output changed in v2: it is now an object with
reproducibility metadata instead of a bare list of rows.

    code-similarity.py [--reference DIR_OR_FILE ...] [--target DIR_OR_FILE ...]
                       [--match-mode {structure,numbers,raw}] [--window N]
                       [--k N] [--threshold F] [--json-out PATH] [--no-json]
                       [--fixtures] [--fixtures-dir DIR]

``--fixtures`` runs the self-authored fixture suite in
``scripts/similarity-fixtures`` and exits non-zero if an expected outcome fails.
It measures detection and false positives; it does not write to the repository
unless ``--json-out`` is given.

Supported target languages: C, C headers, C++, C#, Rust.
"""

from __future__ import annotations

import argparse
import collections
import hashlib
import json
import os
import pathlib
import re
import subprocess
import sys
from typing import NamedTuple

ROOT = pathlib.Path(__file__).resolve().parent.parent
# The reference checkout is owner-supplied at runtime; no personal path is
# hardcoded in the public source.
DEFAULT_REFERENCE = (
    pathlib.Path(os.environ["OPERA_REFERENCE_DIR"])
    if os.environ.get("OPERA_REFERENCE_DIR")
    else None
)
DEFAULT_TARGET = ROOT / "crates"
DEFAULT_JSON = ROOT / "docs" / "code-similarity.json"
FIXTURES_DIR = pathlib.Path(__file__).resolve().parent / "similarity-fixtures"

# Reference locations that are checked for the audit metadata but cannot be
# used for matching.  They are reported under ``unavailable_references``.
KNOWN_REFERENCE_LOCATIONS = (
    (pathlib.Path("$HOME/opt/5do"), "binary distribution; no source code available"),
    (pathlib.Path("$HOME/src/4do"), "4DO source mirror not present"),
)

LANG_SUFFIX = {
    ".c": "c",
    ".h": "c",
    ".cc": "cpp",
    ".cpp": "cpp",
    ".cxx": "cpp",
    ".hpp": "cpp",
    ".hh": "cpp",
    ".hxx": "cpp",
    ".cs": "csharp",
    ".rs": "rust",
}

MATCHER_ID = "token-window-v2"

# ---------------------------------------------------------------------------
# Lexer
# ---------------------------------------------------------------------------

_OP_TOKENS = (
    ">>=", "<<=", "->*", "...", "<=>",
    "::", "->", "++", "--", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||",
    "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "=>", "..", "??", "?.",
    "(", ")", "{", "}", "[", "]", ";", ",", ".", "+", "-", "*", "/", "%",
    "&", "|", "^", "~", "!", "<", ">", "=", "?", ":", "#", "@", "$",
)
_OP_SORTED = tuple(sorted(_OP_TOKENS, key=len, reverse=True))

_NUMBER_RE = re.compile(
    r"""
    (?:
        0[xX][0-9a-fA-F](?:[0-9a-fA-F_'])*
      | 0[bB][01](?:[01_'])*
      | 0[oO][0-7](?:[0-7_'])*
      | (?:\d(?:[\d_'])*)(?:\.(?:[\d_'])*)?(?:[eE][+-]?\d+)?
      | \.\d(?:[\d_'])*(?:[eE][+-]?\d+)?
    )
    (?:u128|usize|u64|u32|u16|u8|i128|isize|i64|i32|i16|i8|f64|f32
       |[uUlLfFdDmM])*
    """,
    re.VERBOSE,
)

_IDENT_RE = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


class Token(NamedTuple):
    kind: str  # ident | number | string | char | lifetime | op
    text: str
    line: int


def _lex_string(text: str, i: int) -> tuple[int, str] | None:
    """Return (end, kind) when a string literal starts at *i*."""
    n = len(text)

    # C++ raw string: R"delim( ... )delim"
    m = re.match(r'(?:u8|u|U|L)?R"([^ ()\\\t\n]{0,16})\(', text[i:])
    if m:
        close = ")" + m.group(1) + '"'
        j = text.find(close, i + m.end())
        return (n if j < 0 else j + len(close)), "string"

    # Rust raw string: r"..." / r#"..."# / br#"..."#
    m = re.match(r'(?:b|c)?r(#*)"', text[i:])
    if m:
        close = '"' + m.group(1)
        j = text.find(close, i + m.end())
        return (n if j < 0 else j + len(close)), "string"

    # C# verbatim / interpolated verbatim strings: @"..." or $@"..." or @$"..."
    if text.startswith('@"', i) or text.startswith('$@"', i) or text.startswith('@$"', i):
        j = text.index('"', i) + 1
        while j < n:
            if text[j] == '"':
                if j + 1 < n and text[j + 1] == '"':
                    j += 2
                    continue
                return j + 1, "string"
            j += 1
        return n, "string"

    # Ordinary (optionally prefixed) string literal.
    m = re.match(r'(?:u8|u|U|L|b|c|f)?"', text[i:])
    if m:
        j = i + m.end()
        while j < n:
            c = text[j]
            if c == "\\":
                j += 2
                continue
            if c == '"':
                return j + 1, "string"
            if c == "\n":  # unterminated: stop at the newline
                return j, "string"
            j += 1
        return n, "string"
    return None


def _lex_char_or_lifetime(text: str, i: int, lang: str) -> tuple[int, str] | None:
    """Distinguish C/Rust char literals from Rust lifetimes."""
    n = len(text)
    j = i + 1
    if j >= n:
        return None

    if text[j] == "\\":  # escaped char literal
        k = j + 2
        if k <= n and text[j + 1] in "xuU":
            if j + 2 < n and text[j + 2] == "{":
                k = text.find("}", j + 2)
                k = n if k < 0 else k + 1
            else:
                while k < n and text[k].isalnum():
                    k += 1
        else:
            while k < n and text[k] not in "'\n" and k - j < 5:
                k += 1
        if k < n and text[k] == "'":
            return k + 1, "char"
        return None

    if lang == "rust":
        # Rust lifetimes are 'ident; a one-character body followed by a
        # closing quote is a char literal instead.
        m = _IDENT_RE.match(text, j)
        if m:
            end = m.end()
            if end < n and text[end] == "'" and end - j == 1:
                return end + 1, "char"
            return end, "lifetime"
        return None

    k = text.find("'", j)
    if (
        k != -1
        and k - j <= 8
        and "\n" not in text[j:k]
        and " " not in text[j:k]
        and "\t" not in text[j:k]
    ):
        return k + 1, "char"

    if text[j].isalpha() or text[j] == "_":
        m = _IDENT_RE.match(text, j)
        if m:
            return m.end(), "lifetime"
    return None


def _lex_csharp_interpolated(text: str, i: int) -> tuple[int, str] | None:
    if not text.startswith('$"', i):
        return None
    # Treat as a plain string; nested expressions are a documented limit.
    j = i + 2
    n = len(text)
    while j < n:
        c = text[j]
        if c == "\\":
            j += 2
            continue
        if c == '"':
            return j + 1, "string"
        j += 1
    return n, "string"


def lex(text: str, lang: str = "auto") -> list[Token]:
    """Tokenize C, C++, C# or Rust source.

    Comments and whitespace are dropped.  Strings and chars are kept as single
    tokens so their contents can never be mistaken for code.  Unterminated
    constructs consume to end of file rather than crashing.
    """
    tokens: list[Token] = []
    i = 0
    n = len(text)
    line = 1
    while i < n:
        c = text[i]
        if c == "\n":
            line += 1
            i += 1
            continue
        if c in " \t\r\f\v":
            i += 1
            continue

        if text.startswith("//", i):
            j = text.find("\n", i)
            i = n if j < 0 else j
            continue
        if text.startswith("/*", i):
            if lang == "rust":  # Rust block comments nest
                depth = 0
                j = i
                while j < n:
                    if text.startswith("/*", j):
                        depth += 1
                        j += 2
                    elif text.startswith("*/", j):
                        depth -= 1
                        j += 2
                        if depth == 0:
                            break
                    else:
                        j += 1
                end = j
            else:
                j = text.find("*/", i + 2)
                end = n if j < 0 else j + 2
            line += text.count("\n", i, end)
            i = end
            continue

        # Rust raw identifiers: r#type
        if text.startswith("r#", i) and i + 2 < n and (text[i + 2].isalpha() or text[i + 2] == "_"):
            m = _IDENT_RE.match(text, i + 2)
            if m:
                tokens.append(Token("ident", m.group(), line))
                i = m.end()
                continue

        res = _lex_string(text, i)
        if res is None:
            res = _lex_csharp_interpolated(text, i)
        if res is not None:
            end, kind = res
            tokens.append(Token(kind, text[i:end], line))
            line += text.count("\n", i, end)
            i = end
            continue

        if c == "'":
            res = _lex_char_or_lifetime(text, i, lang)
            if res is not None:
                end, kind = res
                tokens.append(Token(kind, text[i:end], line))
                line += text.count("\n", i, end)
                i = end
                continue

        if c.isdigit() or (c == "." and i + 1 < n and text[i + 1].isdigit()):
            m = _NUMBER_RE.match(text, i)
            if m and m.end() > i:
                tokens.append(Token("number", m.group(), line))
                i = m.end()
                continue

        m = _IDENT_RE.match(text, i)
        if m:
            tokens.append(Token("ident", m.group(), line))
            i = m.end()
            continue

        for op in _OP_SORTED:
            if text.startswith(op, i):
                tokens.append(Token("op", op, line))
                i += len(op)
                break
        else:
            i += 1  # unknown character: ignore rather than fail
    return tokens


# ---------------------------------------------------------------------------
# Number canonicalization
# ---------------------------------------------------------------------------

_SUFFIX_RE = re.compile(
    r"(?:u128|usize|u64|u32|u16|u8|i128|isize|i64|i32|i16|i8|f64|f32"
    r"|ul|ull|lu|llu|u|l|f|d|m)$",
    re.IGNORECASE,
)


def canonical_number(raw: str, lang: str = "auto") -> tuple[str, str]:
    """Return (kind, canonical value).

    ``0x10``, ``16`` and ``0b10000`` all canonicalize to ``("int", "16")``.
    C/C++ leading-zero literals are read as octal; Rust ``0o`` is octal too.
    Suffixes (``u32``, ``UL``, ``f64``, ...) and digit separators are removed.
    """
    s = raw.replace("_", "").replace("'", "")
    lowered = s.lower()
    if lowered.startswith("0x"):
        m = re.match(r"0[xX][0-9a-fA-F]+", s)
        return ("int", str(int(m.group(), 16))) if m else ("raw", raw)
    if lowered.startswith("0b"):
        m = re.match(r"0[bB][01]+", s)
        return ("int", str(int(m.group(), 2))) if m else ("raw", raw)
    if lowered.startswith("0o"):
        m = re.match(r"0[oO][0-7]+", s)
        return ("int", str(int(m.group(), 8))) if m else ("raw", raw)

    core = _SUFFIX_RE.sub("", s)
    if not core:
        return ("raw", raw)
    if lang in ("c", "cpp") and re.fullmatch(r"0[0-7]+", core):
        return ("int", str(int(core, 8)))
    try:
        if "." in core or "e" in core.lower():
            value = float(core)
            return ("float", repr(value))
        return ("int", str(int(core)))
    except ValueError:
        return ("raw", raw)


# ---------------------------------------------------------------------------
# Normalization
# ---------------------------------------------------------------------------

TYPE_KEYWORDS = {
    "void", "int", "char", "short", "long", "float", "double", "unsigned",
    "signed", "bool", "uint8_t", "uint16_t", "uint32_t", "uint64_t", "int8_t",
    "int16_t", "int32_t", "int64_t", "size_t", "ssize_t", "byte", "sbyte",
    "ushort", "uint", "ulong", "object", "string", "var", "u8", "u16", "u32",
    "u64", "u128", "i8", "i16", "i32", "i64", "i128", "usize", "isize", "f32",
    "f64", "Option", "Result",
}

KEYWORD_CANON = {
    # control flow / shared structure
    "if": "IF", "else": "ELSE", "for": "FOR", "while": "WHILE", "do": "DO",
    "loop": "LOOP", "switch": "SWITCH", "match": "SWITCH", "default": "DEFAULT",
    "break": "BREAK", "continue": "CONTINUE", "return": "RETURN", "goto": "GOTO",
    "true": "TRUE", "false": "FALSE", "sizeof": "SIZEOF",
    # declarations / storage
    "struct": "STRUCT", "union": "UNION", "enum": "ENUM", "typedef": "TYPEDEF",
    "static": "STATIC", "const": "CONST", "extern": "EXTERN", "inline": "INLINE",
    "fn": "FN", "let": "LET", "mut": "MUT", "impl": "IMPL", "trait": "TRAIT",
    "pub": "PUB", "use": "USE", "mod": "MOD", "where": "WHERE", "unsafe": "UNSAFE",
    "ref": "REF", "move": "MOVE", "in": "IN", "as": "AS", "type": "TYPEKW",
    "self": "SELF", "super": "SUPER", "crate": "CRATE",
    # null-ish and boolean operators spelled as words
    "null": "NULL", "nullptr": "NULL", "none": "NULL",
    "and": "&&", "or": "||", "not": "!",
}

CANON_OPS = {
    "=>": ":",
    ";": "SEP",
    ",": "SEP",
    "->": ".",
    "::": ".",
}

_DROP_IN_STRUCTURE = {"case"}


def canon_ident(text: str) -> str:
    if text == "_":
        return "DEFAULT"
    low = text.lower()
    if low in KEYWORD_CANON:
        return KEYWORD_CANON[low]
    if low in TYPE_KEYWORDS:
        return "TYPE"
    return "ID"


def _drop_control_parens(texts: list[str], orig: list[int]) -> tuple[list[str], list[int]]:
    """Remove parentheses around if/while/switch conditions (C -> Rust)."""
    out_t: list[str] = []
    out_o: list[int] = []
    i = 0
    n = len(texts)
    while i < n:
        out_t.append(texts[i])
        out_o.append(orig[i])
        if texts[i] in ("IF", "WHILE", "SWITCH") and i + 1 < n and texts[i + 1] == "(":
            depth = 0
            j = i + 1
            while j < n:
                if texts[j] == "(":
                    depth += 1
                elif texts[j] == ")":
                    depth -= 1
                    if depth == 0:
                        break
                j += 1
            if j < n:
                out_t.extend(texts[i + 2 : j])
                out_o.extend(orig[i + 2 : j])
                i = j + 1
                continue
        i += 1
    return out_t, out_o


def normalize(tokens: list[Token], mode: str, lang: str = "auto") -> tuple[list[str], list[int]]:
    """Return (normalized token texts, original token indices)."""
    texts: list[str] = []
    orig: list[int] = []
    for idx, tok in enumerate(tokens):
        if tok.kind in ("string", "char"):
            continue
        if tok.kind == "number":
            if mode == "raw":
                value = "num"
            elif mode == "numbers":
                kind, canonical = canonical_number(tok.text, lang)
                value = ("N:" if kind == "int" else "F:") + canonical
            else:
                value = "NUM"
        elif tok.kind == "ident":
            low = tok.text.lower()
            if mode == "raw":
                value = low
            else:
                if low in _DROP_IN_STRUCTURE:
                    continue
                value = canon_ident(tok.text)
        elif tok.kind == "lifetime":
            value = "LIFETIME" if mode != "raw" else tok.text.lower()
        else:
            value = tok.text
            if mode in ("structure", "numbers"):
                value = CANON_OPS.get(value, value)
        texts.append(value)
        orig.append(idx)
    if mode in ("structure", "numbers"):
        texts, orig = _drop_control_parens(texts, orig)
    return texts, orig


def ngrams(tokens: list[str], k: int) -> collections.Counter:
    return collections.Counter(tuple(tokens[i : i + k]) for i in range(len(tokens) - k + 1))


def containment(candidate: collections.Counter, reference: collections.Counter) -> float:
    if not candidate:
        return 0.0
    hit = sum(min(count, reference.get(gram, 0)) for gram, count in candidate.items())
    return hit / sum(candidate.values())


# ---------------------------------------------------------------------------
# Blocks / functions
# ---------------------------------------------------------------------------

_NON_FUNCTION_IDENTS = {
    "if", "for", "while", "switch", "return", "sizeof", "catch", "match",
    "loop", "do", "else", "when", "lock", "using", "foreach",
}


def _matching(tokens: list[Token], start: int, open_text: str, close_text: str) -> int | None:
    depth = 0
    for i in range(start, len(tokens)):
        if tokens[i].text == open_text:
            depth += 1
        elif tokens[i].text == close_text:
            depth -= 1
            if depth == 0:
                return i
    return None


def split_blocks(tokens: list[Token]) -> list[dict]:
    """Split into function/block ranges.

    Rust ``fn`` definitions and C-like ``name(...) { ... }`` definitions are
    recognized.  Files without functions get one ``file`` block.
    """
    blocks: list[dict] = []
    i = 0
    n = len(tokens)
    while i < n:
        name = None
        start = None
        if tokens[i].text == "fn" and i + 1 < n and tokens[i + 1].kind == "ident":
            name = tokens[i + 1].text
            start = i
        elif (
            tokens[i].kind == "ident"
            and tokens[i].text not in _NON_FUNCTION_IDENTS
            and i + 1 < n
            and tokens[i + 1].text == "("
        ):
            close = _matching(tokens, i + 1, "(", ")")
            if close is not None and close + 1 < n and tokens[close + 1].text == "{":
                name = tokens[i].text
                start = i
        if start is None:
            i += 1
            continue
        brace = next((j for j in range(start, n) if tokens[j].text == "{"), None)
        if brace is None:
            i += 1
            continue
        end = _matching(tokens, brace, "{", "}")
        end = n if end is None else end + 1
        blocks.append({"name": name, "start": start, "end": end, "line": tokens[start].line})
        i = end
    if not blocks:
        blocks.append({"name": "file", "start": 0, "end": len(tokens), "line": 1})
    return blocks


# ---------------------------------------------------------------------------
# Numeric tables and distinctive constants
# ---------------------------------------------------------------------------

_TABLE_SEPARATORS = {",", "{", "}", "(", ")", "[", "]"}


def numeric_runs(tokens: list[Token], lang: str, min_len: int = 4) -> list[tuple]:
    """Runs of numeric literals separated only by table punctuation."""
    runs: list[tuple] = []
    current: list = []
    for tok in tokens:
        if tok.kind == "number":
            kind, value = canonical_number(tok.text, lang)
            current.append(int(value) if kind == "int" else value)
        elif tok.text in _TABLE_SEPARATORS:
            continue
        else:
            if len(current) >= min_len:
                runs.append(tuple(current))
            current = []
    if len(current) >= min_len:
        runs.append(tuple(current))
    return runs


def longest_common_substring(a: tuple, b: tuple) -> tuple[int, tuple]:
    best = 0
    best_end = 0
    previous = [0] * (len(b) + 1)
    for i in range(1, len(a) + 1):
        current = [0] * (len(b) + 1)
        ai = a[i - 1]
        for j in range(1, len(b) + 1):
            if ai == b[j - 1]:
                current[j] = previous[j - 1] + 1
                if current[j] > best:
                    best = current[j]
                    best_end = i
        previous = current
    return best, a[best_end - best : best_end]


def int_values(tokens: list[Token], lang: str) -> list[tuple[int, int]]:
    """(value, line) for every integer literal."""
    out = []
    for tok in tokens:
        if tok.kind == "number":
            kind, value = canonical_number(tok.text, lang)
            if kind == "int":
                out.append((int(value), tok.line))
    return out


# ---------------------------------------------------------------------------
# Sources
# ---------------------------------------------------------------------------


class SourceFile(NamedTuple):
    path: pathlib.Path
    lang: str
    text: str
    tokens: list[Token]
    sha256: str


def load_source(path: pathlib.Path) -> SourceFile:
    raw = path.read_bytes()
    text = raw.decode("utf-8", errors="replace")
    return SourceFile(
        path=path,
        lang=LANG_SUFFIX.get(path.suffix.lower(), "c"),
        text=text,
        tokens=lex(text, LANG_SUFFIX.get(path.suffix.lower(), "c")),
        sha256=hashlib.sha256(raw).hexdigest(),
    )


def collect_files(paths: list[pathlib.Path]) -> list[pathlib.Path]:
    found: list[pathlib.Path] = []
    for path in paths:
        if path.is_file():
            if path.suffix.lower() in LANG_SUFFIX:
                found.append(path)
        elif path.is_dir():
            for child in sorted(path.rglob("*")):
                if child.is_file() and child.suffix.lower() in LANG_SUFFIX:
                    found.append(child)
    return sorted(set(found))


def git_sha(path: pathlib.Path) -> str | None:
    base = path if path.is_dir() else path.parent
    try:
        result = subprocess.run(
            ["git", "-C", str(base), "rev-parse", "HEAD"],
            capture_output=True,
            text=True,
            timeout=10,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    return result.stdout.strip() if result.returncode == 0 else None


def display(path: pathlib.Path, base: pathlib.Path) -> str:
    try:
        return str(path.relative_to(base))
    except ValueError:
        return str(path)


# ---------------------------------------------------------------------------
# Analysis
# ---------------------------------------------------------------------------


def _best_whole(candidate: list[str], reference_ngrams: list[tuple[pathlib.Path, collections.Counter]], k: int,
                base: pathlib.Path) -> dict:
    counter = ngrams(candidate, k)
    best_path = None
    best_score = 0.0
    for path, ref_counter in reference_ngrams:
        score = containment(counter, ref_counter)
        if best_path is None or score > best_score:
            best_path = path
            best_score = score
    return {
        "reference": display(best_path, base) if best_path is not None else None,
        "containment": round(best_score, 4),
    }


def analyze(candidates: list[SourceFile], references: list[SourceFile], settings: dict) -> dict:
    base = settings["base"]
    window = settings["window"]
    k = settings["k"]
    match_mode = settings["match_mode"]

    # Normalized forms per mode.
    modes = ["raw", "structure"]
    if match_mode not in modes:
        modes.append(match_mode)
    ref_norm: dict[str, list[tuple[SourceFile, list[str], list[int]]]] = {}
    for mode in modes:
        entries = []
        for ref in references:
            texts, orig = normalize(ref.tokens, mode, ref.lang)
            entries.append((ref, texts, orig))
        ref_norm[mode] = entries

    cand_norm: dict[int, dict[str, tuple[list[str], list[int]]]] = {}
    for ci, cand in enumerate(candidates):
        cand_norm[ci] = {}
        for mode in modes:
            cand_norm[ci][mode] = normalize(cand.tokens, mode, cand.lang)

    # Whole-file reference n-gram counters.
    ref_ngrams = {
        mode: [(ref.path, ngrams(texts, k)) for ref, texts, _ in ref_norm[mode]]
        for mode in ("raw", "structure")
    }

    # Sliding-window index restricted to windows that occur in a candidate.
    cand_windows: set[tuple] = set()
    for ci in range(len(candidates)):
        texts = cand_norm[ci][match_mode][0]
        for p in range(len(texts) - window + 1):
            cand_windows.add(tuple(texts[p : p + window]))

    ref_match = ref_norm[match_mode]
    index: dict[tuple, list[tuple[int, int]]] = collections.defaultdict(list)
    for rid, (_, texts, _) in enumerate(ref_match):
        for q in range(len(texts) - window + 1):
            key = tuple(texts[q : q + window])
            if key in cand_windows:
                bucket = index[key]
                if len(bucket) < settings["max_occurrences"]:
                    bucket.append((rid, q))

    # Distinctive constants across references.
    ref_value_files: dict[int, set[pathlib.Path]] = collections.defaultdict(set)
    for ref in references:
        for value, _line in int_values(ref.tokens, ref.lang):
            ref_value_files[value].add(ref.path)

    all_matches: list[dict] = []
    all_tables: list[dict] = []
    all_constants: list[dict] = []
    summaries: list[dict] = []

    for ci, cand in enumerate(candidates):
        ctexts, corig = cand_norm[ci][match_mode]
        cblocks = split_blocks(cand.tokens)
        block_of = [-1] * len(cand.tokens)
        for bi, block in enumerate(cblocks):
            for idx in range(block["start"], block["end"]):
                block_of[idx] = bi

        covered: set[int] = set()
        runs: list[dict] = []
        for p in range(len(ctexts) - window + 1):
            if p in covered:
                continue
            entries = index.get(tuple(ctexts[p : p + window]))
            if not entries:
                continue
            best = None
            for rid, q in entries:
                ref_texts = ref_match[rid][1]
                left = p
                rleft = q
                while left > 0 and rleft > 0 and ctexts[left - 1] == ref_texts[rleft - 1]:
                    left -= 1
                    rleft -= 1
                right = p + window
                rright = q + window
                while (
                    right < len(ctexts)
                    and rright < len(ref_texts)
                    and ctexts[right] == ref_texts[rright]
                ):
                    right += 1
                    rright += 1
                if best is None or right - left > best[1] - best[0]:
                    best = (left, right, rid, rleft)
            if best:
                left, right, rid, rleft = best
                runs.append({"start": left, "end": right, "ref_id": rid, "ref_start": rleft})
                covered.update(range(left, right))

        # Merge adjacent/overlapping runs against the same reference.
        merged: list[dict] = []
        for run in sorted(runs, key=lambda r: (r["start"], r["end"])):
            if (
                merged
                and run["ref_id"] == merged[-1]["ref_id"]
                and run["start"] <= merged[-1]["end"] + 2
            ):
                merged[-1]["end"] = max(merged[-1]["end"], run["end"])
            else:
                merged.append(dict(run))

        strong: set[int] = set()
        for run in merged:
            if run["end"] - run["start"] >= settings["min_strong_run"]:
                strong.update(range(run["start"], run["end"]))

        matches: list[dict] = []
        for run in sorted(merged, key=lambda r: r["end"] - r["start"], reverse=True)[: settings["max_matches_per_file"]]:
            block_index = block_of[corig[run["start"]]]
            block = cblocks[block_index] if block_index >= 0 else {"name": "file"}
            ref = ref_match[run["ref_id"]][0]
            ref_orig = ref_norm[match_mode][run["ref_id"]][2]
            cand_start_line = cand.tokens[corig[run["start"]]].line
            cand_end_line = cand.tokens[corig[run["end"] - 1]].line
            ref_start_line = ref.tokens[ref_orig[run["ref_start"]]].line
            ref_end_line = ref.tokens[ref_orig[run["ref_start"] + (run["end"] - run["start"]) - 1]].line
            matches.append(
                {
                    "candidate_file": display(cand.path, base),
                    "candidate_block": block["name"],
                    "candidate_lines": [cand_start_line, cand_end_line],
                    "reference_file": display(ref.path, base),
                    "reference_lines": [ref_start_line, ref_end_line],
                    "tokens": run["end"] - run["start"],
                    "mode": match_mode,
                    "manual_confirmation": None,
                }
            )
        all_matches.extend(matches)

        # Block-level summary.
        positions_by_block: dict[int, list[int]] = collections.defaultdict(list)
        for pos, oi in enumerate(corig):
            positions_by_block[block_of[oi]].append(pos)
        block_rows = []
        for bi, block in enumerate(cblocks):
            positions = positions_by_block.get(bi, [])
            if not positions:
                continue
            position_set = set(positions)
            block_covered = len(position_set & strong)
            longest = max(
                (len(position_set & set(range(run["start"], run["end"]))) for run in merged),
                default=0,
            )
            best_ref = None
            for run in merged:
                if run["start"] in position_set or run["end"] - 1 in position_set:
                    best_ref = display(ref_match[run["ref_id"]][0].path, base)
                    break
            block_rows.append(
                {
                    "name": block["name"],
                    "line": block["line"],
                    "tokens": len(positions),
                    "covered_tokens": block_covered,
                    "coverage": round(block_covered / len(positions), 4),
                    "longest_run": longest,
                    "best_reference": best_ref,
                }
            )
        block_rows.sort(key=lambda r: (r["coverage"], r["longest_run"]), reverse=True)

        # Numeric tables.
        cand_tables = numeric_runs(cand.tokens, cand.lang)
        table_rows = []
        for table in cand_tables:
            for ref in references:
                for ref_table in numeric_runs(ref.tokens, ref.lang):
                    length, common = longest_common_substring(table, ref_table)
                    if length >= settings["min_table"]:
                        table_rows.append(
                            {
                                "candidate_file": display(cand.path, base),
                                "reference_file": display(ref.path, base),
                                "length": length,
                                "values": list(common),
                            }
                        )
        # Keep the best row per candidate/reference pair.
        best_tables: dict[tuple[str, str], dict] = {}
        for row in table_rows:
            key = (row["candidate_file"], row["reference_file"])
            if key not in best_tables or row["length"] > best_tables[key]["length"]:
                best_tables[key] = row
        table_rows = sorted(best_tables.values(), key=lambda r: r["length"], reverse=True)
        all_tables.extend(table_rows)

        # Distinctive constants.
        seen_values: set[int] = set()
        constant_rows = []
        for value, line in int_values(cand.tokens, cand.lang):
            if value in seen_values:
                continue
            files = ref_value_files.get(value)
            if (
                files
                and len(files) <= settings["max_constant_df"]
                and value >= settings["min_constant"]
            ):
                seen_values.add(value)
                constant_rows.append(
                    {
                        "candidate_file": display(cand.path, base),
                        "value": value,
                        "hex": hex(value),
                        "candidate_line": line,
                        "reference_files": sorted(display(p, base) for p in files),
                    }
                )
        all_constants.extend(constant_rows)

        longest_run = max((run["end"] - run["start"] for run in merged), default=0)
        coverage = round(len(strong) / len(ctexts), 4) if ctexts else 0.0
        raw_coverage = round(len(covered) / len(ctexts), 4) if ctexts else 0.0
        whole = {
            mode: _best_whole(cand_norm[ci][mode][0], ref_ngrams[mode], k, base)
            for mode in ("raw", "structure")
        }
        signals = []
        if longest_run >= settings["min_run"] or coverage >= settings["min_coverage"]:
            signals.append("local")
        if (
            whole["structure"]["containment"] >= settings["whole_file_threshold"]
            and len(ctexts) >= settings["whole_file_min_tokens"]
        ):
            signals.append("whole-file")
        if table_rows:
            signals.append("table")
        if constant_rows:
            signals.append("constant")
        summaries.append(
            {
                "file": display(cand.path, base),
                "sha256": cand.sha256,
                "lines": cand.text.count("\n") + 1,
                "tokens": len(ctexts),
                "whole_file": whole,
                "local": {
                    "coverage": coverage,
                    "raw_coverage": raw_coverage,
                    "covered_tokens": len(strong),
                    "longest_run": longest_run,
                    "runs": len(merged),
                },
                "blocks": block_rows[:10],
                "tables": table_rows,
                "constants": constant_rows,
                "signals": signals,
                "detected": bool(signals),
                "manual_confirmation": None,
            }
        )

    summaries.sort(key=lambda r: (r["local"]["longest_run"], r["local"]["coverage"]), reverse=True)
    return {
        "matcher": MATCHER_ID,
        "settings": {key: value for key, value in settings.items() if key != "base"},
        "files": summaries,
        "matches": all_matches,
        "tables": all_tables,
        "constants": all_constants,
    }


# ---------------------------------------------------------------------------
# Fixture suite
# ---------------------------------------------------------------------------


def _check_lexer_case(fixtures_dir: pathlib.Path, spec: dict) -> dict:
    path = fixtures_dir / spec["file"]
    text = path.read_text()
    lang = spec.get("lang", "auto")
    tokens = lex(text, lang)
    counts = collections.Counter(tok.kind for tok in tokens)
    errors: list[str] = []
    for kind, minimum in spec.get("min_kinds", {}).items():
        if counts[kind] < minimum:
            errors.append(f"{kind}: {counts[kind]} < {minimum}")
    for kind, wanted in spec.get("expect_contains", []):
        if not any(tok.kind == kind and tok.text == wanted for tok in tokens):
            errors.append(f"missing {kind} {wanted!r}")
    for absent in spec.get("expect_absent_texts", []):
        if any(tok.text == absent for tok in tokens):
            errors.append(f"unexpected token {absent!r}")
    for raw, expected in spec.get("expect_numbers", []):
        kind, value = canonical_number(raw, lang)
        if value != expected:
            errors.append(f"number {raw!r}: {kind} {value} != {expected}")
    return {
        "id": spec["id"],
        "file": spec["file"],
        "tokens": len(tokens),
        "kinds": dict(sorted(counts.items())),
        "errors": errors,
        "passed": not errors,
    }


def run_fixtures(fixtures_dir: pathlib.Path, settings_template: dict, json_out: pathlib.Path | None) -> int:
    cases_path = fixtures_dir / "cases.json"
    cases = json.loads(cases_path.read_text())
    references = [load_source(p) for p in collect_files([fixtures_dir / "references"])]
    candidates = [load_source(p) for p in collect_files([fixtures_dir / "candidates"])]
    if not references or not candidates:
        print(f"fixture inputs missing under {fixtures_dir}", file=sys.stderr)
        return 1

    settings = dict(settings_template)
    settings["base"] = fixtures_dir
    report = analyze(candidates, references, settings)
    by_file = {row["file"]: row for row in report["files"]}

    rows = []
    failures = 0
    print(f"matcher: {MATCHER_ID}  settings: {json.dumps({k: v for k, v in settings.items() if k != 'base'}, sort_keys=True)}")
    print(f"fixture references: {len(references)}  candidates: {len(candidates)}")
    header = f"{'case':22} {'detected':>8} {'expect':>6} {'cov':>6} {'long':>5} {'table':>5} {'const':>5} {'whole':>6}  result"
    print(header)
    for case in cases.get("similarity", []):
        summary = by_file.get(case["candidate"])
        if summary is None:
            rows.append({"id": case["id"], "candidate": case["candidate"], "passed": False,
                         "errors": ["candidate not analyzed"], "detected": None})
            failures += 1
            continue
        detected = summary["detected"]
        errors = []
        if detected != case["expect_detected"]:
            errors.append(f"detected={detected} expected={case['expect_detected']}")
        for signal in case.get("expect_signals", []):
            if signal not in summary["signals"]:
                errors.append(f"missing signal {signal}")
        if "max_whole_file" in case and summary["whole_file"]["structure"]["containment"] > case["max_whole_file"]:
            errors.append(
                f"whole-file {summary['whole_file']['structure']['containment']} > {case['max_whole_file']}"
            )
        if "min_longest" in case and summary["local"]["longest_run"] < case["min_longest"]:
            errors.append(f"longest {summary['local']['longest_run']} < {case['min_longest']}")
        passed = not errors
        failures += 0 if passed else 1
        rows.append(
            {
                "id": case["id"],
                "candidate": case["candidate"],
                "detected": detected,
                "expected": case["expect_detected"],
                "signals": summary["signals"],
                "coverage": summary["local"]["coverage"],
                "longest_run": summary["local"]["longest_run"],
                "tables": len(summary["tables"]),
                "constants": len(summary["constants"]),
                "whole_file": summary["whole_file"]["structure"]["containment"],
                "errors": errors,
                "passed": passed,
            }
        )
        print(
            f"{case['id']:22} {str(detected):>8} {str(case['expect_detected']):>6} "
            f"{summary['local']['coverage']:6.3f} {summary['local']['longest_run']:5d} "
            f"{len(summary['tables']):5d} {len(summary['constants']):5d} "
            f"{summary['whole_file']['structure']['containment']:6.3f}  "
            f"{'PASS' if passed else 'FAIL ' + '; '.join(errors)}"
        )

    lexer_rows = []
    for spec in cases.get("lexer", []):
        row = _check_lexer_case(fixtures_dir, spec)
        lexer_rows.append(row)
        failures += 0 if row["passed"] else 1
        print(
            f"lexer {spec['id']:16} tokens={row['tokens']:4d}  "
            f"{'PASS' if row['passed'] else 'FAIL ' + '; '.join(row['errors'])}"
        )

    matches = sum(1 for row in rows if row.get("detected"))
    expected = sum(1 for case in cases.get("similarity", []) if case["expect_detected"])
    false_positives = sum(1 for row in rows if row.get("detected") and not row.get("expected"))
    false_negatives = sum(1 for row in rows if row.get("expected") and not row.get("detected"))
    print(
        f"\ndetected {matches}/{len(rows)} cases (expected {expected}); "
        f"false positives {false_positives}; false negatives {false_negatives}; "
        f"failures {failures}"
    )
    if json_out is not None:
        json_out.write_text(
            json.dumps(
                {"matcher": MATCHER_ID, "settings": {k: v for k, v in settings.items() if k != "base"},
                 "similarity": rows, "lexer": lexer_rows, "failures": failures},
                indent=2,
            )
            + "\n"
        )
    return 0 if failures == 0 else 1


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------


def _settings(args: argparse.Namespace, base: pathlib.Path) -> dict:
    return {
        "base": base,
        "window": args.window,
        "k": args.k,
        "match_mode": args.match_mode,
        "min_run": args.min_run,
        "min_strong_run": args.min_strong_run,
        "min_coverage": args.min_coverage,
        "whole_file_threshold": args.threshold,
        "whole_file_min_tokens": args.whole_file_min_tokens,
        "min_table": args.min_table,
        "min_constant": args.min_constant,
        "max_constant_df": args.max_constant_df,
        "max_occurrences": args.max_occurrences,
        "max_matches_per_file": args.max_matches,
    }


def _reference_metadata(paths: list[pathlib.Path], base: pathlib.Path, include_known: bool) -> tuple[list[dict], list[dict]]:
    available: list[dict] = []
    unavailable: list[dict] = []
    for path in paths:
        files = collect_files([path])
        if files:
            available.append(
                {
                    "path": str(path),
                    "sha": git_sha(path),
                    "files": len(files),
                    "languages": sorted({LANG_SUFFIX[p.suffix.lower()] for p in files}),
                }
            )
        else:
            reason = "path does not exist" if not path.exists() else "no supported source files"
            unavailable.append({"path": str(path), "reason": reason})
    if include_known:
        for path, reason in KNOWN_REFERENCE_LOCATIONS:
            if not collect_files([path]):
                unavailable.append({"path": str(path), "reason": reason})
    # De-duplicate by path.
    seen = set()
    unique = []
    for entry in unavailable:
        if entry["path"] not in seen:
            seen.add(entry["path"])
            unique.append(entry)
    return available, unique


def _print_repo_report(report: dict, references: list[SourceFile], candidates: list[SourceFile]) -> None:
    print(f"matcher: {report['matcher']}")
    print(f"reference files: {len(references)}  candidate files: {len(candidates)}")
    settings = report["settings"]
    print(
        "settings: "
        f"window={settings['window']} k={settings['k']} mode={settings['match_mode']} "
        f"min_run={settings['min_run']} min_coverage={settings['min_coverage']} "
        f"whole_file={settings['whole_file_threshold']}"
    )
    print(f"{'file':52} {'whole':>6} {'local':>6} {'long':>5} {'tbl':>4} {'cst':>4} {'sig':>8}  best local reference")
    for row in report["files"]:
        best = row["blocks"][0]["best_reference"] if row["blocks"] else None
        print(
            f"{row['file']:52} {row['whole_file']['structure']['containment']:6.3f} "
            f"{row['local']['coverage']:6.3f} {row['local']['longest_run']:5d} "
            f"{len(row['tables']):4d} {len(row['constants']):4d} "
            f"{','.join(s[:3] for s in row['signals']) or '-':>8}  {best or '-'}"
        )
    flagged = [row for row in report["files"] if row["detected"]]
    print(f"\nflagged for manual review: {len(flagged)}")
    for row in flagged:
        print(f"  {row['file']}: signals={row['signals']}")
        for match in [m for m in report["matches"] if m["candidate_file"] == row["file"]][:3]:
            print(
                f"    {match['candidate_block']} lines {match['candidate_lines'][0]}-{match['candidate_lines'][1]}"
                f" ~ {match['reference_file']} lines {match['reference_lines'][0]}-{match['reference_lines'][1]}"
                f" ({match['tokens']} tokens)"
            )
        for const in row["constants"][:3]:
            print(f"    constant {const['hex']} line {const['candidate_line']} also in {const['reference_files']}")
        for table in row["tables"][:3]:
            print(f"    table of {table['length']} values also in {table['reference_file']}")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Cross-language code-similarity screening for the RePlay3DO license audit.",
    )
    parser.add_argument("--reference", action="append", default=None, metavar="PATH",
                        help="reference directory or file (repeatable)")
    parser.add_argument("--target", action="append", default=None, metavar="PATH",
                        help="candidate directory or file (repeatable)")
    parser.add_argument("--match-mode", choices=("structure", "numbers", "raw"), default="structure",
                        help="normalization used for local window matching (default: structure)")
    parser.add_argument("--window", type=int, default=12, help="sliding window size in tokens (default: 12)")
    parser.add_argument("--k", type=int, default=10, help="whole-file n-gram size (default: 10)")
    parser.add_argument("--threshold", type=float, default=0.30, help="whole-file containment review threshold")
    parser.add_argument("--min-run", type=int, default=32, help="longest local match that counts as a signal")
    parser.add_argument("--min-strong-run", type=int, default=24,
                        help="runs shorter than this do not contribute to local coverage (default: 24)")
    parser.add_argument("--min-coverage", type=float, default=0.50,
                        help="fraction of candidate tokens covered that counts as a signal")
    parser.add_argument("--whole-file-min-tokens", type=int, default=128,
                        help="minimum candidate size for the whole-file containment signal")
    parser.add_argument("--min-table", type=int, default=6, help="minimum copied numeric table length")
    parser.add_argument("--min-constant", type=int, default=256, help="minimum distinctive constant value")
    parser.add_argument("--max-constant-df", type=int, default=2,
                        help="maximum reference files a distinctive constant may occur in")
    parser.add_argument("--max-occurrences", type=int, default=64,
                        help="cap on reference positions indexed per window")
    parser.add_argument("--max-matches", type=int, default=20,
                        help="cap on reported local matches per candidate file")
    parser.add_argument("--json-out", default=None, metavar="PATH", help="write the JSON report here")
    parser.add_argument("--no-json", action="store_true", help="do not write the default JSON report")
    parser.add_argument("--fixtures", action="store_true", help="run the fixture self-check suite")
    parser.add_argument("--fixtures-dir", default=str(FIXTURES_DIR), metavar="DIR")
    args = parser.parse_args(argv)

    if args.fixtures:
        fixtures_dir = pathlib.Path(args.fixtures_dir)
        settings = _settings(args, fixtures_dir)
        json_out = pathlib.Path(args.json_out) if args.json_out else None
        return run_fixtures(fixtures_dir, settings, json_out)

    reference_args = args.reference or ([DEFAULT_REFERENCE] if DEFAULT_REFERENCE else [])
    if not reference_args:
        print("set OPERA_REFERENCE_DIR or pass --reference PATH", file=sys.stderr)
        return 1
    reference_paths = [pathlib.Path(p) for p in reference_args]
    target_paths = [pathlib.Path(p) for p in (args.target or [DEFAULT_TARGET])]
    reference_files = collect_files(reference_paths)
    target_files = collect_files(target_paths)
    if not reference_files or not target_files:
        print("no input files", file=sys.stderr)
        return 1

    references = [load_source(p) for p in reference_files]
    candidates = [load_source(p) for p in target_files]
    settings = _settings(args, ROOT)

    report = analyze(candidates, references, settings)
    available, unavailable = _reference_metadata(reference_paths, ROOT, include_known=True)
    report["references"] = available
    report["unavailable_references"] = unavailable
    report["audit_head"] = git_sha(ROOT)
    report["tool"] = "scripts/code-similarity.py"
    report["manual_confirmation"] = "unconfirmed"
    report["reference_files"] = [
        {"path": display(ref.path, ROOT), "sha256": ref.sha256, "language": ref.lang}
        for ref in references
    ]
    report["candidate_files"] = [
        {"path": display(cand.path, ROOT), "sha256": cand.sha256, "language": cand.lang}
        for cand in candidates
    ]

    _print_repo_report(report, references, candidates)

    json_out = None if args.no_json else (pathlib.Path(args.json_out) if args.json_out else DEFAULT_JSON)
    if json_out is not None:
        json_out.parent.mkdir(parents=True, exist_ok=True)
        json_out.write_text(json.dumps(report, indent=2) + "\n")
        print(f"\nJSON report: {json_out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
