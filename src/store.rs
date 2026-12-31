//! The row is also the outbox. Only a validated summary survives the scan.
//! No execution lock, input file, or model connection is held during a wait.
use crate::{
    plan,
    program::ReportProgram,
    slots, storage,
    stream::{self, scan, Evidence},
};
use anyhow::{bail, ensure, Context, Result};
use mica_runtime::{
    cli::{parts, validate_ttl},
    ExpectedRequest, InputSha256, JsonIntegers, PartList, PartialList, ReplyMode,
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, value::RawValue, Value};
use std::{
    collections::{BTreeMap, HashSet},
    io::{self, IoSlice, Write},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub id: String,
    pub input: String,
    #[serde(default, deserialize_with = "parts::expected_digest")]
    pub input_sha256: Option<InputSha256>,
    #[serde(default, deserialize_with = "expected_request")]
    pub request: Option<String>,
}

fn expected_request<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<String>, D::Error> {
    String::deserialize(de).map(Some)
}

fn check_request(expected: Option<&str>, actual: &str) -> Result<()> {
    ensure!(
        expected.is_none_or(|value| value == actual),
        "request does not match this job"
    );
    Ok(())
}

impl Job {
    fn verify(&self, data: &Evidence) -> Result<()> {
        if let Some(expected) = &self.input_sha256 {
            expected.check(&data.input_digest)?;
        }
        Ok(())
    }
}

pub enum Submission {
    Single(Job),
    Parts(String, PartList, Option<String>),
    Partials(String, std::sync::Arc<PartialList>, Option<String>),
}

// The digest is the one computed from the saved row. Reuse it for a
// requested confirmation after the commit, without another database read.
struct CheckedReply {
    replay: bool,
    review_sha256: Option<String>,
}

// Multiple requests can refer to a single scan. Positions refer to the
// caller's manifest, never the lexical or completion order of the scans.
fn group_inputs(jobs: &[Job], limit: usize) -> Result<Vec<(&str, Vec<usize>)>> {
    ensure!(
        (1..=limit).contains(&jobs.len()),
        "expected 1..{limit} jobs"
    );
    let mut seen = HashSet::new();
    let mut by_input = BTreeMap::<&str, Vec<usize>>::new();
    for (i, job) in jobs.iter().enumerate() {
        ensure!(
            stream::valid_id(&job.id) && seen.insert(&job.id),
            "invalid or duplicate job id in batch"
        );
        by_input.entry(&job.input).or_default().push(i);
    }

    Ok(by_input.into_iter().collect())
}

// Keep one encoded summary per input. Only indices live per manifest entry.
// Publish a single report once every input has succeeded and the slot is free.
pub fn run_manifest(
    home: &Path,
    wait: Duration,
    plan: &plan::Plan,
    jobs: &[Job],
    integers: JsonIntegers,
    mut output: impl Write,
) -> Result<()> {
    let groups = group_inputs(jobs, 100)?;
    ensure!(
        jobs.iter().all(|job| job.request.is_none()),
        "run --manifest does not create requests"
    );
    let mut summaries = Vec::with_capacity(groups.len());
    // (summary index, end of encoded job label) in caller order.
    let mut positions = vec![(0, 0); jobs.len()];
    {
        let _inputs = storage::admit(home, None)?;
        let _grant = slots::acquire(home, 1, wait)?;
        for (name, indices) in groups {
            let needs_digest = indices.iter().any(|&i| jobs[i].input_sha256.is_some());
            let first = || format!("job {}", jobs[indices[0]].id);
            let summary = if needs_digest {
                let data = scan(home, name, plan, integers).with_context(first)?;
                for &i in &indices {
                    jobs[i]
                        .verify(&data)
                        .with_context(|| format!("job {}", jobs[i].id))?;
                }
                data.summary
            } else {
                let mut file = stream::open_input(home, name).with_context(first)?;
                stream::read_counted(&mut file, plan, integers)
                    .with_context(first)?
                    .0
            };
            for i in indices {
                positions[i].0 = summaries.len();
            }
            summaries.push(RawValue::from_string(summary)?);
        }
    }
    // Write each checked summary by reference. Encode all job-specific
    // fields before publishing any part of the reply.
    let mut labels = Vec::with_capacity(
        jobs.iter()
            .map(|j| j.id.len() + j.input.len() + 32)
            .sum::<usize>()
            + 32,
    );
    write!(labels, "{{\"input_scans\":{},\"items\":[", summaries.len())?;
    for (n, job) in jobs.iter().enumerate() {
        if n != 0 {
            labels.extend_from_slice(b"},");
        }
        labels.extend_from_slice(b"{\"id\":");
        serde_json::to_writer(&mut labels, &job.id)?;
        labels.extend_from_slice(b",\"input\":");
        serde_json::to_writer(&mut labels, &job.input)?;
        labels.extend_from_slice(b",\"summary\":");
        positions[n].1 = labels.len();
    }
    let mut pieces = Vec::with_capacity(2 * jobs.len() + 1);
    let mut start = 0;
    for (i, end) in positions {
        pieces.push(IoSlice::new(&labels[start..end]));
        pieces.push(IoSlice::new(summaries[i].get().as_bytes()));
        start = end;
    }
    pieces.push(IoSlice::new(b"}]}\n"));
    let mut rest = &mut pieces[..];
    while !rest.is_empty() {
        match output.write_vectored(rest) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero).into()),
            Ok(n) => IoSlice::advance_slices(&mut rest, n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(output.flush()?)
}

pub struct Store {
    pub home: PathBuf,
    pub integers: JsonIntegers,
    db: Connection,
    wait: Duration,
}

// Keep the same indexed deadline predicate in standalone and combined reads.
// likely() favors the partial deadlines index over walking every waiting job.
macro_rules! any_due {
    () => {
        "EXISTS(
            SELECT 1 FROM jobs WHERE likely(state='waiting') AND expires_ms <=
            CAST(unixepoch('subsec') * 1000 AS INTEGER)
        )"
    };
}
const ANY_DUE: &str = concat!("SELECT ", any_due!());

const CHECK_REPLY: &str =
    "SELECT request,phase,answer,json_type(summary,'$.reply') FROM visible_jobs WHERE id=?1";
const CHECK_REVIEW: &str = "SELECT request,phase,answer,summary FROM visible_jobs WHERE id=?1";
const CHECK_JOB_REVIEW: &str =
    "SELECT request,phase,answer,summary,input,expires_ms FROM visible_jobs WHERE id=?1";

impl Store {
    // Check and run must not initialize a home, migrate, sweep deadlines
    // or re-encode a report just to bind a saved reference.
    pub fn read_reference(home: &Path, receipt: &ExpectedRequest) -> Result<String> {
        let db = storage::read_only(home)?.context("missing report database")?;
        Self::reference_from(&db, receipt)
    }

    pub fn reference(&self, receipt: &ExpectedRequest) -> Result<String> {
        Self::reference_from(&self.db, receipt)
    }

    fn reference_from(db: &Connection, receipt: &ExpectedRequest) -> Result<String> {
        let mut statement = db.prepare_cached(
            "SELECT summary FROM jobs
             WHERE id=?1 AND request=?2 AND state='done' AND answer IS NULL",
        )?;
        statement
            .query_row(params![receipt.id, receipt.request], |row| row.get(0))
            .optional()?
            .context("expected a completed reference job with the approved request and no reply")
    }

    pub fn init(home: &Path, wait: Duration) -> Result<Self> {
        storage::prepare_dir(home, "home")?;
        storage::prepare_dir(&home.join("inputs"), "inputs")?;
        let dbname = home.join("jobs.sqlite");
        storage::database_exists(&dbname)?;
        Self::from_connection(home, Connection::open(dbname)?, wait)
    }

    fn from_connection(home: &Path, mut db: Connection, wait: Duration) -> Result<Self> {
        db.busy_timeout(Duration::from_secs(5))?;
        storage::check_sqlite(&db)?;
        db.execute_batch(
            "PRAGMA cache_size=-1024; PRAGMA synchronous=FULL;
             PRAGMA temp_store=MEMORY; PRAGMA max_page_count=8192;",
        )?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        ensure!(
            (0..=storage::STORE_VERSION).contains(&version),
            "incompatible database version"
        );
        if version < 3 {
            // Serialize migration and re-read inside the lock in case a peer won.
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let locked: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            ensure!(
                (0..=storage::STORE_VERSION).contains(&locked),
                "incompatible database version"
            );
            if locked == 0 {
                tx.execute_batch(
                    "CREATE TABLE jobs(
                    id TEXT PRIMARY KEY, input TEXT NOT NULL, request TEXT UNIQUE NOT NULL,
                    state TEXT NOT NULL CHECK(state IN ('waiting','done','cancelled')),
                    summary TEXT NOT NULL, answer TEXT,
                    created INTEGER NOT NULL DEFAULT (unixepoch()),
                    modified INTEGER NOT NULL DEFAULT (unixepoch()));
                    CREATE INDEX states ON jobs(state,id);",
                )?;
            }
            if locked < 2 {
                tx.execute_batch("ALTER TABLE jobs ADD COLUMN expires_ms INTEGER;
                    ALTER TABLE jobs ADD COLUMN expired INTEGER NOT NULL DEFAULT 0;
                    CREATE INDEX deadlines ON jobs(expires_ms) WHERE state='waiting' AND expires_ms IS NOT NULL;
                    CREATE VIEW visible_jobs AS SELECT *, CASE WHEN expired=1 THEN 'expired'
                        ELSE state END AS phase FROM jobs;
                    PRAGMA user_version=2;")?;
            }
            if locked < 3 {
                storage::migrate(&tx)?;
            }
            tx.commit()?;
        }
        Ok(Self {
            home: home.to_owned(),
            integers: JsonIntegers::Numbers,
            db,
            wait,
        })
    }

    pub fn peer(&self) -> Result<Self> {
        let mut peer = Self::init(&self.home, self.wait)?;
        peer.integers = self.integers;
        Ok(peer)
    }

    // No timer or process is required during a wait. Persist terminal expiry
    // on the first observation; an expired task cannot revive on clock rollback.
    fn observe_expiry(&self) -> Result<()> {
        let due: bool = self
            .db
            .prepare_cached(ANY_DUE)?
            .query_row([], |r| r.get(0))?;
        if due {
            let tx =
                rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
            Self::prepare_write(&tx)?;
            tx.commit()?;
        }
        Ok(())
    }
    fn prepare_write(db: &Connection) -> Result<()> {
        storage::enforce(db)?;
        db.prepare_cached(
            "UPDATE jobs SET state='cancelled', expired=1, modified=unixepoch()
             WHERE likely(state='waiting') AND expires_ms <= CAST(unixepoch('subsec') * 1000 AS INTEGER)",
        )?
        .execute([])?;
        Ok(())
    }
    fn persist(
        &mut self,
        job: &Job,
        data: &Evidence,
        program: &ReportProgram,
        ttl: Option<u64>,
    ) -> Result<Value> {
        // Check each approval even on a shared scan or replay. The actual
        // input digest is already part of the request key.
        job.verify(data)?;
        let key = program
            .requests
            .observed(&job.id, &job.input, &data.input_digest, ttl);
        check_request(job.request.as_deref(), &key)?;
        // Read the receipt and pending expirations in the same snapshot.
        // A matching request never changes, but a waiting job can expire.
        let replay = |db: &Connection| -> Result<Option<(Value, bool)>> {
            let current: Option<(String, String, bool)> = db
                .prepare_cached(concat!(
                    "SELECT request, phase, ",
                    any_due!(),
                    " FROM visible_jobs WHERE id=?1"
                ))?
                .query_row([&job.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .optional()?;
            let Some((previous, state, due)) = current else {
                return Ok(None);
            };
            ensure!(
                previous == key,
                "job already exists with different input or program"
            );
            let receipt = json!({"id":job.id,"created":false,"state":state,"request":key});
            Ok(Some((receipt, due)))
        };
        if let Some((receipt, false)) = replay(&self.db)? {
            return Ok(receipt);
        }

        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::prepare_write(&tx)?;
        // A peer may have inserted this ID, or the expiry sweep changed it.
        if let Some((receipt, _)) = replay(&tx)? {
            tx.commit()?;
            return Ok(receipt);
        }
        let count: i64 = tx
            .prepare_cached("SELECT count(*) FROM jobs")?
            .query_row([], |r| r.get(0))?;
        ensure!(
            count < 10000,
            "job limit reached; archive this home before creating a new one"
        );
        let state = if data.waiting { "waiting" } else { "done" };
        let positions = data.waiting
            && matches!(
                program.requests.reply_mode(),
                Some(ReplyMode::Positions | ReplyMode::BoundedPositions)
            );
        if positions || job.input.starts_with('[') {
            storage::enable_job_format(&tx, positions)?;
        }
        tx.prepare_cached(
            "INSERT INTO jobs(id,input,request,state,summary,expires_ms,input_digest)
             VALUES(?1,?2,?3,?4,?5,CAST(unixepoch('subsec') * 1000 AS INTEGER)+?6,?7)",
        )?
        .execute(params![
            job.id,
            job.input,
            key,
            state,
            data.summary,
            ttl.filter(|_| data.waiting).map(|t| t as i64 * 1000),
            data.input_digest.as_str()
        ])?;
        tx.commit()?;
        Ok(json!({"id":job.id,"created":true,"state":state,"request":key}))
    }
    // Terminal jobs never change. Release each SQLite row before the
    // scanner processes its groups. No original JSONL file is opened.
    fn scan_partials(
        &self,
        list: &PartialList,
        plan: &plan::Plan,
        integers: JsonIntegers,
    ) -> Result<(String, bool)> {
        let mut read = self.db.prepare_cached(
            "SELECT input,input_digest,summary FROM jobs
            WHERE id=?1 AND request=?2 AND state='done' AND answer IS NULL",
        )?;
        let mut seen = HashSet::new();
        plan::scan_partials(list, plan, integers, &mut |receipt| {
            let mut rows = read.query(params![receipt.id, receipt.request])?;
            let row = rows.next()?.context(
                "expected a completed partial job with the approved request and no reply",
            )?;
            parts::note_sources(
                row.get_ref(0)?.as_str()?,
                row.get_ref(1)?.as_str()?,
                &mut seen,
            )?;
            Ok(row.get(2)?)
        })
    }

    pub fn run_partials(&self, list: &PartialList, plan: &plan::Plan) -> Result<Vec<u8>> {
        let _grant = slots::acquire(&self.home, 1, self.wait)?;
        let (summary, _) = self.scan_partials(list, plan, self.integers)?;
        let mut bytes = summary.into_bytes();
        bytes.push(b'\n');
        Ok(bytes)
    }

    pub fn submit(
        &mut self,
        submission: Submission,
        program: &ReportProgram,
        ttl: Option<u64>,
        receipt_only: bool,
    ) -> Result<Value> {
        validate_ttl(ttl)?;
        let p = &program.plan;
        let _inputs = storage::admit(&self.home, Some(&self.db))?;
        let id = match &submission {
            Submission::Single(job) => &job.id,
            Submission::Parts(id, ..) | Submission::Partials(id, ..) => id,
        };
        ensure!(stream::valid_id(id), "invalid job id");
        let (job, evidence) = {
            let _grant = slots::acquire(&self.home, 1, self.wait)?;
            let combined = |id, request, (input, data)| {
                (
                    Job {
                        id,
                        input,
                        input_sha256: None,
                        request,
                    },
                    data,
                )
            };
            match submission {
                Submission::Single(job) => {
                    let evidence = scan(&self.home, &job.input, p, JsonIntegers::Numbers)?;
                    (job, evidence)
                }
                Submission::Parts(id, list, request) => {
                    combined(id, request, parts::scan(list, &self.home, p)?)
                }
                Submission::Partials(id, list, request) => {
                    let (input, input_digest) = list.identity()?;
                    if request.is_some() {
                        let actual = program.requests.observed(&id, &input, &input_digest, ttl);
                        check_request(request.as_deref(), &actual)?;
                    }
                    let (summary, waiting) = self.scan_partials(&list, p, JsonIntegers::Numbers)?;
                    combined(
                        id,
                        request,
                        (
                            input,
                            Evidence {
                                summary,
                                waiting,
                                input_digest,
                            },
                        ),
                    )
                }
            }
        };
        let receipt = self.persist(&job, &evidence, program, ttl)?;
        // The submitting host may only need the same receipt as batch.
        // A later reader can check the request and fetch the saved report.
        if receipt_only {
            return Ok(receipt);
        }
        let mut item = self.show(&job.id)?;
        item["created"] = receipt["created"].clone();
        Ok(item)
    }
    pub fn batch(
        &mut self,
        jobs: Vec<Job>,
        program: &ReportProgram,
        workers: usize,
        ttl: Option<u64>,
    ) -> Result<Value> {
        validate_ttl(ttl)?;
        ensure!((1..=4).contains(&workers), "workers must be 1..4");
        let groups = group_inputs(&jobs, 1000)?;
        let p = &program.plan;
        let _inputs = storage::admit(&self.home, Some(&self.db))?;
        let mut items = vec![Value::Null; jobs.len()];
        let (mut created, mut errors, mut scans) = (0, 0, 0);
        let mut grants = slots::acquire(&self.home, workers.min(jobs.len()), self.wait)?;
        // Preserve the original grant in worker_limit. Return unused slots
        // before starting workers, even if every job uses the same input.
        let worker_limit = grants.len();
        grants.truncate(groups.len());
        let workers = grants.len();
        // Only the writer persists results, with a separate approval and
        // receipt for each job in the original manifest.
        let mut record = |store: &mut Self, indices: &[usize], result: Result<Evidence>| {
            scans += 1;
            for &i in indices {
                let job = &jobs[i];
                let receipt = match &result {
                    Ok(data) => store
                        .persist(job, data, program, ttl)
                        .map_err(|e| format!("{e:#}")),
                    Err(e) => Err(format!("{e:#}")),
                };
                items[i] = match receipt {
                    Ok(r) => {
                        created += usize::from(r["created"] == true);
                        r
                    }
                    Err(error) => {
                        errors += 1;
                        json!({"id":job.id, "error":error})
                    }
                };
            }
        };
        if let [(name, indices)] = groups.as_slice() {
            // One scan has no other work to overlap. Release the slot
            // before committing even when many jobs share this input.
            let result = scan(&self.home, name, p, JsonIntegers::Numbers);
            drop(grants);
            record(self, indices, result);
        } else {
            let home = self.home.clone();
            let (send, recv) = std::sync::mpsc::sync_channel(workers);
            std::thread::scope(|scope| {
                for (lane, grant) in grants.into_iter().enumerate() {
                    let (tx, plan, path, groups) = (send.clone(), p, home.as_path(), &groups);
                    scope.spawn(move || {
                        let _grant = grant;
                        for (name, indices) in groups.iter().skip(lane).step_by(workers) {
                            let result = scan(path, name, plan, JsonIntegers::Numbers);
                            if tx.send((indices, result)).is_err() {
                                break;
                            }
                        }
                    });
                }
                drop(send);
                for (indices, result) in recv {
                    record(self, indices, result);
                }
            });
        }
        // Move the receipts into the envelope. Serializing them through
        // json! would build another array and copy every request string.
        let mut batch = json!({"created":created, "errors":errors,
            "worker_limit":worker_limit, "scan_workers":workers, "input_scans":scans});
        batch["items"] = Value::Array(items);
        Ok(batch)
    }
    fn saved_job(row: &rusqlite::Row<'_>) -> Result<Value> {
        let mut job = json!({
            "id": row.get_ref("id")?.as_str()?,
            "request": row.get_ref("request")?.as_str()?,
            "state": row.get_ref("phase")?.as_str()?,
            "answer": row.get_ref("answer")?.as_str_or_null()?,
            "expires_at_ms": row.get::<_, Option<i64>>("expires_ms")?,
        });
        // Move the parsed tree into the result. Passing it through json! would
        // visit every field again to turn a Value back into a Value.
        job["input"] = parts::saved_input(row.get_ref("input")?.as_str()?)?;
        job["summary"] = serde_json::from_str(row.get_ref("summary")?.as_str()?)?;
        Ok(job)
    }

    pub fn show(&self, id: &str) -> Result<Value> {
        self.show_checked(id, None)
    }

    pub fn show_checked(&self, id: &str, expected: Option<&str>) -> Result<Value> {
        // Check the report and pending deadlines in the same read snapshot.
        // Release it before a sweep, then read the persisted state again.
        let mut st = self.db.prepare_cached(concat!(
            "SELECT id, request, phase, answer, expires_ms, input, summary, ",
            any_due!(),
            " AS due FROM visible_jobs WHERE id=?1"
        ))?;
        let read = |row: &rusqlite::Row<'_>| {
            if expected.is_some() {
                check_request(expected, row.get_ref("request")?.as_str()?)?;
            }
            Self::saved_job(row)
        };
        {
            let mut rows = st.query([id])?;
            if let Some(row) = rows.next()? {
                if !row.get::<_, bool>("due")? {
                    return read(row);
                }
            }
        }
        // A missing ID must still record unrelated expirations.
        self.observe_expiry()?;
        let mut rows = st.query([id])?;
        read(rows.next()?.context("job not found")?)
    }

    // Both consumers need compact JSON. The encoded page is also the byte
    // counter, so we only hold one parsed job at a time.
    pub fn pending_json(&self, after: &str, limit: usize, details: bool) -> Result<String> {
        const PAGE_BYTES: usize = 24 * 1024;
        ensure!((1..=100).contains(&limit), "limit must be 1..100");
        self.observe_expiry()?;
        let sql = if details {
            "SELECT * FROM visible_jobs WHERE state='waiting' AND id>?1 ORDER BY id LIMIT ?2"
        } else {
            "SELECT id,request FROM jobs WHERE state='waiting' AND id>?1 ORDER BY id LIMIT ?2"
        };
        let mut st = self.db.prepare_cached(sql)?;
        let mut rows = st.query(params![after, (limit + usize::from(details)) as i64])?;
        let mut page = br#"{"items":["#.to_vec();
        let end = page.len() + PAGE_BYTES - 2; // Both array brackets count.
        let mut cursor = Value::Null;
        for i in 0..=limit {
            let Some(row) = rows.next()? else {
                cursor = Value::Null;
                break;
            };
            if i == limit {
                break; // A lookahead row exists. Keep the last delivered ID.
            }
            let mut item = if details {
                Self::saved_job(row)?
            } else {
                json!({"id":row.get_ref(0)?.as_str()?, "request":row.get_ref(1)?.as_str()?})
            };
            let start = page.len();
            if i > 0 {
                page.push(b',');
            }
            item.serialize(&mut serde_json::Serializer::with_formatter(
                &mut page,
                self.integers,
            ))?;
            if details && page.len() > end {
                ensure!(i > 0, "job exceeds pending page budget");
                page.truncate(start); // Remove this item and its comma together.
                break;
            }
            cursor = item["id"].take();
        }
        page.push(b']');
        if details {
            page.extend_from_slice(br#","next_after":"#);
            serde_json::to_writer(&mut page, &cursor)?;
        }
        page.push(b'}');
        Ok(String::from_utf8(page)?)
    }

    // Only waiting rows can change. A terminal reply can be checked with one
    // read, including the distinction between cancellation and an expired job.
    fn check_reply(
        &self,
        id: &str,
        request: &str,
        target: &str,
        answer: Option<&str>,
        review_sha256: Option<&str>,
    ) -> Result<CheckedReply> {
        // Read the immutable reply contract and the state in one snapshot.
        // A plain reply needs only the presence of a declared reply mode.
        let review_job = review_sha256.is_some_and(|s| s.starts_with("job:"));
        let sql = if review_job {
            CHECK_JOB_REVIEW
        } else if review_sha256.is_some() {
            CHECK_REVIEW
        } else {
            CHECK_REPLY
        };
        let mut statement = self.db.prepare_cached(sql)?;
        let mut rows = statement.query([id])?;
        let row = rows.next()?.context("job not found")?;
        let key = row.get_ref(0)?.as_str()?;
        ensure!(key == request, "request does not match this job");
        let previous = row.get_ref(2)?.as_str_or_null()?;
        let replay = match row.get_ref(1)?.as_str()? {
            "waiting" => false,
            "expired" => bail!("reply deadline expired"),
            s if s == target && previous == answer => true,
            _ => bail!("conflicting reply or terminal state"),
        };
        let review_sha256 = if let Some(expected) = review_sha256 {
            let ticket = ExpectedRequest {
                id: id.into(),
                request: key.into(),
            };
            let summary = serde_json::from_str(row.get_ref(3)?.as_str()?)?;
            let answer = answer.context("review needs an answer")?;
            let digest = if review_job {
                // Match the public input seen in show and pending. Stored
                // part lists may also contain private file digests.
                let input = parts::saved_input(row.get_ref("input")?.as_str()?)?;
                ticket.review_job_sha256(input, row.get("expires_ms")?, summary, answer)?
            } else {
                ticket.review_sha256(summary, answer)?
            };
            ensure!(
                expected.eq_ignore_ascii_case(&digest),
                "review SHA-256 mismatch"
            );
            Some(digest)
        } else {
            if answer.is_some() {
                ensure!(
                    row.get_ref(3)?.as_str_or_null()?.is_none(),
                    "positions require a job: review with the original input and deadline"
                );
            }
            None
        };
        Ok(CheckedReply {
            replay,
            review_sha256,
        })
    }

    pub fn settle(&mut self, id: &str, request: &str, answer: Option<&str>) -> Result<Value> {
        self.settle_checked(id, request, answer, None, false)
    }

    pub fn settle_checked(
        &mut self,
        id: &str,
        request: &str,
        answer: Option<&str>,
        review_sha256: Option<&str>,
        confirm_review: bool,
    ) -> Result<Value> {
        ensure!(
            !confirm_review || review_sha256.is_some(),
            "confirm_review requires review_sha256"
        );
        if let Some(a) = answer {
            ensure!(
                !a.trim().is_empty() && a.len() <= 4096,
                "answer must be 1..4096 bytes"
            )
        }
        let target = if answer.is_some() {
            "done"
        } else {
            "cancelled"
        };
        let mut changed = false;
        let mut checked = self.check_reply(id, request, target, answer, review_sha256)?;
        if !checked.replay {
            let tx = self
                .db
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            Self::prepare_write(&tx)?;
            changed = tx
                .prepare_cached(
                    "UPDATE jobs SET state=?1,answer=?2,modified=unixepoch()
                 WHERE id=?3 AND state='waiting' AND request=?4",
                )?
                .execute(params![target, answer, id, request])?
                == 1;
            tx.commit()?;

            // Expiry or another reply may have won since the read. Persist any
            // expiry first, then classify the immutable result by the same rule.
            if !changed {
                checked = self.check_reply(id, request, target, answer, review_sha256)?;
                ensure!(checked.replay, "job changed before commit");
            }
        }
        let mut receipt = json!({"id":id,"state":target,"committed":changed});
        if let Some(digest) = checked.review_sha256.filter(|_| confirm_review) {
            receipt["review_sha256"] = Value::String(digest);
        }
        Ok(receipt)
    }
    pub fn quota(&mut self, inputs: Option<u64>, pages: Option<u64>) -> Result<Value> {
        storage::configure(&self.home, &mut self.db, inputs, pages)
    }
    pub fn prune(&self, input: &str, apply: Option<&str>) -> Result<Value> {
        self.observe_expiry()?;
        storage::prune(&self.home, &self.db, input, apply)
    }
    pub fn status(&self) -> Result<Value> {
        self.observe_expiry()?;
        // Every job retains its summary. Only a committed reply adds answer bytes.
        // Read all counters in one snapshot, without decoding either text column.
        let mut status = self
            .db
            .prepare_cached(
                "SELECT count(*) FILTER (WHERE phase='waiting') AS waiting,
                    count(*) FILTER (WHERE phase='done') AS done,
                    count(*) FILTER (WHERE phase='cancelled') AS cancelled,
                    count(*) FILTER (WHERE phase='expired') AS expired,
                    coalesce(sum(octet_length(summary)) FILTER (WHERE phase='waiting'),0)
                        AS waiting_summary_bytes,
                    coalesce(max(octet_length(summary)) FILTER (WHERE phase='waiting'),0)
                        AS max_waiting_summary_bytes,
                    coalesce(sum(octet_length(summary)),0) AS retained_summary_bytes,
                    coalesce(sum(octet_length(answer)),0) AS retained_answer_bytes
             FROM visible_jobs",
            )?
            .query_row([], |row| {
                let mut counters = json!({});
                for i in 0..row.as_ref().column_count() {
                    counters[row.as_ref().column_name(i)?] = row.get::<_, u64>(i)?.into();
                }
                Ok(counters)
            })?;
        let usage = storage::usage(&self.home, &self.db)?;
        status["scan_capacity"] = slots::CAPACITY.into();
        status["version"] = env!("CARGO_PKG_VERSION").into();
        status["db_bytes"] = usage["db_bytes"].clone();
        status["storage"] = usage;
        Ok(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_follow_state_changes() -> Result<()> {
        let mut store =
            Store::from_connection(Path::new(""), Connection::open_in_memory()?, Duration::ZERO)?;
        store.db.execute_batch(
            "INSERT INTO jobs(id,input,request,state,summary,expires_ms) VALUES
             ('a','ci.jsonl','ra','waiting','{}',NULL),
             ('b','ci.jsonl','rb','waiting','{}',NULL),
             ('c','ci.jsonl','rc','waiting','{}',NULL),
             ('d','ci.jsonl','rd','waiting','{}',4102444800000),
             ('e','ci.jsonl','re','waiting','{}',NULL);",
        )?;
        assert_eq!(store.show("a")?["state"], "waiting");
        store.settle("a", "ra", Some("saved"))?;
        store.settle("b", "rb", None)?;
        assert_eq!(store.show("a")?["answer"], "saved");
        assert_eq!(store.show("b")?["state"], "cancelled");

        // A read of an unrelated ID still records every due deadline once.
        store.db.execute(
            "UPDATE jobs SET expires_ms=0 WHERE id IN ('a','b','c','e')",
            [],
        )?;
        let before = store.db.total_changes();
        assert_eq!(store.show("d")?["state"], "waiting");
        assert_eq!(store.db.total_changes(), before + 2);
        for (id, phase) in [
            ("a", "done"),
            ("b", "cancelled"),
            ("c", "expired"),
            ("e", "expired"),
        ] {
            assert_eq!(store.show(id)?["state"], phase);
        }
        assert_eq!(store.show("a")?["answer"], "saved");
        assert_eq!(store.db.total_changes(), before + 2);
        // Neither an unknown ID nor a stale request may skip the sweep.
        for (due, id, error) in [
            ("f", "missing", "job not found"),
            ("g", "d", "request does not match this job"),
        ] {
            store.db.execute(
                "INSERT INTO jobs(id,input,request,state,summary,expires_ms)
                 VALUES(?1,'ci.jsonl',?1,'waiting','{}',0)",
                [due],
            )?;
            let before = store.db.total_changes();
            assert_eq!(
                store.show_checked(id, Some("old")).unwrap_err().to_string(),
                error
            );
            assert_eq!(store.db.total_changes(), before + 1);
        }
        store
            .db
            .execute("UPDATE jobs SET expires_ms=0 WHERE id='d'", [])?;
        assert_eq!(store.show_checked("d", Some("rd"))?["state"], "expired");
        Ok(())
    }

    #[test]
    fn deadline_lookup() -> Result<()> {
        use rusqlite::StatementStatus::VmStep;
        let store =
            Store::from_connection(Path::new(""), Connection::open_in_memory()?, Duration::ZERO)?;
        let db = &store.db;
        let baseline = ANY_DUE.replace("likely(state='waiting')", "state='waiting'");
        // Count VM steps separately from timings. Both queries must agree.
        // The planner and exact step counts can vary across SQLite versions.
        for count in [1, 10, 100] {
            db.execute("DELETE FROM jobs", [])?;
            for id in 0..count {
                db.execute(
                    "INSERT INTO jobs(id,input,request,state,summary) VALUES
                            (?1,'ci.jsonl',?1,'waiting','{}')",
                    [id],
                )?;
            }
            for (shape, deadline) in [
                ("none", None),
                ("future", Some(4102444800000_i64)),
                ("due", Some(0)),
            ] {
                db.execute("UPDATE jobs SET expires_ms=?1", [deadline])?;
                let steps = |sql: &str| -> Result<i32> {
                    let mut stmt = db.prepare(sql)?;
                    let due: bool = stmt.query_row([], |r| r.get(0))?;
                    assert_eq!(due, deadline == Some(0));
                    Ok(stmt.get_status(VmStep))
                };
                let record = json!({"sqlite":rusqlite::version(), "jobs":count, "deadlines":shape,
                                    "plain":steps(&baseline)?, "hint":steps(ANY_DUE)?});
                println!("lookup {record}");
            }
        }
        Ok(())
    }

    #[test]
    fn submission_replay_and_expiry() -> Result<()> {
        use std::cell::Cell;
        thread_local! { static WRITES: Cell<usize> = const { Cell::new(0) }; }

        let mut store =
            Store::from_connection(Path::new(""), Connection::open_in_memory()?, Duration::ZERO)?;
        // Count transaction starts on this test database only, after migration.
        store.db.trace(Some(|sql| {
            if sql.starts_with("BEGIN IMMEDIATE") {
                WRITES.set(WRITES.get() + 1);
            }
        }));
        let data = Evidence {
            summary: "{}".into(),
            input_digest: InputSha256::of(b"same"),
            waiting: true,
        };
        let program = ReportProgram::compile(
            plan::DEFAULT,
            &plan::Arguments::new(),
            JsonIntegers::Numbers,
            None,
        )?;
        let submit = |store: &mut Store, id: &str| {
            let job = Job {
                id: id.into(),
                input: "ci.jsonl".into(),
                input_sha256: None,
                request: None,
            };
            store.persist(&job, &data, &program, Some(600))
        };
        let mut first = submit(&mut store, "a")?;
        assert_eq!(first["created"], true);
        assert_eq!(WRITES.get(), 1);
        first["created"] = false.into();
        assert_eq!(submit(&mut store, "a")?, first);
        assert_eq!(WRITES.get(), 1);

        // An unrelated deadline is still observed on a successful replay.
        submit(&mut store, "b")?;
        store
            .db
            .execute("UPDATE jobs SET expires_ms=0 WHERE id='b'", [])?;
        assert_eq!(submit(&mut store, "a")?, first);
        assert_eq!(WRITES.get(), 3);
        assert_eq!(submit(&mut store, "b")?["state"], "expired");
        assert_eq!(WRITES.get(), 3);

        // The replayed job can itself be due. Never return the pre-sweep state.
        store
            .db
            .execute("UPDATE jobs SET expires_ms=0 WHERE id='a'", [])?;
        first["state"] = "expired".into();
        assert_eq!(submit(&mut store, "a")?, first);
        assert_eq!(submit(&mut store, "a")?, first);
        assert_eq!(WRITES.get(), 4);
        Ok(())
    }

    #[test]
    fn reply_statement_reuse() -> Result<()> {
        use rusqlite::StatementStatus::{MemUsed, RePrepare, Run};
        let mut store =
            Store::from_connection(Path::new(""), Connection::open_in_memory()?, Duration::ZERO)?;
        for i in 0..100 {
            let answer = (i < 37).then_some("saved");
            let state = if answer.is_some() { "done" } else { "waiting" };
            store.db.execute(
                "INSERT INTO jobs(id,input,request,state,summary,answer)
                 VALUES (?1,'ci.jsonl',?1,?2,'{}',?3)",
                params![i.to_string(), state, answer],
            )?;
        }
        for (stage, first, changes, reads) in [("commit", 37, 63, 63), ("replay", 0, 0, 163)] {
            let before = store.db.total_changes();
            for i in first..100 {
                let key = i.to_string();
                let receipt = store.settle(&key, &key, Some("saved"))?;
                assert_eq!(receipt["committed"], stage == "commit");
            }
            assert_eq!(store.db.total_changes() - before, changes);

            // SQLite counts runs on this statement, not on the SQL text.
            let stmt = store.db.prepare_cached(CHECK_REPLY)?;
            assert_eq!(stmt.get_status(Run), reads);
            assert_eq!(stmt.get_status(RePrepare), 0);
            let report = json!({"stage":stage, "runs":stmt.get_status(Run),
                "reprepares":stmt.get_status(RePrepare), "bytes":stmt.get_status(MemUsed),
                "sqlite":rusqlite::version()});
            println!("lookup {report}");
        }
        Ok(())
    }

    #[test]
    fn confirmation_reuses_the_checked_summary() -> Result<()> {
        use std::cell::Cell;
        thread_local! { static READS: Cell<usize> = const { Cell::new(0) }; }

        let mut store =
            Store::from_connection(Path::new(""), Connection::open_in_memory()?, Duration::ZERO)?;
        let program = ReportProgram::compile(
            "jsonl.sum_by(.account:int,.units,2)\nawait llm.analyze(\"positions\")",
            &plan::Arguments::new(),
            JsonIntegers::Numbers,
            None,
        )?;
        let original = br#"{"account":9007199254740993,"units":30}
{"account":9007199254740992,"units":20}"#;
        let job = Job {
            id: "confirm".into(),
            input: "use.jsonl".into(),
            input_sha256: None,
            request: None,
        };
        let mut rows = original.as_slice();
        let (summary, _) = stream::read_counted(&mut rows, &program.plan, JsonIntegers::Numbers)?;
        let evidence = Evidence {
            summary,
            input_digest: InputSha256::of(original),
            waiting: true,
        };
        store.persist(&job, &evidence, &program, Some(600))?;
        let waiting = store.show(&job.id)?;
        let expected = ExpectedRequest {
            id: job.id.clone(),
            request: waiting["request"].as_str().unwrap().into(),
        };
        let (answer, digest) =
            expected.review_by_keys(&waiting, &[json!({"account":9007199254740992_i64})])?;
        assert_eq!(answer, "[2]");

        store.db.trace(Some(|sql| {
            if sql.contains("FROM visible_jobs") {
                READS.set(READS.get() + 1);
            }
        }));
        for (reads, commits) in [(1, true), (2, false)] {
            let before = store.db.total_changes();
            let receipt = store.settle_checked(
                &job.id,
                &expected.request,
                Some(&answer),
                Some(&digest),
                true,
            )?;
            assert_eq!(receipt["committed"], commits);
            assert_eq!(store.db.total_changes() - before, u64::from(commits));
            let selected = expected.confirmed_items(&waiting, &answer, &digest, &receipt)?;
            assert_eq!(selected[0]["key"], "9007199254740992");
            assert_eq!(READS.get(), reads);
        }
        Ok(())
    }

    #[test]
    fn replay_does_not_touch_other_jobs() -> Result<()> {
        let mut store =
            Store::from_connection(Path::new(""), Connection::open_in_memory()?, Duration::ZERO)?;
        // A deadline already due makes an unnecessary expiry sweep observable.
        // SQLite counts changes even when the transaction is later rolled back.
        store.db.execute_batch(
            "INSERT INTO jobs(id,input,request,state,summary,answer,expires_ms) VALUES
            ('a','ci.jsonl','ra','done','{}','saved',NULL),
            ('b','ci.jsonl','rb','cancelled','{}',NULL,NULL),
            ('c','ci.jsonl','rc','done','{}',NULL,NULL),
            ('d','ci.jsonl','rd','waiting','{}',NULL,0);",
        )?;
        let before = store.db.total_changes();
        let reply = store.settle("a", "ra", Some("saved"))?;
        assert_eq!(reply, json!({"id":"a","state":"done","committed":false}));
        let cancel = store.settle("b", "rb", None)?;
        assert_eq!(
            cancel,
            json!({"id":"b","state":"cancelled","committed":false})
        );
        assert!(store.settle("a", "ra", Some("saved ")).is_err());
        assert!(store.settle("a", "rb", Some("saved")).is_err());
        assert!(store.settle("b", "rb", Some("late")).is_err());
        // A synchronous report has no answer, but it was never cancelled.
        assert!(store.settle("c", "rc", None).is_err());
        assert_eq!(store.db.total_changes(), before);

        let late = store.settle("d", "rd", Some("late")).unwrap_err();
        assert_eq!(late.to_string(), "reply deadline expired");
        // Read directly so observing the row cannot itself record expiry.
        let phase: String =
            store
                .db
                .query_row("SELECT phase FROM visible_jobs WHERE id='d'", [], |row| {
                    row.get(0)
                })?;
        assert_eq!(phase, "expired");
        assert!(store.settle("d", "rd", None).is_err());
        assert_eq!(store.db.total_changes(), before + 1);
        Ok(())
    }
}
