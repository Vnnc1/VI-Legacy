//! Readback on demand (`VICTORY_LAZY_READBACK=1`; off by default): with the
//! relay (`VICTORY_RELAY=1`), what shaders wrote into a copy in the card's
//! memory stays there, neither fetched nor landed in title memory, for the
//! pieces nothing but the copy itself reads back.
//!
//! Measured on the RX 580 (01/12, `VICTORY_READBACK_TOUCH=1`):
//! - 99.5% of the bytes the relay lands are in memory the title reserved
//!   write-combined, and there the title's code never read them (only wrote
//!   ~46 pages a frame);
//! - of the runtime's ~11,000 reads a frame of such pages, 99.7% were the
//!   same copy reading what it had just landed (to merge the next fetch, or
//!   to send it up again); ~31 pages a frame were other copies or textures
//!   over the same memory.
//!
//! Leaving everything on the card (`=ceiling`) took the frame from 324 to
//! 223 ms and broke the image: those ~31 pages a frame went stale for their
//! readers, and a page the title wrote went up whole, its old bytes over what
//! the shaders had written.
//!
//! So a piece (64 KiB of title memory, as the card's compare cuts them, of
//! one copy) goes through three states:
//! 1. **Watched.** Landed as before; the pages it landed are guarded
//!    (`PAGE_GUARD`). The copy's own reads (tagged with [`reading_as`]) put
//!    the guard back. Any other first touch (the title's code, another
//!    copy's refresh, a texture, a constant read, a kernel write) makes it
//!    shared.
//! 2. **On the card**, after [`QUIET`] landings with no other touch: the
//!    relay no longer fetches it ([`keep`]); its pages stay guarded.
//! 3. **Shared**, for good: landed as before, never kept again. A piece on
//!    the card that becomes shared is fetched and landed by the next relay
//!    landing ([`take_fetches`]).
//!
//! While a piece is on the card the copy's CPU side is older than the card's
//! side there. A refresh of the copy over it (the title wrote the page) puts
//! up only the bytes the title changed (`Shadow::copy`), never the whole
//! page. A window held on the card is not let go before it is fetched.
//!
//! shortcut: the read that makes a piece on the card shared still sees the
//! older bytes, once (the fetch runs on the relay's thread afterwards). It
//! takes [`QUIET`] landings with only the copy itself reading for a piece to
//! get there.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, Weak};

use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualProtect, VirtualQuery,
};

use crate::shadow::Shadow;

const KPAGE: usize = 4096;
/// The card's compare cuts copies at multiples of 64 KiB of title memory.
const PIECE: usize = 64 << 10;
/// Landings with no touch but the copy's own before a piece stays on the card.
const QUIET: u8 = 3;

/// Whether readback on demand is on (`VICTORY_LAZY_READBACK=1`).
pub(crate) fn on() -> bool {
    *LAZY_ON.get_or_init(|| {
        let on = std::env::var("VICTORY_LAZY_READBACK").is_ok_and(|v| v == "1");
        if on {
            tracing::info!(
                "VICTORY_LAZY_READBACK=1: pieces of card copies that only the copy itself reads back stay on the card"
            );
        }
        on
    })
}

static LAZY_ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// For the exception handlers and the copies: [`on`] as known so far (it
/// is asked first by the relay, before any guard exists).
fn on_now() -> bool {
    LAZY_ON.get().copied().unwrap_or(false)
}

/// (copy id, title piece number).
type Key = (u64, usize);

#[derive(Default)]
struct Piece {
    /// Landings with no other touch since it was first watched.
    quiet: u8,
    shared: bool,
    /// Found with no other address and no copy in place over it ([`keep`]).
    seen_alone: bool,
    /// On the card: the copy's offsets `[lo, hi)` whose newest bytes are
    /// there and not in title memory, and the copy.
    kept: Option<(usize, usize, Weak<Shadow>)>,
}

#[derive(Default)]
struct State {
    pieces: HashMap<Key, Piece>,
    /// Guarded kernel pages → the piece they belong to.
    guarded: BTreeMap<usize, Key>,
    /// Pages the copy's own reads took the guard off, to guard again.
    rearm: Vec<(usize, Key)>,
    /// Pieces on the card that became shared: fetched by the next landing.
    fetch: Vec<(Weak<Shadow>, usize, usize)>,
    /// Every kernel page we ever put `PAGE_GUARD` on. A guard fault there
    /// is ours even when the page's entry went meanwhile: a fault consumed
    /// the guard while this lock was held by a path that dropped the entry
    /// (the lost-guard sweep, a piece made shared). Refused, it reached the
    /// title's handlers (01/12, 13:59: `0x80000001` on a title write) and
    /// failed the runtime's in-place copies (zeros copied for 30 MB/frame).
    ever: std::collections::HashSet<usize>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Since the last frame line: bytes kept on the card, pieces that became
/// shared (all, and of those on the card), bytes fetched for them, guards
/// found gone.
static STATS: [AtomicU64; 15] = [const { AtomicU64::new(0) }; 15];
/// Pieces never kept: their pages show at another address too, or a copy
/// in place holds them.
const ALIASED: usize = 13;
const PLACED: usize = 14;
/// Bytes of changed pieces the relay still fetches: not write-combined,
/// still watched, shared.
const NOT_WC: usize = 10;
const WATCHING: usize = 11;
const SHARED_BYTES: usize = 12;
/// Refreshes of a copy over its pieces on the card (`Shadow::copy`): calls,
/// bytes read, microseconds.
pub(crate) const DIFF_CALLS: usize = 6;
pub(crate) const DIFF_BYTES: usize = 7;
pub(crate) const DIFF_US: usize = 8;
/// Guard faults of the copy's own reads and writes (guarded again after).
const OWN_FAULTS: usize = 9;

pub(crate) fn count(what: usize, n: u64) {
    STATS[what].fetch_add(n, Relaxed);
}
const KEPT_BYTES: usize = 0;
const SHARED: usize = 1;
const SHARED_KEPT: usize = 2;
const FETCHED_BYTES: usize = 3;
const LOST: usize = 4;
const STRAY: usize = 5;

thread_local! {
    /// The copy the runtime reads or writes title memory for on this thread.
    static READER: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Runs `f`, the runtime reading or writing title memory for copy `id`
/// (its refresh, its merges): a guard fault it takes on a page of its own
/// pieces is not a touch by anyone else.
pub(crate) fn reading_as<R>(id: u64, f: impl FnOnce() -> R) -> R {
    if !on_now() {
        return f();
    }
    let old = READER.with(|r| r.replace(id));
    let out = f();
    READER.with(|r| r.set(old));
    out
}

fn piece_key(shadow: &Shadow, lo: usize) -> Key {
    (shadow.id(), (shadow.span().0 as usize + lo) / PIECE)
}

fn set(from: usize, to: usize, protect: u32) -> bool {
    let mut old = 0;
    // SAFETY: title memory whose base protection is kept; only the guard
    // modifier changes.
    unsafe { VirtualProtect((from * KPAGE) as *const _, (to - from) * KPAGE, protect, &mut old) != 0 }
}

fn query(at: usize) -> Option<MEMORY_BASIC_INFORMATION> {
    // SAFETY: plain data filled in by the query.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out pointer of the right size.
    let n = unsafe { VirtualQuery(at as *const _, &mut info, size_of_val(&info)) };
    (n != 0).then_some(info)
}

/// Committed runs of one protection in kernel pages `[first, last)`.
fn regions(first: usize, last: usize, mut f: impl FnMut(usize, usize, u32)) {
    let mut page = first;
    while page < last {
        let Some(info) = query(page * KPAGE) else { return };
        let end = ((info.BaseAddress as usize).saturating_add(info.RegionSize) / KPAGE).clamp(page + 1, last);
        if info.State == MEM_COMMIT {
            f(page, end, info.Protect);
        }
        page = end;
    }
}

/// Guards kernel pages `[first, last)` for `key`. A page another piece
/// guards (an overlapping copy) makes both shared instead. The caller holds
/// the write guard's lock (`crate::watch::serialized`).
fn guard(s: &mut State, key: Key, first: usize, last: usize) {
    let others: Vec<Key> = s.guarded.range(first..last).map(|(_, &k)| k).filter(|&k| k != key).collect();
    if !others.is_empty() {
        for k in others {
            make_shared(s, k);
        }
        make_shared(s, key);
        return;
    }
    regions(first, last, |from, to, protect| {
        if protect != 0 && protect & (PAGE_GUARD | PAGE_NOACCESS) == 0 && set(from, to, protect | PAGE_GUARD) {
            for page in from..to {
                s.guarded.insert(page, key);
                s.ever.insert(page);
            }
        }
    });
}

/// Takes the guard off `key`'s pages that still have it.
fn unguard(s: &mut State, key: Key) {
    let pages: Vec<usize> = s.guarded.iter().filter(|&(_, &k)| k == key).map(|(&p, _)| p).collect();
    for &page in &pages {
        s.guarded.remove(&page);
    }
    s.rearm.retain(|&(_, k)| k != key);
    for page in pages {
        regions(page, page + 1, |from, to, protect| {
            if protect & PAGE_GUARD != 0 {
                set(from, to, protect & !PAGE_GUARD);
            }
        });
    }
}

fn make_shared(s: &mut State, key: Key) {
    let piece = s.pieces.entry(key).or_default();
    if piece.shared {
        return;
    }
    piece.shared = true;
    STATS[SHARED].fetch_add(1, Relaxed);
    // Still on the card until the fetch lands ([`landed`]): a refresh
    // meanwhile puts up only the title's bytes ([`kept_in`]).
    if let Some((lo, hi, copy)) = piece.kept.clone() {
        STATS[SHARED_KEPT].fetch_add(1, Relaxed);
        s.fetch.push((copy, lo, hi));
    }
    unguard(s, key);
}

/// On the relay's thread, for a piece `[lo, hi)` of `shadow` the card's
/// compare found changed: true if it stays on the card (not fetched, not
/// landed). Only for memory the title reserved write-combined.
pub(crate) fn keep(shadow: &Arc<Shadow>, lo: usize, hi: usize) -> bool {
    if !on() || lo >= hi {
        return false;
    }
    let start = shadow.span().0 as usize;
    if crate::spaces::class_of(start + lo, hi - lo) != crate::spaces::WRITE_COMBINED {
        STATS[NOT_WC].fetch_add((hi - lo) as u64, Relaxed);
        return false;
    }
    let key = piece_key(shadow, lo);
    let mut s = state();
    let piece = s.pieces.entry(key).or_default();
    if piece.shared || piece.quiet < QUIET {
        STATS[if piece.shared { SHARED_BYTES } else { WATCHING }].fetch_add((hi - lo) as u64, Relaxed);
        return false;
    }
    if !piece.seen_alone {
        // Readers no guard sees, asked once, as the piece would first stay
        // on the card: the same physical pages at another address of the
        // title (a guard is on one address), or a copy in place over them
        // (the card reads title memory itself). Asked without our lock.
        drop(s);
        let piece_start = (start + lo) / PIECE * PIECE;
        let elsewhere = crate::inplace::mapped_elsewhere(piece_start, PIECE);
        let placed = crate::shadow::placed_over(piece_start as u64, PIECE as u64);
        s = state();
        if elsewhere || placed {
            STATS[if elsewhere { ALIASED } else { PLACED }].fetch_add(1, Relaxed);
            make_shared(&mut s, key);
            STATS[SHARED_BYTES].fetch_add((hi - lo) as u64, Relaxed);
            return false;
        }
        let piece = s.pieces.entry(key).or_default();
        if piece.shared {
            return false;
        }
        piece.seen_alone = true;
    }
    let piece = s.pieces.entry(key).or_default();
    let (lo, hi) = match &piece.kept {
        Some((a, b, _)) => ((*a).min(lo), (*b).max(hi)),
        None => (lo, hi),
    };
    piece.kept = Some((lo, hi, Arc::downgrade(shadow)));
    STATS[KEPT_BYTES].fetch_add((hi - lo) as u64, Relaxed);
    true
}

/// On the relay's thread, after a piece `[lo, hi)` of `shadow` was fetched
/// and its title memory written: one more landing watched, and its pages
/// guarded so that the next touch by anything but the copy is seen.
pub(crate) fn landed(shadow: &Shadow, lo: usize, hi: usize) {
    if !on() || lo >= hi {
        return;
    }
    let start = shadow.span().0 as usize;
    if crate::spaces::class_of(start + lo, hi - lo) != crate::spaces::WRITE_COMBINED {
        return;
    }
    let key = piece_key(shadow, lo);
    crate::watch::serialized(|| {
        let mut s = state();
        install();
        rearm_locked(&mut s);
        let piece = s.pieces.entry(key).or_default();
        if piece.shared {
            // A fetch that covers what was on the card has landed: title
            // memory and the CPU side are current again there.
            if piece.kept.as_ref().is_some_and(|&(a, b, _)| lo <= a && hi >= b) {
                piece.kept = None;
            }
            return;
        }
        piece.quiet = piece.quiet.saturating_add(1);
        let (first, last) = ((start + lo) / KPAGE, (start + hi).div_ceil(KPAGE));
        guard(&mut s, key, first, last);
    });
}

/// Pieces on the card that became shared since the last call, for the
/// relay to fetch and land now; their copies still alive.
pub(crate) fn take_fetches() -> Vec<(Arc<Shadow>, usize, usize)> {
    if !on() {
        return Vec::new();
    }
    let taken = std::mem::take(&mut state().fetch);
    let out: Vec<_> = taken.into_iter().filter_map(|(w, lo, hi)| w.upgrade().map(|s| (s, lo, hi))).collect();
    STATS[FETCHED_BYTES].fetch_add(out.iter().map(|(_, lo, hi)| (hi - lo) as u64).sum(), Relaxed);
    out
}

/// Whether offsets `[from, to)` of copy `shadow` hold a piece on the card:
/// its CPU side is older than its card side there.
pub(crate) fn kept_in(shadow: &Shadow, from: usize, to: usize) -> bool {
    if !on() || from >= to {
        return false;
    }
    let start = shadow.span().0 as usize;
    let id = shadow.id();
    let s = state();
    ((start + from) / PIECE..=(start + to - 1) / PIECE).any(|p| {
        s.pieces
            .get(&(id, p))
            .and_then(|piece| piece.kept.as_ref())
            .is_some_and(|&(lo, hi, _)| lo < to && hi > from)
    })
}

/// Whether copy `shadow` holds any piece on the card (it must not be let
/// go: those bytes are nowhere else). Its pieces are queued for the next
/// landing to fetch, so that it can go after that.
pub(crate) fn holds(shadow: &Shadow) -> bool {
    if !on() {
        return false;
    }
    let id = shadow.id();
    let mut s = state();
    let keys: Vec<Key> = s.pieces.iter().filter(|(k, p)| k.0 == id && p.kept.is_some()).map(|(&k, _)| k).collect();
    for &key in &keys {
        make_shared(&mut s, key);
    }
    !keys.is_empty()
}

/// A guard exception at `at`: if the page is one of ours, notes the touch
/// and returns true (the system took the guard off; the access runs on).
pub(crate) fn claim(at: usize) -> bool {
    if !on_now() {
        return false;
    }
    let page = at / KPAGE;
    let mut s = state();
    let Some(key) = s.guarded.remove(&page) else {
        // A guard of ours whose entry went ([`State::ever`]). The system
        // took it off; the access runs on.
        if s.ever.contains(&page) {
            STATS[STRAY].fetch_add(1, Relaxed);
            return true;
        }
        return false;
    };
    if READER.with(|r| r.get()) == key.0 {
        // The copy itself: guarded again after its copy.
        STATS[OWN_FAULTS].fetch_add(1, Relaxed);
        s.rearm.push((page, key));
    } else {
        make_shared(&mut s, key);
    }
    true
}

fn rearm_locked(s: &mut State) {
    let pending = std::mem::take(&mut s.rearm);
    for (page, key) in pending {
        if !s.guarded.contains_key(&page) && !s.pieces.get(&key).is_some_and(|p| p.shared) {
            guard(s, key, page, page + 1);
        }
    }
}

/// After a runtime copy of title memory: guards again what the copy's own
/// reads took the guard off, if the write guard's lock can be had now.
pub(crate) fn rearm() {
    if !on_now() {
        return;
    }
    crate::watch::try_serialized(|| {
        let mut s = state();
        if !s.rearm.is_empty() {
            rearm_locked(&mut s);
        }
    });
}

/// The write guard (`crate::watch`) just set the protection of title memory
/// `[from, to)` whole, which takes `PAGE_GUARD` off: our pages there get it
/// back. The caller holds the write guard's lock.
pub(crate) fn reguard(from: usize, to: usize) {
    if !on_now() {
        return;
    }
    let s = state();
    let pages: Vec<usize> = s.guarded.range(from / KPAGE..to.div_ceil(KPAGE)).map(|(&p, _)| p).collect();
    for page in pages {
        regions(page, page + 1, |a, b, protect| {
            if protect != 0 && protect & (PAGE_GUARD | PAGE_NOACCESS) == 0 {
                set(a, b, protect | PAGE_GUARD);
            }
        });
    }
}

/// Before (or after a failed) kernel read or write by the runtime of `[at,
/// at + len)`, which fails on a guarded page: its pieces become shared,
/// unguarded. Whether any page there was ours.
pub(crate) fn disarm(at: usize, len: usize) -> bool {
    if !on_now() {
        return false;
    }
    let (first, last) = (at / KPAGE, at.saturating_add(len).div_ceil(KPAGE));
    let reader = READER.with(|r| r.get());
    let mut s = state();
    let pages: Vec<(usize, Key)> = s.guarded.range(first..last).map(|(&p, &k)| (p, k)).collect();
    let mut ours = !pages.is_empty();
    // Guards of ours left with no entry ([`State::ever`]).
    for page in first..last {
        if s.ever.contains(&page) && !s.guarded.contains_key(&page) {
            regions(page, page + 1, |from, to, protect| {
                if protect & PAGE_GUARD != 0 && set(from, to, protect & !PAGE_GUARD) {
                    ours = true;
                }
            });
        }
    }
    for (page, key) in pages {
        if key.0 == reader {
            // The copy itself (its landing): unguarded for the write, and
            // guarded again after it.
            s.guarded.remove(&page);
            regions(page, page + 1, |from, to, protect| {
                if protect & PAGE_GUARD != 0 {
                    set(from, to, protect & !PAGE_GUARD);
                }
            });
            s.rearm.push((page, key));
        } else {
            make_shared(&mut s, key);
        }
    }
    ours
}

/// `[at, at + len)` gets a reader no guard sees (another view of the same
/// physical pages, a copy in place): its pieces become shared, and those on
/// the card are fetched by the next landing.
pub(crate) fn share_range(at: usize, len: usize) {
    if !on_now() || len == 0 {
        return;
    }
    let (first, last) = (at / PIECE, at.saturating_add(len).div_ceil(PIECE));
    let mut s = state();
    let keys: Vec<Key> = s.pieces.keys().filter(|k| k.1 >= first && k.1 < last).copied().collect();
    for key in keys {
        make_shared(&mut s, key);
    }
}

/// `[at, at + len)` shows new memory: what the card held for the old is of
/// no use there, and the guards went with the old mapping.
pub(crate) fn forget(at: usize, len: usize) {
    if !on_now() {
        return;
    }
    let (first, last) = (at / KPAGE, at.saturating_add(len).div_ceil(KPAGE));
    let mut s = state();
    let pages: Vec<(usize, Key)> = s.guarded.range(first..last).map(|(&p, &k)| (p, k)).collect();
    for (page, key) in pages {
        s.guarded.remove(&page);
        if let Some(piece) = s.pieces.get_mut(&key) {
            piece.kept = None;
            piece.shared = true;
        }
        // A remap does not always replace the page (a commit of more,
        // a part unmapped): a guard left with no entry would reach the
        // title's handlers.
        regions(page, page + 1, |from, to, protect| {
            if protect & PAGE_GUARD != 0 {
                set(from, to, protect & !PAGE_GUARD);
            }
        });
    }
    s.rearm.retain(|&(p, _)| p < first || p >= last);
}

/// Once a frame line: pages of pieces on the card whose guard something else
/// took off (the title's `VirtualProtect`, a remap) are as good as touched;
/// pieces of copies gone are dropped. Then the line.
pub(crate) fn frame(frames: f64) {
    if !on() {
        return;
    }
    {
        let mut s = state();
        let pages: Vec<(usize, Key)> = s.guarded.iter().map(|(&p, &k)| (p, k)).collect();
        let mut lost = Vec::new();
        for (page, key) in pages {
            let guarded = query(page * KPAGE).is_some_and(|i| i.State == MEM_COMMIT && i.Protect & PAGE_GUARD != 0);
            if !guarded {
                lost.push(key);
                s.guarded.remove(&page);
            }
        }
        STATS[LOST].fetch_add(lost.len() as u64, Relaxed);
        for key in lost {
            make_shared(&mut s, key);
        }
        s.pieces.retain(|_, p| !p.kept.as_ref().is_some_and(|(_, _, w)| w.strong_count() == 0));
    }
    let n: Vec<f64> = STATS.iter().map(|c| c.swap(0, Relaxed) as f64 / frames).collect();
    let (kept, pieces) = {
        let s = state();
        let kept = s.pieces.values().filter(|p| p.kept.is_some()).count();
        (kept, s.pieces.len())
    };
    tracing::info!(
        "readback on demand per frame (VICTORY_LAZY_READBACK=1): {:.2} MB left on the card, {:.1} pieces became shared \
         ({:.1} of them on the card, {:.3} MB fetched for those), {:.1} guards lost, {:.1} stray guard faults; \
         {kept} of {pieces} pieces on the card now; refreshes over them {:.1} ({:.2} MB, {:.1} ms), the copies' own guard faults {:.1}; still fetched: {:.2} MB not write-combined, {:.2} MB watched, {:.2} MB shared; never kept: {:.1} pieces shown at another address, {:.1} under a copy in place",
        n[KEPT_BYTES] / 1e6,
        n[SHARED],
        n[SHARED_KEPT],
        n[FETCHED_BYTES] / 1e6,
        n[LOST],
        n[STRAY],
        n[DIFF_CALLS],
        n[DIFF_BYTES] / 1e6,
        n[DIFF_US] / 1e3,
        n[OWN_FAULTS],
        n[NOT_WC] / 1e6,
        n[WATCHING] / 1e6,
        n[SHARED_BYTES] / 1e6,
        n[ALIASED],
        n[PLACED],
    );
}

fn install() {
    use windows_sys::Win32::Foundation::EXCEPTION_GUARD_PAGE;
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn on_guard(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception being dispatched.
        let r = unsafe { &*(*info).ExceptionRecord };
        if r.ExceptionCode != EXCEPTION_GUARD_PAGE || r.NumberParameters < 2 {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        if claim(r.ExceptionInformation[1]) {
            EXCEPTION_CONTINUE_EXECUTION
        } else {
            EXCEPTION_CONTINUE_SEARCH
        }
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: the handler only touches this module's state.
    ONCE.call_once(|| unsafe {
        AddVectoredExceptionHandler(1, Some(on_guard));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};

    /// A piece's guarded page: the copy's own read keeps the piece on the
    /// card and is guarded again; anyone else's read makes it shared, queues
    /// what was on the card for a fetch, and unguards it.
    #[test]
    fn foreign_touch_shares_and_own_touch_rearms() {
        let _ = LAZY_ON.set(true);
        assert!(on_now());
        install();
        // SAFETY: a fresh allocation, freed at the end.
        let p = unsafe { VirtualAlloc(std::ptr::null(), 2 * KPAGE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(p, 0);
        let page = p / KPAGE;
        // Ids no real copy has.
        let (own, other) = (u64::MAX - 1, u64::MAX - 2);
        let key = (own, p / PIECE);
        {
            let mut s = state();
            s.pieces.insert(key, Piece { quiet: QUIET, shared: false, seen_alone: true, kept: Some((0, 2 * KPAGE, Weak::new())) });
            guard(&mut s, key, page, page + 2);
            assert_eq!(s.guarded.range(page..page + 2).count(), 2);
        }
        let guarded = |at: usize| query(at).is_some_and(|i| i.Protect & PAGE_GUARD != 0);
        // The copy's own read: runs on, noted to guard again.
        // SAFETY: committed, readable.
        let byte = reading_as(own, || unsafe { std::ptr::read_volatile(p as *const u8) });
        assert_eq!(byte, 0);
        assert!(!guarded(p));
        rearm();
        assert!(guarded(p));
        assert!(!state().pieces[&key].shared);
        // Someone else's read of the second page.
        // SAFETY: as above.
        let byte = reading_as(other, || unsafe { std::ptr::read_volatile((p + KPAGE) as *const u8) });
        assert_eq!(byte, 0);
        {
            let mut s = state();
            assert!(s.pieces[&key].shared);
            assert!(s.pieces[&key].kept.is_some(), "on the card until its fetch lands");
            assert_eq!(s.guarded.range(page..page + 2).count(), 0);
            assert_eq!(s.fetch.iter().filter(|f| f.1 == 0 && f.2 == 2 * KPAGE).count(), 1);
            s.fetch.clear();
            s.pieces.remove(&key);
        }
        assert!(!guarded(p) && !guarded(p + KPAGE));
        // SAFETY: allocated above.
        unsafe { VirtualFree(p as *mut _, 0, MEM_RELEASE) };
    }
}
