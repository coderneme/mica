// Use the actual reviewed job, including its full summary. A receipt must
// come from the host's earlier approval. No external action happens here.
import {createHash} from "node:crypto";

// Decode only the envelope. A relay must preserve every integer in the report.
// Use digests kept before dispatch, including the fixed program pin for --inputs.
export function verifiedBatchText(reply, arraySha256, programSha256 = null) {
  function digest(value) {
    if (typeof value !== "string" || !/^[a-fA-F0-9]{64}$/.test(value)) {
      throw new TypeError("expected an approved SHA-256 digest");
    }
    return value.toLowerCase();
  }
  const text = reply?.batch_text;
  if (typeof text !== "string" || text.length < 2 || !text.endsWith("\n") || text.indexOf("\n") !== text.length - 1 ||
      Object.keys(reply).length !== 2) throw new TypeError("expected one complete batch");
  const hash = value => createHash("sha256").update(value).digest("hex");
  const program = programSha256 === null ? null : digest(programSha256);
  const fields = ["mica/batch/v1", digest(arraySha256), program, hash(text)];
  if (reply.batch_sha256 !== hash(JSON.stringify(fields))) throw new Error("batch receipt mismatch");
  return text;
}

function exact(_, value) {
  if (typeof value === "number" && !Number.isSafeInteger(value)) {
    throw new TypeError("read the report with quote_wide before review");
  }
  if (value && typeof value === "object" && !Array.isArray(value)) {
    return Object.fromEntries(Object.keys(value).sort().map(key => [key, value[key]]));
  }
  return value;
}

function integer(value) {
  if (Number.isSafeInteger(value)) return BigInt(value);
  if (typeof value === "string" && /^-?[1-9][0-9]{15,18}$/.test(value)) {
    const n = BigInt(value);
    if (BigInt.asIntN(64, n) === n && (n >= 2n ** 53n || n <= -(2n ** 53n))) return n;
  }
  throw new TypeError("expected a quote_wide integer");
}

function compareMean(sum, count, bound) {
  if (!bound || typeof bound !== "object") return sum - integer(bound) * count;
  const d = integer(bound.denominator);
  if (d <= 0n || d > 4294967295n || Object.keys(bound).length !== 2) {
    throw new RangeError("invalid mean ratio");
  }
  return sum * d - integer(bound.numerator) * count;
}

function checkPositions(summary, positions) {
  const bounded = summary.reply === "bounded_positions";
  if ((!bounded && summary.reply !== "positions") || summary.output_integers !== "quote_wide" ||
      !Array.isArray(summary.top) || !summary.top.length || !Array.isArray(positions)) {
    throw new TypeError("expected a positions report and a list of positions");
  }
  if (bounded !== ("require_selected" in summary) || (!bounded && "selected_limits" in summary)) {
    throw new TypeError("expected the original selected ranges and limits");
  }
  let previous = 0;
  for (const position of positions) {
    if (!Number.isSafeInteger(position) || position <= previous || position > summary.top.length) {
      throw new RangeError("positions must increase within the delivered list, starting at 1");
    }
    previous = position;
  }
  if (!bounded) return;
  const limits = summary.selected_limits ?? summary.require_selected;
  if (!Object.keys(limits).length) throw new TypeError("missing selected limits");
  if (JSON.stringify(limits.mean, exact) !== JSON.stringify(summary.require_selected.mean, exact)) {
    throw new TypeError("expected the original selected mean range");
  }
  const mean = "mean" in limits;
  let sum = 0n, count = 0n;
  for (const pos of positions) {
    const entry = summary.top[pos - 1];
    if (mean || "sum" in limits) sum += integer(entry.sum);
    if (mean || "count" in limits) {
      const n = integer(entry.count);
      if (n < 0n || n > 4294967295n || (mean && !n)) throw new RangeError("invalid count");
      count += n;
    }
  }
  for (const [field, bounds] of Object.entries(limits)) {
    let ok;
    if (field === "mean") {
      if (!count) throw new RangeError("selected(.mean) needs a nonempty selection");
      ok = compareMean(sum, count, bounds.min) >= 0n && compareMean(sum, count, bounds.max) <= 0n;
    } else {
      if (field !== "sum" && field !== "count") throw new TypeError("unknown selected measure");
      const total = field === "sum" ? sum : count;
      ok = total >= integer(bounds.min) && total <= integer(bounds.max);
    }
    if (!ok) throw new RangeError("selected(." + field + ") outside required range");
  }
}

function reviewed(approved, job, answer, includeSource, expectedState = "waiting") {
  const {id, request, summary, state} = job;
  if (typeof id !== "string" || typeof request !== "string" ||
      id !== approved.id || request !== approved.request || state !== expectedState) {
    throw new Error("expected the approved " + expectedState + " job");
  }
  if (!summary || typeof summary !== "object" || Array.isArray(summary) ||
      typeof answer !== "string" || !answer.trim() || Buffer.byteLength(answer) > 4096) {
    throw new TypeError("expected the reviewed summary and a 1-4096 byte answer");
  }
  const fields = [id, request];
  if (summary.reply !== undefined && !includeSource) {
    throw new Error("positions require a job: review");
  }
  if (includeSource) {
    const {input, expires_at_ms} = job;
    if ((!input || (typeof input !== "string" && typeof input !== "object")) ||
        (expires_at_ms !== null && !Number.isSafeInteger(expires_at_ms))) {
      throw new TypeError("expected the reviewed input and expires_at_ms");
    }
    fields.push(input, expires_at_ms);
  }
  fields.push(summary, answer);
  const digest = createHash("sha256").update(JSON.stringify(fields, exact)).digest("hex");
  return {id, request, answer, review_sha256: includeSource ? "job:" + digest : digest};
}

// Return arguments for mica_resolve. Keep them together for retries.
export function reviewJobReply(approved, job, answer) {
  if (job.summary?.reply !== undefined) {
    checkPositions(job.summary, answer);
    answer = JSON.stringify(answer);
  }
  return reviewed(approved, job, answer, true);
}

function keyColumns(summary) {
  const fields = ["sum_by", "count_by", "max_by", "group_by"].filter(name => Object.hasOwn(summary, name));
  if (fields.length !== 1) throw new TypeError("expected one grouping");
  const layout = summary[fields[0]];
  if (Array.isArray(layout) && layout.length < 2) throw new TypeError("expected multiple grouping fields");
  const entries = Array.isArray(layout) ? layout : [layout];
  const typed = typeof entries[0] !== "string";
  const columns = new Map();
  for (const entry of entries) {
    if (typed && (!entry || typeof entry !== "object" || Array.isArray(entry) ||
        Object.keys(entry).length !== 2 || !Object.hasOwn(entry, "field") || !Object.hasOwn(entry, "kind"))) {
      throw new TypeError("expected typed grouping fields");
    }
    const field = typed ? entry.field : entry, kind = typed ? entry.kind : "text";
    if (typeof field !== "string" || !/^[A-Za-z_][A-Za-z_0-9]{0,39}$/.test(field) ||
        columns.has(field) || (kind !== "text" && kind !== "int")) {
      throw new TypeError("invalid or duplicate grouping field");
    }
    columns.set(field, kind);
  }
  if (typed && ![...columns.values()].includes("int")) throw new TypeError("unexpected types on text grouping");
  return [...columns];
}

function keyValue(value, kind, delivered) {
  if (kind === "int") {
    if (delivered) return integer(value).toString();
    if (typeof value !== "bigint" && !Number.isSafeInteger(value)) {
      throw new TypeError("expected a safe integer or BigInt key");
    }
    const n = BigInt(value);
    if (BigInt.asIntN(64, n) !== n) throw new RangeError("expected a signed 64-bit key");
    return n.toString();
  }
  if (typeof value !== "string" || !/\P{White_Space}/u.test(value) ||
      /[\p{Cc}\p{Cs}]/u.test(value) || Buffer.byteLength(value) > 128) {
    throw new TypeError("invalid text key");
  }
  return value;
}

// Preserve field boundaries and compare each component in its own type.
// Only the resulting positions are sent to resolve.
export function reviewByKeys(approved, job, keys) {
  const {summary, state, id, request} = job;
  if (id !== approved.id || request !== approved.request || state !== "waiting" || job.answer != null) {
    throw new Error("expected the approved waiting job");
  }
  if (!["positions", "bounded_positions"].includes(summary.reply) || summary.output_integers !== "quote_wide" ||
      !Array.isArray(summary.top) || !summary.top.length || summary.top.length > 2048 ||
      !Array.isArray(keys) || keys.length > summary.top.length) {
    throw new TypeError("expected a positions report and a list of named keys");
  }
  const columns = keyColumns(summary), index = new Map();
  for (const [i, {key}] of summary.top.entries()) {
    const parts = columns.length === 1 ? [key] : key;
    if (!Array.isArray(parts) || parts.length !== columns.length) throw new TypeError("wrong delivered key width");
    const tuple = JSON.stringify(columns.map(([,kind], j) => keyValue(parts[j], kind, true)));
    if (index.has(tuple)) throw new Error("duplicate delivered key");
    index.set(tuple, i + 1);
  }
  const positions = [];
  for (const [i, record] of keys.entries()) {
    if (!record || typeof record !== "object" || Array.isArray(record) ||
        Object.keys(record).length !== columns.length || columns.some(([name]) => !Object.hasOwn(record, name))) {
      throw new TypeError("selected key " + (i + 1) + " needs exactly the grouping fields");
    }
    const tuple = JSON.stringify(columns.map(([name, kind]) => keyValue(record[name], kind, false)));
    const pos = index.get(tuple);
    if (!index.delete(tuple)) throw new Error("selected key " + (i + 1) + " missing or repeated");
    positions.push(pos);
  }
  return reviewJobReply(approved, job, positions.sort((a, b) => a - b));
}


// Keep the original resolve arguments. Verify the completed job before
// using its positions, even when the request ID is unchanged.
export function selectedItems(reply, job) {
  return reviewedItems(reply, job, job.answer, "done");
}

// Keep reply and waiting independently of the confirmation returned by
// resolve. A replay confirms the same choice, including the same order.
export function confirmedItems(reply, waiting, receipt) {
  if (receipt?.id !== reply.id || receipt.state !== "done" ||
      typeof receipt.committed !== "boolean" || receipt.review_sha256 !== reply.review_sha256) {
    throw new Error("expected a matching review confirmation");
  }
  if (waiting.answer != null) throw new Error("expected the original waiting job");
  return reviewedItems(reply, waiting, reply.answer, "waiting");
}

function reviewedItems(reply, job, answer, state) {
  const actual = reviewed(reply, job, answer, true, state);
  if (reply.answer !== actual.answer || reply.review_sha256 !== actual.review_sha256) {
    throw new Error("review SHA-256 mismatch");
  }
  const positions = JSON.parse(answer);
  checkPositions(job.summary, positions);
  return positions.map(i => job.summary.top[i - 1]);
}

// Original format for decisions that depend only on the summary.
export function reviewReply(approved, job, answer) {
  return reviewed(approved, job, answer, false);
}
