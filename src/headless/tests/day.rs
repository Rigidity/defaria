//! Days and nights in the game: the server's time reaching the client's
//! sky, and the `time` command moving it.

use bevy::prelude::*;
use defaria_client::sky::SkyClock;
use defaria_core::{day::WorldTime, light::SkyLight};

fn srgb(color: Color) -> [u8; 3] {
    let [r, g, b, _] = color.to_srgba().to_u8_array();
    [r, g, b]
}

/// The sky's color and sky light's, on the client.
fn sky(app: &App) -> ([u8; 3], [u8; 3]) {
    (
        srgb(app.world().resource::<ClearColor>().0),
        srgb(app.world().resource::<SkyLight>().0),
    )
}

/// The client hears the server's time and counts along with it; setting
/// the time to midnight turns its sky to the test planet's night, and
/// noon brings the day back.
#[test]
fn the_time_of_day_colors_the_sky() {
    let mut app = crate::headless::test_game(crate::headless::Script::parse("settle\n").unwrap());
    crate::headless::settle(&mut app);
    crate::headless::run_more(&mut app, "wait 30\n");
    let server = crate::headless::server_world(&app)
        .resource::<WorldTime>()
        .ticks;
    let client = *app.world().resource::<SkyClock>();
    assert!(client.heard.is_some(), "the server said the time");
    assert!(
        (client.ticks - server as f64).abs() <= 25.0,
        "the client keeps up: {client:?} against {server}"
    );
    // A new world starts at noon: the sky as it always was.
    assert_eq!(sky(&app), ([0x87, 0xbf, 0xf2], [255; 3]));

    crate::headless::run_more(&mut app, "time set midnight\nwait 2\n");
    let ticks = crate::headless::server_world(&app)
        .resource::<WorldTime>()
        .ticks;
    assert!(ticks > server, "the time only goes forward");
    assert!(ticks % (1200 * 20) < 10, "midnight: {ticks}");
    assert_eq!(sky(&app), ([0x0a, 0x0f, 0x24], [0x50, 0x5a, 0x78]));

    crate::headless::run_more(&mut app, "time set noon\nwait 2\n");
    assert_eq!(sky(&app), ([0x87, 0xbf, 0xf2], [255; 3]));
}
