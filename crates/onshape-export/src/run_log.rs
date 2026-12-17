use crate::Event;
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

pub(crate) const LIMIT: usize = 1024 * 1024;
const NOTICE: &str = "Could not write the export log. Export will continue without logging.";

pub(crate) struct RunLog<'a> {
    file: Option<File>,
    // Held for the run. A lock on the log itself would stop people reading it on Windows.
    lock: Option<(File, std::path::PathBuf)>,
    size: usize,
    events: &'a dyn Fn(Event),
}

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
                }
            }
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

    pub(crate) fn append(&mut self, line: &str) {
        let Some(file) = self.file.as_mut() else {
            return;
        };
        let result = (|| -> std::io::Result<()> {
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
        if result.is_err() {
            self.file = None;
            (self.events)(Event::Step {
                text: NOTICE.into(),
            });
        }
    }
}

impl Drop for RunLog<'_> {
    fn drop(&mut self) {
        // Close (and unlock) before removing: Windows cannot delete an open file.
        if let Some((file, path)) = self.lock.take() {
            drop(file);
            let _ = std::fs::remove_file(path);
        }
    }
}
