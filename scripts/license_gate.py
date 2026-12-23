#!/usr/bin/env python3
"""Validate license-analyzer JSON reports and apply the license quality gate.

Modes:
  report    print a summary; never fail on findings (default)
  gate      fail on unapproved blocking findings or incomplete analysis
  baseline  write/refresh the baseline; existing approvals are preserved
  diff      print findings added since / resolved against the baseline

A baseline entry records a known finding and its approval state. Recording a
finding is not an approval: only ``"approval": "approved"`` clears a blocker
in ``gate`` mode, and that field is an Owner decision.
"""
import argparse
import json
import sys

REQUIRED_TOP = [
    "schema_version", "tool", "tool_version", "status",
    "analysis_scope", "evidence", "summary", "diagnostics",
]
PINNED_SCHEMA = "1"

BLOCKING_DISPOSITIONS = {"MERGE_BLOCKER"}
BLOCKING_SEVERITIES = {"CRITICAL", "MAJOR"}


def die(message):
    print(f"license-gate: {message}", file=sys.stderr)
    sys.exit(2)


def load(path):
    with open(path, "rb") as handle:
        raw = handle.read()
    try:
        doc = json.loads(raw)
    except json.JSONDecodeError as exc:
        die(f"{path}: not valid JSON: {exc}")
    missing = [key for key in REQUIRED_TOP if key not in doc]
    if missing:
        die(f"{path}: missing required fields {missing}")
    if doc["schema_version"] != PINNED_SCHEMA:
        die(f"{path}: unsupported schema_version {doc['schema_version']!r}")
    if doc["tool"] != "license-analyzer":
        die(f"{path}: unexpected tool {doc['tool']!r}")
    if not isinstance(doc["diagnostics"], list):
        die(f"{path}: diagnostics is not a list")
    # Summary counters must agree with the diagnostics they summarise.
    summary = doc["summary"]
    if summary.get("diagnostics") != len(doc["diagnostics"]):
        die(f"{path}: summary.diagnostics does not match the diagnostics list")
    blockers = sum(1 for d in doc["diagnostics"] if is_blocking(d))
    if summary.get("merge_blockers") != blockers:
        die(f"{path}: summary.merge_blockers does not match the list")
    return doc


def subject(diag):
    location = diag.get("location") or {}
    return location.get("path") or diag.get("detected") or diag.get("title") or "-"


def key(diag):
    return f'{diag["id"]}:{subject(diag)}'


def findings(doc):
    out = []
    for diag in doc["diagnostics"]:
        missing = [k for k in ("id", "severity", "disposition", "message")
                   if k not in diag]
        if missing:
            die(f"diagnostic {diag.get('title', '?')!r} is missing {missing}")
        out.append({
            "key": key(diag),
            "id": diag["id"],
            "severity": diag["severity"],
            "disposition": diag["disposition"],
            "subject": subject(diag),
            "message": diag["message"],
        })
    return out


def is_blocking(finding):
    return (
        finding["disposition"] in BLOCKING_DISPOSITIONS
        or finding["severity"] in BLOCKING_SEVERITIES
    )


def load_baseline(path):
    try:
        with open(path, "r", encoding="utf-8") as handle:
            doc = json.load(handle)
    except FileNotFoundError:
        return {"schema": "replay3do-license-baseline/1", "entries": []}
    except json.JSONDecodeError as exc:
        die(f"{path}: not valid JSON: {exc}")
    if doc.get("schema") != "replay3do-license-baseline/1":
        die(f"{path}: unsupported baseline schema")
    if not isinstance(doc.get("entries"), list):
        die(f"{path}: entries is not a list")
    for entry in doc["entries"]:
        if not isinstance(entry, dict) or "key" not in entry:
            die(f"{path}: each baseline entry must be an object with a key")
        if entry.get("approval") not in ("pending", "approved", "rejected"):
            die(f"{path}: entry {entry.get('key')} has an invalid approval state")
    return doc


def write_baseline(path, entries):
    doc = {"schema": "replay3do-license-baseline/1", "entries": entries}
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(doc, handle, indent=2, ensure_ascii=False)
        handle.write("\n")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--mode", default="report",
                        choices=["report", "gate", "baseline", "diff"])
    parser.add_argument("--scan", required=True)
    parser.add_argument("--dependencies", required=True)
    parser.add_argument("--baseline", default="docs/license-analysis/baseline.json")
    parser.add_argument("--tool-version", default="0.1.0")
    args = parser.parse_args()

    scan = load(args.scan)
    deps = load(args.dependencies)
    for name, doc in (("scan", scan), ("dependencies", deps)):
        if doc["tool_version"] != args.tool_version:
            die(f"{name}: tool_version {doc['tool_version']!r} is not the pinned "
                f"{args.tool_version!r}")
        if args.tool_version == "0.1.0" and doc["status"] != "COMPLETE":
            die(f"{name}: analysis status is {doc['status']}, not COMPLETE")

    current = findings(scan) + findings(deps)
    by_id = {}
    for finding in current:
        by_id.setdefault(finding["id"], 0)
        by_id[finding["id"]] += 1
    blocking = [f for f in current if is_blocking(f)]
    print(f"license-gate: {len(current)} findings, {len(blocking)} blocking "
          f"({', '.join(f'{k}x{v}' for k, v in sorted(by_id.items()))})")

    baseline = load_baseline(args.baseline)
    known = {entry["key"]: entry for entry in baseline["entries"]}

    if args.mode == "report":
        return 0

    if args.mode == "baseline":
        entries = []
        for finding in current:
            old = known.get(finding["key"], {})
            entries.append({
                **finding,
                "reason": old.get("reason", "Triage pending"),
                "approval": old.get("approval", "pending"),
            })
        write_baseline(args.baseline, entries)
        print(f"license-gate: baseline written to {args.baseline} "
              f"({len(entries)} entries, approvals unchanged)")
        return 0

    if args.mode == "diff":
        current_by_key = {f["key"]: f for f in current}
        added = [f for f in current if f["key"] not in known]
        resolved = [e for e in baseline["entries"] if e["key"] not in current_by_key]
        changed = [
            (known[f["key"]], f) for f in current
            if f["key"] in known
            and (known[f["key"]].get("severity") != f["severity"]
                 or known[f["key"]].get("disposition") != f["disposition"])
        ]
        for finding in added:
            print(f"ADDED    {finding['severity']:8} {finding['key']}  {finding['message']}")
        for entry in resolved:
            print(f"RESOLVED {entry['severity']:8} {entry['key']}")
        for old, new in changed:
            print(f"CHANGED  {new['key']}: {old.get('severity')}/{old.get('disposition')}"
                  f" -> {new['severity']}/{new['disposition']}")
        print(f"license-gate: {len(added)} added, {len(resolved)} resolved, "
              f"{len(changed)} changed")
        return 0

    # gate
    failures = 0
    for finding in blocking:
        entry = known.get(finding["key"])
        if entry is None:
            print(f"GATE: unbaselined blocker {finding['key']} ({finding['severity']})")
            failures += 1
        elif entry.get("approval") != "approved":
            print(f"GATE: unapproved blocker {finding['key']} "
                  f"({finding['severity']}, approval={entry.get('approval')})")
            failures += 1
        elif (entry.get("severity") != finding["severity"]
              or entry.get("disposition") != finding["disposition"]):
            # An approval is bound to what was triaged; an escalation is a
            # new finding and needs a new decision.
            print(f"GATE: blocker {finding['key']} changed since approval "
                  f"({entry.get('severity')}/{entry.get('disposition')} -> "
                  f"{finding['severity']}/{finding['disposition']})")
            failures += 1
    if scan["status"] != "COMPLETE" or deps["status"] != "COMPLETE":
        print(f"GATE: incomplete analysis ({scan['status']}, {deps['status']})")
        failures += 1
    if failures:
        print(f"license-gate: FAILED ({failures})")
        return 1
    print("license-gate: PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
