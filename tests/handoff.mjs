// The acceptance host sends only a name and data. Import the same modules
// once and parse a fresh copy of the original JSON for every invocation.
import { createInterface } from 'node:readline'
import assert from 'node:assert/strict'
import { partialInput, coveredPartialInput } from '../examples/partials.mjs'
import { reviewJobReply, reviewReply, reviewByKeys, confirmedItems, selectedItems, verifiedBatchText } from '../examples/review.mjs'

const checks = {
  batch_receipt([reply, array, program, stale]) {
    const text = verifiedBatchText(reply, array, program)
    assert.throws(() => verifiedBatchText(stale, array, program), /mismatch/)
    const rounded = JSON.stringify(JSON.parse(text)) + "\n"
    assert.notEqual(rounded, text)
    assert.throws(() => verifiedBatchText({...reply, batch_text: rounded}, array, program), /mismatch/)
    return text
  },

  pinned_handoff(pairs) {
    const start = 1700000000000000000n
    for (const stage of ["from_select", "consumer"]) {
      const bounds = pairs.map(p => p[stage].plan.at_least.value)
      assert.equal(Number(bounds[0]), Number(bounds[1]))
      assert.deepEqual(bounds.map(BigInt), [start, start + 1n])
    }
  },

  peak_handoff([ticket, job, reply, receipt]) {
    const [item] = job.summary.top
    assert.equal(Number(item.max), Number(item.thresholds.max))
    assert.equal(BigInt(item.max) - BigInt(item.thresholds.max), 1n)
    assert.throws(() => reviewByKeys(ticket, job, [{account: 9007199254740992n}]))
    const approved = reviewByKeys(ticket, job, [{account: 9007199254740993n}])
    assert.deepEqual(approved, reply)
    assert.deepEqual(confirmedItems(approved, job, receipt), [item])
  },

  same_metric_handoff(payload) {
    const reports = payload
    const id = reports[0].equals_int.value
    function pick(convert) {
        return new Map(reports.map(r => [convert(r.equals_int.value), r])).get(convert(id))
    }
    return JSON.stringify(pick(Number)) + "\n" + JSON.stringify(pick(BigInt)) + "\n"
  },

  per_group_reference_handoff(payload) {
    const [item] = payload.summary.top
    const {sum,count,thresholds:{mean:{numerator:n,denominator:d}}} = item
    assert.equal(sum/count, n/d)
    assert.equal(BigInt(sum)*BigInt(d) - BigInt(n)*BigInt(count), 1n)
  },

  pin_partial_producer(payload) {
    const [pair,jobs,approval] = payload
    const raw = partialInput(pair.from_partials,jobs,pair)
    assert.equal(raw,partialInput(approval,jobs,pair))
    approval.requests.reverse()
    assert.throws(() => partialInput(approval,jobs,pair))
    return raw
  },

  partial_reference_decision(payload) {
    const pair = payload
    assert.throws(() => partialInput(pair.from_partials,[],pair), /partial receipts/)
  },

  covered_partial_handoff(payload) {
    const [none,one,end,shift,short] = payload
    const expected = {field:"offset",first:9007199254740989n,last:9007199254740994n}
    const good = [end,none,one]
    const bounds = s => s.pair.from_partials.plan.require_ranges[0]
    assert.equal(Number(bounds(one).max),Number(bounds(end).min))
    assert.equal(none.job.summary.matched,0)
    for (const bad of [[none,one,shift],[none,one,short],[none,end],[one,end],[...good,one]])
      assert.throws(() => coveredPartialInput(expected,bad))
    assert.throws(() => coveredPartialInput({...expected,last:Number(expected.last)},good))
    for (const change of [
      s => s.job.summary.rows--,
      s => s.pair.consumer.program_sha256='0'.repeat(64),
      s => s.pair.from_partials.program_sha256='invalid',
      s => s.pair.from_partials.requests[0].request='0'.repeat(64),
      s => { for (const obj of [s.pair.from_partials.plan,s.job.summary])
               obj.equals.value='auth' },
      s => bounds(s).complete=false,
      s => bounds(s).min=Number(bounds(s).min),
    ]) {
      const altered = JSON.parse(JSON.stringify(good))
      change(altered[0])
      assert.throws(() => coveredPartialInput(expected,altered))
    }
    const raw = coveredPartialInput(expected,good)
    const separate = good.map(({pair,job}) => {
      const {requests,...producer} = pair.from_partials
      return {approval:pair.from_partials, pair:{...pair,from_partials:producer}, job}
    })
    assert.equal(coveredPartialInput(expected,separate),raw)
    return raw
  },

  original_keys_after_merge(payload) {
    const [p,parts,t,j,reply,ack] = payload
    const target = t.id === 'route' ? {queue:'west',region:'east'} : {payee:2n**53n+1n,payer:2n**53n}
    assert.deepEqual(reviewByKeys(t,j,[target]),reply)
    assert.equal(confirmedItems(reply,j,ack)[0].sum,21)
    const legacy = partialInput(p.from_partials,parts)
    assert.deepEqual(Object.keys(JSON.parse(legacy.split('\n')[0])),['key1','key2','sum','count'])
    const raw = partialInput(p.from_partials,parts,p)
    // Saved reports have one counted trailer per segment. Forwarding has just one.
    const trailer = n => Buffer.byteLength(JSON.stringify(['rows',n])) + 1
    const dataBytes = Buffer.byteLength(raw) - trailer(j.summary.rows)
    const trailers = parts.reduce((n,x)=>n+trailer(x.summary.groups),0)
    assert.equal(dataBytes+trailers,j.summary.input_bytes)
    p.consumer.plan.group_by.reverse()
    assert.throws(()=>partialInput(p.from_partials,parts,p), /partial keys/)
    return raw
  },

  composite_partial_handoff(payload) {
    const [pin,jobs,pair] = payload
    const totals = new Map()
    for (const job of jobs) for (const {key,sum} of job.summary.top)
      totals.set(String(key), (totals.get(String(key)) || 0) + sum)
    assert.equal(Math.max(...totals.values()),11)
    for (const change of [
      (p,top) => p.from_partials.program_sha256 = '0'.repeat(64),
      (p,top) => top[0].key.pop(),
      (p,top) => top[1].key = [...top[0].key],
      (p,top) => top[0].key[2] = Number(top[0].key[2]),
    ]) {
      const [p,js] = JSON.parse(JSON.stringify([pair,jobs]))
      change(p,js[0].summary.top)
      assert.throws(() => partialInput(pin,js,p))
    }
    return partialInput(pin,jobs,pair)
  },

  partial_node_reader(payload) {
    const [pin, jobs] = payload
    const input = partialInput(pin, jobs)
    const swapped = JSON.parse(JSON.stringify(jobs))
    swapped[0].summary.top[0].key = "9007199254740994"
    assert.throws(() => partialInput(pin, swapped), /qualifying group keys/)
    for (const range of [{min:1,max:1}, {min:2,max:2049}, null, [2,2]]) {
      const [p, parts] = JSON.parse(JSON.stringify([pin, jobs]))
      p.plan.require_groups = range
      for (const part of parts) part.summary.require_groups = range
      assert.throws(() => partialInput(p, parts), /group count/)
    }
    assert.throws(() => partialInput(pin, jobs.slice(1)))
    assert.throws(() => partialInput(pin, [jobs[0],jobs[0]]))
    for (const name of ["max_sum", "max_count", "max_mean", "min_sum_share", "min_count_share",
                        "max_sum_share", "max_count_share", "require_top", "change_keys_sha256"]) {
      const [p, js] = JSON.parse(JSON.stringify([pin, jobs]))
      p.plan[name] = name.includes("share") ? {numerator:1,denominator:2} : 10
      for (const j of js) j.summary[name] = p.plan[name]
      assert.throws(() => partialInput(p, js), /complete ranking/)
    }
    for (const change of [
      (p, j) => j.request = p.requests[0].request,
      (p, j) => j.summary.top.pop(),
      (p, j) => j.summary.top[0].count++,
      (p, j) => j.summary.top[0].key = j.summary.top[1].key,
      (p, j) => j.summary.top[0].key = Number(j.summary.top[0].key),
      (p, j) => j.summary.top[1].sum = Number(j.summary.top[1].sum),
      (p, j) => j.summary.value = "bytes",
      (p, j) => p.plan.min_sum = j.summary.min_sum = 1,
      (p, j) => p.plan.per_group = j.summary.per_group = [{measure:"sum",bound:"budget"}],
      (p, j) => p.plan.limit = j.summary.limit = 2,
      (p, j) => p.plan.count_if = j.summary.count_if = {at_least:{field:"units",value:1}}
    ]) {
      const [p, js] = JSON.parse(JSON.stringify([pin, jobs]))
      change(p, js[0])
      assert.throws(() => partialInput(p, js))
    }
    return input
  },

  ascending_handoff(payload) {
    const [pair,jobs] = payload
    return partialInput(pair.from_partials,jobs,pair)
  },

  check_selected_budget(payload) {
    const [ticket,job,done,valid] = payload
    const total = job.summary.top[0].sum + job.summary.top[1].sum
    // Ordinary number arithmetic would approve both cases.
    assert.ok('total_sum' in job.summary ? total/job.summary.total_sum <= .1 : total <= 2**53)
    assert.throws(() => reviewJobReply(ticket,job,[1,2]), /outside required range/)
    const reply = reviewJobReply(ticket,job,valid)
    return JSON.stringify([reply,selectedItems(reply,done)]) + "\n"
  },

  check_selected_mean(payload) {
    const [ticket,job,done,bad,good] = payload
    for (const choice of [bad, []])
        assert.throws(() => reviewJobReply(ticket,job,choice), /selected\(\.mean\)/)
    const reply = reviewJobReply(ticket,job,good)
    return JSON.stringify([reply,selectedItems(reply,done)]) + "\n"
  },

  review_by_keys_after_restart(payload) {
    const wanted = [{account:9007199254740992n},{tool:"b,c",team:"a"},{queue:"west",region:"east"}]
    for (const [i,[t,job,reply,receipt]] of payload.entries()) {
        const [a,b] = job.summary.top
        if (i===0) {
            assert.equal(Number(a.key),Number(b.key))
            for (const account of [Number(b.key), b.key, 2n**63n, true, 1.1])
                assert.throws(()=>reviewByKeys(t,job,[{account}]))
            assert.throws(()=>reviewByKeys(t,job,[wanted[i],{account:1}]),/missing/)
            assert.throws(()=>reviewByKeys(t,job,[wanted[i],{account:9007199254740993n}]),/outside/)
        } else if (i===1) assert.equal(a.key.join(','),b.key.join(','))
        else assert.deepEqual(Object.values(wanted[i]),a.key)
        for (const keys of [[],[wanted[i],wanted[i]],[{}],[{...wanted[i],extra:1}]])
            assert.throws(()=>reviewByKeys(t,job,keys))
        const actual=reviewByKeys(t,job,[wanted[i]])
        assert.deepEqual(actual,reply)
        assert.deepEqual(confirmedItems(actual,job,receipt),[b])
    }
  },

  review_by_mixed_keys(payload) {
    const [ticket,job,reply]=payload
    const name='9007199254740993'
    assert.deepEqual(reviewByKeys(ticket,job,[{name,account:2n**63n-1n},{account:-(2n**63n),name}]),reply)
    assert.throws(()=>reviewByKeys(ticket,job,[{name:BigInt(name),account:3}]))
    const s=job.summary
    for(const changes of [{top:[s.top[0],s.top[0]]},{sum_by:'name'},{group_by:['name']},
                         {group_by:['name','name']},{top:[{key:[name,2**63]}]}])
        assert.throws(()=>reviewByKeys(ticket,{...job,summary:{...s,...changes}},[]))
  },

  confirm_review_after_restart(payload) {
    const cases = payload
    for (const [i,[job,reply,r,expected]] of cases.entries()) {
        assert.deepEqual(reviewJobReply(reply, job, [i+1]), reply)
        for (const committed of [false,true])
            assert.deepEqual(confirmedItems(reply,job,{...r,committed}), expected)
        for (const bad of [cases[1-i][2],{...r,committed:1},{...r,state:'waiting'},{...r,review_sha256:null}])
            assert.throws(() => confirmedItems(reply,job,bad), /confirmation/)
        assert.throws(() => confirmedItems({...reply,answer:cases[1-i][1].answer},job,r))
        assert.throws(() => confirmedItems(reply,{...job,input:'other.jsonl'},r))
    }
  },

  positions_review_after_restart(payload) {
    const [ticket, job, done] = payload
    const [winner, second] = job.summary.top
    assert.equal(String(Number(winner.key)), second.key)
    assert.throws(() => reviewReply(ticket, job, '[1]'))
    for (const bad of [second.key, [0], [1.2], [1,1], [2,1], [3], ['1']])
      assert.throws(() => reviewJobReply(ticket, job, bad))
    const reply = reviewJobReply(ticket, job, [1])
    assert.deepEqual(selectedItems(reply, done), [winner])
    done.summary.top.reverse()
    assert.throws(() => selectedItems(reply, done))
    return JSON.stringify(reply) + "\n"
  },

  reviewed_decision_handoff(payload) {
    const [ticket, job, answer] = payload
    const exact = reviewReply(ticket, job, answer)
    assert.throws(() => reviewReply({...ticket, id: 'other'}, job, answer))
    assert.throws(() => reviewReply(ticket, {...job, state: 'done'}, answer))
    const report = job.summary
    const target = report.equals_int || report.top[0].key
    const field = report.equals_int ? 'value' : 1
    target[field] = Number(target[field])
    assert.throws(() => reviewReply(ticket, job, answer), /quote_wide/)
    target[field] = String(target[field])
    job.summary = Object.fromEntries(Object.entries(report).reverse())
    return JSON.stringify([exact, reviewReply(ticket, job, answer)]) + "\n"
  },

  reviewed_resume_offset(payload) {
    const [ticket, job] = payload
    const next = () => 'Resume at ' + (BigInt(job.input.coverage.last) + 1n)
    const correct = reviewJobReply(ticket, job, next())
    for (const key of ['input', 'expires_at_ms'])
      assert.throws(() => reviewJobReply(ticket, {...job, [key]: undefined}, next()))
    job.input.coverage.last = Number(job.input.coverage.last)
    assert.throws(() => reviewJobReply(ticket, job, next()), /quote_wide/)
    job.input.coverage.last = String(job.input.coverage.last)
    return JSON.stringify([correct, reviewJobReply(ticket, job, next())]) + "\n"
  },
}

const input = createInterface({ input: process.stdin, crlfDelay: Infinity, terminal: false })
let next = 1
for await (const line of input) {
  const [id, name, raw] = JSON.parse(line)
  assert.equal(id, next++)
  assert.ok(Object.hasOwn(checks, name))
  const output = checks[name](JSON.parse(raw)) ?? ''
  assert.equal(typeof output, 'string')
  process.stdout.write(JSON.stringify([id, name, output]) + '\n')
}
