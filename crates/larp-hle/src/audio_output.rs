//! The title's own audio output ring (`larp_game::hooks::AudioOutput`).
//!
//! One title thread mixes a block of 256 samples whenever the ring has room
//! for one, then hands Windows 480 samples each time the spatial stream asks,
//! every 10 ms. The ring holds four blocks (21 ms). When a few mixes in a row
//! come late on a busy CPU it holds less than Windows asks for, the title
//! skips that pass, and the 10 ms missing are heard as a crackle.
//!
//! `LARP_AUDIO_BLOCKS` sets how many blocks the ring holds, 4 to 16, 8 by
//! default (43 ms). The title sizes its allocation and the silence it starts
//! with from that one number. 4 leaves the title as it is.
//!
//! With `LARP_AUDIO_TIMING=1` the passes that found too little are counted.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use larp_game::hooks::AudioOutput;

const TITLE_BLOCKS: u32 = 4;
const DEFAULT_BLOCKS: u32 = 8;
const MAX_BLOCKS: u32 = 16;

fn blocks(value: Option<&str>) -> u32 {
    match value.map(str::trim) {
        Some("0" | "off") => TITLE_BLOCKS,
        Some(value) => value
            .parse()
            .map_or(DEFAULT_BLOCKS, |n: u32| n.clamp(TITLE_BLOCKS, MAX_BLOCKS)),
        None => DEFAULT_BLOCKS,
    }
}

/// The title's store of its block count, with `blocks` for the immediate that
/// ends it.
fn deeper(store: &[u8], blocks: u32) -> Option<Vec<u8>> {
    let at = store.len().checked_sub(4)?;
    (store[at..] == TITLE_BLOCKS.to_le_bytes()).then(|| [&store[..at], &blocks.to_le_bytes()].concat())
}

/// Sets the ring's depth and, for the timing log, detours the output pass.
///
/// # Safety
/// `base` is the mapped title image matching `spec`, and no title thread is
/// running yet.
pub unsafe fn install(base: usize, spec: &AudioOutput) {
    let blocks = blocks(std::env::var("LARP_AUDIO_BLOCKS").ok().as_deref());
    if blocks != TITLE_BLOCKS
        && let Some(new) = deeper(spec.depth_store, blocks)
    {
        // SAFETY: the caller's idle image; the loader checks the bytes first.
        match unsafe { larp_loader::patch(base + spec.depth_store_rva, spec.depth_store, &new) } {
            Ok(()) => tracing::info!(blocks, ms = blocks * 256 / 48, "audio: the title's output ring holds more"),
            Err(error) => tracing::warn!(%error, "audio: the title's output ring is left as it is"),
        }
    }
    if crate::modules::apu::workers::timing_enabled() {
        SERVED_AT.store(base + spec.served_at_rva, Relaxed);
        // SAFETY: as above, with the pass's own signature.
        let hooked = unsafe {
            larp_loader::detour(
                base + spec.pass.rva,
                spec.pass.entry,
                spec.pass.rip_relative,
                pass as *const () as usize,
                &ORIGINAL,
            )
        };
        match hooked {
            Ok(()) => report(),
            Err(error) => tracing::warn!(%error, "audio: output timing unavailable"),
        }
    }
}

/// The pass: the manager, a byte it sets when the stream is lost, and how long
/// to wait for Windows to ask, in ms.
type Pass = unsafe extern "system" fn(*mut c_void, *mut u8, u32);

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static SERVED_AT: AtomicUsize = AtomicUsize::new(0);
static PASSES: AtomicU64 = AtomicU64::new(0);
static STARVED: AtomicU64 = AtomicU64::new(0);
static LEAST: AtomicU32 = AtomicU32::new(u32::MAX);
static LAST_US: AtomicU64 = AtomicU64::new(0);
static GAP_US: AtomicU64 = AtomicU64::new(0);
static LATE: AtomicU64 = AtomicU64::new(0);

/// Windows asks every 10 ms: a pass this long after the last missed one.
const LATE_US: u64 = 15_000;

/// The first ring's channel count and channel array, in the manager; and the
/// bytes waiting, in a channel.
const CHANNELS: usize = 0x530 + 0x34;
const CHANNEL_ARRAY: usize = 0x530 + 0x38;
const WAITING: usize = 8;

/// Bytes waiting in the first channel of the first ring.
///
/// # Safety
/// `manager` is the title's live manager, on the thread that mixes and hands
/// out (nothing else moves the ring while it runs).
unsafe fn waiting(manager: *const c_void) -> Option<u32> {
    let manager = manager.cast::<u8>();
    // SAFETY: both fields are inside the manager, and a non-empty array holds
    // channels of 16 bytes.
    unsafe {
        let channels = manager.add(CHANNELS).cast::<u32>().read_unaligned();
        let array = manager.add(CHANNEL_ARRAY).cast::<*const u8>().read_unaligned();
        (channels != 0 && !array.is_null()).then(|| array.add(WAITING).cast::<u32>().read_unaligned())
    }
}

unsafe extern "system" fn pass(manager: *mut c_void, lost: *mut u8, wait_ms: u32) {
    // SAFETY: stored by the detour before the first call, with this signature.
    let original: Pass = unsafe { std::mem::transmute(ORIGINAL.load(Relaxed)) };
    let served_at = SERVED_AT.load(Relaxed) as *const u32;
    // SAFETY: the title's live arguments, and its clock inside the image.
    unsafe {
        let (clock, before) = (served_at.read_volatile(), waiting(manager));
        original(manager, lost, wait_ms);
        // The title stamps the clock when Windows asked. Milliseconds: two
        // passes in the same one, after a stall, count as one.
        if served_at.read_volatile() != clock
            && let (Some(before), Some(after)) = (before, waiting(manager))
        {
            record(before, after, now_us());
        }
    }
}

fn now_us() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_micros() as u64 + 1
}

fn record(before: u32, after: u32, now: u64) {
    PASSES.fetch_add(1, Relaxed);
    STARVED.fetch_add(u64::from(after == before), Relaxed);
    LEAST.fetch_min(before, Relaxed);
    let last = LAST_US.swap(now, Relaxed);
    if last != 0 {
        let gap = now.saturating_sub(last);
        GAP_US.fetch_max(gap, Relaxed);
        LATE.fetch_add(u64::from(gap >= LATE_US), Relaxed);
    }
}

/// Logs from a thread of its own, away from the title's.
fn report() {
    let started = std::thread::Builder::new().name("larp-audio-output".into()).spawn(|| {
        for _ in 0..240 {
            std::thread::sleep(Duration::from_secs(5));
            let passes = PASSES.swap(0, Relaxed);
            if passes != 0 {
                tracing::info!(
                    passes,
                    starved = STARVED.swap(0, Relaxed),
                    late = LATE.swap(0, Relaxed),
                    max_gap_us = GAP_US.swap(0, Relaxed),
                    least_samples = LEAST.swap(u32::MAX, Relaxed) / 4,
                    "audio: output since last report (480 samples asked every 10 ms)"
                );
            }
        }
    });
    if let Err(error) = started {
        tracing::warn!(%error, "audio: output timing reporter unavailable");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_depth_is_bounded_and_four_is_the_titles_own() {
        for (value, n) in [
            (None, 8), (Some("4"), 4), (Some("0"), 4), (Some("off"), 4), (Some(" 12 "), 12),
            (Some("1"), 4), (Some("99"), 16), (Some("x"), 8),
        ] {
            assert_eq!(blocks(value), n, "{value:?}");
        }
    }

    #[test]
    fn only_the_block_count_changes() {
        let store = [0xC7, 0x81, 0x10, 0x0E, 0, 0, 4, 0, 0, 0];
        assert_eq!(deeper(&store, 8).unwrap(), [0xC7, 0x81, 0x10, 0x0E, 0, 0, 8, 0, 0, 0]);
        assert!(deeper(&store[..8], 8).is_none());
        assert!(deeper(&[], 8).is_none());
    }

    #[test]
    fn the_first_channel_is_read_and_an_empty_ring_is_not() {
        let channel = [0u32, 1024, 3072, 0];
        let mut manager = vec![0u8; 0x600];
        // SAFETY: a stand-in manager of the size read.
        unsafe {
            assert_eq!(waiting(manager.as_ptr().cast()), None);
            manager[CHANNELS] = 1;
            assert_eq!(waiting(manager.as_ptr().cast()), None);
            manager[CHANNEL_ARRAY..CHANNEL_ARRAY + 8].copy_from_slice(&(channel.as_ptr() as usize).to_le_bytes());
            assert_eq!(waiting(manager.as_ptr().cast()), Some(3072));
        }
    }

    #[test]
    fn a_pass_that_took_nothing_is_starved_and_a_missed_one_is_late() {
        record(3072, 1152, 1_000);
        record(1152, 1152, 11_000);
        record(2176, 256, 31_000);
        assert_eq!((PASSES.load(Relaxed), STARVED.load(Relaxed), LATE.load(Relaxed)), (3, 1, 1));
        assert_eq!((GAP_US.load(Relaxed), LEAST.load(Relaxed)), (20_000, 1152));
    }
}
