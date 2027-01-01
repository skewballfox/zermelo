use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::marker::PhantomData;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;
use serde::de::DeserializeOwned;
use zermelo_core::Fingerprint;

/// A file with the results of a run that did not end.
///
/// The first line is the key of the run. Each other line is one entry in
/// JSON. A run that stops while it writes an entry leaves a partial last line,
/// which the next run removes.
pub struct Journal<T> {
    file: File,
    path: Utf8PathBuf,
    entry: PhantomData<T>,
}

impl<T: Serialize + DeserializeOwned> Journal<T> {
    /// Opens the journal at `path`, and returns the entries of an earlier run
    /// with the same key. Removes the entries of a run with a different key.
    pub fn open(path: &Utf8Path, key: &Fingerprint) -> io::Result<(Self, Vec<T>)> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let header = format!("{}\n", key.to_hex());
        let old = match fs::read(path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Vec::new(),
            result => result?,
        };
        let mut entries = Vec::new();
        let mut valid = 0;
        if let Some(lines) = old.strip_prefix(header.as_bytes()) {
            valid = header.len();
            for line in lines.split_inclusive(|&byte| byte == b'\n') {
                let Some(entry) = line
                    .ends_with(b"\n")
                    .then(|| serde_json::from_slice(line).ok())
                    .flatten()
                else {
                    break;
                };
                entries.push(entry);
                valid += line.len();
            }
        }
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        file.set_len(valid as u64)?;
        if valid == 0 {
            file.write_all(header.as_bytes())?;
        }
        let journal = Self {
            file,
            path: path.to_owned(),
            entry: PhantomData,
        };
        Ok((journal, entries))
    }

    pub fn path(&self) -> &Utf8Path {
        &self.path
    }

    pub fn add(&mut self, entry: &T) -> io::Result<()> {
        let mut line = serde_json::to_vec(entry)?;
        line.push(b'\n');
        self.file.write_all(&line)
    }

    /// Removes the file after a run that ended.
    pub fn remove(self) -> io::Result<()> {
        drop(self.file);
        fs::remove_file(self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_stay_for_the_same_key_without_a_partial_last_line() {
        let dir = std::env::temp_dir().join(format!("zermelo-journal-{}", std::process::id()));
        let path = Utf8PathBuf::from_path_buf(dir.clone())
            .unwrap()
            .join("runs");
        let open = |key: &str| Journal::<u32>::open(&path, &Fingerprint::of_str(key)).unwrap();

        let (mut journal, entries) = open("a");
        assert_eq!(entries, Vec::<u32>::new());
        journal.add(&1).unwrap();
        journal.add(&2).unwrap();
        let written = fs::read(&path).unwrap();
        fs::write(&path, [&written[..], b"34"].concat()).unwrap();

        let (mut journal, entries) = open("a");
        assert_eq!(entries, [1, 2]);
        journal.add(&5).unwrap();
        assert_eq!(open("a").1, [1, 2, 5]);

        let (journal, entries) = open("b");
        assert_eq!(entries, Vec::<u32>::new());
        journal.remove().unwrap();
        assert!(!path.exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
