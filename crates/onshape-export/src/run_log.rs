use crate::{disk, Event};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub(crate) const LIMIT: usize = 1024 * 1024;
/// The list of what the latest export could not save. Unlike the log, it has names in it.
pub const FAILED_LIST: &str = "lifeboat-onshape-failed.txt";
const FAILED_HEADER: &str = "This file contains the names of your documents and tabs: keep it on your computer. It lists what the latest export could not save. The next export into this folder replaces it once it starts to save.\nDocument\tTab\tReason\tLink\n";
const FAILED_NOTICE: &str =
    "Could not write lifeboat-onshape-failed.txt. The export goes on without that list.";
const NOTICE: &str = "Could not write the export log. Export will continue without logging.";

pub(crate) struct RunLog<'a> {
    file: Option<File>,
    // Held for the run. A lock on the log itself would stop people reading it on Windows.
    lock: Option<(File, std::path::PathBuf)>,
    size: usize,
    events: &'a dyn Fn(Event),
    /// Failed items in the local list so far, or None when it cannot be written.
    failed: Option<usize>,
    folder: PathBuf,
    /// The disk is away. What is to be written is kept until it is back.
    away: bool,
    kept: Vec<String>,
    kept_failed: Vec<String>,
}

/// So many lines are kept at most while the disk is away. The export waits, so there are few.
const KEPT: usize = 1000;

impl<'a> RunLog<'a> {
    pub(crate) fn open(folder: &Path, events: &'a dyn Fn(Event)) -> Self {
        let opened = (|| -> std::io::Result<(File, File, usize)> {
            // A competing run on this folder logs nothing.
            let lock = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(folder.join("lifeboat-onshape.log.lock"))?;
            lock.try_lock().map_err(std::io::Error::other)?;
            let mut file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(folder.join("lifeboat-onshape.log"))?;
            let metadata = file.metadata()?;
            if metadata.permissions().readonly() {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            let size = metadata.len();
            let size = if size > LIMIT as u64 {
                Self::trim(&mut file, LIMIT / 2)?
            } else {
                file.seek(SeekFrom::End(0))?;
                size as usize
            };
            Ok((lock, file, size))
        })();
        match opened {
            Ok((lock, file, size)) => Self {
                file: Some(file),
                lock: Some((lock, folder.join("lifeboat-onshape.log.lock"))),
                size,
                events,
                failed: Some(0),
                folder: folder.to_path_buf(),
                away: false,
                kept: Vec::new(),
                kept_failed: Vec::new(),
            },
            Err(_) => {
                events(Event::Step {
                    text: NOTICE.into(),
                });
                Self {
                    file: None,
                    lock: None,
                    size: 0,
                    events,
                    failed: None,
                    folder: folder.to_path_buf(),
                    away: false,
                    kept: Vec::new(),
                    kept_failed: Vec::new(),
                }
            }
        }
    }

    /// After a wait for the disk: the files that were open belong to the disk as it was before.
    /// They are opened again, and get what was kept.
    pub(crate) fn reopen(&mut self) {
        // It was not written before either, for another reason.
        if self.lock.is_none() {
            return;
        }
        let failed = self.failed;
        let kept = std::mem::take(&mut self.kept);
        let kept_failed = std::mem::take(&mut self.kept_failed);
        // The lock goes first, or this run would be in its own way.
        (self.file, self.lock) = (None, None);
        let folder = self.folder.clone();
        *self = Self::open(&folder, self.events);
        if self.lock.is_some() {
            self.failed = failed;
        }
        for line in kept {
            self.append(&line);
        }
        for line in kept_failed {
            self.add_failed(line);
        }
    }

    fn trim(file: &mut File, keep: usize) -> std::io::Result<usize> {
        file.seek(SeekFrom::End(-(keep as i64)))?;
        let mut tail = Vec::with_capacity(keep);
        file.read_to_end(&mut tail)?;
        let start = tail
            .iter()
            .position(|&b| b == b'\n')
            .map_or(tail.len(), |n| n + 1);
        let tail = &tail[start..];
        file.seek(SeekFrom::Start(0))?;
        file.write_all(tail)?;
        file.set_len(tail.len() as u64)?;
        Ok(tail.len())
    }

    /// Removes the list of an earlier run. Call it once this run is sure to export: until then that
    /// list is the only record of what is missing.
    pub(crate) fn forget_failed_items(&self) {
        if let Some((_, lock)) = &self.lock {
            let _ = std::fs::remove_file(lock.with_file_name(FAILED_LIST));
        }
    }

    /// Adds a document, tab, reason, and link to the local list, which is made at the first one.
    pub(crate) fn failed_item(&mut self, columns: [&str; 4]) {
        let line = columns
            .map(|column| column.replace(|c: char| c.is_control(), " "))
            .join("\t");
        self.add_failed(line);
    }

    fn add_failed(&mut self, line: String) {
        let (Some(count), Some((_, lock))) = (self.failed, &self.lock) else {
            return;
        };
        if self.away {
            if self.kept_failed.len() < KEPT {
                self.kept_failed.push(line);
            }
            return;
        }
        let result = (|| -> std::io::Result<()> {
            disk::guard(lock)?;
            let mut options = OpenOptions::new();
            options.create(true);
            if count == 0 {
                options.write(true).truncate(true);
            } else {
                options.append(true);
            }
            let mut file = options.open(lock.with_file_name(FAILED_LIST))?;
            let header = if count == 0 { FAILED_HEADER } else { "" };
            file.write_all(format!("{header}{line}\n").as_bytes())
        })();
        if result.as_ref().is_err_and(disk::report) {
            self.away = true;
            self.kept_failed.push(line);
            return;
        }
        self.failed = result.is_ok().then_some(count + 1);
        if result.is_err() {
            (self.events)(Event::Step {
                text: FAILED_NOTICE.into(),
            });
        }
    }

    pub(crate) fn has_failed_items(&self) -> bool {
        self.failed
            .is_some_and(|count| count > 0 || !self.kept_failed.is_empty())
    }

    pub(crate) fn append(&mut self, line: &str) {
        if self.away {
            if self.kept.len() < KEPT {
                self.kept.push(line.to_owned());
            }
            return;
        }
        let Some(file) = self.file.as_mut() else {
            return;
        };
        let result = (|| -> std::io::Result<()> {
            disk::heard()?;
            // Bound even a single unusually long name; preserve UTF-8 and the final newline.
            let mut end = line.len().min(LIMIT / 2 - 1);
            while !line.is_char_boundary(end) {
                end -= 1;
            }
            let line = &line[..end];
            if self.size + line.len() + 1 > LIMIT {
                self.size = Self::trim(file, LIMIT / 2)?;
            }
            file.write_all(line.trim_end_matches('\n').as_bytes())?;
            file.write_all(b"\n")?;
            file.flush()?;
            self.size += line.trim_end_matches('\n').len() + 1;
            Ok(())
        })();
        if result.as_ref().is_err_and(disk::report) {
            self.away = true;
            self.kept.push(line.to_owned());
        } else if result.is_err() {
            self.file = None;
            (self.events)(Event::Step {
                text: NOTICE.into(),
            });
        }
    }
}

impl Drop for RunLog<'_> {
    fn drop(&mut self) {
        let log = self.file.take();
        // Close (and unlock) before removing: Windows cannot delete an open file.
        if let Some((file, path)) = self.lock.take() {
            disk::close(move || {
                drop((log, file));
                let _ = std::fs::remove_file(path);
            });
        }
    }
}
