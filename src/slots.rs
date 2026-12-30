//! One kernel lock per active scan lane, shared by all Mica processes
//! using the same local home. There is no lease to clean up after a crash.
use anyhow::{bail, ensure, Context, Result};
use std::cell::Cell;
use std::fs::{File, Metadata, OpenOptions, TryLockError};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

pub const CAPACITY: usize = 4;

fn handle(home: &Path, idx: usize) -> Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(home.join(format!(".scan-{idx}.lock")))
        .context("cannot open scan slot")?;
    let meta = f.metadata()?;
    ensure!(
        meta.is_file() && meta.nlink() == 1,
        "invalid scan slot file"
    );
    Ok(f)
}

// A partial grant can start immediately. Never wait while holding a slot.
pub fn acquire(home: &Path, wanted: usize, wait: Duration) -> Result<Vec<File>> {
    ensure!((1..=CAPACITY).contains(&wanted), "invalid slot count");
    let start = Instant::now();
    // Open and validate a lane only when probing it. Keep the locked
    // handles at the front so a partial grant needs no second allocation.
    let mut files = Vec::with_capacity(wanted);
    loop {
        let mut granted = 0;
        for idx in 0..CAPACITY {
            if idx == files.len() {
                files.push(handle(home, idx)?);
            }
            match files[idx].try_lock() {
                Ok(()) => {
                    files.swap(granted, idx);
                    granted += 1;
                    if granted == wanted {
                        break;
                    }
                }
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(e)) => return Err(e).context("cannot lock scan slot"),
            }
        }
        if granted != 0 {
            files.truncate(granted);
            return Ok(files);
        }
        // Nothing was locked or moved. Retry with the same open handles.
        let remaining = wait.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            bail!(
                "scan capacity busy: no slot in {} ms; retry later",
                wait.as_millis()
            )
        }
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}

// A short session may keep one unlocked file between frames. Only reuse
// it if the first lane still names that file and its status hasn't changed.
struct Lane {
    file: File,
    device: u64,
    inode: u64,
    changed: (i64, i64),
}

impl Lane {
    fn matches(&self, m: &Metadata) -> bool {
        m.is_file()
            && m.nlink() == 1
            && m.dev() == self.device
            && m.ino() == self.inode
            && (m.ctime(), m.ctime_nsec()) == self.changed
    }
}

#[derive(Default)]
pub struct Session {
    idle: Cell<Option<Lane>>,
}

pub struct Guard<'a> {
    pool: &'a Session,
    held: Option<Lane>,
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        if let Some(lane) = self.held.take() {
            // If unlocking fails, close the file instead of keeping it.
            if lane.file.unlock().is_ok() {
                self.pool.idle.set(Some(lane));
            }
        }
    }
}

impl Session {
    fn take(&self, home: &Path, wait: Duration) -> Result<Lane> {
        let start = Instant::now();
        if let Some(lane) = self.idle.take() {
            if home
                .join(".scan-0.lock")
                .symlink_metadata()
                .is_ok_and(|m| lane.matches(&m))
            {
                match lane.file.try_lock() {
                    Ok(()) => return Ok(lane),
                    Err(TryLockError::WouldBlock) => (),
                    Err(TryLockError::Error(e)) => return Err(e).context("cannot lock scan slot"),
                }
            }
        }
        // Use the usual four-lane search on a miss or a busy first lane.
        let file = acquire(home, 1, wait.saturating_sub(start.elapsed()))?
            .pop()
            .context("missing scan slot")?;
        let m = file.metadata()?;
        Ok(Lane {
            file,
            device: m.dev(),
            inode: m.ino(),
            changed: (m.ctime(), m.ctime_nsec()),
        })
    }

    pub fn acquire(&self, home: &Path, wait: Duration) -> Result<Guard<'_>> {
        Ok(Guard {
            pool: self,
            held: Some(self.take(home, wait)?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_releases_and_rechecks_the_lane() -> Result<()> {
        let root = std::env::temp_dir().join(format!("mica-session-{}", std::process::id()));
        let other = root.join("other");
        std::fs::create_dir(&root)?;
        std::fs::create_dir(&other)?;
        let session = Session::default();
        let first = session.acquire(&root, Duration::ZERO)?;
        let inode = first.held.as_ref().unwrap().inode;
        assert!(session.idle.take().is_none());
        drop(first);

        // Another ordinary call can use lane zero between frames, even
        // though the session still has its file open.
        let grant = acquire(&root, 1, Duration::ZERO)?;
        assert_eq!(grant[0].metadata()?.ino(), inode);
        drop(grant);
        let again = session.acquire(&root, Duration::ZERO)?;
        assert_eq!(again.held.as_ref().unwrap().inode, inode);
        drop(again);
        let idle = session.idle.take().unwrap();
        assert!(idle.matches(&root.join(".scan-0.lock").symlink_metadata()?));
        session.idle.set(Some(idle));

        // A different home must get its own slot even with an idle file.
        let next = session.acquire(&other, Duration::ZERO)?;
        assert_ne!(next.held.as_ref().unwrap().inode, inode);
        drop(next);
        drop(session);
        for dir in [other, root] {
            std::fs::remove_file(dir.join(".scan-0.lock"))?;
            std::fs::remove_dir(dir)?;
        }
        Ok(())
    }

    #[test]
    fn partial_grant_and_release() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("mica-stage-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let a = acquire(&dir, 3, Duration::ZERO)?;
        let b = acquire(&dir, 4, Duration::ZERO)?;
        assert_eq!((a.len(), b.len()), (3, 1));
        assert!(acquire(&dir, 1, Duration::ZERO).is_err());
        drop(a);
        assert_eq!(acquire(&dir, 4, Duration::ZERO)?.len(), 3);
        drop(b);
        assert_eq!(acquire(&dir, 4, Duration::ZERO)?.len(), 4);
        for idx in 0..CAPACITY {
            std::fs::remove_file(dir.join(format!(".scan-{idx}.lock")))?;
        }
        std::fs::remove_dir(dir)?;
        Ok(())
    }
}
