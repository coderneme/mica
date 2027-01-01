"""Measure Mica plan compilation after grouping front-end functions at link time on macOS."""
import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
import time

import noise


# Rust's legacy symbol names include the length of each path component.
# Pick compiler functions by role, without pinning a hash, address or page.
FRONT_END = (
    "syntax", "pipeline", "Predicates.step", "identifier", "Fields",
    "InputRequirements", "IntegerBounds", "lower_bound", "upper_bound",
    "exact_integer", "key_literal", "text_literal", "Aggregate.set_key",
    "Comparison.parse", "RowRequirement", "RowFilter", "add", "pairs",
    "params.Prepared.parse_with_partials", "params.Parameters.operand",
    "params.Parameters.register", "params.Parameters.dynamic_rows", "params.parameter",
)


def plan_symbols(link_map):
    def prefix(path):
        return "__ZN11mica_engine4plan" + "".join(f"{len(x)}{x}" for x in path.split("."))

    wanted = tuple(prefix(path) for path in FRONT_END)
    symbols = {}
    # Literal data in a link map may not be UTF-8. Only decode matching symbol lines.
    records = link_map.read_bytes().split(b"# Symbols:\n", 1)
    if len(records) != 2:
        raise ValueError("expected an Apple linker symbol map")
    for line in records[1].split(b"# Dead Stripped Symbols:", 1)[0].split(b"\n"):
        location, _, raw = line.partition(b"] ")
        if not raw.startswith(b"__ZN11mica_engine4plan"):
            continue
        name = raw.decode("ascii").split(".llvm.", 1)[0]
        if not name.startswith(wanted) or any(s in name for s in ("closure", "serialize", "7explain")):
            continue
        address, size, _ = location.split(b"\t", 2)
        if int(size, 16):
            if name in symbols:
                raise ValueError("ambiguous Rust symbol in link map")
            symbols[name] = (int(address, 16), int(size, 16))
    for path in ("pipeline", "Predicates.step", "InputRequirements.field", "Fields.get", "syntax"):
        if not any(name.startswith(prefix(path)) for name in symbols):
            raise ValueError(f"missing {path} in compiler map, check the Rust version")
    return symbols


def collect(tmp, mode):
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        raise ValueError("this experiment requires macOS on arm64")
    root = tmp / "source"
    noise.prepare(root, mode)
    order = tmp / "plan.order"
    tools, builds = {}, {}
    page = os.sysconf("SC_PAGE_SIZE")
    for key in "AB":
        link_map = tmp / f"{key}.map"
        flags = ["-map", str(link_map)]
        if key == "B":
            flags += ["-order_file", str(order)]
        cmd = ["cargo", "rustc", "--release", "--offline", "--locked", "--bin", "mica",
               "--jobs", "4", "--target-dir", str(tmp / "target"), "--"]
        for arg in flags:
            cmd.extend(["-C", "link-arg=-Xlinker", "-C", f"link-arg={arg}"])
        start = time.monotonic_ns()
        subprocess.run(cmd, cwd=root, check=True)
        elapsed = time.monotonic_ns() - start
        tools[key] = tmp / key
        shutil.copy2(tmp / "target/release/mica", tools[key])
        found = plan_symbols(link_map)
        sizes = {name: size for name, (_, size) in found.items()}
        if key == "A":
            original = sizes
            order.write_text("".join(name + "\n" for name in found), encoding="ascii")
        elif sizes != original:
            raise ValueError("selected functions or sizes changed across builds")
        builds[key] = dict(sha256=noise.digest(tools[key]), build_ns=elapsed,
                           executable_bytes=tools[key].stat().st_size,
                           entries=len(found), selected_bytes=sum(sizes.values()),
                           entry_pages=len({a // page for a, _ in found.values()}))
    if builds["B"]["entry_pages"] >= builds["A"]["entry_pages"]:
        raise ValueError("the linker did not group function entries onto fewer pages")

    fresh = {k: noise.measure(path, root) for k, path in tools.items()}
    groups = []
    for i in range(4):
        for order_keys in noise.ORDERS[i:] + noise.ORDERS[:i]:
            times = [noise.measure(tools[k], root) for k in order_keys]
            groups.append(dict(order=order_keys, ns=times))
    if any(noise.digest(path) != builds[k]["sha256"] for k, path in tools.items()):
        raise ValueError("compiler changed during measurement")
    return dict(mode=mode, source_sha256=noise.INPUT, page_bytes=page, builds=builds,
                first_use_ns=fresh, groups=groups, **noise.summarize(groups))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["plan", "whole"])
    parser.add_argument("--scratch", type=Path, required=True, help="existing directory for temporary builds")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir=args.scratch.resolve(strict=True)) as tmp:
        result = collect(Path(tmp), args.mode)
    print(json.dumps(result))


if __name__ == "__main__":
    main()
