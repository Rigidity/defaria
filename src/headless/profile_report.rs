//! The `profile` command: the frame profiler's slowest frames
//! (`defaria_core::profile`), printed, or its recording saved.

use bevy::prelude::*;

use super::script::Profile;
use defaria_client::profiler::Counted;
use defaria_core::profile::{self, Frame, History, recording};

/// How many of a frame's areas and systems are printed.
const PARTS: usize = 6;

/// Does what a frame's `profile` commands ask, of the same recording. A
/// report starts it over, so the next is of the frames after it.
pub(super) fn run_all(world: &mut World, frame: u32, asked: Vec<Profile>) {
    if asked.is_empty() {
        return;
    }
    profile::catch_up();
    let reports = (asked.iter()).any(|profile| matches!(profile, Profile::Report(_)));
    for profile in asked {
        run(world, frame, profile);
    }
    if reports {
        profile::restart();
    }
}

fn run(world: &mut World, frame: u32, profile: Profile) {
    match profile {
        Profile::Report(count) => {
            for line in report(&profile::history(), count) {
                println!("[frame {frame}] {line}");
            }
        }
        Profile::Save(path) => {
            let counts = world
                .run_system_cached(|counted: Counted| counted.counts())
                .expect("the counts");
            let text = recording(&profile::history(), &counts);
            let saved = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, text));
            match saved {
                Ok(()) => println!("[frame {frame}] profile saved to {}", path.display()),
                Err(error) => {
                    error!("profile save {}: {error}", path.display());
                    world.write_message(AppExit::error());
                }
            }
        }
    }
}

fn report(history: &History, count: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for (whose, frames) in [
        ("frames", &history.frames),
        ("server ticks", &history.ticks),
    ] {
        if frames.is_empty() {
            lines.push(format!("profile: no {whose} yet"));
            continue;
        }
        let mut times: Vec<f32> = frames.iter().map(|frame| frame.ms).collect();
        times.sort_by(f32::total_cmp);
        let at = |share: usize| times[(times.len() * share).div_ceil(1000) - 1];
        let mut line = format!(
            "profile of {} {whose}: half under {:.2} ms, 99% under {:.2}, 99.9% under {:.2}, \
             worst {:.2}",
            times.len(),
            at(500),
            at(990),
            at(999),
            at(1000),
        );
        let gpu: Vec<f32> = frames.iter().filter_map(|frame| frame.gpu).collect();
        if !gpu.is_empty() {
            line += &format!(
                "; GPU mean {:.2}, worst {:.2}",
                gpu.iter().sum::<f32>() / gpu.len() as f32,
                gpu.iter().copied().fold(0.0, f32::max)
            );
        }
        lines.push(line);
        lines.extend((History::slowest(frames, 0, count).into_iter()).flat_map(detail));
    }
    lines
}

fn detail(frame: &Frame) -> Vec<String> {
    let list = |parts: Vec<(String, f32)>| -> String {
        let parts: Vec<_> = (parts.into_iter().take(PARTS))
            .map(|(name, ms)| format!("{name} {ms:.2}"))
            .collect();
        parts.join(", ")
    };
    let areas = (frame.areas().into_iter())
        .map(|(area, ms)| (area.name().to_owned(), ms))
        .collect();
    vec![
        format!("  {:.2} ms: {}", frame.ms, list(areas)),
        format!("    {}", list(frame.systems())),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::profile::Area;

    #[test]
    fn a_report_has_the_spread_and_the_slowest() {
        let mut history = History::default();
        for at in 1..=100 {
            let ms = if at == 40 { 30.0 } else { 2.0 };
            (history.frames).push_back(Frame::told(at, None, &[(Area::Meshing, ms)]));
        }
        assert_eq!(
            report(&history, 1),
            [
                "profile of 100 frames: half under 2.00 ms, 99% under 2.00, 99.9% under 30.00, \
                 worst 30.00",
                "  30.00 ms: Terrain meshing 30.00",
                "    ",
                "profile: no server ticks yet",
            ]
        );
    }
}
