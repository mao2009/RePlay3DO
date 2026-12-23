#!/usr/bin/env python3
"""Validate license-analyzer JSON reports and apply the license quality gate.

Modes:
  report    print a summary; never fail on findings (default)
  gate      fail on unapproved blocking findings or incomplete analysis
  baseline  write/refresh the baseline; existing approvals are preserved only
            for the exact same finding content
  diff      print findings added/resolved/changed against the baseline

A baseline entry records a known finding and its approval state. Recording a
finding is not an approval: only ``"approval": "approved"`` clears a blocker
in ``gate`` mode, and that field is an Owner decision.

Approvals are bound to the finding's stable fingerprint (diagnostic id +
severity + disposition + location + detected + message + evidence). When the
finding changes, the fingerprint changes, the old entry is stale and its
approval is never carried over to the new finding.

The JSON is validated strictly (required fields, types, enum values, summary
consistency). An unknown severity or disposition is a format error, never a
non-blocking finding.
"""
import argparse
import json
import re
import subprocess
import sys
from collections import Counter
from dataclasses import dataclass

BASELINE_SCHEMA = "replay3do-license-baseline/3"
LEGACY_BASELINE_SCHEMAS = {
    "replay3do-license-baseline/1",
    "replay3do-license-baseline/2",
}
PINNED_FINGERPRINT_VERSION = 2

SEVERITIES = ["INFO", "MINOR", "MEDIUM", "MAJOR", "CRITICAL"]
DISPOSITIONS = ["MERGE_BLOCKER", "FOLLOW_UP", "OPTIONAL"]
STATUSES = ["COMPLETE", "ANALYSIS_INCOMPLETE", "FAILED"]
KINDS = [
    "scan",
    "dependencies",
    "check",
    "report",
    "provenance",
    "compare",
    "package-audit",
    "contract-change",
    "validate-contract",
]
APPROVAL_STATES = ["pending", "approved", "rejected"]
BLOCKING_SEVERITIES = {"CRITICAL", "MAJOR"}
FINGERPRINT = re.compile(r"^sha256:[0-9a-f]{64}$")
TOOL_STAMP = re.compile(
    r"commit (?P<commit>[0-9a-fA-F]{40,64}|unknown), "
    r"dirty (?P<dirty>true|false|unknown), "
    r"profile (?P<profile>[A-Za-z0-9_-]+)"
)

REQUIRED_TOP = [
    "schema_version",
    "tool",
    "tool_version",
    "status",
    "analysis",
    "analysis_scope",
    "evidence",
    "summary",
    "diagnostics",
]
ALLOWED_TOP = set(REQUIRED_TOP) | {"details"}

DIAGNOSTIC_REQUIRED = [
    "id",
    "severity",
    "disposition",
    "title",
    "message",
    "location",
    "detected",
    "rationale",
    "identity",
    "fingerprint",
]
DIAGNOSTIC_OPTIONAL = [
    "conditions",
    "unverified",
    "suggestions",
    "references",
    "evidence",
]
LOCATION_KEYS = {"path", "line", "end_line", "region"}
EVIDENCE_KEYS = {
    "head_sha",
    "worktree_dirty",
    "contract_digest",
    "input_digest",
    "compared_ref",
    "tools",
    "execution_failures",
    "approval",
}
SUMMARY_KEYS = [
    "diagnostics",
    "merge_blockers",
    "critical",
    "major",
    "medium",
    "minor",
    "info",
    "by_id",
]
SCOPE_KEYS = {
    "root",
    "included",
    "excluded",
    "analyzed_files",
    "analyzed_bytes",
    "skipped",
    "unsupported",
    "limits",
}


def die(message):
    print(f"license-gate: {message}", file=sys.stderr)
    sys.exit(2)


def expect(condition, message):
    if not condition:
        die(message)


def is_str(value):
    return isinstance(value, str)


def is_int(value):
    return isinstance(value, int) and not isinstance(value, bool)


def is_str_list(value):
    return isinstance(value, list) and all(is_str(item) for item in value)


def _reject_duplicate_keys(pairs):
    """object_pairs_hook: a duplicate key is an ambiguous document, not a
    last-one-wins value. This applies to every nested object."""
    seen = {}
    for key, value in pairs:
        if key in seen:
            die(f"duplicate JSON key {key!r}")
        seen[key] = value
    return seen


def load_json(path, missing_ok=False):
    try:
        with open(path, "rb") as handle:
            raw = handle.read()
    except FileNotFoundError:
        if missing_ok:
            return None
        die(f"{path}: cannot be read: file not found")
    except OSError as exc:
        die(f"{path}: cannot be read: {exc}")
    try:
        return json.loads(raw, object_pairs_hook=_reject_duplicate_keys)
    except json.JSONDecodeError as exc:
        die(f"{path}: not valid JSON: {exc}")
    except UnicodeDecodeError as exc:
        die(f"{path}: not valid UTF-8 JSON: {exc}")


# --------------------------------------------------------------------------
# Report validation
# --------------------------------------------------------------------------


def validate_location(path, location):
    expect(isinstance(location, dict), f"{path}: location is not an object")
    unknown = set(location) - LOCATION_KEYS
    expect(not unknown, f"{path}: location has unknown fields {sorted(unknown)}")
    for key in ("path", "region"):
        if key in location:
            expect(is_str(location[key]), f"{path}: location.{key} is not a string")
    for key in ("line", "end_line"):
        if key in location:
            expect(
                is_int(location[key]) and location[key] >= 1,
                f"{path}: location.{key} is not a positive integer",
            )


def validate_diagnostic(path, index, diagnostic):
    where = f"{path}: diagnostic #{index}"
    expect(isinstance(diagnostic, dict), f"{where} is not an object")
    missing = [key for key in DIAGNOSTIC_REQUIRED if key not in diagnostic]
    expect(not missing, f"{where} is missing {missing}")
    unknown = set(diagnostic) - set(DIAGNOSTIC_REQUIRED) - set(DIAGNOSTIC_OPTIONAL)
    expect(not unknown, f"{where} has unknown fields {sorted(unknown)}")
    expect(
        is_str(diagnostic["id"]) and re.fullmatch(r"LIC[0-9]{3}", diagnostic["id"]),
        f"{where}: id {diagnostic['id']!r} is not a LICnnn diagnostic id",
    )
    expect(
        diagnostic["severity"] in SEVERITIES,
        f"{where}: unknown severity {diagnostic['severity']!r} (known: {SEVERITIES})",
    )
    expect(
        diagnostic["disposition"] in DISPOSITIONS,
        f"{where}: unknown disposition {diagnostic['disposition']!r} "
        f"(known: {DISPOSITIONS})",
    )
    for key in ("title", "message", "detected", "rationale", "identity", "fingerprint"):
        expect(is_str(diagnostic[key]), f"{where}: {key} is not a string")
    for key in ("identity", "fingerprint"):
        expect(
            FINGERPRINT.fullmatch(diagnostic[key]),
            f"{where}: {key} {diagnostic[key]!r} is not sha256:<64 hex>",
        )
    validate_location(where, diagnostic["location"])
    for key in DIAGNOSTIC_OPTIONAL:
        if key in diagnostic:
            expect(is_str_list(diagnostic[key]), f"{where}: {key} is not a string list")


def validate_scope(path, scope):
    expect(isinstance(scope, dict), f"{path}: analysis_scope is not an object")
    unknown = set(scope) - SCOPE_KEYS
    expect(not unknown, f"{path}: analysis_scope has unknown fields {sorted(unknown)}")
    expect(is_str(scope.get("root")), f"{path}: analysis_scope.root is missing")
    for key in ("analyzed_files",):
        if key in scope:
            expect(
                is_int(scope[key]) and scope[key] >= 0,
                f"{path}: analysis_scope.{key} is not a non-negative integer",
            )
    if "analyzed_bytes" in scope:
        expect(
            is_int(scope["analyzed_bytes"]) and scope["analyzed_bytes"] >= 0,
            f"{path}: analysis_scope.analyzed_bytes is not a non-negative integer",
        )
    for key in ("included",):
        if key in scope:
            expect(is_str_list(scope[key]), f"{path}: analysis_scope.{key} is not a string list")
    for key, fields in (
        ("excluded", ("pattern", "reason", "origin")),
        ("skipped", ("path", "reason")),
        ("unsupported", ("area", "reason")),
    ):
        if key in scope:
            expect(isinstance(scope[key], list), f"{path}: analysis_scope.{key} is not a list")
            for item in scope[key]:
                expect(isinstance(item, dict), f"{path}: analysis_scope.{key} item is not an object")
                for field in fields:
                    expect(
                        is_str(item.get(field)),
                        f"{path}: analysis_scope.{key} item has no string {field}",
                    )


def validate_tools(path, tools):
    expect(isinstance(tools, list), f"{path}: evidence.tools is not a list")
    for tool in tools:
        expect(isinstance(tool, dict), f"{path}: evidence.tools item is not an object")
        expect(is_str(tool.get("name")), f"{path}: tool entry has no name")
        expect(is_str(tool.get("status")), f"{path}: tool {tool.get('name')} has no status")
        for key in ("version", "detail"):
            if key in tool:
                expect(is_str(tool[key]), f"{path}: tool {tool['name']}.{key} is not a string")


def validate_evidence(path, evidence):
    expect(isinstance(evidence, dict), f"{path}: evidence is not an object")
    unknown = set(evidence) - EVIDENCE_KEYS
    expect(not unknown, f"{path}: evidence has unknown fields {sorted(unknown)}")
    for key in ("head_sha", "contract_digest", "input_digest", "compared_ref"):
        if key in evidence:
            expect(is_str(evidence[key]), f"{path}: evidence.{key} is not a string")
    if "worktree_dirty" in evidence:
        expect(
            isinstance(evidence["worktree_dirty"], bool),
            f"{path}: evidence.worktree_dirty is not a boolean",
        )
    if "tools" in evidence:
        validate_tools(path, evidence["tools"])
    if "execution_failures" in evidence:
        failures = evidence["execution_failures"]
        expect(isinstance(failures, list), f"{path}: evidence.execution_failures is not a list")
        for failure in failures:
            expect(
                isinstance(failure, dict)
                and is_str(failure.get("tool"))
                and is_str(failure.get("message")),
                f"{path}: execution failure needs tool and message",
            )


def validate_summary(path, summary, diagnostics):
    expect(isinstance(summary, dict), f"{path}: summary is not an object")
    missing = [key for key in SUMMARY_KEYS if key not in summary]
    expect(not missing, f"{path}: summary is missing {missing}")
    expect(
        set(summary) == set(SUMMARY_KEYS),
        f"{path}: summary has unknown fields {sorted(set(summary) - set(SUMMARY_KEYS))}",
    )
    for key in SUMMARY_KEYS:
        if key == "by_id":
            continue
        expect(
            is_int(summary[key]) and summary[key] >= 0,
            f"{path}: summary.{key} is not a non-negative integer",
        )
    by_id = summary["by_id"]
    expect(isinstance(by_id, dict), f"{path}: summary.by_id is not an object")
    for key, value in by_id.items():
        expect(
            is_int(value) and value >= 0,
            f"{path}: summary.by_id[{key!r}] is not a non-negative integer",
        )

    severity_counts = Counter(d["severity"] for d in diagnostics)
    id_counts = Counter(d["id"] for d in diagnostics)
    expected = {
        "diagnostics": len(diagnostics),
        "merge_blockers": sum(
            1 for d in diagnostics if d["disposition"] == "MERGE_BLOCKER"
        ),
        "critical": severity_counts["CRITICAL"],
        "major": severity_counts["MAJOR"],
        "medium": severity_counts["MEDIUM"],
        "minor": severity_counts["MINOR"],
        "info": severity_counts["INFO"],
    }
    for key, value in expected.items():
        expect(
            summary[key] == value,
            f"{path}: summary.{key} is {summary[key]} but the diagnostics say {value}",
        )
    expect(
        dict(by_id) == dict(id_counts),
        f"{path}: summary.by_id does not match the diagnostics",
    )


def validate_analysis(path, analysis, expected_kind):
    expect(isinstance(analysis, dict), f"{path}: analysis is not an object")
    allowed = {
        "kind",
        "repository",
        "source_head",
        "source_prefix",
        "config_digest",
        "input_digest",
        "fingerprint_version",
        "tool_build",
        "session",
    }
    expect(
        not set(analysis) - allowed,
        f"{path}: analysis has unknown fields {sorted(set(analysis) - allowed)}",
    )
    expect(
        analysis.get("kind") in KINDS,
        f"{path}: analysis.kind {analysis.get('kind')!r} is not a known analysis kind",
    )
    if expected_kind is not None:
        expect(
            analysis["kind"] == expected_kind,
            f"{path}: this is a {analysis['kind']} report, expected {expected_kind}",
        )
    expect(is_str(analysis.get("tool_build")) and analysis["tool_build"],
           f"{path}: analysis.tool_build is missing")
    expect(
        is_str(analysis.get("session")) and FINGERPRINT.fullmatch(analysis["session"]),
        f"{path}: analysis.session is not a sha256 digest",
    )
    expect(
        analysis.get("fingerprint_version") == PINNED_FINGERPRINT_VERSION,
        f"{path}: fingerprint_version {analysis.get('fingerprint_version')!r} is not the "
        f"pinned {PINNED_FINGERPRINT_VERSION}",
    )
    for key in ("repository", "source_head", "source_prefix", "config_digest", "input_digest"):
        if key in analysis:
            expect(is_str(analysis[key]), f"{path}: analysis.{key} is not a string")


def validate_build_manifest(path, args):
    """The formal gate accepts only an artifact with a verified provenance
    manifest (see license-analyzer-rs scripts/build-provenance.py)."""
    doc = load_json(path)
    expect(isinstance(doc, dict), f"{path}: build manifest is not an object")
    expect(
        doc.get("schema_version") == "1",
        f"{path}: unsupported build manifest schema {doc.get('schema_version')!r}",
    )
    git = doc.get("git")
    source = doc.get("source")
    build = doc.get("build")
    artifact = doc.get("artifact")
    for name, value in (("git", git), ("source", source), ("build", build), ("artifact", artifact)):
        expect(isinstance(value, dict), f"{path}: build manifest has no {name} object")
    commit = git.get("commit")
    expect(
        is_str(commit) and re.fullmatch(r"[0-9a-fA-F]{40}|[0-9a-fA-F]{64}", commit),
        f"{path}: build manifest commit is not a full SHA",
    )
    expect(
        git.get("head_before", "").lower() == commit.lower()
        and git.get("head_after", "").lower() == commit.lower(),
        f"{path}: HEAD moved during the recorded build",
    )
    expect(git.get("dirty_after") is False, f"{path}: the recorded build was dirty")
    stamp = artifact.get("version_stamp")
    expect(is_str(stamp), f"{path}: the artifact has no build stamp")
    match = TOOL_STAMP.search(stamp)
    expect(match is not None, f"{path}: unreadable artifact build stamp {stamp!r}")
    expect(
        match.group("commit").lower() == commit.lower(),
        f"{path}: the artifact stamp commit is not the manifest commit",
    )
    expect(match.group("dirty") == "false", f"{path}: the artifact stamp is dirty")
    if args.tool_commit:
        expect(
            commit.lower() == args.tool_commit.lower(),
            f"{path}: manifest commit {commit} is not the binary commit {args.tool_commit}",
        )
    if args.tool_profile:
        expect(
            build.get("profile") == args.tool_profile,
            f"{path}: manifest profile {build.get('profile')!r} is not {args.tool_profile!r}",
        )
        expect(
            match.group("profile") == args.tool_profile,
            f"{path}: artifact profile is not {args.tool_profile!r}",
        )
    if args.tool_sha256:
        expect(
            artifact.get("sha256", "").removeprefix("sha256:").lower()
            == args.tool_sha256.removeprefix("sha256:").lower(),
            f"{path}: manifest artifact SHA-256 is not the binary's",
        )
    # The manifest repository is the analyzer's own source repository, not the
    # analyzed project; it is recorded in the manifest but not compared here.
    return doc


@dataclass(frozen=True)
class Report:
    path: str
    kind: str
    doc: dict

    @property
    def analysis(self):
        return self.doc["analysis"]

    @property
    def status(self):
        return self.doc["status"]

    @property
    def diagnostics(self):
        return self.doc["diagnostics"]

    @property
    def evidence(self):
        return self.doc["evidence"]


def load_report(path, expected_kind):
    doc = load_json(path)
    expect(isinstance(doc, dict), f"{path}: report is not an object")
    missing = [key for key in REQUIRED_TOP if key not in doc]
    expect(not missing, f"{path}: missing required fields {missing}")
    unknown = set(doc) - ALLOWED_TOP
    expect(not unknown, f"{path}: unknown top-level fields {sorted(unknown)}")
    expect(doc["schema_version"] == "1", f"{path}: unsupported schema_version {doc['schema_version']!r}")
    expect(doc["tool"] == "license-analyzer", f"{path}: unexpected tool {doc['tool']!r}")
    expect(is_str(doc["tool_version"]) and doc["tool_version"], f"{path}: tool_version is empty")
    expect(doc["status"] in STATUSES, f"{path}: unknown status {doc['status']!r}")
    validate_analysis(path, doc["analysis"], expected_kind)
    validate_scope(path, doc["analysis_scope"])
    validate_evidence(path, doc["evidence"])
    expect(isinstance(doc["diagnostics"], list), f"{path}: diagnostics is not a list")
    for index, diagnostic in enumerate(doc["diagnostics"]):
        validate_diagnostic(path, index, diagnostic)
    validate_summary(path, doc["summary"], doc["diagnostics"])
    return Report(path=path, kind=doc["analysis"]["kind"], doc=doc)


# --------------------------------------------------------------------------
# Findings
# --------------------------------------------------------------------------


def subject(diagnostic):
    location = diagnostic.get("location") or {}
    return (
        location.get("path")
        or diagnostic.get("detected")
        or diagnostic.get("title")
        or "-"
    )


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def package_info(diagnostic):
    package = None
    origin = None
    for item in diagnostic.get("evidence", []):
        if item.startswith("package:") and package is None:
            name_version = item[len("package:"):]
            name, _, version = name_version.rpartition("@")
            package = {"name": name or name_version, "version": version}
        elif item.startswith("origin:") and origin is None:
            origin = item[len("origin:"):]
    if package is None:
        return None
    package["origin"] = origin
    return package


def license_expression(diagnostic):
    for item in diagnostic.get("evidence", []):
        if item.startswith("license-expression:"):
            return item[len("license-expression:"):]
    references = diagnostic.get("references") or []
    return ", ".join(references) if references else None


@dataclass(frozen=True)
class Finding:
    report: str
    id: str
    identity: str
    fingerprint: str
    severity: str
    disposition: str
    subject: str
    message: str
    detected: str
    location: str
    evidence: tuple
    package: tuple
    license_expression: str

    @property
    def key(self):
        return f"{self.report}:{self.id}:{self.fingerprint}"

    def is_blocking(self):
        return (
            self.disposition == "MERGE_BLOCKER"
            or self.severity in BLOCKING_SEVERITIES
        )


def finding_from(report_kind, diagnostic):
    package = package_info(diagnostic)
    return Finding(
        report=report_kind,
        id=diagnostic["id"],
        identity=diagnostic["identity"],
        fingerprint=diagnostic["fingerprint"],
        severity=diagnostic["severity"],
        disposition=diagnostic["disposition"],
        subject=subject(diagnostic),
        message=diagnostic["message"],
        detected=diagnostic["detected"],
        location=canonical(diagnostic["location"]),
        evidence=tuple(diagnostic.get("evidence", [])),
        package=tuple(sorted(package.items())) if package else (),
        license_expression=license_expression(diagnostic) or "",
    )


def findings(reports):
    found = []
    for report in reports:
        for diagnostic in report.diagnostics:
            found.append(finding_from(report.kind, diagnostic))
    by_key = {}
    for finding in found:
        expect(
            finding.key not in by_key,
            f"ambiguous finding key {finding.key}: two diagnostics share it",
        )
        by_key[finding.key] = finding
    return found


# --------------------------------------------------------------------------
# Baseline
# --------------------------------------------------------------------------

ENTRY_REQUIRED = [
    "key",
    "report",
    "id",
    "identity",
    "fingerprint",
    "severity",
    "disposition",
    "subject",
    "message",
    "detected",
    "location",
    "evidence",
    "package",
    "license_expression",
    "reason",
    "approval",
]


def entry_from_finding(finding, reason="Triage pending", approval="pending"):
    package = dict(finding.package) if finding.package else None
    return {
        "key": finding.key,
        "report": finding.report,
        "id": finding.id,
        "identity": finding.identity,
        "fingerprint": finding.fingerprint,
        "severity": finding.severity,
        "disposition": finding.disposition,
        "subject": finding.subject,
        "message": finding.message,
        "detected": finding.detected,
        "location": json.loads(finding.location),
        "evidence": list(finding.evidence),
        "package": package,
        "license_expression": finding.license_expression or None,
        "reason": reason,
        "approval": approval,
    }


def entry_matches(entry, finding):
    """Full content equality, not just the key. An approval is bound to all of
    these fields, so a changed package version/origin/expression/severity
    invalidates it even if a fingerprint were forged."""
    current = entry_from_finding(
        finding,
        reason=entry.get("reason", ""),
        approval=entry.get("approval", ""),
    )
    return all(entry.get(key) == current[key] for key in current)


def empty_baseline():
    return {"schema": BASELINE_SCHEMA, "metadata": None, "entries": []}


def validate_baseline_entry(path, entry):
    expect(isinstance(entry, dict), f"{path}: baseline entry is not an object")
    missing = [key for key in ENTRY_REQUIRED if key not in entry]
    expect(not missing, f"{path}: baseline entry is missing {missing}")
    unknown = set(entry) - set(ENTRY_REQUIRED)
    expect(not unknown, f"{path}: baseline entry has unknown fields {sorted(unknown)}")
    expect(is_str(entry["key"]) and entry["key"], f"{path}: entry key is empty")
    expect(entry["report"] in KINDS, f"{path}: entry {entry['key']} has unknown report kind")
    expect(is_str(entry["id"]), f"{path}: entry {entry['key']} has no id")
    expect(
        is_str(entry["identity"]) and FINGERPRINT.fullmatch(entry["identity"]),
        f"{path}: entry {entry['key']} has an invalid identity",
    )
    expect(
        is_str(entry["fingerprint"]) and FINGERPRINT.fullmatch(entry["fingerprint"]),
        f"{path}: entry {entry['key']} has an invalid fingerprint",
    )
    expect(
        entry["severity"] in SEVERITIES,
        f"{path}: entry {entry['key']} has unknown severity {entry['severity']!r}",
    )
    expect(
        entry["disposition"] in DISPOSITIONS,
        f"{path}: entry {entry['key']} has unknown disposition {entry['disposition']!r}",
    )
    for key in ("subject", "message", "detected", "reason"):
        expect(is_str(entry[key]), f"{path}: entry {entry['key']}.{key} is not a string")
    validate_location(f"{path}: entry {entry['key']}", entry["location"])
    expect(is_str_list(entry["evidence"]), f"{path}: entry {entry['key']}.evidence is not a list")
    expect(
        entry["package"] is None
        or (
            isinstance(entry["package"], dict)
            and set(entry["package"]) == {"name", "version", "origin"}
            and all(is_str(value) or value is None for value in entry["package"].values())
        ),
        f"{path}: entry {entry['key']}.package is malformed",
    )
    expect(
        entry["license_expression"] is None or is_str(entry["license_expression"]),
        f"{path}: entry {entry['key']}.license_expression is malformed",
    )
    expect(
        entry["approval"] in APPROVAL_STATES,
        f"{path}: entry {entry['key']} has an invalid approval state {entry['approval']!r}",
    )


def load_baseline(path):
    doc = load_json(path, missing_ok=True)
    if doc is None:
        # No baseline yet: baseline mode can create one, and gate mode then
        # reports every blocker as unbaselined (never as approved).
        return empty_baseline()
    expect(isinstance(doc, dict), f"{path}: baseline is not an object")
    schema = doc.get("schema")
    if schema in LEGACY_BASELINE_SCHEMAS:
        entries = doc.get("entries")
        expect(isinstance(entries, list), f"{path}: entries is not a list")
        legacy = []
        for entry in entries:
            expect(
                isinstance(entry, dict) and is_str(entry.get("key")),
                f"{path}: each legacy baseline entry must be an object with a key",
            )
            expect(
                entry.get("approval") in APPROVAL_STATES,
                f"{path}: entry {entry.get('key')} has an invalid approval state",
            )
            legacy.append(entry)
        return {"schema": schema, "metadata": None, "entries": legacy}
    expect(schema == BASELINE_SCHEMA, f"{path}: unsupported baseline schema {schema!r}")
    metadata = doc.get("metadata")
    expect(isinstance(metadata, dict), f"{path}: baseline metadata is missing")
    expect(
        metadata.get("fingerprint_version") == PINNED_FINGERPRINT_VERSION,
        f"{path}: baseline fingerprint_version {metadata.get('fingerprint_version')!r} is not "
        f"the pinned {PINNED_FINGERPRINT_VERSION}",
    )
    for key in ("tool", "source"):
        expect(isinstance(metadata.get(key), dict), f"{path}: metadata.{key} is missing")
    expect(
        is_str(metadata["tool"].get("commit")),
        f"{path}: metadata.tool.commit is missing",
    )
    entries = doc.get("entries")
    expect(isinstance(entries, list), f"{path}: entries is not a list")
    seen = set()
    for entry in entries:
        validate_baseline_entry(path, entry)
        expect(
            entry["key"] not in seen,
            f"{path}: duplicate baseline key {entry['key']}",
        )
        seen.add(entry["key"])
    return doc


def write_baseline(path, metadata, entries):
    doc = {"schema": BASELINE_SCHEMA, "metadata": metadata, "entries": entries}
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(doc, handle, indent=2, ensure_ascii=False)
        handle.write("\n")


# --------------------------------------------------------------------------
# Run identity
# --------------------------------------------------------------------------


def tool_identity(reports, args):
    """Tool build recorded in every report must agree with the binary."""
    stamps = []
    for report in reports:
        entries = [
            tool
            for tool in report.evidence.get("tools", [])
            if tool.get("name") == "license-analyzer"
        ]
        expect(
            len(entries) == 1,
            f"{report.path}: expected exactly one license-analyzer tool entry, "
            f"found {len(entries)}",
        )
        version = entries[0].get("version") or ""
        expect(
            report.analysis.get("tool_build") == version,
            f"{report.path}: analysis.tool_build {report.analysis.get('tool_build')!r} does not "
            f"match the tool evidence {version!r}",
        )
        match = TOOL_STAMP.search(version)
        expect(match, f"{report.path}: tool build stamp is unreadable: {version!r}")
        stamps.append(
            (
                match.group("commit"),
                match.group("dirty"),
                match.group("profile"),
            )
        )
        expect(
            report.doc["tool_version"] in version,
            f"{report.path}: tool_version does not match the build stamp {version!r}",
        )
    expect(
        len(set(stamps)) == 1,
        f"reports were produced by different tool builds: {sorted(set(stamps))}",
    )
    commit, dirty, profile = stamps[0]
    reported = {"commit": commit, "dirty": dirty, "profile": profile}
    actual = {
        "commit": args.tool_commit,
        "dirty": args.tool_dirty,
        "profile": args.tool_profile,
        "sha256": args.tool_sha256,
    }
    for key in ("commit", "dirty", "profile"):
        if actual[key] is not None:
            expect(
                str(actual[key]).lower() == str(reported[key]).lower(),
                f"report tool {key} {reported[key]!r} does not match the binary {actual[key]!r}",
            )
    return {
        "commit": commit,
        "dirty": dirty,
        "profile": profile,
        "sha256": args.tool_sha256,
    }


def common_identity(reports, args, require):
    heads = {report.analysis.get("source_head") for report in reports}
    prefixes = {report.analysis.get("source_prefix") for report in reports}
    repositories = {report.analysis.get("repository") for report in reports}
    configs = {report.analysis.get("config_digest") for report in reports}
    sessions = [report.analysis.get("session") for report in reports]
    expect(
        len(heads) == 1,
        f"reports disagree about the source HEAD: {sorted(str(h) for h in heads)}",
    )
    head = heads.pop()
    expect(
        len(prefixes) == 1,
        f"reports disagree about the source prefix: {sorted(str(p) for p in prefixes)}",
    )
    expect(
        len(repositories) == 1,
        f"reports disagree about the repository: {sorted(str(r) for r in repositories)}",
    )
    repository = repositories.pop()
    expect(
        len(configs) == 1,
        f"reports disagree about the analysis configuration: {sorted(str(c) for c in configs)}",
    )
    config = configs.pop()
    expect(len(set(sessions)) == len(sessions), "two reports share an execution session")

    if require:
        expect(
            is_str(head) and re.fullmatch(r"[0-9a-fA-F]{40}|[0-9a-fA-F]{64}", head),
            f"source HEAD is not recorded as a full SHA: {head!r}",
        )
        expect(
            is_str(args.head) and args.head,
            "--head (the actual checkout HEAD) is required in gate mode",
        )
        expect(
            head.lower() == args.head.lower(),
            f"reports are for HEAD {head} but the checkout is {args.head}",
        )
        if args.repository:
            expect(
                repository is not None,
                "the repository identity is not recorded in the reports",
            )
            expect(
                normalize_repository(repository) == normalize_repository(args.repository),
                f"reports are for repository {repository} but the checkout is {args.repository}",
            )
        if args.expect_head:
            expect(
                args.head.lower() == args.expect_head.lower(),
                f"checkout HEAD {args.head} is not the expected {args.expect_head}",
            )
    return {"head": head, "repository": repository, "prefix": prefixes.pop(), "config": config}


def normalize_repository(repo):
    value = repo.strip().lower()
    if value.startswith("git@github.com:"):
        value = "https://github.com/" + value[len("git@github.com:"):]
    return value.rstrip("/").removesuffix(".git")


def metadata(identity, tool, reports):
    return {
        "fingerprint_version": PINNED_FINGERPRINT_VERSION,
        "tool": {
            "name": "license-analyzer",
            "version": reports[0].doc["tool_version"],
            "schema_version": reports[0].doc["schema_version"],
            "commit": tool["commit"],
            "dirty": tool["dirty"],
            "profile": tool["profile"],
            "binary_sha256": tool["sha256"],
        },
        "source": {
            "head": identity["head"],
            "repository": identity["repository"],
            "prefix": identity["prefix"],
        },
        "config_digest": identity["config"],
        "sessions": {report.kind: report.analysis.get("session") for report in reports},
    }


def head_is_ancestor(root, old, new):
    """The baseline may be committed at an ancestor of the analyzed HEAD.

    Approval identity is content-bound; the HEAD check only proves that the
    baseline belongs to this line of history (a rebased or unrelated baseline
    is stale).
    """
    if old is None or new is None:
        return False
    if old.lower() == new.lower():
        return True
    if not re.fullmatch(r"[0-9a-fA-F]{40}|[0-9a-fA-F]{64}", str(old) + "") or not re.fullmatch(
        r"[0-9a-fA-F]{40}|[0-9a-fA-F]{64}", str(new)
    ):
        return False
    try:
        result = subprocess.run(
            ["git", "-C", root, "merge-base", "--is-ancestor", old, new],
            capture_output=True,
            text=True,
        )
    except OSError:
        # Without git the ancestry cannot be verified; treat it as stale.
        return False
    return result.returncode == 0


def check_metadata(baseline_path, recorded, current, args, require):
    if recorded is None:
        expect(
            not require,
            f"{baseline_path}: the baseline has no run metadata; regenerate it "
            "with --mode baseline before gating",
        )
        return
    problems = []

    def compare(label, old, new):
        if old != new:
            problems.append(f"{label}: baseline {old!r} != current {new!r}")

    compare(
        "fingerprint_version",
        recorded.get("fingerprint_version"),
        current["fingerprint_version"],
    )
    tool = recorded.get("tool", {})
    compare("tool.version", tool.get("version"), current["tool"]["version"])
    compare("tool.schema_version", tool.get("schema_version"), current["tool"]["schema_version"])
    compare("tool.commit", tool.get("commit"), current["tool"]["commit"])
    compare("tool.dirty", tool.get("dirty"), current["tool"]["dirty"])
    compare("tool.profile", tool.get("profile"), current["tool"]["profile"])
    if args.tool_sha256:
        compare("tool.binary_sha256", tool.get("binary_sha256"), current["tool"]["binary_sha256"])
    source = recorded.get("source", {})
    recorded_head = source.get("head")
    current_head = current["source"]["head"]
    if not head_is_ancestor(args.root, recorded_head, current_head):
        problems.append(
            f"source.head: baseline {recorded_head!r} is not an ancestor of current "
            f"{current_head!r}"
        )
    compare("config_digest", recorded.get("config_digest"), current["config_digest"])
    if problems:
        message = f"{baseline_path}: the baseline is stale for this run: " + "; ".join(problems)
        if require:
            die(message)
        print(f"STALE    {message}")


# --------------------------------------------------------------------------
# Modes
# --------------------------------------------------------------------------


def print_findings(found):
    by_id = Counter(finding.id for finding in found)
    blocking = [finding for finding in found if finding.is_blocking()]
    print(
        f"license-gate: {len(found)} findings, {len(blocking)} blocking "
        f"({', '.join(f'{key}x{value}' for key, value in sorted(by_id.items()))})"
    )


def content_without_position(entry):
    """Entry content with the line numbers removed, for relocation detection."""
    content = {
        key: value for key, value in entry.items() if key not in ("key", "fingerprint")
    }
    location = dict(content.get("location") or {})
    location.pop("line", None)
    location.pop("end_line", None)
    content["location"] = location
    return content


def is_relocation(entry, finding):
    """Same logical finding, same content, only the line numbers moved."""
    expected = entry_from_finding(
        finding, entry.get("reason", ""), entry.get("approval", "")
    )
    old_location = entry.get("location") or {}
    new_location = json.loads(finding.location)
    moved = (old_location.get("line"), old_location.get("end_line")) != (
        new_location.get("line"),
        new_location.get("end_line"),
    )
    return moved and content_without_position(entry) == content_without_position(expected)


def run(args, reports):
    found = findings(reports)
    print_findings(found)
    baseline = load_baseline(args.baseline)
    known = {entry["key"]: entry for entry in baseline["entries"]}

    if args.mode == "report":
        for report in reports:
            print(f"report: {report.kind} ({report.status}) {report.path}")
        return 0

    tool = tool_identity(reports, args)
    identity = common_identity(reports, args, require=args.mode == "gate")
    current_metadata = metadata(identity, tool, reports)

    if args.mode == "baseline":
        entries = []
        preserved = dropped = 0
        # Legacy schema/1 entries have no fingerprint or evidence, so their
        # identity cannot be proven. An approval is never carried over from
        # them; the Owner has to approve the new finding explicitly.
        legacy_approved = sum(
            1
            for entry in baseline["entries"]
            if "fingerprint" not in entry and entry.get("approval") == "approved"
        )
        for finding in found:
            old = known.get(finding.key)
            if old is not None and entry_matches(old, finding):
                entries.append(
                    entry_from_finding(
                        finding,
                        reason=old.get("reason", "Triage pending"),
                        approval=old.get("approval", "pending"),
                    )
                )
                if old.get("approval") == "approved":
                    preserved += 1
            else:
                if old is not None and old.get("approval") == "approved":
                    dropped += 1
                entries.append(entry_from_finding(finding))
        write_baseline(args.baseline, current_metadata, entries)
        print(
            f"license-gate: baseline written to {args.baseline} "
            f"({len(entries)} entries, {preserved} approvals preserved, "
            f"{dropped} approvals dropped because the finding changed, "
            f"{legacy_approved} legacy approvals dropped because their identity "
            "cannot be proven)"
        )
        return 0

    if args.mode == "diff":
        if baseline["metadata"] is None:
            print(
                "NOTE     legacy baseline without identity/fingerprint version; "
                "run --mode baseline to migrate (approvals are not carried over)"
            )
        # An identity may legitimately have several entries (same rule and
        # subject at different lines). Match exact fingerprints first, then
        # relocation candidates; every entry is consumed at most once.
        by_identity = {}
        for entry in baseline["entries"]:
            by_identity.setdefault(
                (entry.get("report"), entry.get("identity")), []
            ).append(entry)
        consumed = set()
        added = []
        changed = []
        relocated = []
        unchanged = 0
        for finding in found:
            candidates = [
                entry
                for entry in by_identity.get((finding.report, finding.identity), [])
                if entry["key"] not in consumed
            ]
            exact = next(
                (e for e in candidates if e.get("fingerprint") == finding.fingerprint),
                None,
            )
            if exact is not None:
                consumed.add(exact["key"])
                unchanged += 1
                continue
            candidate = next((e for e in candidates if is_relocation(e, finding)), None)
            if candidate is not None:
                consumed.add(candidate["key"])
                relocated.append((candidate, finding))
                continue
            if candidates:
                consumed.add(candidates[0]["key"])
                changed.append((candidates[0], finding))
            else:
                added.append(finding)
        resolved = [entry for entry in baseline["entries"] if entry["key"] not in consumed]
        for finding in added:
            print(f"ADDED    {finding.severity:8} {finding.key}  {finding.message}")
        for entry in resolved:
            print(f"RESOLVED {entry.get('severity', '?'):8} {entry['key']}")
        for old, new in relocated:
            print(
                f"RELOCATED {new.key}: line {(old.get('location') or {}).get('line')} -> "
                f"{json.loads(new.location).get('line')}"
            )
            if old.get("approval") == "approved":
                print("         approval is NOT carried over to the relocated finding")
        for old, new in changed:
            print(
                f"CHANGED  {new.key}: {old.get('severity')}/{old.get('disposition')} "
                f"-> {new.severity}/{new.disposition}"
            )
            if old.get("approval") == "approved":
                print("         approval is NOT carried over to the changed finding")
        check_metadata(args.baseline, baseline["metadata"], current_metadata, args, require=False)
        print(
            f"license-gate: {len(added)} added, {len(resolved)} resolved, "
            f"{len(changed)} changed, {len(relocated)} relocated, {unchanged} unchanged"
        )
        return 0

    # gate
    check_metadata(args.baseline, baseline["metadata"], current_metadata, args, require=True)
    for report in reports:
        expect(
            report.status == "COMPLETE",
            f"{report.path}: analysis status is {report.status}, not COMPLETE",
        )
        expect(
            not [
                failure
                for failure in report.evidence.get("execution_failures", [])
                if failure.get("tool") != "contract"
            ],
            f"{report.path}: analysis recorded execution failures "
            f"{[f.get('tool') for f in report.evidence.get('execution_failures', []) if f.get('tool') != 'contract']}",
        )
    scan = next(report for report in reports if report.kind == "scan")
    expect(
        scan.doc["analysis_scope"].get("analyzed_files", 0) > 0,
        f"{scan.path}: the scan analyzed no files; an empty scope is not a pass",
    )
    failures = 0
    if not args.check:
        print(
            "GATE: no contract check report was supplied "
            "(license.contract.toml is missing or check did not run); "
            "the absence of a contract is not a compliance pass"
        )
        failures += 1

    for finding in found:
        if not finding.is_blocking():
            continue
        entry = known.get(finding.key)
        if entry is None:
            print(f"GATE: unbaselined blocker {finding.key} ({finding.severity})")
            failures += 1
        elif entry.get("approval") != "approved":
            print(
                f"GATE: unapproved blocker {finding.key} "
                f"({finding.severity}, approval={entry.get('approval')})"
            )
            failures += 1
        elif not entry_matches(entry, finding):
            print(
                f"GATE: blocker {finding.key} changed since approval; "
                "the approval is invalidated"
            )
            failures += 1
    if failures:
        print(f"license-gate: FAILED ({failures})")
        return 1
    print("license-gate: PASS")
    return 0


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--mode", default="report", choices=["report", "gate", "baseline", "diff"])
    parser.add_argument("--scan", required=True)
    parser.add_argument("--dependencies", required=True)
    parser.add_argument("--check")
    parser.add_argument("--baseline", default="docs/license-analysis/baseline.json")
    parser.add_argument("--root", default=".")
    parser.add_argument("--head")
    parser.add_argument("--repository")
    parser.add_argument("--tool-commit")
    parser.add_argument("--tool-dirty")
    parser.add_argument("--tool-profile")
    parser.add_argument("--tool-sha256")
    parser.add_argument("--build-manifest")
    parser.add_argument("--expect-head")
    parser.add_argument("--expect-tool-commit")
    parser.add_argument("--expect-tool-sha256")
    parser.add_argument("--expect-tool-profile")
    args = parser.parse_args()

    reports = [
        load_report(args.scan, "scan"),
        load_report(args.dependencies, "dependencies"),
    ]
    if args.check:
        reports.append(load_report(args.check, "check"))

    if args.mode == "gate":
        missing = [
            name
            for name, value in (
                ("--expect-head", args.expect_head),
                ("--expect-tool-commit", args.expect_tool_commit),
                ("--expect-tool-sha256", args.expect_tool_sha256),
                ("--expect-tool-profile", args.expect_tool_profile),
                ("--tool-commit", args.tool_commit),
                ("--tool-sha256", args.tool_sha256),
                ("--tool-profile", args.tool_profile),
                ("--head", args.head),
                ("--build-manifest", args.build_manifest),
            )
            if not value
        ]
        expect(
            not missing,
            "gate mode requires pinned values "
            f"{missing}; set them explicitly instead of trusting the checkout",
        )
        expect(
            args.expect_tool_commit.lower() == args.tool_commit.lower(),
            f"tool commit {args.tool_commit} is not the expected {args.expect_tool_commit}",
        )
        expect(
            args.expect_tool_sha256.lower() == args.tool_sha256.lower(),
            f"tool binary sha256 {args.tool_sha256} is not the expected {args.expect_tool_sha256}",
        )
        expect(
            args.expect_tool_profile == args.tool_profile,
            f"tool profile {args.tool_profile} is not the expected {args.expect_tool_profile}",
        )
        expect(
            args.tool_dirty == "false",
            f"the analyzing binary was built from a dirty tree ({args.tool_dirty})",
        )
    if args.build_manifest:
        validate_build_manifest(args.build_manifest, args)
    return run(args, reports)


if __name__ == "__main__":
    sys.exit(main())
