"""One offline command for the two policies, Mica tests and Python controls."""
import json
import subprocess
import sys

from measure import BINARY, HERE, ROOT, freeze, report


def main():
    subprocess.run(["cargo", "build", "--offline", "--locked", "--release", "--bin", "mica"],
                   cwd=ROOT, check=True)
    pinned = freeze()
    records = ROOT / "docs/apps/results"
    recorded = json.loads((records / "freeze.json").read_bytes())
    summary = {"source_matches_freeze": recorded["toolchain"] == pinned["toolchain"],
               "binary_sha256": pinned["binary_sha256"], "agent": None}
    failed = False
    for stage, apps in [("base", HERE / "before"), ("final", ROOT / "examples/apps")]:
        result = report(stage, apps)
        prior = json.loads((records / (stage + ".json")).read_bytes())
        stage_report = {"sources_match": prior["sources"] == result["sources"]}
        for app in ("decision", "booking"):
            raw = subprocess.check_output([BINARY, "app", "test", apps / app / "main.mica"])
            stage_report[app + "_tests"] = json.loads(raw)["passed"]
        for lang in ("mica", "python"):
            rows = [r for r in result["samples"] if r["language"] == lang]
            bad = [r["id"] for r in rows if not r["passed"]]
            failed |= bool(bad) or len(rows) != (14 if stage == "base" else 23)
            stage_report[lang] = {"passed": len(rows) - len(bad), "failed": bad,
                                  "elapsed_ns": sum(r["elapsed_ns"] for r in rows)}
        summary[stage] = stage_report
    summary["unchanged_during_replay"] = pinned == freeze()
    print(json.dumps(summary, indent=2))
    return int(failed or not summary["unchanged_during_replay"])


if __name__ == "__main__":
    sys.exit(main())
