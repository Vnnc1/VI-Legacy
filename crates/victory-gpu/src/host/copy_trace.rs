//! Opt-in observations of the 2 KiB wait, recorded under the line lock and logged after it.

use super::{Block, Host, LandingWriter, Late, Line};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

type SourceBytes = [u8; 2048];

/// Read the live source through the kernel. A partial read cannot be compared.
fn snapshot(src: usize) -> Option<Box<SourceBytes>> {
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    let mut bytes = Box::new([0u8; 2048]);
    let mut read = 0;
    // SAFETY: the kernel checks the source and the destination holds the full range.
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            src as *const _,
            bytes.as_mut_ptr().cast(),
            bytes.len(),
            &mut read,
        )
    };
    (ok != 0 && read == bytes.len()).then_some(bytes)
}

fn changed_bytes(before: &SourceBytes, after: &SourceBytes) -> usize {
    before.iter().zip(after).filter(|(a, b)| a != b).count()
}

pub(super) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_TRACE_COPY_2K").is_some_and(|v| v == "1"))
}

fn intersects(at: usize, from: usize, to: usize) -> bool {
    from < to && at < to && from < at.saturating_add(2048)
}

fn origins(at: usize, ranges: &[(usize, usize, LandingWriter)]) -> u8 {
    ranges
        .iter()
        .filter(|&&(lo, hi, _)| intersects(at, lo, hi))
        .fold(0, |mask, r| mask | r.2 as u8)
}

struct Check {
    at: Instant,
    settling: bool,
    published: bool,
    queued_runs: usize,
    queued_writes: usize,
    queued_signals: usize,
    declaring_src: usize,
    unfinished_src: usize,
    declaring_dst: usize,
    src_origins: u8,
    dst_origins: u8,
    refined: &'static str,
    eligible: bool,
}

pub(super) struct Wait {
    frame: u64,
    src: usize,
    dst: usize,
    before: Option<Box<SourceBytes>>,
    checks: Vec<Check>,
}

impl Wait {
    pub(super) fn new(block: Block) -> Option<Self> {
        let Block::Copy {
            src,
            dst,
            len: 2048,
        } = block
        else {
            return None;
        };
        enabled().then(|| Self {
            frame: crate::queue::presented() + 1,
            src,
            dst,
            before: None,
            checks: Vec::new(),
        })
    }

    pub(super) fn observe(
        &mut self,
        host: &Host,
        line: &Line,
        refined: Option<Block>,
        eligible: bool,
    ) {
        let at = Instant::now();
        if self.checks.is_empty() {
            self.before = snapshot(self.src);
        }
        // SAFETY: a query of the live queue fence, with no CPU or GPU wait.
        let completed = unsafe { host.fence.GetCompletedValue() };
        let mut check = Check {
            at,
            settling: line.settling,
            published: line.landing_writes.is_some(),
            queued_runs: 0,
            queued_writes: 0,
            queued_signals: 0,
            declaring_src: 0,
            unfinished_src: 0,
            declaring_dst: 0,
            src_origins: origins(self.src, &line.landing_origins),
            dst_origins: origins(self.dst, &line.landing_origins),
            refined: match refined {
                _ if line.landing_writes.is_none() => "unknown",
                None => "clear",
                Some(Block::Copy {
                    src,
                    dst,
                    len: 2048,
                }) if src == self.src && dst == self.dst => "this_copy",
                Some(Block::Copy { .. }) => "other_copy",
                Some(Block::Upload) => "upload",
                Some(Block::Texture) => "texture",
                Some(Block::Run) => "run",
            },
            eligible,
        };
        for item in &line.line {
            match item {
                Late::Run(flight) => {
                    check.queued_runs += 1;
                    let declares = |at| {
                        flight
                            .back
                            .iter()
                            .any(|(_, spans)| spans.iter().any(|&(lo, hi)| intersects(at, lo, hi)))
                    };
                    if declares(self.src) {
                        check.declaring_src += 1;
                        check.unfinished_src += usize::from(flight.fence > completed);
                    }
                    check.declaring_dst += usize::from(declares(self.dst));
                }
                Late::Write(..) => check.queued_writes += 1,
                Late::Signal(..) => check.queued_signals += 1,
            }
        }
        self.checks.push(check);
    }

    pub(super) fn report(self) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let end = Instant::now();
        let wait = NEXT.fetch_add(1, Ordering::Relaxed);
        let count = self.checks.len();
        let after = if count != 0 { snapshot(self.src) } else { None };
        let changed = self
            .before
            .as_deref()
            .zip(after.as_deref())
            .map(|(a, b)| changed_bytes(a, b));
        tracing::info!(
            wait,
            frame = self.frame,
            checks = count,
            src = self.src,
            dst = self.dst,
            src_before_ok = self.before.is_some(),
            src_after_ok = after.is_some(),
            src_changed_bytes = changed,
            "2 KiB wait trace"
        );
        for (i, c) in self.checks.iter().enumerate() {
            let until = self.checks.get(i + 1).map_or(end, |next| next.at);
            tracing::info!(
                wait,
                check = i + 1,
                last = i + 1 == count,
                us = (until - c.at).as_micros() as u64,
                settling = c.settling,
                published = c.published,
                runs = c.queued_runs,
                writes = c.queued_writes,
                signals = c.queued_signals,
                declaring_src = c.declaring_src,
                unfinished_src = c.unfinished_src,
                declaring_dst = c.declaring_dst,
                src_origins = c.src_origins,
                dst_origins = c.dst_origins,
                refined = c.refined,
                eligible = c.eligible,
                "2 KiB wait check"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_different_byte_positions_in_full_snapshots() {
        let mut source = [0x5au8; 2048];
        let at = source.as_ptr() as usize;
        let before = snapshot(at).unwrap();
        assert_eq!(changed_bytes(&before, &snapshot(at).unwrap()), 0);
        source[0] ^= 0xff;
        source[2047] ^= 1;
        assert_eq!(
            changed_bytes(&before, &snapshot(source.as_ptr() as usize).unwrap()),
            2
        );
        assert!(snapshot(0).is_none());
    }

    #[test]
    fn writer_mask_keeps_overlapping_causes_and_excludes_adjacent_ranges() {
        let ranges = [
            (5, 10, LandingWriter::Write),
            (10, 11, LandingWriter::CardPiece),
            (2057, 2059, LandingWriter::HostDeclaration),
            (2058, 2060, LandingWriter::Signal),
            (12, 12, LandingWriter::Texture),
        ];
        assert_eq!(origins(10, &ranges), 3);
        assert_eq!(origins(2060, &ranges), 0);
    }
}
