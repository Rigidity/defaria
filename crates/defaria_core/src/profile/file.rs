//! A recording as a file, to hand to whoever's looking for a slow frame's
//! cause: timings and counts, and the names of the engine's own systems.
//! Nothing of the world, its players or the computer. The format is in
//! `docs/world-format.md`.

use serde_json::{Value, json};

use super::history::{Frame, History};
use super::record::{Source, sources};

/// Counts to put beside the timings (how many chunks, how far they're
/// drawn), by name.
pub type Counts = Vec<(&'static str, f64)>;

/// How many of the slowest frames say where their time went.
const DETAILED: usize = 200;

/// What's kept of the last minute, as JSON.
pub fn recording(history: &History, counts: &Counts) -> String {
    let sources = sources();
    let from = [&history.frames, &history.ticks]
        .into_iter()
        .filter_map(|frames| frames.front())
        .map(|frame| frame.at)
        .min()
        .unwrap_or(0);
    let frames = |frames: &std::collections::VecDeque<Frame>| {
        let all: Vec<Value> = (frames.iter())
            .map(|frame| match frame.gpu {
                Some(gpu) => json!([since(from, frame), round(frame.ms), round(gpu)]),
                None => json!([since(from, frame), round(frame.ms)]),
            })
            .collect();
        let slowest: Vec<Value> = (History::slowest(frames, 0, DETAILED).into_iter())
            .map(|frame| detail(frame, from, &sources))
            .collect();
        json!({ "all": all, "slowest": slowest })
    };
    let ended = [&history.frames, &history.ticks]
        .into_iter()
        .filter_map(|frames| frames.back())
        .map(|frame| frame.at + (f64::from(frame.ms) * 1e6) as u64)
        .max()
        .unwrap_or(history.began);
    let mut totals: Vec<_> = (sources.iter().zip(&history.totals))
        .filter(|(_, total)| total.runs > 0)
        .collect();
    totals.sort_by_key(|(_, total)| std::cmp::Reverse(total.nanos));
    let totals: Vec<Value> = (totals.into_iter())
        .map(|(source, total)| {
            json!({
                "name": source.name,
                "of": format!("{:?}", source.lane).to_lowercase(),
                "area": source.area.name(),
                "runs": total.runs,
                "ms": round(total.nanos as f32 / 1e6),
                "worst_ms": round(total.worst as f32 / 1e6),
            })
        })
        .collect();
    let counts: serde_json::Map<String, Value> = (counts.iter())
        .map(|&(name, count)| (name.to_owned(), json!(count)))
        .collect();
    json!({
        "format": 1,
        "counts": counts,
        "frames": frames(&history.frames),
        "server_ticks": frames(&history.ticks),
        "recorded_ms": round(ended.saturating_sub(history.began) as f32 / 1e6),
        "systems": totals,
    })
    .to_string()
}

fn detail(frame: &Frame, from: u64, sources: &[std::sync::Arc<Source>]) -> Value {
    let areas: Vec<Value> = (frame.areas().into_iter())
        .map(|(area, ms)| json!([area.name(), round(ms)]))
        .collect();
    let systems: Vec<Value> = (frame.most.iter())
        .map(|&(source, ms)| json!([sources[source as usize].name, round(ms)]))
        .collect();
    json!({
        "at_ms": since(from, frame),
        "ms": round(frame.ms),
        "gpu_ms": frame.gpu.map(round),
        "areas": areas,
        "systems": systems,
    })
}

/// Milliseconds from `from` to a frame's start.
fn since(from: u64, frame: &Frame) -> f64 {
    round(((frame.at - from) as f64 / 1e6) as f32)
}

/// To the microsecond, which is as much as it's worth.
fn round(ms: f32) -> f64 {
    (f64::from(ms) * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::super::history::frame;
    use super::*;

    #[test]
    fn a_recording_has_every_frame_and_where_the_slowest_went() {
        let mut history = History::default();
        (history.frames).extend([frame(1, 5_000_000, 4.0), frame(2, 9_000_000, 40.5)]);
        history.frames[1].gpu = Some(2.25);
        history.began = 500_000;
        let text = recording(&history, &vec![("chunks", 12.0)]);
        let saved: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(saved["counts"]["chunks"], 12.0);
        assert_eq!(saved["recorded_ms"], 49.0);
        assert_eq!(
            saved["frames"]["all"],
            json!([[0.0, 4.0], [4.0, 40.5, 2.25]])
        );
        let slowest = &saved["frames"]["slowest"][0];
        assert_eq!(slowest["ms"], 40.5);
        assert_eq!(slowest["areas"], json!([["Not accounted for", 40.5]]));
        assert_eq!(saved["server_ticks"]["all"], json!([]));
    }
}
