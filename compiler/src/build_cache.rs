//! Native programs that were already built, by what they were built from.
//!
//! The same program always gives the same C, so the C, the arguments and the version of the C compiler say what the
//! result is, and building again is a copy. Nothing here can fail a build: what goes wrong is as if it was not stored.

use sha2::{Digest, Sha256};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// What the stored programs may take before the ones not used for longest go.
const MAX_BYTES: u64 = 256 * 1024 * 1024;

/// Settings that change what a C compiler reads or writes.
const COMPILER_SETTINGS: [&str; 7] = [
    "CPATH",
    "C_INCLUDE_PATH",
    "LIBRARY_PATH",
    "COMPILER_PATH",
    "GCC_EXEC_PREFIX",
    "SDKROOT",
    "MACOSX_DEPLOYMENT_TARGET",
];

pub struct Entry {
    path: PathBuf,
    max_bytes: u64,
}

impl Entry {
    /// Where the program of this source is or will be, or `None` when it can't be stored: the user said so, or passes
    /// options of their own, which can read or write other files.
    pub fn find(source: &str, compiler: &str, arguments: &[String]) -> Option<Entry> {
        if env::var_os("OSTRIN_NO_CACHE").is_some() || env::var_os("OSTRIN_CFLAGS").is_some() {
            return None;
        }
        let directory = directory()?;
        let version = Command::new(compiler).arg("--version").output().ok()?;
        if !version.status.success() {
            return None;
        }
        let mut hasher = Sha256::new();
        let mut add = |part: &[u8]| {
            hasher.update((part.len() as u64).to_le_bytes());
            hasher.update(part);
        };
        add(source.as_bytes());
        add(compiler.as_bytes());
        add(&version.stdout);
        for argument in arguments {
            add(argument.as_bytes());
        }
        for setting in COMPILER_SETTINGS {
            add(setting.as_bytes());
            add(env::var_os(setting).unwrap_or_default().as_encoded_bytes());
        }
        let name: String = hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Some(Entry {
            path: directory.join(name),
            max_bytes: MAX_BYTES,
        })
    }

    /// Puts the stored program in `output`. Returns whether it was there.
    pub fn restore(&self, output: &Path) -> bool {
        if !self.path.is_file() {
            return false;
        }
        match fs::symlink_metadata(output) {
            // macOS stops a program whose file was written over, and Linux does not write over one that is running.
            Ok(found) if found.is_file() => {
                if fs::remove_file(output).is_err() {
                    return false;
                }
            }
            Ok(_) => return false,
            Err(_) => {}
        }
        if fs::copy(&self.path, output).is_err() {
            return false;
        }
        touch(output);
        touch(&self.path);
        true
    }

    /// Keeps the program that was just built in `output`.
    pub fn store(&self, output: &Path) {
        let Some(directory) = self.path.parent() else {
            return;
        };
        if !output.is_file() || fs::create_dir_all(directory).is_err() {
            return;
        }
        // Another build may be writing or reading the same program: it only ever sees a whole one.
        let partial = self
            .path
            .with_extension(format!("{}.partial", std::process::id()));
        if fs::copy(output, &partial).is_err() || fs::rename(&partial, &self.path).is_err() {
            let _ = fs::remove_file(&partial);
            return;
        }
        touch(&self.path);
        self.make_room(directory);
    }

    /// Removes the programs not used for longest until the rest take three quarters of the limit.
    fn make_room(&self, directory: &Path) {
        let Ok(files) = fs::read_dir(directory) else {
            return;
        };
        let mut stored: Vec<(SystemTime, u64, PathBuf)> = files
            .flatten()
            .filter(|file| is_entry(&file.file_name().to_string_lossy()))
            .filter_map(|file| {
                let about = file.metadata().ok().filter(|about| about.is_file())?;
                Some((about.modified().ok()?, about.len(), file.path()))
            })
            .collect();
        let mut total: u64 = stored.iter().map(|(_, size, _)| size).sum();
        if total <= self.max_bytes {
            return;
        }
        stored.sort();
        for (_, size, path) in stored {
            if total <= self.max_bytes / 4 * 3 {
                break;
            }
            if path != self.path && fs::remove_file(&path).is_ok() {
                total -= size;
            }
        }
    }
}

/// Whether a file has the name of a stored program, whole or partial: nothing else in the folder is touched.
fn is_entry(name: &str) -> bool {
    let hash = name.split('.').next().unwrap_or("");
    let rest = &name[hash.len()..];
    hash.len() == 64
        && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        && (rest.is_empty() || rest.ends_with(".partial"))
}

/// A copy can keep the date of the original, and a stored program is as old as its last use.
fn touch(path: &Path) {
    if let Ok(file) = fs::OpenOptions::new().append(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

/// `$OSTRIN_CACHE_DIR`, or the folder of the system for files that can be made again.
fn directory() -> Option<PathBuf> {
    let set = |name: &str| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    if let Some(directory) = set("OSTRIN_CACHE_DIR") {
        return Some(directory);
    }
    let base = if cfg!(windows) {
        set("LOCALAPPDATA")?
    } else if cfg!(target_os = "macos") {
        set("HOME")?.join("Library").join("Caches")
    } else {
        set("XDG_CACHE_HOME").or_else(|| Some(set("HOME")?.join(".cache")))?
    };
    Some(base.join("ostrin").join("native"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_programs_not_used_for_longest_go_first() {
        let directory = env::temp_dir().join(format!("ostrin_cache_room_{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let path = |digit: char| directory.join(digit.to_string().repeat(64));
        for (age, digit) in ['a', 'b', 'c', 'd'].into_iter().enumerate() {
            fs::write(path(digit), [0u8; 100]).unwrap();
            let used = SystemTime::now() - Duration::from_secs(1000 * (age as u64 + 1));
            let file = fs::OpenOptions::new().append(true).open(path(digit));
            file.unwrap().set_modified(used).unwrap();
        }
        fs::write(directory.join("notes.txt"), [0u8; 1000]).unwrap();
        let entry = Entry {
            path: path('d'),
            max_bytes: 300,
        };
        entry.make_room(&directory);
        let left: Vec<bool> = ['a', 'b', 'c', 'd']
            .map(|digit| path(digit).exists())
            .to_vec();
        let notes = directory.join("notes.txt").exists();
        fs::remove_dir_all(&directory).unwrap();
        // The one just stored stays although its date is the oldest, and so does a file that is not ours.
        assert_eq!(left, [true, false, false, true]);
        assert!(notes);
    }
}
