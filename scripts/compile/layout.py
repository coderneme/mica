"""Measure Mica plan compilation after grouping front-end functions at link time on macOS."""
import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import time

import noise


# Rust's legacy symbol names include the length of each path component.
# Pick compiler functions by role, without pinning a hash, address or page.
FRONT_END = (
    "syntax", "pipeline", "Predicates.step", "identifier", "Fields",
    "InputRequirements", "RequiredLayout", "IntegerBounds", "lower_bound", "upper_bound",
    "exact_integer", "key_literal", "text_literal", "Aggregate.set_key",
    "Comparison.parse", "RowRequirement", "RowFilter", "add", "pairs",
    "params.Prepared.parse_with_partials", "params.Parameters.operand",
    "params.Parameters.register", "params.Parameters.dynamic_rows", "params.parameter",
)


def prefix(path):
    return "__ZN11mica_engine4plan" + "".join(f"{len(x)}{x}" for x in path.split("."))


WANTED = tuple(prefix(path) for path in FRONT_END)
STEP = prefix("Predicates.step")
CALLS = prefix("syntax.Calls.next")
STR = b"__ZN4core3str21_$LT$impl$u20$str$GT$"
TRIMS = (STR + b"12trim_matches17h", STR + b"16trim_end_matches17h")


def plan_name(raw):
    if raw.startswith(b"__ZN11mica_engine4plan"):
        name = raw.decode("ascii").split(".llvm.", 1)[0]
        # The step closures include key parsing for ordinary group operations.
        if "closure" in name and not name.startswith(STEP):
            return None
        if name.startswith(WANTED) and "serialize" not in name and "7explain" not in name:
            return name
    return None


def check_names(symbols, source="symbols"):
    for path in ("pipeline", "Predicates.step", "RequiredLayout.field", "Fields.get", "syntax"):
        if not any(name.startswith(prefix(path)) for name in symbols):
            raise ValueError(f"missing {path} in compiler {source}, check the Rust version")


def selected(entries, *, include_trims=True):
    """Keep plan order, then the string helpers emitted with the call reader."""
    readers = set()
    trims = []
    for obj, raw, value in entries:
        name = plan_name(raw)
        if name:
            if name.startswith(CALLS):
                readers.add(obj)
            yield name, value
        elif include_trims and raw.startswith(TRIMS):
            trims.append((obj, raw.decode("ascii").split(".llvm.", 1)[0], value))
    for obj, name, value in trims:
        if obj in readers:
            yield name, value


def map_entries(link_map):
    # Literal data in a link map may not be UTF-8. Only decode matching symbol lines.
    records = link_map.read_bytes().split(b"# Symbols:\n", 1)
    if len(records) != 2:
        raise ValueError("expected an Apple linker symbol map")
    for line in records[1].split(b"# Dead Stripped Symbols:", 1)[0].split(b"\n"):
        location, _, raw = line.partition(b"] ")
        if not raw.startswith((b"__ZN11mica_engine4plan", *TRIMS)):
            continue
        address, size, obj = location.split(b"\t", 2)
        if int(size, 16):
            yield obj, raw, (int(address, 16), int(size, 16))


def report_entries(entries):
    # Even the simple report in this fixture enters these checks. A check
    # can return at its first guard, so count only its entry point.
    owner = "_$LT$impl$u20$mica_engine..plan..Columns$GT$"
    found = []
    for module, method in (("coverage", "check_partial_count"),
                           ("thresholds", "check_pair_identity"),
                           ("thresholds", "check_score_bounds")):
        name = prefix(module) + f"{len(owner)}{owner}{len(method)}{method}17h"
        start = name.encode("ascii")
        matches = [pos[0] for _, raw, pos in entries if raw.startswith(start)]
        if len(matches) != 1:
            return None
        found.append(matches[0])
    return found


def read_layout(link_map, *, include_trims=True):
    entries = list(map_entries(link_map))
    symbols = {}
    for name, position in selected(entries, include_trims=include_trims):
        if name in symbols:
            raise ValueError("ambiguous Rust symbol in link map")
        symbols[name] = position
    check_names(symbols, "map")
    return symbols, report_entries(entries)


def plan_symbols(link_map, *, include_trims=True):
    return read_layout(link_map, include_trims=include_trims)[0]


def placement(symbols, page, checks=None):
    # Include the last byte of each body. An entry alone can hide a page crossing.
    covered = set()
    for address, size in symbols.values():
        covered.update(range(address // page, (address + size - 1) // page + 1))
    extra = None if checks is None else len({a // page for a in checks} - covered)
    return dict(entry_pages=len({a // page for a, _ in symbols.values()}),
                code_pages=len(covered), extra_check_entry_pages=extra)


def collect(tmp, mode, *, single_pass=False, remap_source=False, relink_control=False):
    if relink_control and not single_pass:
        raise ValueError("--relink-control requires --single-pass")
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        raise ValueError("this experiment requires macOS on arm64")
    root = tmp / "source"
    noise.prepare(root, mode)
    env = noise.build_env(root, remap_source)
    order = tmp / "plan.order"
    tools, builds, orders = {}, {}, {}
    page = os.sysconf("SC_PAGE_SIZE")
    # Build B first in single-pass mode so it has no map or objects from A.
    for key in ("BA" if single_pass else "AB"):
        link_map = tmp / f"{key}.map"
        flags = ["-map", str(link_map)]
        target = tmp / (f"target-{key}" if single_pass else "target")
        cmd = ["cargo", "rustc", "--release", "--offline", "--locked", "--bin", "mica",
               "--jobs", "4", "--target-dir", str(target), "--"]
        if key == "B" or relink_control:
            if single_pass:
                cmd.extend(["-C", f"linker={Path(__file__).resolve().with_name('plan-cc')}"])
            else:
                flags += ["-order_file", str(order)]
        for arg in flags:
            cmd.extend(["-C", "link-arg=-Xlinker", "-C", f"link-arg={arg}"])
        start = time.monotonic_ns()
        subprocess.run(cmd, cwd=root, env=env, check=True)
        elapsed = time.monotonic_ns() - start
        tools[key] = tmp / key
        shutil.copy2(target / "release/mica", tools[key])
        found, checks = read_layout(link_map)
        orders[key] = sorted(found, key=found.get)
        sizes = {name: size for name, (_, size) in found.items()}
        if not builds:
            original = sizes
            positions = found
        elif sizes != original:
            raise ValueError("selected functions or sizes changed across builds")
        elif relink_control and found != positions:
            raise ValueError("selected functions moved between control builds")
        if key == "A":
            requested = list(found)
            if not single_pass:
                order.write_text("".join(name + "\n" for name in requested), encoding="ascii")
        builds[key] = dict(sha256=noise.digest(tools[key]), build_ns=elapsed,
                           executable_bytes=tools[key].stat().st_size,
                           entries=len(found), selected_bytes=sum(sizes.values()),
                           **placement(found, page, checks))
    # Compare actual linker order without publishing addresses or symbol names.
    indices = {name: i for i, name in enumerate(orders["A"])}
    # A's map appends the reader's helpers after the plan functions.
    # This requested order can differ from A's address order.
    builds["B"]["matches_map_order"] = orders["B"] == requested
    builds["B"]["order_in_a"] = [indices[name] for name in orders["B"]]
    if relink_control:
        if builds["A"]["sha256"] == builds["B"]["sha256"]:
            raise ValueError("identical executables, no distinct link to compare")
    elif builds["B"]["entry_pages"] >= builds["A"]["entry_pages"]:
        raise ValueError("the linker did not group function entries onto fewer pages")

    fresh = {k: noise.measure(path, root) for k, path in tools.items()}
    groups = []
    for i in range(4):
        for order_keys in noise.ORDERS[i:] + noise.ORDERS[:i]:
            times = [noise.measure(tools[k], root) for k in order_keys]
            groups.append(dict(order=order_keys, ns=times))
    if any(noise.digest(path) != builds[k]["sha256"] for k, path in tools.items()):
        raise ValueError("compiler changed during measurement")
    if remap_source or relink_control:
        for key, path in tools.items():
            builds[key]["code_sha256"] = noise.code_digest(path)
        if relink_control and builds["A"]["code_sha256"] != builds["B"]["code_sha256"]:
            raise ValueError("machine code changed between control builds")
    return dict(mode=mode, source_sha256=noise.INPUT, page_bytes=page, builds=builds,
                first_use_ns=fresh, groups=groups, **noise.summarize(groups))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=noise.MODES)
    noise.add_workspace_args(parser)
    parser.add_argument("--single-pass", action="store_true",
                        help="derive B's order from its own objects and build A independently")
    parser.add_argument("--relink-control", action="store_true",
                        help="use the same single-pass ordering for both independent builds")
    args = parser.parse_args()
    if args.relink_control and not args.single_pass:
        parser.error("--relink-control requires --single-pass")
    with noise.workspace(args.scratch, args.fixed_path) as tmp:
        result = collect(tmp, args.mode, single_pass=args.single_pass,
                         remap_source=args.remap_source, relink_control=args.relink_control)
    if args.remap_source:
        result["remap_source"] = True
    if args.fixed_path:
        result["fixed_path"] = True
    if args.single_pass:
        result["single_pass"] = True
    if args.relink_control:
        result["relink_control"] = True
    print(json.dumps(result))


if __name__ == "__main__":
    main()
