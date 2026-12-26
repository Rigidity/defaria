//! The frame profiler through the whole game. What it records is the
//! process's, and every other game in the process turns it off, so each of
//! these has a process to itself.

use bevy::prelude::*;
use defaria_client::profiler::ProfilerPanel;
use defaria_core::profile::{self, Area, Frame, Lane};
use serde_json::Value;

use crate::headless::{Script, run_more, test_game};

/// Runs `test`, the test called `name` here, in a process of its own: this
/// one again, told to run only it.
fn alone(name: &str, test: impl FnOnce()) {
    const ALONE: &str = "DEFARIA_TEST_ALONE";
    if std::env::var_os(ALONE).is_some() {
        return test();
    }
    let path = format!("headless::tests::profiler::{name}");
    let ran = std::process::Command::new(std::env::current_exe().unwrap())
        .args([&path, "--exact", "--nocapture"])
        .env(ALONE, "1")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&ran.stdout);
    let errors = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}\n{errors}");
    assert!(said.contains("1 passed"), "no test {path}: {said}");
}

fn took(frame: &Frame, area: Area) -> bool {
    frame.areas().iter().any(|&(of, _)| of == area)
}

/// What the panel says, its texts in order.
fn panel(app: &mut App) -> Vec<String> {
    let world = app.world_mut();
    let mut panels = world.query_filtered::<Entity, With<ProfilerPanel>>();
    let Ok(panel) = panels.single(world) else {
        return Vec::new();
    };
    let mut parts = world.query::<(Option<&Text>, Option<&Children>, &Node)>();
    let mut said = Vec::new();
    let mut left = vec![panel];
    while let Some(part) = left.pop() {
        let (text, children, node) = parts.get(world, part).unwrap();
        if node.display == Display::None {
            continue;
        }
        said.extend(text.map(|text| text.0.clone()));
        left.extend(children.into_iter().flat_map(|c| c.iter().rev()));
    }
    said
}

/// F9 shows the panel and records the game's own frames and the server's,
/// each with where its time went, and stops them; the recording has no
/// path in it.
#[test]
fn f9_records_frames_and_the_servers_ticks() {
    alone("f9_records_frames_and_the_servers_ticks", || {
        let mut app = test_game(Script::parse("mods test-mods\nwait 2\n").unwrap());
        run_more(&mut app, "wait 2");
        assert!(!profile::is_on());
        assert!(panel(&mut app).is_empty());
        run_more(
            &mut app,
            "hold F9 1\nfill 40 60 90 44 64 94 stone\nwait 30\n",
        );
        assert!(profile::is_on());
        profile::catch_up();
        let history = profile::history().clone();
        assert!(history.frames.len() >= 25, "{}", history.frames.len());
        assert!(history.ticks.len() >= 25, "{}", history.ticks.len());
        for frame in history.frames.iter().chain(&history.ticks) {
            let whole: f32 = frame.areas().iter().map(|(_, ms)| ms).sum();
            assert!((whole - frame.ms).abs() < 0.05, "{frame:?}");
        }
        // Stepped with the client's frames here, the server's are part of
        // them, and nothing of it is the game's thread helping out.
        let some = |area| history.frames.iter().any(|frame| took(frame, area));
        assert!(some(Area::Server) && some(Area::Interface));
        assert!(!some(Area::Borrowed));
        assert!(history.ticks.iter().any(|f| took(f, Area::Messages)));
        let saved = profile::recording(&history, &Vec::new());
        let path = saved.split('"').find(|word| word.contains('/'));
        assert_eq!(path, None);
        // Work given to other threads is in it.
        assert!(saved.contains("meshing a changed chunk"));

        // Long enough that the words are written again.
        std::thread::sleep(std::time::Duration::from_millis(600));
        run_more(&mut app, "wait 2\n");
        let said = panel(&mut app);
        let number = |text: &str| text.ends_with(" ms") && text.contains(|c: char| c.is_numeric());
        let usually: Vec<_> = (said.iter()).filter(|t| t.starts_with("Usually")).collect();
        assert_eq!(usually.len(), 2, "{said:?}");
        assert!(
            said.iter().filter(|text| number(text)).count() >= 4,
            "{said:?}"
        );
        assert!(said.iter().any(|text| text.ends_with(" s ago")), "{said:?}");
        let mut graphs = app
            .world_mut()
            .query_filtered::<&ImageNode, With<defaria_client::profiler::Graph>>();
        let images = app.world().resource::<Assets<Image>>();
        let drawn = |node: &ImageNode| {
            let pixels = images.get(&node.image).unwrap().data.as_ref().unwrap();
            // Its bottom row, which only a frame's column reaches.
            let row = &pixels[pixels.len() - 4 * defaria_client::profiler::COLUMNS..];
            row.chunks(4).any(|pixel| pixel[3] > 0)
        };
        let graphs: Vec<bool> = graphs.iter(app.world()).map(drawn).collect();
        assert_eq!(graphs, [true, true]);

        run_more(&mut app, "hold F9 1\nwait 2\n");
        assert!(!profile::is_on());
        assert!(panel(&mut app).is_empty());
    });
}

/// Systems a plugin adds as it finishes are timed too, and the render
/// world's.
#[test]
fn every_plugins_systems_are_timed() {
    use bevy::{app::SubApp, render::RenderApp};
    fn added_late() {}
    fn draws() {}
    struct Late;
    impl Plugin for Late {
        fn build(&self, _: &mut App) {}
        fn finish(&self, app: &mut App) {
            app.add_systems(Update, added_late);
        }
    }
    let mut app = App::new();
    let mut render = SubApp::new();
    render.add_systems(bevy::render::Render, draws);
    app.insert_sub_app(RenderApp, render);
    app.add_plugins((Late, crate::TimeSystemsPlugin));
    app.finish();
    let lane = |name: &str| {
        let timed = profile::timed();
        (timed.into_iter()).find_map(|(system, lane)| system.ends_with(name).then_some(lane))
    };
    assert_eq!(lane("::added_late"), Some(Lane::Game));
    assert_eq!(lane("::draws"), Some(Lane::Render));
}

/// `profile` records without the panel; one that saves on the same frame as
/// a report has what it reported, and one later what came after it.
#[test]
fn the_profile_command_reports_and_saves() {
    alone("the_profile_command_reports_and_saves", || {
        let folder = defaria_core::testing::temp_folder("profile-command");
        let path = |name: &str| folder.join(name).display().to_string();
        let script = format!(
            "mods test-mods\nwait 20\nprofile 2\nprofile save {}\nwait 5\nprofile save {}\n",
            path("all.json"),
            path("after.json")
        );
        let mut app = test_game(Script::parse(&script).unwrap());
        run_more(&mut app, "wait 2");
        assert!(panel(&mut app).is_empty());
        let frames = |name: &str, whose: &str| -> usize {
            let text = std::fs::read_to_string(folder.join(name)).unwrap();
            let saved: Value = serde_json::from_str(&text).unwrap();
            saved[whose]["all"].as_array().unwrap().len()
        };
        for whose in ["frames", "server_ticks"] {
            let (all, after) = (frames("all.json", whose), frames("after.json", whose));
            assert!(all >= 15, "{whose}: {all}");
            assert!((1..=6).contains(&after), "{whose}: {after}");
        }
    });
}
