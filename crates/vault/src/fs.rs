//! The file system calls the vault makes, in one place.
//!
//! In tests, a [`Probe`] can count calls, run code after a read, refuse changes or answer
//! `realpath` itself, to recreate races such as a folder swapped for a symbolic link mid-scan.

use std::ffi::OsString;
use std::fs::{self, FileType, Metadata};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Default)]
pub(crate) struct Fs {
    #[cfg(test)]
    pub probe: std::sync::Arc<Probe>,
}

impl Fs {
    /// Like `lstat`: a symbolic link is described, not followed.
    pub fn lstat(&self, path: &Path) -> io::Result<Metadata> {
        self.called("lstat", path);
        fs::symlink_metadata(path)
    }

    pub fn stat(&self, path: &Path) -> io::Result<Metadata> {
        fs::metadata(path)
    }

    /// A folder's entries, sorted by name so every scan sees them in the same order.
    pub fn read_dir(&self, path: &Path) -> io::Result<Vec<(OsString, FileType)>> {
        self.called("readdir", path);
        let mut entries = Vec::new();
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            entries.push((entry.file_name(), entry.file_type()?));
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(entries)
    }

    /// Like `realpath`: the path with every symbolic link resolved.
    pub fn realpath(&self, path: &Path) -> io::Result<PathBuf> {
        self.called("realpath", path);
        #[cfg(test)]
        if let Some(path) = self.probe.realpath(path) {
            return Ok(path);
        }
        fs::canonicalize(path)
    }

    pub fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let bytes = fs::read(path)?;
        #[cfg(test)]
        self.probe.after_read(path)?;
        Ok(bytes)
    }

    /// Reads a text file; invalid UTF-8 becomes U+FFFD, as Node reads it.
    pub fn read_text(&self, path: &Path) -> io::Result<String> {
        Ok(String::from_utf8_lossy(&self.read(path)?).into_owned())
    }

    pub fn create_dir(&self, path: &Path) -> io::Result<()> {
        self.mutating()?;
        fs::create_dir(path)
    }

    pub fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        self.mutating()?;
        fs::create_dir_all(path)
    }

    pub fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.mutating()?;
        fs::rename(from, to)
    }

    /// Writes a file that must not exist yet.
    pub fn write_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        fs::OpenOptions::new().write(true).create_new(true).open(path)?.write_all(bytes)
    }

    /// Writes beside the file, flushes, then renames over it, so no reader sees half a file.
    pub fn write_atomic(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let temporary = path.with_file_name(format!(".{name}.hackdesk-tmp-{}", uuid::Uuid::new_v4()));
        let written = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_data()))
            .and_then(|()| self.rename(&temporary, path));
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        written
    }

    fn called(&self, _name: &'static str, _path: &Path) {
        #[cfg(test)]
        self.probe.calls.lock().unwrap().push((_name, _path.to_path_buf()));
    }

    fn mutating(&self) -> io::Result<()> {
        #[cfg(test)]
        self.probe.before_mutation()?;
        Ok(())
    }
}

#[cfg(test)]
pub(crate) use probe::Probe;

#[cfg(test)]
mod probe {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    type Hook<A, R> = Mutex<Option<Arc<dyn Fn(A) -> R + Send + Sync>>>;

    #[derive(Default)]
    pub(crate) struct Probe {
        pub calls: Mutex<Vec<(&'static str, PathBuf)>>,
        pub after_read: Hook<PathBuf, io::Result<()>>,
        pub before_mutation: Hook<(), io::Result<()>>,
        pub realpath: Hook<PathBuf, Option<PathBuf>>,
    }

    fn hook<A, R>(hook: &Hook<A, R>) -> Option<Arc<dyn Fn(A) -> R + Send + Sync>> {
        hook.lock().unwrap().clone()
    }

    impl Probe {
        pub fn after_read(&self, path: &Path) -> io::Result<()> {
            hook(&self.after_read).map_or(Ok(()), |f| f(path.to_path_buf()))
        }

        pub fn before_mutation(&self) -> io::Result<()> {
            hook(&self.before_mutation).map_or(Ok(()), |f| f(()))
        }

        pub fn realpath(&self, path: &Path) -> Option<PathBuf> {
            hook(&self.realpath).and_then(|f| f(path.to_path_buf()))
        }

        pub fn count(&self, name: &str, matches: impl Fn(&Path) -> bool) -> usize {
            self.calls.lock().unwrap().iter().filter(|(n, p)| *n == name && matches(p)).count()
        }
    }
}
