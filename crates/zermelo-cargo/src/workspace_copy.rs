use std::collections::HashSet;
use std::fs;
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use walkdir::WalkDir;

/// Makes the directory `to` a copy of the directory `from`.
///
/// The function writes only files that are different, so that Cargo can use
/// the results of an earlier build. It does not copy `.git`, `exclude`, and
/// directories with a `CACHEDIR.TAG` file (such as target directories).
pub fn sync(from: &Utf8Path, to: &Utf8Path, exclude: &Utf8Path) -> io::Result<()> {
    let mut wanted = HashSet::new();
    fs::create_dir_all(to)?;
    let walker = WalkDir::new(from)
        .follow_links(true)
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() == 0
                || !(entry.file_name() == ".git"
                    || entry.path().starts_with(exclude)
                    || entry.path().join("CACHEDIR.TAG").is_file())
        });
    for entry in walker {
        // A broken link is not a source file that a build can use.
        let Ok(entry) = entry else { continue };
        let Some(relative) =
            Utf8Path::from_path(entry.path()).and_then(|path| path.strip_prefix(from).ok())
        else {
            continue;
        };
        let target = to.join(relative);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target)?;
        } else if entry.file_type().is_file() {
            let bytes = fs::read(entry.path())?;
            if fs::read(&target).ok().as_deref() != Some(&bytes) {
                fs::write(&target, bytes)?;
                fs::set_permissions(&target, fs::metadata(entry.path())?.permissions())?;
            }
        } else {
            continue;
        }
        wanted.insert(target);
    }
    remove_others(to, &wanted)
}

fn remove_others(dir: &Utf8Path, wanted: &HashSet<Utf8PathBuf>) -> io::Result<()> {
    for entry in dir.read_dir_utf8()? {
        let entry = entry?;
        let path = entry.path();
        match (wanted.contains(path), entry.file_type()?.is_dir()) {
            (true, true) => remove_others(path, wanted)?,
            (true, false) => {}
            (false, true) => fs::remove_dir_all(path)?,
            (false, false) => fs::remove_file(path)?,
        }
    }
    Ok(())
}
