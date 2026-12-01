//! Warm the ordinary Windows file cache from previous successful title reads.
//! The rolling reader uses the same offset-based I/O as DirectStorage's workers.

use std::collections::{HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::path::Path;
use std::sync::{Arc, OnceLock, Weak, mpsc};
use std::time::{Duration, Instant, UNIX_EPOCH};

const ARCHIVES: [&str; 5] = [
    "textures.rpf",
    "shaders.rpf",
    "anim.rpf",
    "levels.rpf",
    "packs.rpf",
];
const BLOCK: usize = 256 * 1024;
const HISTORY: usize = 32_768;
const OPENING: usize = 32;
const AHEAD: usize = 4;
static REQUESTS: OnceLock<mpsc::SyncSender<Message>> = OnceLock::new();

pub(super) fn archive_id(name: &str) -> Option<usize> {
    let name = name
        .strip_prefix("G:\\")
        .or_else(|| name.strip_prefix("g:\\"))?;
    ARCHIVES
        .iter()
        .position(|entry| entry.eq_ignore_ascii_case(name))
}

enum Message {
    Read {
        archive: usize,
        file: Weak<File>,
        first: u64,
        last: u64,
        read_started: Instant,
    },
    Stop,
}

pub(super) fn observed(
    archive: usize,
    file: &Arc<File>,
    offset: u64,
    len: usize,
    read_started: Instant,
) {
    if let Some(tx) = REQUESTS.get()
        && len != 0
        && let Some(end) = offset.checked_add(len as u64 - 1)
    {
        let _ = tx.try_send(Message::Read {
            archive,
            file: Arc::downgrade(file),
            first: offset / BLOCK as u64,
            last: end / BLOCK as u64,
            read_started,
        });
    }
}

struct Archive {
    size: u64,
    log: Option<File>,
    blocks: Vec<u64>,
    index: HashMap<u64, usize>,
    previous_count: usize,
    // A completed warm read is useful only if it preceded the title's file read.
    recent: VecDeque<(u64, Instant, bool)>,
    last_request: Option<u64>,
}

impl Archive {
    fn open(root: &Path, history: &Path, name: &str, record: bool) -> Option<Self> {
        let meta = std::fs::metadata(root.join(name)).ok()?;
        let size = meta.len();
        let mut blocks = Vec::new();
        let mut index = HashMap::new();
        let log = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .and_then(|t| {
                let path = history.join(format!("{name}-{size}-{}.pages", t.as_nanos()));
                // One appender. Concurrent sessions can still read the last complete records.
                let mut log = if record {
                    OpenOptions::new()
                        .create(true)
                        .append(true)
                        .share_mode(1)
                        .open(&path)
                        .ok()
                } else {
                    None
                };
                if let Ok(reader) = File::open(&path) {
                    let mut bytes = Vec::new();
                    if reader
                        .take((HISTORY * 8 + 1) as u64)
                        .read_to_end(&mut bytes)
                        .is_err()
                        || bytes.len() % 8 != 0
                        || bytes.len() > HISTORY * 8
                    {
                        return None;
                    }
                    for entry in bytes.chunks_exact(8) {
                        let block = u64::from_le_bytes(entry.try_into().unwrap());
                        if block >= size.div_ceil(BLOCK as u64)
                            || index.insert(block, blocks.len()).is_some()
                        {
                            blocks.clear();
                            index.clear();
                            return None;
                        }
                        blocks.push(block);
                    }
                    if blocks.len() == HISTORY {
                        log = None;
                    }
                }
                log
            });
        let previous_count = blocks.len();
        Some(Self {
            size,
            log,
            blocks,
            index,
            previous_count,
            recent: VecDeque::new(),
            last_request: None,
        })
    }

    fn note(&mut self, first: u64, last: u64, read_started: Instant) -> usize {
        let mut matches = 0;
        for (block, completed, used) in &mut self.recent {
            if !*used && *completed < read_started && (first..=last).contains(block) {
                *used = true;
                matches += 1;
            }
        }
        let mut records = Vec::new();
        for block in first..=last.min(self.size.div_ceil(BLOCK as u64).saturating_sub(1)) {
            if self.blocks.len() == HISTORY {
                break;
            }
            if let std::collections::hash_map::Entry::Vacant(entry) = self.index.entry(block) {
                entry.insert(self.blocks.len());
                self.blocks.push(block);
                records.extend_from_slice(&block.to_le_bytes());
            }
        }
        if !records.is_empty()
            && self
                .log
                .as_mut()
                .is_some_and(|f| f.write_all(&records).is_err())
        {
            self.log = None;
        }
        matches
    }

    fn upcoming(&self, first: u64, last: u64) -> Vec<u64> {
        if let Some(start) = self
            .index
            .get(&last)
            .map(|i| i + 1)
            .filter(|i| *i < self.previous_count)
        {
            return self.blocks[start..(start + AHEAD).min(self.previous_count)].to_vec();
        }
        if self.last_request.and_then(|b| b.checked_add(1)) == Some(first) {
            let end = last.saturating_add(3).min(self.size.div_ceil(BLOCK as u64));
            return (last.saturating_add(1)..end).collect();
        }
        Vec::new()
    }

    fn warm(&mut self, file: &File, block: u64, scratch: &mut [u8]) -> usize {
        let Some(offset) = block.checked_mul(BLOCK as u64) else {
            return 0;
        };
        let len = self.size.saturating_sub(offset).min(BLOCK as u64) as usize;
        if len == 0 || self.recent.iter().any(|&(b, _, _)| b == block) {
            return 0;
        }
        let mut done = 0;
        while done < len {
            match file.seek_read(&mut scratch[done..len], offset + done as u64) {
                Ok(0) | Err(_) => return done,
                Ok(n) => done += n,
            }
        }
        if self.recent.len() == 128 {
            self.recent.pop_front();
        }
        self.recent.push_back((block, Instant::now(), false));
        done
    }
}

pub struct Session(Option<std::thread::JoinHandle<()>>);

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(tx) = REQUESTS.get() {
            let _ = tx.send(Message::Stop);
        }
        if let Some(worker) = self.0.take() {
            let _ = worker.join();
        }
    }
}

fn read_opening(root: &Path, history: &Path, record: bool) -> [Option<Archive>; ARCHIVES.len()] {
    let began = Instant::now();
    if record && let Err(e) = std::fs::create_dir_all(history) {
        tracing::warn!(%e, "archive preload history is unavailable");
    }
    let mut archives = ARCHIVES.map(|name| Archive::open(root, history, name, record));
    let mut scratch = vec![0; BLOCK];
    let mut total = 0;
    let count = archives.iter().flatten().count();
    let mut completed = 0;
    for (i, archive) in archives.iter_mut().enumerate() {
        let Some(a) = archive else { continue };
        let Ok(file) = File::open(root.join(ARCHIVES[i])) else {
            continue;
        };
        let plan: Vec<_> = if a.previous_count == 0 {
            // Cold cache: just the package header and first blocks.
            (0..4.min(a.size.div_ceil(BLOCK as u64))).collect()
        } else {
            a.blocks.iter().take(OPENING).copied().collect()
        };
        let mut bytes = 0;
        let planned = plan.len();
        let mut read_blocks = 0;
        for block in plan {
            if !victory_gpu::preload::host_room() {
                break;
            }
            let read = a.warm(&file, block, &mut scratch);
            bytes += read;
            read_blocks += usize::from(read > 0);
        }
        total += bytes;
        completed += 1;
        println!(
            "preload        [{completed}/{count}] {}  {read_blocks}/{planned} blocks, {} KiB read  ({} blocks learned)",
            ARCHIVES[i],
            bytes / 1024,
            a.previous_count
        );
    }
    tracing::info!(
        bytes = total,
        elapsed_us = began.elapsed().as_micros() as u64,
        "opening archive preload finished"
    );
    archives
}

/// Prepare the same opening reads from the CLI without starting a game or worker.
pub fn warm_files(root: &Path, history: &Path) {
    drop(read_opening(root, history, false));
}

pub fn start(root: &Path, history: &Path) -> Option<Session> {
    if REQUESTS.get().is_some() {
        return None;
    }
    let mut archives = read_opening(root, history, true);
    let mut scratch = vec![0; BLOCK];
    let (tx, rx) = mpsc::sync_channel(512);
    let worker = std::thread::Builder::new()
        .name("asset-read-ahead".into())
        .spawn(move || {
            let mut next = Instant::now();
            let mut bytes = 0u64;
            let mut matched = 0;
            let mut report_at = 1;
            while let Ok(Message::Read {
                archive,
                file,
                first,
                last,
                read_started,
            }) = rx.recv()
            {
                let Some(a) = &mut archives[archive] else {
                    continue;
                };
                let hits = a.note(first, last, read_started);
                matched += hits;
                if matched >= report_at {
                    report_at = if matched < 128 {
                        (matched + 1).next_power_of_two()
                    } else {
                        (matched / 128 + 1) * 128
                    };
                    tracing::info!(
                        matched,
                        archive = ARCHIVES[archive],
                        "prefetched archive blocks requested by title"
                    );
                }
                if Instant::now() >= next {
                    let ahead = a.upcoming(first, last);
                    if !ahead.is_empty() {
                        next = Instant::now() + Duration::from_millis(50);
                    }
                    if !ahead.is_empty()
                        && victory_gpu::preload::host_room()
                        && let Some(file) = file.upgrade()
                    {
                        let before = bytes;
                        for block in ahead {
                            if !(first..=last).contains(&block) {
                                bytes += a.warm(&file, block, &mut scratch) as u64;
                            }
                        }
                        if bytes != before && (before == 0 || before >> 23 != bytes >> 23) {
                            tracing::info!(
                                archive = ARCHIVES[archive],
                                bytes,
                                "archive reads completed ahead of demand"
                            );
                        }
                    }
                }
                a.last_request = Some(last);
            }
            tracing::info!(bytes, matched, "rolling archive preload finished");
        })
        .ok()?;
    REQUESTS.set(tx).ok()?;
    Some(Session(Some(worker)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_demand_order_and_reads_only_the_expected_archive_bytes() {
        let root = tempfile::tempdir().unwrap();
        let history = tempfile::tempdir().unwrap();
        let name = ARCHIVES[0];
        let mut contents = Vec::new();
        for byte in 0..9 {
            contents.extend(std::iter::repeat_n(byte, BLOCK));
        }
        contents.push(99);
        std::fs::write(root.path().join(name), &contents).unwrap();
        let open = || Archive::open(root.path(), history.path(), name, true).unwrap();
        let mut a = open();
        let initial_read = Instant::now();
        a.note(6, 7, initial_read);
        a.note(2, 2, initial_read);
        a.note(6, 6, initial_read);
        a.note(9, 15, initial_read);
        assert_eq!(a.blocks, [6, 7, 2, 9]);
        assert!(a.upcoming(5, 5).is_empty());
        a.last_request = Some(4);
        assert_eq!(a.upcoming(5, 5), [6, 7]);
        let mut scratch = vec![0; BLOCK];
        drop(a);
        let mut a = open();
        assert_eq!(a.upcoming(7, 7), [2, 9]);
        let file = File::open(root.path().join(name)).unwrap();
        assert_eq!(a.warm(&file, 2, &mut scratch), BLOCK);
        assert_eq!(scratch, contents[2 * BLOCK..3 * BLOCK]);
        assert_eq!(a.warm(&file, 2, &mut scratch), 0);
        // An old completion waiting in the notification queue is not a hit.
        assert_eq!(a.note(1, 2, initial_read), 0);
        let after_warm = a.recent.back().unwrap().1 + Duration::from_micros(1);
        assert_eq!(a.note(1, 2, after_warm), 1);
        assert_eq!(a.note(1, 2, after_warm), 0);
        assert_eq!(a.warm(&file, 9, &mut scratch), 1);
        assert_eq!(scratch[0], 99);
        assert_eq!(a.warm(&file, u64::MAX, &mut scratch), 0);
        assert_eq!(archive_id(r"G:\Textures.RPF"), Some(0));
        assert_eq!(archive_id(r"T:\textures.rpf"), None);
        assert_eq!(archive_id(r"G:\backup\textures.rpf"), None);
    }

    #[test]
    fn malformed_history_and_replaced_archives_begin_with_an_empty_plan() {
        let root = tempfile::tempdir().unwrap();
        let history = tempfile::tempdir().unwrap();
        let path = root.path().join(ARCHIVES[0]);
        std::fs::write(&path, [0; 16]).unwrap();
        let open = || Archive::open(root.path(), history.path(), ARCHIVES[0], true).unwrap();
        open().note(0, 0, Instant::now());
        let log = history
            .path()
            .read_dir()
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        std::fs::write(&log, [0; 9]).unwrap();
        assert!(open().blocks.is_empty());
        assert_eq!(std::fs::read(&log).unwrap().len(), 9);
        std::fs::write(&path, [1; 50]).unwrap();
        assert!(open().blocks.is_empty());
        assert_eq!(history.path().read_dir().unwrap().count(), 2);
    }

    #[test]
    fn offline_reads_leave_the_history_writer_available_to_the_game() {
        let root = tempfile::tempdir().unwrap();
        let history = tempfile::tempdir().unwrap();
        let name = ARCHIVES[0];
        std::fs::write(root.path().join(name), [0; 16]).unwrap();
        let open = |record| Archive::open(root.path(), history.path(), name, record).unwrap();
        let offline = open(false);
        assert!(history.path().read_dir().unwrap().next().is_none());
        let mut game = open(true);
        assert!(game.log.is_some());
        game.note(0, 0, Instant::now());
        assert_eq!(open(false).blocks, [0]);
        assert!(offline.log.is_none());
    }
}
