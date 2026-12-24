#!/usr/bin/env python3
"""Regression tests for scripts/license_gate.py.

Run: python3 scripts/test_license_gate.py
"""
import contextlib
import hashlib
import io
import json
import os
import sys
import tempfile
import types
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import license_gate as gate  # noqa: E402

HEAD = "a" * 40
TOOL_COMMIT = "b" * 40
SHA = hashlib.sha256(b"binary").hexdigest()


def diagnostic(**overrides):
    diag = {
        "id": "LIC024",
        "severity": "MAJOR",
        "disposition": "MERGE_BLOCKER",
        "title": "Dependency license is unknown",
        "message": "pkg 1.0.0 declares neither license nor license-file",
        "location": {"path": "pkg"},
        "detected": "pkg@1.0.0",
        "rationale": "A missing license field is not a pass.",
        "identity": "sha256:" + "b" * 64,
        "fingerprint": "sha256:" + "a" * 64,
        "evidence": [
            "package:pkg@1.0.0",
            "origin:https://registry.example/pkg",
            "license-expression:none",
        ],
    }
    diag.update(overrides)
    return diag


def summary(diagnostics):
    counts = {key: 0 for key in ("critical", "major", "medium", "minor", "info")}
    by_id = {}
    for diag in diagnostics:
        severity = diag["severity"].lower()
        if severity in counts:
            counts[severity] += 1
        by_id[diag["id"]] = by_id.get(diag["id"], 0) + 1
    return {
        "diagnostics": len(diagnostics),
        "merge_blockers": sum(
            1 for diag in diagnostics if diag["disposition"] == "MERGE_BLOCKER"
        ),
        **counts,
        "by_id": by_id,
    }


def report(kind="dependencies", diagnostics=None, session=None, **overrides):
    diagnostics = [diagnostic()] if diagnostics is None else diagnostics
    doc = {
        "schema_version": "1",
        "tool": "license-analyzer",
        "tool_version": "0.1.0",
        "status": "COMPLETE",
        "analysis": {
            "kind": kind,
            "fingerprint_version": 2,
            "repository": "https://example.com/repo",
            "source_head": HEAD,
            "source_prefix": "",
            "config_digest": "sha256:" + "c" * 64,
            "input_digest": "sha256:" + "d" * 64,
            "tool_build": f"0.1.0 (commit {TOOL_COMMIT}, dirty false, profile release)",
            "session": session
            or "sha256:" + hashlib.sha256(kind.encode()).hexdigest(),
        },
        "analysis_scope": {"root": ".", "analyzed_files": 10},
        "evidence": {
            "head_sha": HEAD,
            "worktree_dirty": False,
            "tools": [
                {
                    "name": "license-analyzer",
                    "status": "USED",
                    "version": f"0.1.0 (commit {TOOL_COMMIT}, dirty false, profile release)",
                }
            ],
        },
        "summary": summary(diagnostics),
        "diagnostics": diagnostics,
    }
    doc.update(overrides)
    return doc


def write_json(directory, name, doc):
    path = os.path.join(directory, name)
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(doc, handle)
    return path


def report_json_with_duplicate_severity():
    doc = report()
    text = json.dumps(doc)
    return text.replace('"severity": "MAJOR"', '"severity": "MAJOR", "severity": "INFO"', 1)


def args(mode, baseline, check=None, **overrides):
    values = dict(
        mode=mode,
        root=os.getcwd(),
        baseline=baseline,
        check=check,
        head=HEAD,
        repository="https://example.com/repo",
        tool_commit=TOOL_COMMIT,
        tool_dirty="false",
        tool_profile="release",
        tool_sha256=SHA,
        expect_head=HEAD,
        expect_tool_commit=TOOL_COMMIT,
        expect_tool_sha256=SHA,
        expect_tool_profile="release",
    )
    values.update(overrides)
    return types.SimpleNamespace(**values)


class GateTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = self.tmp.name
        self.scan_path = write_json(self.dir, "scan.json", report("scan", diagnostics=[]))
        self.deps_path = write_json(self.dir, "dependencies.json", report())
        self.check_path = write_json(self.dir, "check.json", report("check", diagnostics=[]))
        self.baseline_path = os.path.join(self.dir, "baseline.json")

    def load(self, scan=None, deps=None, check=None):
        reports = [
            gate.load_report(scan or self.scan_path, "scan"),
            gate.load_report(deps or self.deps_path, "dependencies"),
        ]
        if check:
            reports.append(gate.load_report(check, "check"))
        return reports

    def run_mode(self, mode, reports, check=None, **overrides):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = gate.run(args(mode, self.baseline_path, check=check, **overrides), reports)
        return code, out.getvalue()

    def default_metadata(self):
        return {
            "fingerprint_version": 2,
            "tool": {
                "name": "license-analyzer",
                "version": "0.1.0",
                "schema_version": "1",
                "commit": TOOL_COMMIT,
                "dirty": "false",
                "profile": "release",
                "binary_sha256": SHA,
            },
            "source": {
                "head": HEAD,
                "repository": "https://example.com/repo",
                "prefix": "",
            },
            "config_digest": "sha256:" + "c" * 64,
            "sessions": {},
        }

    def write_baseline(self, entries, metadata=None):
        if metadata is None:
            metadata = self.default_metadata()
        with open(self.baseline_path, "w", encoding="utf-8") as handle:
            json.dump(
                {
                    "schema": gate.BASELINE_SCHEMA,
                    "metadata": metadata,
                    "entries": entries,
                },
                handle,
            )

    def test_unknown_severity_is_a_format_error(self):
        bad = write_json(self.dir, "bad.json", report(diagnostics=[diagnostic(severity="SEVERE")]))
        with self.assertRaises(SystemExit) as raised:
            gate.load_report(bad, "dependencies")
        self.assertEqual(raised.exception.code, 2)

    def test_unknown_disposition_is_a_format_error(self):
        bad = write_json(
            self.dir, "bad.json", report(diagnostics=[diagnostic(disposition="IGNORED")])
        )
        with self.assertRaises(SystemExit):
            gate.load_report(bad, "dependencies")

    def test_summary_must_match_diagnostics(self):
        doc = report()
        doc["summary"]["major"] = 0
        bad = write_json(self.dir, "bad.json", doc)
        with self.assertRaises(SystemExit):
            gate.load_report(bad, "dependencies")

    def test_report_kind_must_match_the_command(self):
        with self.assertRaises(SystemExit):
            gate.load_report(self.deps_path, "scan")

    def test_duplicate_finding_keys_are_rejected(self):
        doc = report(diagnostics=[diagnostic(), diagnostic()])
        path = write_json(self.dir, "dup.json", doc)
        with self.assertRaises(SystemExit):
            gate.findings([gate.load_report(path, "dependencies")])

    def test_unapproved_blocker_fails_and_exact_approval_clears_it(self):
        self.write_baseline([])
        code, out = self.run_mode("gate", self.load(check=self.check_path), check=self.check_path)
        self.assertEqual(code, 1)
        self.assertIn("blocker", out)

        finding = gate.finding_from("dependencies", diagnostic())
        entry = gate.entry_from_finding(finding, approval="approved")
        self.write_baseline([entry])
        code, out = self.run_mode("gate", self.load(check=self.check_path), check=self.check_path)
        self.assertEqual(code, 0)
        self.assertIn("PASS", out)

    def test_changed_content_invalidates_an_approval(self):
        finding = gate.finding_from("dependencies", diagnostic())
        entry = gate.entry_from_finding(finding, approval="approved")
        self.write_baseline([entry])
        tampered = diagnostic(message="different message, same fingerprint")
        deps = write_json(self.dir, "tampered.json", report(diagnostics=[tampered]))
        code, out = self.run_mode(
            "gate", self.load(deps=deps, check=self.check_path), check=self.check_path
        )
        self.assertEqual(code, 1)
        self.assertIn("changed since approval", out)

    def test_stale_baseline_metadata_blocks_the_gate(self):
        finding = gate.finding_from("dependencies", diagnostic())
        entry = gate.entry_from_finding(finding, approval="approved")
        self.write_baseline(
            [entry],
            metadata={
                "tool": {
                    "name": "license-analyzer",
                    "version": "0.1.0",
                    "schema_version": "1",
                    "commit": TOOL_COMMIT,
                    "dirty": "false",
                    "profile": "release",
                    "binary_sha256": SHA,
                },
                "source": {
                    "head": "f" * 40,
                    "repository": "https://example.com/repo",
                    "prefix": "",
                },
                "config_digest": "sha256:" + "c" * 64,
                "sessions": {},
            },
        )
        with self.assertRaises(SystemExit):
            self.run_mode("gate", self.load(check=self.check_path), check=self.check_path)

    def test_missing_contract_is_not_a_pass(self):
        self.write_baseline([])
        code, out = self.run_mode("gate", self.load(), check=None)
        self.assertEqual(code, 1)
        self.assertIn("absence of a contract is not a compliance pass", out)
        self.assertNotIn("PASS", out.splitlines()[-1])

    def build_manifest(self, **overrides):
        manifest = {
            "schema_version": "1",
            "repository": "https://example.com/repo",
            "git": {
                "commit": TOOL_COMMIT,
                "head_before": TOOL_COMMIT,
                "head_after": TOOL_COMMIT,
                "dirty_after": False,
            },
            "source": {"input_digest": "sha256:" + "d" * 64},
            "build": {"profile": "release"},
            "artifact": {
                "sha256": SHA,
                "version_stamp": (
                    f"license-analyzer 0.1.0 (commit {TOOL_COMMIT}, dirty false, "
                    "profile release)"
                ),
            },
        }
        for path, value in overrides.items():
            node = manifest
            parts = path.split(".")
            for part in parts[:-1]:
                node = node[part]
            node[parts[-1]] = value
        return write_json(self.dir, "build-manifest.json", manifest)

    def test_build_manifest_is_required_and_validated_in_gate_mode(self):
        path = self.build_manifest()
        gate.validate_build_manifest(path, args("gate", self.baseline_path))
        for bad in (
            {"artifact.sha256": "sha256:" + "0" * 64},
            {"git.commit": "e" * 40},
            {"git.dirty_after": True},
            {"build.profile": "debug"},
        ):
            with self.assertRaises(SystemExit):
                gate.validate_build_manifest(self.build_manifest(**bad), args("gate", self.baseline_path))

    def test_reports_must_agree_on_identity(self):
        for field, value in (
            ("source_head", "f" * 40),
            ("repository", "https://example.com/other"),
            ("config_digest", "sha256:" + "e" * 64),
            ("source_prefix", "sub"),
            (
                "tool_build",
                f"0.1.0 (commit {'e' * 40}, dirty false, profile release)",
            ),
        ):
            doc = report()
            doc["analysis"][field] = value
            deps = write_json(self.dir, f"mismatch-{field}.json", doc)
            with self.assertRaises(SystemExit):
                self.run_mode("diff", self.load(deps=deps))

    def test_two_reports_cannot_share_a_session(self):
        doc = report()
        doc["analysis"]["session"] = "sha256:" + hashlib.sha256(b"scan").hexdigest()
        deps = write_json(self.dir, "shared-session.json", doc)
        with self.assertRaises(SystemExit):
            self.run_mode("diff", self.load(deps=deps))

    def test_report_tool_build_must_match_the_binary(self):
        with self.assertRaises(SystemExit):
            self.run_mode(
                "diff", self.load(), tool_commit="e" * 40
            )

    def test_duplicate_json_keys_are_rejected_at_any_depth(self):
        for name, raw in (
            ("top", '{"a": 1, "a": 2}'),
            ("nested", '{"outer": {"x": 1, "x": 1}}'),
            ("severity", report_json_with_duplicate_severity()),
        ):
            path = os.path.join(self.dir, f"duplicate-{name}.json")
            with open(path, "w", encoding="utf-8") as handle:
                handle.write(raw)
            with self.assertRaises(SystemExit):
                gate.load_json(path)

    def test_identity_with_several_baseline_entries(self):
        first = diagnostic(location={"path": "pkg", "line": 3})
        second = diagnostic(location={"path": "pkg", "line": 9}, fingerprint="sha256:" + "c" * 64)
        entries = [
            gate.entry_from_finding(gate.finding_from("dependencies", d))
            for d in (first, second)
        ]
        self.write_baseline(entries)
        deps = write_json(self.dir, "one.json", report(diagnostics=[first]))
        code, out = self.run_mode("diff", self.load(deps=deps))
        self.assertEqual(code, 0)
        self.assertIn("RESOLVED", out)
        self.assertIn("1 resolved", out)

    def test_fingerprint_version_mismatch_is_rejected(self):
        doc = report()
        doc["analysis"]["fingerprint_version"] = 1
        path = write_json(self.dir, "old-version.json", doc)
        with self.assertRaises(SystemExit):
            gate.load_report(path, "dependencies")

    def test_relocated_finding_keeps_identity_but_not_approval(self):
        old = diagnostic(location={"path": "pkg", "line": 3})
        finding = gate.finding_from("dependencies", old)
        entry = gate.entry_from_finding(finding, approval="approved")
        self.write_baseline([entry])
        moved = diagnostic(
            location={"path": "pkg", "line": 9}, fingerprint="sha256:" + "c" * 64
        )
        deps = write_json(self.dir, "moved.json", report(diagnostics=[moved]))
        code, out = self.run_mode("diff", self.load(deps=deps))
        self.assertEqual(code, 0)
        self.assertIn("RELOCATED", out)
        self.assertIn("approval is NOT carried over", out)

    def test_changed_finding_is_not_reported_as_relocated(self):
        old = diagnostic()
        finding = gate.finding_from("dependencies", old)
        entry = gate.entry_from_finding(finding, approval="approved")
        self.write_baseline([entry])
        changed = diagnostic(message="different", fingerprint="sha256:" + "c" * 64)
        deps = write_json(self.dir, "changed.json", report(diagnostics=[changed]))
        code, out = self.run_mode("diff", self.load(deps=deps))
        self.assertEqual(code, 0)
        self.assertIn("CHANGED", out)
        self.assertNotIn("RELOCATED", out)

    def test_baseline_mode_creates_a_missing_baseline(self):
        self.assertFalse(os.path.exists(self.baseline_path))
        code, _ = self.run_mode("baseline", self.load())
        self.assertEqual(code, 0)
        self.assertTrue(os.path.exists(self.baseline_path))
        with open(self.baseline_path, encoding="utf-8") as handle:
            baseline = json.load(handle)
        self.assertEqual(baseline["schema"], gate.BASELINE_SCHEMA)

    def test_legacy_approval_is_not_carried_to_a_changed_finding(self):
        legacy = {
            "key": "LIC024:pkg",
            "id": "LIC024",
            "severity": "MAJOR",
            "disposition": "MERGE_BLOCKER",
            "subject": "pkg",
            "message": "pkg 1.0.0 declares neither license nor license-file",
            "reason": "old",
            "approval": "approved",
        }
        with open(self.baseline_path, "w", encoding="utf-8") as handle:
            json.dump({"schema": "replay3do-license-baseline/1", "entries": [legacy]}, handle)
        code, out = self.run_mode("baseline", self.load())
        self.assertEqual(code, 0)
        with open(self.baseline_path, encoding="utf-8") as handle:
            baseline = json.load(handle)
        self.assertTrue(all(e["approval"] == "pending" for e in baseline["entries"]))
        self.assertIn("0 approvals preserved", out)
        self.assertIn("1 legacy approvals dropped", out)


if __name__ == "__main__":
    unittest.main()
