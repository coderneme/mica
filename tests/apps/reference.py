#!/usr/bin/env python3
"""Small Python reference for the public examples. Not a Mica adapter."""
import json
import sys


def integer(value, lower=0):
    if type(value) is not int or not lower <= value <= 2**63 - 1:
        raise ValueError("expected an integer in range")
    return value


def decision(request):
    minimum = integer(request["minimum"])
    limit = integer(request.get("review_limit", 1), 1)
    hits = 0
    for line in request["jsonl"].splitlines():
        row = json.loads(line)
        size = integer(row["bytes"])
        if not isinstance(row["extension"], str):
            raise ValueError("expected a text extension")
        if row["extension"] == "js" and size >= minimum:
            hits += 1
    result = "clear" if hits == 0 else "review" if hits <= limit else "split"
    return {"decision": result}


def booking(request):
    gap = integer(request.get("gap", 0))
    active, events = {}, []
    for item in request["ops"]:
        op, key = item["op"], item["id"]
        if op == "get":
            result = "present" if key in active else "missing"
        elif op == "cancel":
            result = "cancelled" if active.pop(key, None) is not None else "missing"
        elif op == "book":
            room, start, end = item["room"], item["start"], item["end"]
            if type(start) is not int or type(end) is not int or not 0 <= start < end <= 1440:
                result = "invalid"
            elif key in active:
                result = "duplicate"
            elif any(other == room and start - to < gap and since - end < gap
                     for other, since, to in active.values()):
                result = "conflict"
            else:
                active[key] = (room, start, end)
                result = "booked"
        else:
            raise ValueError("unknown operation")
        events.append(result)
    return {"events": events, "active": sorted(active)}


if __name__ == "__main__":
    try:
        app = {"decision": decision, "booking": booking}[sys.argv[1]]
        response = app(json.load(sys.stdin))
    except (ValueError, KeyError, TypeError, AttributeError, IndexError):
        print(json.dumps({"code": "invalid_input", "message": "Input does not match the public contract."}),
              file=sys.stderr)
        sys.exit(1)
    print(json.dumps(response, ensure_ascii=False))
