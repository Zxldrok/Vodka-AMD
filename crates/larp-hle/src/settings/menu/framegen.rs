//! What F10 says about frame generation: whether the saved choice can run in
//! this session, the rate it is held to, and what the player can do instead.

use super::*;
use larp_gpu::dlssfg::{Backend, Blocked, Cap, Live};

pub(super) const MULTIPLIER: &str = "frame_generation";
pub(super) const GENERATOR: &str = "frame_generator";

/// The two rows as saved, a step still waiting to be saved included.
#[derive(Clone, Copy, Debug)]
struct Choice {
    /// 1 is off.
    rate: u32,
    /// `None` is Auto.
    saved: Option<Backend>,
    /// The generator this session was last told to use.
    run: Option<Backend>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Report {
    /// A warning beside the label.
    pub tag: Option<String>,
    /// For the information panel, before the description.
    pub notice: Option<String>,
    /// Instead of "Now", where the choice does not apply now.
    pub applies: Option<&'static str>,
    /// The choice has nothing to run on in this session.
    pub blocked: bool,
}

impl Report {
    fn blocked(tag: &str, applies: &'static str, notice: String) -> Self {
        Report { tag: Some(tag.into()), notice: Some(notice), applies: Some(applies), blocked: true }
    }
}

pub(super) fn report(s: &State, key: &str) -> Report {
    let Some(choice) = choice(s) else { return Report::default() };
    match key {
        MULTIPLIER => multiplier(&s.menu.frame_gen, choice),
        GENERATOR => generator(&s.menu.frame_gen, choice),
        _ => Report::default(),
    }
}

/// "Generating now" and "Ready now" for the information panel.
pub(super) fn facts(s: &State, key: &str) -> Vec<(String, String)> {
    if !matches!(key, MULTIPLIER | GENERATOR) {
        return Vec::new();
    }
    let live = &s.menu.frame_gen;
    let running = live.running.map_or_else(|| "Off".into(), |(b, rate)| format!("{} {rate}x", b.name()));
    let mut ready = live.ready().map(Backend::name).collect::<Vec<_>>().join(", ");
    if ready.is_empty() {
        ready = "None".into();
    }
    vec![("Generating now".into(), running), ("Ready now".into(), ready)]
}

/// Auto with the generator it resolves to in this session.
pub(super) fn auto_label(live: &Live) -> String {
    format!("Auto ({})", live.auto.map_or("none", Backend::name))
}

/// The generator's row stands on Auto.
pub(super) fn is_auto(s: &State, opt: &Opt) -> bool {
    opt.def.key == GENERATOR && saved(s, opt).is_none()
}

fn saved(s: &State, opt: &Opt) -> Option<f64> {
    let pick = s.menu.shown_index(Item::Option(opt.def.key)).or(opt.wanted);
    opt.env.as_ref().map(|e| e.1).or_else(|| pick.map(|i| opt.def.choices[i].value))
}

fn choice(s: &State) -> Option<Choice> {
    let generator = option(s, GENERATOR)?;
    let generated = saved(s, option(s, MULTIPLIER)?).unwrap_or(0.0);
    Some(Choice {
        rate: generated as u32 + 1,
        saved: saved(s, generator).and_then(Backend::from_setting),
        run: generator.written().and_then(Backend::from_setting),
    })
}

/// The generator this session uses for `c`.
fn in_session(live: &Live, c: Choice) -> Option<Backend> {
    if live.xess_presents() {
        return Some(Backend::Xess);
    }
    match c.saved {
        // XeSS waits for the next start. Until then the one before goes on.
        Some(Backend::Xess) => c.run.or(live.auto),
        saved => saved.or(live.auto),
    }
}

fn generator(live: &Live, c: Choice) -> Report {
    let Some(backend) = c.saved else {
        if live.xess_presents() && c.run.is_some() {
            let text = "XeSS stays on until you restart the game. Auto then picks FSR.";
            return Report::blocked("Restart required", "After a restart", text.into());
        }
        return if live.auto.is_none() { none(live) } else { loaded(live, c) };
    };
    match live.of(backend) {
        Ok(_) => loaded(live, c),
        Err(why) => blocked(live, backend, why),
    }
}

/// The session has the generator. Every one of them also needs the upscaler.
fn loaded(live: &Live, c: Choice) -> Report {
    if live.upscaling {
        return limit(live, c);
    }
    Report::blocked(
        "Not running",
        "With upscaling on",
        "Turn on FSR or XeSS upscaling. Frame generation needs it.".into(),
    )
}

fn multiplier(live: &Live, c: Choice) -> Report {
    if c.rate < 2 {
        return Report::default();
    }
    let Some(backend) = in_session(live, c) else { return none(live) };
    if let Err(why) = live.of(backend) {
        return blocked(live, backend, why);
    }
    let mut report = loaded(live, c);
    if let Some(next) = c.saved.filter(|&saved| saved != backend)
        && report.notice.is_none()
    {
        let then = match live.of(next) {
            // A restart alone does not bring it, so do not promise it.
            Err(why) if !why.restart() => reason(next, why),
            _ => format!("{} then takes over.", next.name()),
        };
        report.notice = Some(format!("{} is used until you restart the game. {then}", backend.name()));
    }
    report
}

/// The rate asked for against the rate the session's generator runs at.
fn limit(live: &Live, c: Choice) -> Report {
    let Some(backend) = in_session(live, c) else { return Report::default() };
    let Ok(Cap { most }) = live.of(backend) else { return Report::default() };
    if c.rate <= most {
        return Report::default();
    }
    let why = match backend {
        Backend::Fsr => format!("FSR supports up to {most}x."),
        Backend::Xess => format!("XeSS supports up to {most}x on this GPU."),
    };
    let runs = if live.running == Some((backend, most)) { "Active" } else { "Runs" };
    Report {
        tag: Some(format!("{most}x maximum")),
        notice: Some(format!("{runs} at {most}x. {why}")),
        ..Report::default()
    }
}

/// Auto found nothing: say why for the generator this GPU would use.
fn none(live: &Live) -> Report {
    live.of(Backend::Fsr).err().map_or_else(Report::default, |why| blocked(live, Backend::Fsr, why))
}

/// Why `backend` cannot run, and the remedy.
fn reason(backend: Backend, why: Blocked) -> String {
    let name = backend.name();
    match why {
        Blocked::Startup => format!("{name} loads only when the game starts. Restart the game to use it."),
        Blocked::XessChosen => format!("XeSS was chosen when the game started. Restart the game to use {name}."),
        Blocked::NotInstalled => {
            format!("{name} frame generation is not installed. Install it under System in the launcher, then restart the game.")
        }
        Blocked::Stopped => format!("{name} stopped after repeated errors. Restart the game to try it again."),
        Blocked::NoUpscaler => "Turn on FSR or XeSS upscaling, then restart the game.".into(),
        Blocked::GameBuild => "Frame generation does not support this game build.".into(),
        Blocked::Unsupported(advice) => advice.into(),
    }
}

fn blocked(live: &Live, backend: Backend, why: Blocked) -> Report {
    let tag = match why {
        Blocked::NotInstalled => "Not installed",
        _ if why.restart() => "Restart required",
        _ => "Unavailable",
    };
    let applies = if why.restart() { "After a restart" } else { "Not in this session" };
    // What still works without leaving the game.
    let instead = match live.running {
        // Only a switch to or from XeSS leaves the generator before it on.
        Some((running, _)) if running != backend && [running, backend].contains(&Backend::Xess) => format!(" Until then, {} keeps running.", running.name()),
        _ => live.ready().find(|&b| b != backend)
            .map_or_else(String::new, |b| format!(" To use frame generation now, pick {}.", b.name())),
    };
    Report::blocked(tag, applies, reason(backend, why) + &instead)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: Cap = Cap { most: 2 };

    fn session(fsr: Result<Cap, Blocked>, xess: Result<Cap, Blocked>) -> Live {
        let generators = [fsr, xess];
        let auto = [Backend::Xess, Backend::Fsr].into_iter()
            .find(|&b| generators[b as usize].is_ok());
        Live { generators, auto, upscaling: true, ..Live::default() }
    }

    fn pick(rate: u32, saved: Option<Backend>) -> Choice {
        Choice { rate, saved, run: saved }
    }

    #[test]
    fn every_reason_names_a_remedy_and_never_applies_now() {
        for (why, tag, part) in [
            (Blocked::Startup, "Restart required", "Restart the game"),
            (Blocked::XessChosen, "Restart required", "XeSS was chosen"),
            (Blocked::Stopped, "Restart required", "errors"),
            (Blocked::NotInstalled, "Not installed", "Install it"),
            (Blocked::NoUpscaler, "Unavailable", "upscaling"),
            (Blocked::GameBuild, "Unavailable", "game build"),
            (Blocked::Unsupported("Update the driver."), "Unavailable", "Update the driver."),
        ] {
            let live = session(Err(why), Err(Blocked::NotInstalled));
            assert_eq!(auto_label(&live), "Auto (none)");
            // Auto explains FSR, the one a Radeon would use.
            for saved in [Some(Backend::Fsr), None] {
                for report in [multiplier(&live, pick(2, saved)), generator(&live, pick(2, saved))] {
                    assert!(report.blocked);
                    assert_eq!(report.tag.as_deref(), Some(tag));
                    let notice = report.notice.unwrap();
                    assert!(notice.contains(part) && !notice.contains("pick"), "{notice}");
                    assert_ne!(report.applies, None);
                    assert_eq!(report.applies == Some("After a restart"), why.restart());
                }
            }
        }
    }

    #[test]
    fn a_rate_above_the_cap_says_what_really_runs() {
        let live = session(Ok(TWO), Err(Blocked::Startup));
        for rate in 2..=4 {
            for (running, says) in [(None, "Runs at 2x."), (Some((Backend::Fsr, 2)), "Active at 2x.")] {
                let live = Live { running, ..live.clone() };
                let report = multiplier(&live, pick(rate, Some(Backend::Fsr)));
                assert_eq!(report.tag.as_deref(), (rate > 2).then_some("2x maximum"));
                assert_eq!((report.blocked, report.applies), (false, None));
                if let Some(notice) = &report.notice {
                    assert!(notice.starts_with(says) && notice.contains("FSR supports up to 2x"), "{notice}");
                }
                assert_eq!(generator(&live, pick(rate, Some(Backend::Fsr))), report);
            }
        }
    }

    #[test]
    fn xess_waits_for_a_start_while_the_generator_before_goes_on() {
        let live = Live { running: Some((Backend::Fsr, 2)), ..session(Ok(TWO), Err(Blocked::Startup)) };
        let c = Choice { rate: 2, saved: Some(Backend::Xess), run: Some(Backend::Fsr) };
        let row = generator(&live, c);
        assert_eq!(row.tag.as_deref(), Some("Restart required"));
        assert!(row.notice.unwrap().ends_with("Until then, FSR keeps running."));
        let rate = multiplier(&live, c);
        assert_eq!((rate.tag, rate.blocked), (None, false));
        assert_eq!(rate.notice.unwrap(), "FSR is used until you restart the game. XeSS then takes over.");

        // And the other way round, also back to Auto.
        let live = session(Err(Blocked::XessChosen), Ok(TWO));
        assert_eq!(auto_label(&live), "Auto (XeSS)");
        for saved in [Some(Backend::Fsr), None] {
            let c = Choice { rate: 2, saved, run: Some(Backend::Xess) };
            assert_eq!(generator(&live, c).tag.as_deref(), Some("Restart required"));
            assert!(!multiplier(&live, c).blocked);
        }
        assert_eq!(generator(&live, pick(2, Some(Backend::Xess))), Report::default());
    }

    #[test]
    fn xess_that_is_not_installed_is_never_promised_for_the_next_start() {
        for (why, part) in [
            (Blocked::NotInstalled, "XeSS frame generation is not installed. Install it"),
            (Blocked::Unsupported("XeSS could not start."), "XeSS could not start."),
        ] {
            let live = session(Ok(TWO), Err(why));
            let c = Choice { rate: 2, saved: Some(Backend::Xess), run: Some(Backend::Fsr) };
            let notice = multiplier(&live, c).notice.unwrap();
            assert!(notice.starts_with("FSR is used until you restart the game.") && notice.contains(part), "{notice}");
            assert!(!notice.contains("takes over"), "{notice}");
        }
        let live = session(Err(Blocked::XessChosen), Ok(TWO));
        let c = Choice { rate: 2, saved: Some(Backend::Fsr), run: Some(Backend::Xess) };
        assert!(multiplier(&live, c).notice.unwrap().contains("FSR then takes over"));
    }

    #[test]
    fn xess_started_at_2x_shows_its_maximum_when_a_higher_rate_is_picked() {
        let live = session(Err(Blocked::XessChosen), Ok(TWO));
        for rate in 2..=4 {
            let report = multiplier(&live, pick(rate, Some(Backend::Xess)));
            assert_eq!(report.tag.as_deref(), (rate > 2).then_some("2x maximum"));
        }
    }

    #[test]
    fn no_row_applies_now_without_an_upscaler() {
        let live = Live { upscaling: false, ..session(Ok(TWO), Err(Blocked::Startup)) };
        for saved in [None, Some(Backend::Fsr)] {
            for report in [multiplier(&live, pick(2, saved)), generator(&live, pick(2, saved))] {
                assert!(report.blocked && report.notice.unwrap().contains("upscaling"));
                assert_eq!((report.tag.as_deref(), report.applies), (Some("Not running"), Some("With upscaling on")));
            }
        }
        assert_eq!(live.ready().count(), 0);
        // A generator that is not loaded gives its own reason, and no other
        // one is offered as working now.
        let xess = generator(&live, Choice { rate: 2, saved: Some(Backend::Xess), run: Some(Backend::Fsr) });
        assert_eq!(xess.applies, Some("After a restart"));
        assert!(!xess.notice.unwrap().contains("pick"));
        assert_eq!(multiplier(&live, pick(1, None)), Report::default());
    }
}
