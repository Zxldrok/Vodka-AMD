//! What frame generation can do in this session, for the F10 menu. Each
//! generator is settled while the game starts, so a choice made later can be
//! saved and still have nothing to run on. The menu words what this returns.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use super::{GAVE_UP, Generator, MOST_GENERATED, OFFERED};

/// The generators F10 offers. XeSS is not a [`Generator`]: its swap chain
/// presents instead of the layer's ([`crate::xefg`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Fsr,
    Xess,
}

impl Backend {
    pub const ALL: [Backend; 2] = [Backend::Fsr, Backend::Xess];

    /// From the setting's number (`frame_generator`). None for the 1 that was
    /// NVIDIA's.
    pub fn from_setting(value: f64) -> Option<Backend> {
        Backend::ALL.into_iter().find(|b| b.setting() == value)
    }

    pub fn setting(self) -> f64 {
        self as u8 as f64 + 2.0
    }

    pub fn name(self) -> &'static str {
        match self {
            Backend::Fsr => "FSR",
            Backend::Xess => "XeSS",
        }
    }
}

/// What the last presents really showed: the generator and its rate in one
/// value, so a reader never pairs one generator with another's rate. The
/// count asked for is elsewhere ([`super::generated_each`]) and stays up
/// through a pause.
pub(crate) struct Observed(AtomicU32);

pub(crate) static OBSERVED: Observed = Observed::new();

impl Observed {
    const fn new() -> Self {
        Observed(AtomicU32::new(0))
    }

    /// Generated frames were shown, `rate` pictures to each of the title's.
    /// A rate of one is none.
    pub(crate) fn shown(&self, backend: Backend, rate: u32) {
        let rate = rate.min(MOST_GENERATED + 1);
        self.0.store(if rate < 2 { 0 } else { (backend as u32) << 8 | rate }, Relaxed);
    }

    /// Nothing is generated: off, paused, failed, or about to be resized.
    pub(crate) fn clear(&self) {
        self.0.store(0, Relaxed);
    }

    /// The flip clock needs only the last present, never the F10 capability checks.
    pub(crate) fn generating(&self) -> bool {
        self.0.load(Relaxed) != 0
    }

    pub(super) fn get(&self) -> Option<(Backend, u32)> {
        let seen = self.0.load(Relaxed);
        (seen != 0).then(|| (Backend::ALL[(seen >> 8) as usize], seen & 0xff))
    }
}

/// Why a generator cannot run in this session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocked {
    /// It is installed, but only a start can load it.
    Startup,
    /// XeSS was chosen at startup, which keeps the others out.
    XessChosen,
    NotInstalled,
    /// Given up after errors.
    Stopped,
    /// The layer did not take over the game's upscaler at startup.
    NoUpscaler,
    GameBuild,
    /// With what the player can do about it.
    Unsupported(&'static str),
}

impl Blocked {
    /// A restart loads it, with the launcher set up for it.
    pub fn restart(self) -> bool {
        matches!(self, Blocked::Startup | Blocked::XessChosen | Blocked::Stopped)
    }
}

/// [`Blocked`] for the menu and the sentence for the log.
#[derive(Clone, Debug)]
pub(super) struct Refusal {
    pub blocked: Blocked,
    pub why: String,
}

/// The highest rate a generator runs at (2 to 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cap {
    pub most: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Live {
    /// By [`Backend`].
    pub generators: [Result<Cap, Blocked>; 2],
    /// What Auto generates with now.
    pub auto: Option<Backend>,
    /// Seen generating at the last present, and the rate ([`Observed`]).
    pub running: Option<(Backend, u32)>,
    /// The layer's upscaler is on. Its dispatch feeds every generator, so
    /// none is [`Live::ready`] without it.
    pub upscaling: bool,
}

impl Default for Live {
    fn default() -> Self {
        Live {
            generators: [Err(Blocked::NoUpscaler); 2],
            auto: None,
            running: None,
            upscaling: false,
        }
    }
}

impl Live {
    pub fn of(&self, backend: Backend) -> Result<Cap, Blocked> {
        self.generators[backend as usize]
    }

    /// Intel's swap chain presents, so XeSS is the only generator until a restart.
    pub fn xess_presents(&self) -> bool {
        self.of(Backend::Xess).is_ok()
    }

    pub fn ready(&self) -> impl Iterator<Item = Backend> + '_ {
        Backend::ALL.into_iter().filter(move |&b| self.upscaling && self.of(b).is_ok())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Xess {
    /// With the highest rate Intel's library offers on this GPU.
    Presents(u32),
    Failed,
    Idle { installed: bool },
}

/// `fsr` is the most frames it generates to one of the game's.
fn assess(fsr: Result<u32, Blocked>, xess: Xess) -> Live {
    let fsr = if matches!(xess, Xess::Presents(_)) {
        // Keep a lasting reason, which a restart would not change.
        Err(fsr.err().filter(|b| !b.restart()).unwrap_or(Blocked::XessChosen))
    } else {
        fsr.map(|most| Cap { most: most + 1 })
    };
    let xess = match xess {
        Xess::Presents(most) => Ok(Cap { most: most.min(MOST_GENERATED + 1) }),
        Xess::Failed => Err(Blocked::Unsupported("XeSS could not start in this session. The log has the details.")),
        Xess::Idle { installed: true } => Err(Blocked::Startup),
        Xess::Idle { installed: false } => Err(Blocked::NotInstalled),
    };
    let generators = [fsr, xess];
    // The order of `default_generator`, after XeSS when it presents.
    let auto = [Backend::Xess, Backend::Fsr].into_iter().find(|&b| generators[b as usize].is_ok());
    Live { generators, auto, ..Live::default() }
}

fn offered(generator: Generator) -> Result<u32, Blocked> {
    if GAVE_UP[generator.index()].get().is_some() {
        return Err(Blocked::Stopped);
    }
    match OFFERED[generator.index()].get() {
        Some(Ok(most)) => Ok(*most),
        Some(Err(refusal)) => Err(refusal.blocked),
        None => Err(Blocked::NoUpscaler),
    }
}

/// How every generator stands now.
pub fn live() -> Live {
    let xess = if crate::xefg::presents() {
        Xess::Presents(crate::xefg::most())
    } else if crate::xefg::failed() {
        Xess::Failed
    } else {
        Xess::Idle { installed: crate::xefg::installed() }
    };
    Live {
        running: OBSERVED.get(),
        upscaling: crate::dlss::on(),
        ..assess(offered(Generator::Fsr), xess)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: Xess = Xess::Idle { installed: true };

    #[test]
    fn auto_resolves_only_to_a_generator_that_can_run() {
        for (fsr, xess, auto) in [
            (Ok(1), IDLE, Some(Backend::Fsr)),
            (Err(Blocked::Stopped), IDLE, None),
            (Err(Blocked::NotInstalled), IDLE, None),
            (Ok(1), Xess::Presents(2), Some(Backend::Xess)),
            (Ok(1), Xess::Failed, Some(Backend::Fsr)),
        ] {
            let live = Live { upscaling: true, ..assess(fsr, xess) };
            assert_eq!(live.auto, auto, "{live:?}");
            assert!(live.auto.is_none_or(|b| live.of(b).is_ok()));
            assert_eq!(live.ready().count() == 0, auto.is_none());
            // Without the upscaler nothing can generate now.
            assert_eq!(Live { upscaling: false, ..live }.ready().count(), 0);
        }
    }

    #[test]
    fn xess_is_exclusive_and_loads_only_at_startup() {
        for most in [2, 4] {
            let live = assess(Ok(1), Xess::Presents(most));
            assert!(live.xess_presents());
            assert_eq!(live.of(Backend::Xess), Ok(Cap { most }));
            assert_eq!(live.of(Backend::Fsr), Err(Blocked::XessChosen));
        }
        // A restart would not bring it, so it must not be suggested.
        let none = assess(Err(Blocked::NotInstalled), Xess::Presents(2));
        assert_eq!(none.of(Backend::Fsr), Err(Blocked::NotInstalled));

        assert_eq!(assess(Ok(1), IDLE).of(Backend::Fsr), Ok(Cap { most: 2 }));
        assert_eq!(assess(Ok(1), IDLE).of(Backend::Xess), Err(Blocked::Startup));
        let missing = assess(Ok(1), Xess::Idle { installed: false });
        assert_eq!(missing.of(Backend::Xess), Err(Blocked::NotInstalled));
        assert!(!missing.xess_presents());
    }

    #[test]
    fn an_observation_keeps_the_generator_and_its_rate_together() {
        let seen = Observed::new();
        assert_eq!(seen.get(), None);
        for backend in Backend::ALL {
            for rate in 2..=4 {
                seen.shown(backend, rate);
                assert!(seen.generating());
                assert_eq!(seen.get(), Some((backend, rate)));
            }
            // One picture to each of the title's is no generation.
            seen.shown(backend, 1);
            assert!(!seen.generating());
            assert_eq!(seen.get(), None);
            seen.shown(backend, 2);
            seen.clear();
            assert!(!seen.generating());
            assert_eq!(seen.get(), None);
        }

        // Switching generators never shows one with the other's rate.
        let (xess, fsr) = ((Backend::Xess, 4), (Backend::Fsr, 2));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..20_000 {
                    seen.shown(xess.0, xess.1);
                    seen.shown(fsr.0, fsr.1);
                    seen.clear();
                }
            });
            for _ in 0..20_000 {
                let got = seen.get();
                assert!(got.is_none_or(|got| got == xess || got == fsr), "{got:?}");
            }
        });
    }

    #[test]
    fn the_settings_numbers_name_the_same_generators() {
        for (value, backend) in [(2.0, Backend::Fsr), (3.0, Backend::Xess)] {
            assert_eq!(Backend::from_setting(value), Some(backend));
            assert_eq!(backend.setting(), value);
        }
        for value in [0.0, 1.0] {
            assert_eq!(Backend::from_setting(value), None);
        }
    }
}
