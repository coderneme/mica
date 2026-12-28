// Build one counted JSONL stream from already approved, disjoint jobs.
// The caller checks the input list, unit, grouping and rule before submission.
// Use full jobs from submit or show. With --from-requests the producer
// approval is pair.from_partials. Check the consumer pin again before submit.
import { isDeepStrictEqual } from "node:util";
import { createHash } from "node:crypto";

function exactInteger(value) {
  if (Number.isSafeInteger(value)) return true;
  if (typeof value !== "string" || !/^-?[1-9][0-9]{0,18}$/.test(value)) return false;
  const n = BigInt(value);
  return n >= -(2n ** 63n) && n < 2n ** 63n && (n <= -(2n ** 53n) || n >= 2n ** 53n);
}

// Resolve positions once from the approved schema. A quoted integer and
// a text label can have exactly the same JSON representation.
function keyLayout(group, target, checkKeys) {
  const tuple = Array.isArray(group);
  if (tuple && group.length < 2) throw new Error("invalid grouping");
  const source = tuple ? group : [group];
  const aliases = source.map((_, i) => tuple ? "key" + (i + 1) : "key");
  const original = isDeepStrictEqual(group, target);
  const seen = new Set();
  const columns = source.map((col, i) => {
    const kind = typeof col === "string" ? "text" : col?.kind;
    if (kind !== "int" && kind !== "text") throw new Error("invalid key type");
    const field = typeof col === "string" ? col : col.field;
    if (typeof field !== "string" || !/^[A-Za-z_][A-Za-z0-9_]{0,39}$/.test(field) || seen.has(field)) {
      throw new Error("invalid or duplicate grouping field");
    }
    seen.add(field);
    const name = original ? field : aliases[i];
    if (name === "sum" || name === "count" || (aliases.includes(name) && name !== aliases[i])) {
      throw new Error("conflicting partial key, use positional names");
    }
    return {field, name, numeric: kind === "int"};
  });
  if (target !== undefined && !original) {
    const layout = source.map((col, i) =>
      typeof col === "string" ? aliases[i] : {field: aliases[i], kind: col.kind});
    if (!isDeepStrictEqual(target, tuple ? layout : layout[0])) throw new Error("different partial keys");
  }
  const ordered = checkKeys && [...columns].sort((a, b) => a.field < b.field ? -1 : a.field > b.field ? 1 : 0);
  return (key, inventory) => {
    const values = tuple ? key : [key];
    if (!Array.isArray(values) || values.length !== columns.length) throw new Error("invalid key width");
    const row = Object.create(null);
    for (let i = 0; i < columns.length; i++) {
      const {name, numeric} = columns[i];
      if (!(numeric ? exactInteger(values[i]) : typeof values[i] === "string")) {
        throw new Error("invalid key component");
      }
      row[name] = values[i];
    }
    if (inventory) {
      // Use the producer's names even for positional forwarding. Decimal
      // integer tokens are already checked. Never pass a wide ID to Number.
      const members = ordered.map(({field, name, numeric}) =>
        JSON.stringify(field) + ":" + (numeric ? String(row[name]) : JSON.stringify(row[name])));
      inventory.push(Buffer.from("{" + members.join(",") + "}\n"));
    }
    return row;
  };
}

function append(lines, approval, jobs, pair) {
  if (pair?.consumer?.plan?.totals?.from_partials) {
    throw new Error("comparison against the original producer requires approved partial receipts");
  }
  const {requests, ...producer} = approval;
  // A joint approval binds the request list too. Older paired checks
  // carry the producer alone, with requests approved separately.
  const expected = pair?.from_partials?.requests === undefined ? producer : approval;
  if (pair !== undefined && (!isDeepStrictEqual(pair?.from_partials, expected) ||
      !/^[0-9a-f]{64}$/.test(producer.program_sha256) ||
      !/^[0-9a-f]{64}$/.test(pair?.consumer?.program_sha256))) {
    throw new Error("expected the same pinned partial producer");
  }
  const {wait, ...rule} = producer.plan;
  const ranking = Array.isArray(rule.rank_by) ? rule.rank_by : [rule.rank_by];
  const fields = ranking.map(term =>
    term && typeof term === "object" && Object.keys(term).length === 1 ? term.asc : term);
  if (wait !== false || rule.output_integers !== "quote_wide" || rule.limit !== "all" ||
      ![1, 2].includes(fields.length) || new Set(fields).size !== fields.length ||
      !fields.every(k => ["count", "sum", "mean"].includes(k)) ||
      (typeof rule.value !== "string" && !rule.indicator) ||
      ["count_if", "totals", "min_count", "min_sum", "min_mean", "min_count_share", "min_sum_share",
       "max_count_share", "max_sum_share", "max_count", "max_sum", "max_mean", "per_group",
       "require_top", "change_keys_sha256"].some(k => k in rule)) {
    throw new Error("expected one complete ranking with original observation counts");
  }

  const checkKeys = Object.hasOwn(rule, "group_keys_sha256");
  const keyFields = keyLayout(rule.group_by, pair === undefined ? undefined : pair.consumer?.plan?.group_by ?? null, checkKeys);
  const filtered = ["at_least", "above", "equals", "equals_int", "compare_int"].some(k => k in rule);
  const byId = new Map(jobs.map(job => [job.id, job]));
  if (!Array.isArray(requests) || !requests.length || byId.size !== jobs.length) {
    throw new Error("empty plan or duplicate job");
  }
  for (const {id, request} of requests) {
    const job = byId.get(id);
    if (!job || typeof id !== "string" || typeof request !== "string" ||
        !/^[0-9a-f]{64}$/.test(request) || job.request !== request || job.state !== "done") {
      throw new Error("missing, unfinished or mismatched job");
    }
    byId.delete(id);
    const {rows, matched, groups, input_bytes, top, ...criteria} = job.summary;
    if (Object.hasOwn(rule, "require_groups")) {
      const bounds = rule.require_groups;
      if (!bounds || Object.keys(bounds).length !== 2 || !Number.isInteger(bounds.min) ||
          !Number.isInteger(bounds.max) || bounds.min < 0 || bounds.max > 2048 ||
          groups < bounds.min || groups > bounds.max) {
        throw new Error("partial group count outside required range");
      }
    }
    if (!isDeepStrictEqual(criteria, rule) || !Array.isArray(top) || top.length !== groups ||
        !Number.isSafeInteger(rows) || rows < 0 || rows > 500000 || matched > rows ||
        (!filtered && rows !== matched)) {
      throw new Error("unexpected report or incomplete ranking");
    }
    const seen = new Set();
    const inventory = checkKeys ? [] : null;
    let observations = 0;
    for (const {key, sum, count} of top) {
      const fields = keyFields(key, inventory);
      // Equal arrays are distinct JS objects. Joining with commas loses boundaries.
      const identity = Array.isArray(key) ? JSON.stringify(key) : key;
      if (seen.has(identity) ||
          !Number.isSafeInteger(count) || count <= 0 || count > rows || !exactInteger(sum) ||
          (rule.indicator && (typeof sum !== "number" || sum < 0 || sum > count))) {
        throw new Error("invalid or duplicate partial");
      }
      seen.add(identity);
      observations += count;
      fields.sum = sum;
      fields.count = count;
      lines.push(JSON.stringify(fields));
    }
    if (observations !== matched) throw new Error("partial counts do not cover the matches");
    if (inventory) {
      const hash = createHash("sha256");
      for (const line of inventory.sort(Buffer.compare)) hash.update(line);
      if (hash.digest("hex") !== rule.group_keys_sha256) throw new Error("unexpected qualifying group keys");
    }
  }
  if (byId.size) throw new Error("unexpected job");
}

function finish(lines) {
  lines.push(JSON.stringify(["rows", lines.length]));
  return lines.join("\n") + "\n";
}

export function partialInput(approval, jobs, pair) {
  const lines = [];
  append(lines, approval, jobs, pair);
  return finish(lines);
}

// The source supplies the inclusive interval independently of the jobs.
// Each binding covers one slice. Only its two endpoints may vary.
export function coveredPartialInput({field, first, last}, segments) {
  if (typeof field !== "string" || typeof first !== "bigint" || typeof last !== "bigint" ||
      first > last || !Array.isArray(segments) || !segments.length || segments.length > 100) {
    throw new Error("expected an independent interval and 1 to 100 segments");
  }
  let rule;
  const ids = new Set();
  const parts = segments.map(({pair, job, approval = pair?.from_partials}) => {
    if (!pair || !Array.isArray(approval?.requests) || approval.requests.length !== 1) {
      throw new Error("expected one approved job per segment");
    }
    const {require_ranges: ranges = [], ...plan} = approval.plan;
    const index = ranges.findIndex(r => r.field === field);
    const range = ranges[index];
    if (range?.complete !== true || !exactInteger(range.min) || !exactInteger(range.max) ||
        ids.has(job.id)) {
      throw new Error("expected distinct, paired jobs with complete intervals");
    }
    ids.add(job.id);
    const lo = BigInt(range.min), hi = BigInt(range.max);
    if (hi < lo || !Number.isSafeInteger(job.summary?.rows) ||
        hi - lo + 1n !== BigInt(job.summary.rows)) {
      throw new Error("row count differs from the approved interval");
    }
    const commonRanges = ranges.slice();
    commonRanges[index] = {...range, min: first, max: last};
    const common = {plan, ranges: commonRanges, output: approval.output_integers, consumer: pair.consumer};
    rule ??= common;
    if (!isDeepStrictEqual(rule, common)) throw new Error("different segment rules");
    return {lo, hi, approval, job, pair};
  });
  parts.sort((a, b) => a.lo < b.lo ? -1 : a.lo > b.lo ? 1 : 0);
  const lines = [];
  let next = first;
  for (const {lo, hi, approval, job, pair} of parts) {
    if (lo !== next || hi > last) throw new Error("gap, overlap or unexpected interval");
    append(lines, approval, [job], pair);
    next = hi + 1n;
  }
  if (next !== last + 1n) throw new Error("missing end of interval");
  return finish(lines);
}
