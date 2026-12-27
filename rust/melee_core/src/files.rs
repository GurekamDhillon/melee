//! Writing a file that others read, or that a crash must not halve.
use std::io::{Error, Write};
use std::path::Path;

/// Put `data` at `path`, whose folder is made if need be: into a file beside it, which then takes its place. `flush`: it is on
/// the disk before that, so a power cut leaves the old file or the new one; up to 3 ms, so never on the game thread.
pub fn replace(path: &Path, data: &[u8], flush: bool) -> Result<(), Error> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let write = || {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        if flush {
            f.sync_all()?;
        }
        drop(f);
        std::fs::rename(&tmp, path)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_file_or_the_new_one() {
        let d = std::env::temp_dir().join(format!("core-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let f = d.join("new/a.txt");
        for (text, flush) in [("one", false), ("two", true)] {
            replace(&f, text.as_bytes(), flush).unwrap();
            assert_eq!(std::fs::read_to_string(&f).unwrap(), text);
        }
        // a folder in the way: an error, and nothing left behind
        std::fs::create_dir_all(d.join("b/c")).unwrap();
        assert!(replace(&d.join("b"), b"x", false).is_err() && d.join("b/c").is_dir());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
