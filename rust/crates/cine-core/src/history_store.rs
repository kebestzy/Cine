//! Serialized watch-history mutations, shared by playback and the history UI.
//!
//! Every operation reads fresh bytes while holding a persistent sibling `.lock`
//! file, then replaces the history atomically. All Rust windows must disable mpv's
//! `save-watch-history` and append through this service. The original Python/mpv
//! writer does not honor this advisory lock: never run it against the same profile
//! concurrently. Tests use isolated temporary profiles, never a user's history.
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{atomic::{AtomicU64, Ordering}, mpsc, OnceLock},
};

use async_channel::Receiver;
use serde_json::Value;

type Completion = Result<(), String>;

enum Mutation {
    Append(Value),
    Remove { media_path: String, time: f64 },
    RemoveVisible { media_path: String, time: f64, offset: i32 },
    Clear,
}
struct Operation {
    path: PathBuf,
    mutation: Mutation,
    reply: async_channel::Sender<Completion>,
}

/// Append one loaded-media record without losing existing or malformed records.
pub fn append(path: PathBuf, entry: Value) -> Receiver<Completion> {
    submit(path, Mutation::Append(entry))
}

/// Remove all valid records with this exact path and fractional timestamp.
pub fn remove(path: PathBuf, media_path: String, time: f64) -> Receiver<Completion> {
    submit(path, Mutation::Remove { media_path, time })
}

/// Remove a displayed day/path row and the earlier records it suppresses.
/// The selected record is the insertion-order boundary: later appends survive,
/// even when their timestamps are smaller. Unrelated and malformed bytes stay.
pub fn remove_visible(path: PathBuf, media_path: String, time: f64) -> Receiver<Completion> {
    let offset = chrono::Local::now().offset().local_minus_utc();
    submit(path, Mutation::RemoveVisible { media_path, time, offset })
}

/// Clear the file, including malformed records, after caller confirmation.
pub fn clear(path: PathBuf) -> Receiver<Completion> {
    submit(path, Mutation::Clear)
}

fn submit(path: PathBuf, mutation: Mutation) -> Receiver<Completion> {
    static WORKER: OnceLock<Result<mpsc::Sender<Operation>, String>> = OnceLock::new();
    let (reply, receiver) = async_channel::bounded(1);
    let operation = Operation { path, mutation, reply };
    let worker = WORKER.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<Operation>();
        std::thread::Builder::new().name("cine-history".into()).spawn(move || {
            for operation in receiver {
                let result = mutate(&operation.path, operation.mutation)
                    .map_err(|error| format!("{}: {error}", operation.path.display()));
                // Dropping a dialog/receiver must not cancel an accepted write.
                let _ = operation.reply.send_blocking(result);
            }
        }).map_err(|error| error.to_string())?;
        Ok(sender)
    });
    match worker {
        Ok(worker) => if let Err(error) = worker.send(operation) {
            let _ = error.0.reply.try_send(Err("History worker stopped".into()));
        },
        Err(error) => { let _ = operation.reply.try_send(Err(error.clone())); }
    }
    receiver
}

fn mutate(path: &Path, mutation: Mutation) -> io::Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let name = path.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "History path has no filename"))?;
    let mut lock_name = name.to_os_string();
    lock_name.push(".lock");
    // Never unlink this lock: another process may already be waiting on it.
    let lock = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(parent.join(lock_name))?;
    lock.lock()?;
    let original = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error),
    };
    let updated = match mutation {
        Mutation::Append(entry) => {
            if crate::HistoryEntry::from_raw(entry.clone()).is_none() {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid history entry"));
            }
            let mut bytes = original;
            if !bytes.is_empty() && !bytes.ends_with(b"\n") { bytes.push(b'\n'); }
            serde_json::to_writer(&mut bytes, &entry)?;
            bytes.push(b'\n');
            bytes
        }
        Mutation::Remove { media_path, time } => {
            if !time.is_finite() {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid history timestamp"));
            }
            let mut bytes = Vec::with_capacity(original.len());
            for line in original.split_inclusive(|byte| *byte == b'\n') {
                let matches = serde_json::from_slice::<Value>(line).ok()
                    .and_then(crate::HistoryEntry::from_raw)
                    .is_some_and(|entry| entry.path == media_path && entry.time == time);
                if !matches { bytes.extend_from_slice(line); }
            }
            if bytes == original { return Ok(()); }
            bytes
        }
        Mutation::RemoveVisible { media_path, time, offset } => {
            let day = crate::history::local_day(time, offset)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid history timestamp"))?;
            let lines: Vec<_> = original.split_inclusive(|byte| *byte == b'\n').collect();
            let entries: Vec<_> = lines.iter().map(|line| {
                serde_json::from_slice::<Value>(line).ok().and_then(crate::HistoryEntry::from_raw)
            }).collect();
            let Some(boundary) = entries.iter().rposition(|entry| entry.as_ref()
                .is_some_and(|entry| entry.path == media_path && entry.time == time)) else { return Ok(()); };
            let mut bytes = Vec::with_capacity(original.len());
            for (index, (line, entry)) in lines.iter().zip(entries).enumerate() {
                let matches = index <= boundary && entry.is_some_and(|entry| entry.path == media_path
                    && crate::history::local_day(entry.time, offset) == Some(day));
                if !matches { bytes.extend_from_slice(line); }
            }
            bytes
        }
        Mutation::Clear => Vec::new(),
    };
    replace(path, parent, &updated)
    // Closing `lock` releases the advisory lock only after replacement completes.
}

fn replace(path: &Path, parent: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let (temp, mut file) = loop {
        let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(".cine-history-{}-{id}.tmp", std::process::id()));
        match OpenOptions::new().create_new(true).write(true).open(&temp) {
            Ok(file) => break (temp, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let result = (|| {
        // Preserve an existing profile's access permissions.
        if let Ok(metadata) = fs::metadata(path) { file.set_permissions(metadata.permissions())?; }
        file.write_all(bytes)?;
        file.sync_all()?;
        // Windows requires the temporary file handle to be closed before rename.
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() { let _ = fs::remove_file(&temp); }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct Profile(PathBuf);
    impl Profile {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!("cine-history-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> PathBuf { self.0.join("history.jsonl") }
    }
    impl Drop for Profile { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
    fn wait(receiver: Receiver<Completion>) { receiver.recv_blocking().unwrap().unwrap(); }

    #[test]
    fn preserves_retained_bytes_and_matches_fractional_time() {
        let profile = Profile::new();
        let original = b"not-json\r\n\xff\n\n{\"path\":\"a\",\"time\":12.25,\"extra\":true}\n{ \"path\": \"a\", \"time\": 12.5, \"extra\": [1,2] }\r\n{\"path\":\"b\",\"time\":12.25}\n{\"path\":\"a\",\"time\":12.25,\"other\":3}\n{\"path\":\"a\",\"time\":\"12.25\"}";
        fs::write(profile.path(), original).unwrap();
        wait(remove(profile.path(), "a".into(), 12.25));
        assert_eq!(fs::read(profile.path()).unwrap(), b"not-json\r\n\xff\n\n{ \"path\": \"a\", \"time\": 12.5, \"extra\": [1,2] }\r\n{\"path\":\"b\",\"time\":12.25}\n{\"path\":\"a\",\"time\":\"12.25\"}");
        wait(append(profile.path(), serde_json::json!({"path":"c", "time":13, "extra":"kept"})));
        let bytes = fs::read(profile.path()).unwrap();
        assert!(bytes.windows(b"\"12.25\"}\n{".len()).any(|part| part == b"\"12.25\"}\n{"));
        assert_eq!(serde_json::from_slice::<Value>(bytes.split(|b| *b == b'\n').rev().nth(1).unwrap()).unwrap()["extra"], "kept");
    }

    #[test]
    fn visible_remove_clears_suppressed_rows_but_preserves_later_appends_and_bytes() {
        let profile = Profile::new();
        let original = b"malformed\r\n{\"path\":\"a\",\"time\":1200,\"extra\":true}\n{\"path\":\"a\",\"time\":-86400}\n{ \"path\": \"b\", \"time\": 1000 }\r\n{\"path\":\"a\",\"time\":1000}\n{\"path\":\"a\",\"time\":900,\"new\":true}";
        fs::write(profile.path(), original).unwrap();
        mutate(&profile.path(), Mutation::RemoveVisible { media_path: "a".into(), time: 1000.0, offset: 0 }).unwrap();
        assert_eq!(fs::read(profile.path()).unwrap(), b"malformed\r\n{\"path\":\"a\",\"time\":-86400}\n{ \"path\": \"b\", \"time\": 1000 }\r\n{\"path\":\"a\",\"time\":900,\"new\":true}");
        let before = fs::read(profile.path()).unwrap();
        mutate(&profile.path(), Mutation::RemoveVisible { media_path: "a".into(), time: 1000.0, offset: 0 }).unwrap();
        assert_eq!(fs::read(profile.path()).unwrap(), before);
    }

    #[test]
    fn concurrent_appends_and_ordered_mutations_use_fresh_file() {
        let profile = Profile::new();
        let threads: Vec<_> = (0..24).map(|index| {
            let path = profile.path();
            std::thread::spawn(move || wait(append(path, serde_json::json!({"path":format!("media-{index}"), "time":index}))))
        }).collect();
        for thread in threads { thread.join().unwrap(); }
        assert_eq!(crate::parse_history(&fs::read_to_string(profile.path()).unwrap()).len(), 24);
        let before = append(profile.path(), serde_json::json!({"path":"before", "time":1}));
        let cleared = clear(profile.path());
        let after = append(profile.path(), serde_json::json!({"path":"after", "time":2}));
        wait(before); wait(cleared); wait(after);
        let entries = crate::parse_history(&fs::read_to_string(profile.path()).unwrap());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "after");
        assert_eq!(fs::read_dir(&profile.0).unwrap().count(), 2); // history + persistent lock
    }

    #[test]
    fn failed_append_leaves_original_intact_and_worker_recovers() {
        let profile = Profile::new();
        fs::write(profile.path(), b"malformed but preserved").unwrap();
        assert!(append(profile.path(), serde_json::json!({"path":"missing-time"})).recv_blocking().unwrap().is_err());
        assert_eq!(fs::read(profile.path()).unwrap(), b"malformed but preserved");
        wait(clear(profile.path()));
        assert!(fs::read(profile.path()).unwrap().is_empty());
    }
}
