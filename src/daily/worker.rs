//! A short-lived launchd invocation can update public boards and deliver
//! due searches while the desktop is closed. Model access requires an
//! independent, active allowance in the default catalog.
use super::Store;
use crate::{boards::Reader, now};
use anyhow::Result;
use std::{
    fs::{File, OpenOptions, TryLockError},
    path::Path,
    time::{Duration, Instant},
};

fn indicator(path: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("desktop.lock"))?)
}
pub fn foreground(path: &Path) -> Result<File> {
    let file = indicator(path)?;
    file.lock_shared()?;
    Ok(file)
}
pub fn desktop_open(path: &Path) -> Result<bool> {
    let file = indicator(path)?;
    match file.try_lock() {
        Ok(()) => Ok(false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

#[derive(Debug, Default)]
pub struct Checked {
    pub pages: usize,
    pub searches: usize,
}

pub fn check(db: &mut Store, offline: bool) -> Result<Checked> {
    if !db.daily_active()? {
        return Ok(Checked::default());
    }
    let mut pages = 0;
    let collect = (|| -> Result<()> {
        if !offline && db.preference("automatic")?.as_deref() != Some("off") {
            let until = Instant::now() + Duration::from_secs(40);
            if now() >= db.next_sweep()? {
                db.sweep(now())?;
            }
            let reader = Reader::new()?;
            while pages < 40
                && Instant::now() < until
                && db.daily_active()?
                && db.preference("automatic")?.as_deref() != Some("off")
            {
                let Some(c) = db.claim(None, now())? else {
                    break;
                };
                db.finish(&c, reader.fetch(&c), now())?;
                pages += 1;
            }
        }
        Ok(())
    })();
    let searches = if offline {
        db.run_due(now())?
    } else {
        db.run_due_online()?
    };
    collect?;
    Ok(Checked { pages, searches })
}
