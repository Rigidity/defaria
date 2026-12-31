//! Replicated machine state and exposed leaves drive client effects.
use bevy::prelude::*;
use defaria_client::particles::emitters::Emitters;

use crate::headless::{Script, run_more, settle, test_game};

#[test]
fn only_working_machines_and_exposed_leaves_emit() {
    let mut app = test_game(Script::parse("camera 40.5 122.62 41.5 0 -30\nwait 2").unwrap());
    settle(&mut app);
    let emits = |app: &App, y| {
        app.world()
            .resource::<Emitters>()
            .nearest
            .iter()
            .any(|(at, _)| *at == IVec3::new(44, y, 40))
    };
    run_more(
        &mut app,
        "fill 44 118 40 44 118 40 combustion_generator\n\
         fill 44 121 40 44 123 40 leaves\nwait 30",
    );
    assert!(!emits(&app, 118));
    assert!(emits(&app, 121));
    assert!(!emits(&app, 122));
    run_more(&mut app, "put 44 118 40 fuel 1 log[wood=oak]\nwait 40");
    assert!(emits(&app, 118));
    run_more(&mut app, "fill 44 118 40 44 121 40 air\nwait 30");
    assert!(!emits(&app, 118));
    assert!(!emits(&app, 121));
    assert!(emits(&app, 122));
}
