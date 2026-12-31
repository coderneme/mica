"""Pass a trusted entry path and stdin to the local CLI. No application logic."""
import os
import sys
from pathlib import Path

root = Path(__file__).resolve().parents[2]
name = sys.argv[1]
if name not in ("booking", "decision"):
    raise SystemExit("select booking or decision")
binary = root / "target/release/mica"
os.execv(binary, [str(binary), "app", "run", str(root / "examples/apps" / name / "main.mica"),
                  "--allow", "stdin"])
