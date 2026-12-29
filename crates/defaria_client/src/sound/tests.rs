//! Sounds: which play for what the server shows of blocks, and footsteps.
//! There's no audio in tests, so they read the [`SoundLog`].

use std::time::Duration;

use bevy::state::app::StatesPlugin;

use super::*;
use crate::settings::SettingsPlugin;
use defaria_core::effect::SoundAt;
use defaria_core::{
    content::{block, fixture},
    effect::BlockEffect,
    testing::{chunk_app, insert_chunk},
};

/// Sounds over a chunk of stone at the origin (y 0 to 15), air above.
fn app() -> App {
    let mut app = chunk_app(fixture().clone(), Duration::from_millis(50));
    app.add_plugins(StatesPlugin)
        .init_state::<GameState>()
        .add_message::<FromServer>()
        .add_plugins((SettingsPlugin, SoundPlugin));
    insert_chunk(&mut app, IVec3::ZERO, Chunk::filled(block("stone")));
    insert_chunk(&mut app, IVec3::Y, Chunk::default());
    app.update();
    app
}

fn log(app: &App) -> BTreeMap<String, usize> {
    app.world().resource::<SoundLog>().total().clone()
}

fn show(app: &mut App, state: BlockState, kind: BlockEffectKind) {
    app.world_mut()
        .write_message(FromServer(ServerMessage::BlockEffect(BlockEffect {
            pos: IVec3::new(3, 15, 3),
            state,
            kind,
        })));
    app.update();
}

/// Until the next hit on the same block is heard.
fn wait_a_hit(app: &mut App) {
    for _ in 0..3 {
        app.update();
    }
}

/// A drill's hits come quicker than their sounds: at most one each
/// [`HIT_GAP`].
#[test]
fn quick_hits_dont_all_sound() {
    let mut app = app();
    for _ in 0..20 {
        show(&mut app, block("stone"), BlockEffectKind::Hit);
    }
    // One every three frames of 0.05 s.
    let heard = app.world().resource::<SoundLog>().count("fixture:stone");
    assert_eq!(heard, 7);
}

/// Each thing the server shows happening to a block plays its sound:
/// the block's own (glass's break), or its material's (stone's).
#[test]
fn block_effects_play_the_blocks_sounds() {
    let mut app = app();
    show(&mut app, block("stone"), BlockEffectKind::Broken);
    show(&mut app, block("stone"), BlockEffectKind::Hit);
    wait_a_hit(&mut app);
    show(&mut app, block("stone"), BlockEffectKind::Hit);
    assert_eq!(log(&app), BTreeMap::from([("fixture:stone".into(), 3)]));
    show(&mut app, block("glass"), BlockEffectKind::Broken);
    show(&mut app, block("glass"), BlockEffectKind::Placed);
    assert_eq!(app.world().resource::<SoundLog>().count("fixture:glass"), 1);
    assert_eq!(app.world().resource::<SoundLog>().count("fixture:stone"), 4);
    // A hit that does nothing sounds the same whatever it's on.
    wait_a_hit(&mut app);
    show(&mut app, block("glass"), BlockEffectKind::Blocked);
    wait_a_hit(&mut app);
    show(&mut app, block("tuft"), BlockEffectKind::Blocked);
    let sounds = app.world().resource::<SoundLog>();
    assert_eq!(sounds.count("fixture:blocked"), 2);
    assert_eq!(sounds.count("fixture:glass"), 1);
    // A block with no sounds plays nothing.
    let before = log(&app);
    show(&mut app, block("tuft"), BlockEffectKind::Broken);
    assert_eq!(log(&app), before);
}

/// Spawns a walker with its feet at `feet`, a player if `flying` is
/// given (flying or not).
fn walker(app: &mut App, feet: Vec3, flying: Option<bool>) -> Entity {
    let mut entity = app
        .world_mut()
        .spawn((Transform::from_translation(feet), Strides::default()));
    if let Some(flying) = flying {
        entity.insert(Player {
            flying,
            ..default()
        });
    }
    entity.id()
}

/// Moves `walker` by `step` a frame for `frames` frames.
fn walk(app: &mut App, walker: Entity, step: Vec3, frames: usize) {
    for _ in 0..frames {
        app.world_mut()
            .get_mut::<Transform>(walker)
            .unwrap()
            .translation += step;
        app.update();
    }
}

fn steps(app: &App) -> usize {
    app.world().resource::<SoundLog>().count("fixture:stone")
}

/// Walking on stone steps every stride, sounding like stone; standing
/// still, nothing.
#[test]
fn walking_steps_every_stride() {
    let mut app = app();
    let feet = Vec3::new(2.5, 16.0, 2.5);
    let player = walker(&mut app, feet, Some(false));
    app.update();
    walk(&mut app, player, Vec3::ZERO, 10);
    assert_eq!(steps(&app), 0);
    // 40 frames of a tenth: four blocks, two strides.
    walk(&mut app, player, Vec3::X * 0.1, 40);
    assert_eq!(steps(&app), 2);
}

/// No footsteps in the air (over air, or flying over the ground), nor
/// for a jump to somewhere else.
#[test]
fn no_steps_off_the_ground() {
    let mut app = app();
    let high = walker(&mut app, Vec3::new(2.5, 20.0, 2.5), None);
    let flying = walker(&mut app, Vec3::new(8.5, 16.0, 2.5), Some(true));
    app.update();
    walk(&mut app, high, Vec3::X * 0.1, 40);
    walk(&mut app, flying, Vec3::X * 0.1, 40);
    assert_eq!(steps(&app), 0);
    let jumper = walker(&mut app, Vec3::new(2.5, 16.0, 8.5), None);
    app.update();
    walk(&mut app, jumper, Vec3::X * 5.0, 2);
    assert_eq!(steps(&app), 0);
}

/// Other players' replicas step too, from their feet as their drawn pose
/// says, wherever their figure is drawn; swimming flat, they don't.
#[test]
fn other_players_step() {
    use crate::replication::DrawnPose;
    use defaria_core::replication::Pose;
    let mut app = app();
    let spawn = |app: &mut App, x: f64, swimming: bool| {
        let feet = bevy::math::DVec3::new(x, 16.0, 2.5);
        app.world_mut()
            .spawn((
                Replica {
                    id: 7,
                    kind: Kind::Player,
                },
                DrawnPose(Pose {
                    feet,
                    look: default(),
                    crouched: false,
                    extension: 0,
                    swimming,
                }),
                Transform::from_translation(feet.as_vec3() + Vec3::Y * 0.9),
            ))
            .id()
    };
    let replica = spawn(&mut app, 2.5, false);
    let swimmer = spawn(&mut app, 8.5, true);
    app.update();
    assert!(app.world().get::<Strides>(replica).is_some());
    for _ in 0..20 {
        for entity in [replica, swimmer] {
            app.world_mut()
                .get_mut::<DrawnPose>(entity)
                .unwrap()
                .0
                .feet
                .z += 0.1;
        }
        app.update();
    }
    assert_eq!(steps(&app), 1, "the walker, not the swimmer");
}

/// The headless `sounds` report: what played since the last, and the
/// total.
#[test]
fn the_log_reports_what_played_since_last() {
    let mut log = SoundLog::default();
    assert_eq!(log.report(), "none (0 since the start)");
    log.note("fixture:stone");
    log.note("fixture:stone");
    log.note("fixture:wood");
    assert_eq!(
        log.report(),
        "fixture:stone 2, fixture:wood 1 (3, 3 since the start)"
    );
    log.note("fixture:wood");
    assert_eq!(log.report(), "fixture:wood 1 (1, 4 since the start)");
    assert_eq!(log.report(), "none (4 since the start)");
}

/// The distance counts in the air too, and the step falls on landing:
/// a stride up while in the air steps as it lands, once however far it
/// went.
#[test]
fn a_hop_steps_as_it_lands() {
    let mut app = app();
    let player = walker(&mut app, Vec3::new(2.5, 16.0, 2.5), Some(false));
    app.update();
    walk(&mut app, player, Vec3::X * 0.1, 17);
    assert_eq!(steps(&app), 0);
    // Up in the air and across: past a stride, but no ground to step on.
    walk(&mut app, player, Vec3::new(0.2, 2.0, 0.0), 1);
    walk(&mut app, player, Vec3::X * 1.0, 3);
    assert_eq!(steps(&app), 0);
    // Landing steps, once.
    walk(&mut app, player, Vec3::new(0.0, -2.0, 0.0), 1);
    assert_eq!(steps(&app), 1);
    walk(&mut app, player, Vec3::ZERO, 3);
    assert_eq!(steps(&app), 1);
}

/// What the feet stand on: under their middle, or under a corner of
/// them, hanging over an edge or half way up a step; a block with nothing
/// to stand on (a plant) doesn't count; in a voxel of two halves, the
/// upper's sound.
#[test]
fn the_ground_is_under_any_part_of_the_feet() {
    let content = fixture();
    let stone = block("stone");
    let step = content.sound("fixture:stone");
    let only = |at: IVec3, state: BlockState| {
        move |pos: IVec3| {
            Some(VoxelBlock::One(if pos == at {
                state
            } else {
                BlockState::AIR
            }))
        }
    };
    // Right over it.
    assert_eq!(
        ground_under(content, Vec3::new(0.5, 1.0, 0.5), only(IVec3::ZERO, stone)),
        Some(step)
    );
    // The middle over air, a corner over the stone.
    assert_eq!(
        ground_under(content, Vec3::new(1.2, 1.0, 0.5), only(IVec3::ZERO, stone)),
        Some(step)
    );
    assert_eq!(
        ground_under(content, Vec3::new(1.5, 1.0, 0.5), only(IVec3::ZERO, stone)),
        None
    );
    // A plant, which nothing stands on.
    assert_eq!(
        ground_under(
            content,
            Vec3::new(0.5, 1.0, 0.5),
            only(IVec3::ZERO, block("tuft"))
        ),
        None
    );
    // A voxel of two halves: the upper half's step.
    let halves = |_: IVec3| {
        Some(VoxelBlock::Halves([
            defaria_core::content::slab("slab(stone)", "bottom"),
            defaria_core::content::slab("slab(planks)", "top"),
        ]))
    };
    assert_eq!(
        ground_under(content, Vec3::new(0.5, 1.0, 0.5), halves),
        Some(content.sound("fixture:wood"))
    );
}

/// Where sounds play: what plays, and how, once there's audio to play
/// it on (no audio device: only Bevy's assets for it).
mod playing {
    use super::*;
    use defaria_core::testing::test_content;

    const BYTES: &str = "OggS in memory";

    fn app() -> App {
        let content = test_content(&[
            ("sounds/ring.ogg", BYTES),
            (
                "sounds/ring.json5",
                r#"{ files: ["ring"], volume: 0.5, pitch: 0.2 }"#,
            ),
            ("sounds/hush.json5", r#"{ files: [] }"#),
            ("sounds/pop.json5", r#"{ files: ["ring"], gap: 0.12 }"#),
            ("sounds/broken.ogg", "OggS but nothing after"),
            ("sounds/broken.json5", r#"{ files: ["broken"] }"#),
        ]);
        let mut app = chunk_app(content, Duration::from_millis(50));
        app.add_plugins((StatesPlugin, AssetPlugin::default()))
            .init_asset::<AudioSource>()
            .init_resource::<GlobalVolume>()
            .init_state::<GameState>()
            .add_message::<FromServer>()
            .add_plugins((SettingsPlugin, SoundPlugin))
            // There's no real audio here: what's said to be good is.
            .insert_resource(DecodeCheck(|bytes| bytes == BYTES.as_bytes()));
        // The listener, at the origin.
        app.world_mut()
            .spawn((SpatialListener::new(0.3), GlobalTransform::IDENTITY));
        app.update();
        app
    }

    fn play(app: &mut App, id: &str, at: Vec3) {
        let sound = app.world().resource::<Content>().sound(id).unwrap();
        app.world_mut().write_message(PlaySound {
            sound,
            at: Some(at.as_dvec3()),
        });
        app.update();
    }

    fn players(app: &mut App) -> Vec<(Handle<AudioSource>, PlaybackSettings, Vec3)> {
        let mut query = app
            .world_mut()
            .query::<(&AudioPlayer, &PlaybackSettings, &Transform)>();
        query
            .iter(app.world())
            .map(|(player, settings, transform)| {
                (player.0.clone(), *settings, transform.translation)
            })
            .collect()
    }

    #[test]
    fn a_spatial_sound_stays_put_as_the_view_recenters() {
        use defaria_core::player::{DrawnFeet, LocalPlayer};
        let mut app = app();
        app.add_plugins(crate::origin::OriginPlugin);
        let start = bevy::math::DVec3::X * 9_999_744.0;
        let player = app
            .world_mut()
            .spawn((LocalPlayer, DrawnFeet(start), Transform::default()))
            .id();
        app.update();
        let sound = app
            .world()
            .resource::<Content>()
            .sound("test:ring")
            .unwrap();
        app.world_mut().write_message(PlaySound {
            sound,
            at: Some(start + bevy::math::DVec3::X * 1.125),
        });
        app.update();
        assert_eq!(players(&mut app)[0].2, Vec3::X * 1.125);
        app.world_mut().get_mut::<DrawnFeet>(player).unwrap().0.x += 128.0;
        app.update();
        assert_eq!(players(&mut app)[0].2, Vec3::X * (1.125 - 128.0));
    }

    /// A sound plays where it happens, spatial and fading with distance,
    /// at its volume and a pitch within its range, from its file's bytes
    /// in memory (a server's mod).
    #[test]
    fn a_sound_plays_where_it_happens() {
        let mut app = app();
        let at = Vec3::new(3.0, 1.0, -2.0);
        play(&mut app, "test:ring", at);
        let playing = players(&mut app);
        assert_eq!(playing.len(), 1);
        let (handle, settings, position) = &playing[0];
        assert_eq!(*position, at);
        assert!(settings.spatial);
        assert_eq!(
            settings.spatial_scale.map(|scale| scale.0),
            Some(Vec3::splat(SPATIAL_SCALE))
        );
        assert_eq!(settings.volume, Volume::Linear(0.5));
        assert!((0.8..=1.2).contains(&settings.speed), "{}", settings.speed);
        let source = app
            .world()
            .resource::<Assets<AudioSource>>()
            .get(handle)
            .unwrap();
        assert_eq!(&source.bytes[..], BYTES.as_bytes());
        // Played again, the same audio.
        play(&mut app, "test:ring", at);
        let again = players(&mut app);
        assert!(again.iter().all(|(h, _, _)| h == handle));
    }

    /// A sound with no place (a click) plays as it is, not spatial, even
    /// with no listener anywhere (the main menu), and isn't despawned on
    /// leaving a world.
    #[test]
    fn a_sound_with_no_place_plays_as_it_is() {
        let mut app = app();
        let listeners: Vec<Entity> = app
            .world_mut()
            .query_filtered::<Entity, With<SpatialListener>>()
            .iter(app.world())
            .collect();
        for listener in listeners {
            app.world_mut().despawn(listener);
        }
        let sound = app
            .world()
            .resource::<Content>()
            .sound("test:ring")
            .unwrap();
        app.world_mut().write_message(PlaySound { sound, at: None });
        app.update();
        let mut query = app.world_mut().query::<(
            &PlaybackSettings,
            Has<Transform>,
            Has<DespawnOnExit<GameState>>,
        )>();
        let playing: Vec<_> = query
            .iter(app.world())
            .map(|(s, t, d)| (*s, t, d))
            .collect();
        assert_eq!(playing.len(), 1);
        let (settings, placed, despawns) = playing[0];
        assert!(!settings.spatial && !placed && !despawns);
        assert_eq!(settings.volume, Volume::Linear(0.5));
    }

    /// What the server says was heard plays: for the engine's own events,
    /// the sound that `plays` it, the test mod's for a pickup (over the
    /// fixture's, loaded first) and the fixture's for eating. One that
    /// isn't there plays nothing.
    #[test]
    fn sounds_from_the_server_play() {
        let content = test_content(&[
            ("sounds/ring.ogg", BYTES),
            (
                "sounds/ring.json5",
                r#"{ files: ["ring"], plays: ["pickup"] }"#,
            ),
        ]);
        let game = |event| SoundAt::game(&content, event, bevy::math::DVec3::ONE).unwrap();
        let nowhere = SoundAt {
            at: bevy::math::DVec3::ONE,
            sound: content.sounds.len() as u32,
        };
        let heard = [game(GameSound::Pickup), game(GameSound::Eat), nowhere];
        let mut app = chunk_app(content, Duration::from_millis(50));
        app.add_plugins(StatesPlugin)
            .init_state::<GameState>()
            .add_message::<FromServer>()
            .add_plugins((SettingsPlugin, SoundPlugin));
        app.update();
        for sound in heard {
            app.world_mut()
                .write_message(FromServer(ServerMessage::Sound(sound)));
        }
        app.update();
        let log = app.world().resource::<SoundLog>().total().clone();
        let expected = [("fixture:eat".to_string(), 1), ("test:ring".to_string(), 1)];
        assert_eq!(log, BTreeMap::from(expected));
    }

    /// A sound with a gap plays once for many at once, and again once the
    /// gap's gone by; those left out don't count. One too far off to hear
    /// doesn't keep a near one quiet, and other sounds aren't held up.
    #[test]
    fn a_sound_with_a_gap_doesnt_pile_up() {
        let mut app = app();
        let pop = app.world().resource::<Content>().sound("test:pop").unwrap();
        let far = Vec3::X * (HEARD_WITHIN + 1.0);
        for at in [far, Vec3::ZERO, Vec3::X, Vec3::Y] {
            app.world_mut().write_message(PlaySound {
                sound: pop,
                at: Some(at.as_dvec3()),
            });
        }
        app.update();
        let count = |app: &App| app.world().resource::<SoundLog>().count("test:pop");
        assert_eq!((players(&mut app).len(), count(&app)), (1, 2));
        // 50 and 100 ms later is too soon; 150 isn't.
        play(&mut app, "test:pop", Vec3::ZERO);
        play(&mut app, "test:pop", Vec3::ZERO);
        assert_eq!(players(&mut app).len(), 1);
        play(&mut app, "test:ring", Vec3::ZERO);
        assert_eq!(players(&mut app).len(), 2);
        play(&mut app, "test:pop", Vec3::ZERO);
        assert_eq!((players(&mut app).len(), count(&app)), (3, 3));
    }

    /// A faint one in the distance doesn't keep one beside the player
    /// quiet, but one a little nearer than the last is left out.
    #[test]
    fn a_near_sound_plays_over_a_far_ones_gap() {
        let mut app = app();
        for (distance, playing) in [(40.0, 1), (30.0, 1), (3.0, 2), (0.0, 2), (40.0, 2)] {
            play(&mut app, "test:pop", Vec3::X * distance);
            assert_eq!(players(&mut app).len(), playing, "{distance} off");
            app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                Duration::ZERO,
            ));
        }
    }

    /// A sound with no files, or too far off to hear, plays nothing, but
    /// counts.
    #[test]
    fn silent_and_distant_sounds_only_count() {
        let mut app = app();
        play(&mut app, "test:hush", Vec3::ZERO);
        play(&mut app, "test:ring", Vec3::X * (HEARD_WITHIN + 1.0));
        assert!(players(&mut app).is_empty());
        let log = app.world().resource::<SoundLog>();
        assert_eq!((log.count("test:hush"), log.count("test:ring")), (1, 1));
    }

    /// A file that doesn't decode never plays (Bevy's decoder would
    /// panic on it), though the sound counts.
    #[test]
    fn a_file_that_doesnt_decode_never_plays() {
        let mut app = app();
        play(&mut app, "test:broken", Vec3::ZERO);
        play(&mut app, "test:broken", Vec3::ZERO);
        assert!(players(&mut app).is_empty());
        assert_eq!(app.world().resource::<SoundLog>().count("test:broken"), 2);
    }

    /// The real check: bytes that start like Ogg but aren't audio don't
    /// decode.
    #[test]
    fn garbage_doesnt_decode() {
        assert!(!decodes(b""));
        assert!(!decodes(b"OggS but nothing after"));
        assert!(!decodes(&[0u8; 4096]));
    }

    /// A file from disk, checked once, still plays after the content is
    /// loaded again (a mod edited), with no new event to check it by.
    #[test]
    fn disk_files_keep_playing_after_the_content_reloads() {
        let folder = defaria_core::testing::temp_folder("sound-disk");
        let mods = folder.join("mods");
        std::fs::create_dir_all(mods.join("disk/sounds")).unwrap();
        std::fs::write(
            mods.join("disk/mod.json5"),
            r#"{ id: "disk", name: "Disk" }"#,
        )
        .unwrap();
        std::fs::write(mods.join("disk/sounds/bell.ogg"), BYTES).unwrap();
        std::fs::write(
            mods.join("disk/sounds/bell.json5"),
            r#"{ files: ["bell"] }"#,
        )
        .unwrap();
        let (mods, errors) = defaria_core::content::load::read_mods(&mods, "mods");
        assert!(errors.is_empty(), "{errors:?}");
        let content = Content::from_mods(mods);
        assert!(content.errors.is_empty(), "{:?}", content.errors);
        let mut app = chunk_app(content, Duration::from_millis(50));
        app.add_plugins((
            StatesPlugin,
            AssetPlugin {
                file_path: folder.to_string_lossy().into_owned(),
                ..default()
            },
        ))
        .init_asset::<AudioSource>()
        .init_asset_loader::<bevy::audio::AudioLoader>()
        .init_resource::<GlobalVolume>()
        .init_state::<GameState>()
        .add_message::<FromServer>()
        .add_plugins((SettingsPlugin, SoundPlugin))
        .insert_resource(DecodeCheck(|bytes| bytes == BYTES.as_bytes()));
        app.world_mut()
            .spawn((SpatialListener::new(0.3), GlobalTransform::IDENTITY));
        // Until it's loaded from disk and checked.
        for _ in 0..200 {
            app.update();
            std::thread::sleep(Duration::from_millis(5));
            play(&mut app, "disk:bell", Vec3::ZERO);
            if !players(&mut app).is_empty() {
                break;
            }
        }
        assert!(!players(&mut app).is_empty(), "never loaded");
        let mut query = app
            .world_mut()
            .query_filtered::<Entity, With<AudioPlayer>>();
        let playing: Vec<Entity> = query.iter(app.world()).collect();
        for entity in playing {
            app.world_mut().despawn(entity);
        }
        app.world_mut().resource_mut::<Content>().set_changed();
        app.update();
        play(&mut app, "disk:bell", Vec3::ZERO);
        assert_eq!(players(&mut app).len(), 1);
    }

    /// Everything plays at the player's volume.
    #[test]
    fn the_volume_setting_is_the_global_volume() {
        let mut app = app();
        app.world_mut().resource_mut::<PlayerSettings>().0.volume = 0.3;
        app.update();
        assert_eq!(
            app.world().resource::<GlobalVolume>().volume,
            Volume::Linear(0.3)
        );
    }
}

/// The base game's sounds are all there and all play: each has files,
/// and every file decodes (Bevy's decoder would panic on one that
/// doesn't). And nothing in it is silent: each of the engine's events
/// has a sound, and every block but its fluids
/// (and the engine's own blocks) sounds for each of break, place, hit and step.
#[test]
fn the_base_games_sounds_play() {
    let base = Content::load(defaria_core::content::MODS_DIR);
    assert!(base.errors.is_empty(), "{:#?}", base.errors);
    assert!(!base.sounds.is_empty());
    for sound in &base.sounds {
        assert!(!sound.files.is_empty(), "{} has no files", sound.id);
        for file in &sound.files {
            let path = defaria_core::content::assets_dir().join(file);
            let bytes = std::fs::read(&path).unwrap_or_else(|error| panic!("{file}: {error}"));
            assert!(decodes(&bytes), "{file} doesn't decode");
        }
    }
    // The engine's own events each have one.
    for event in [
        GameSound::Click,
        GameSound::Pickup,
        GameSound::Drop,
        GameSound::Eat,
        GameSound::ToolBreak,
        GameSound::Blocked,
        GameSound::Overheat,
    ] {
        assert!(base.game_sound(event).is_some(), "nothing plays {event:?}");
    }
    for block in base.blocks.iter().skip(1) {
        let state = block.default_state();
        // The engine's own (a double slab's `combined`) sound as their
        // halves.
        if !block.id.starts_with("defaria:") || base.states[state.0 as usize].is_fluid() {
            continue;
        }
        for event in [
            BlockSound::Break,
            BlockSound::Place,
            BlockSound::Hit,
            BlockSound::Step,
        ] {
            assert!(
                block_sound(&base, state, event).is_some(),
                "{} is silent when {event:?}",
                block.id
            );
        }
    }
}

/// A button clicks on a left click, once; not on another button, nor
/// while it's disabled; and something that isn't a button doesn't.
#[test]
fn buttons_click() {
    use bevy::{
        camera::NormalizedRenderTarget,
        picking::{
            backend::HitData,
            events::{Pointer, PointerClick},
            pointer::{Location, PointerButton, PointerId},
        },
        ui::InteractionDisabled,
    };
    let mut app = app();
    let button = app
        .world_mut()
        .spawn(crate::ui::button(&crate::ui::UiTheme::default(), "Go"))
        .id();
    let panel = app.world_mut().spawn(Node::default()).id();
    app.update();
    let click = |app: &mut App, entity: Entity, button: PointerButton| {
        app.world_mut().trigger(PointerClick {
            entity,
            pointer: Pointer::new(
                PointerId::Mouse,
                Location {
                    target: NormalizedRenderTarget::None {
                        width: 1280,
                        height: 720,
                    },
                    position: Vec2::ZERO,
                },
            ),
            button,
            hit: HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
            duration: Duration::ZERO,
            count: 1,
        });
        app.update();
        app.world().resource::<SoundLog>().count("fixture:click")
    };
    assert_eq!(click(&mut app, button, PointerButton::Primary), 1);
    assert_eq!(click(&mut app, button, PointerButton::Secondary), 1);
    assert_eq!(click(&mut app, panel, PointerButton::Primary), 1);
    app.world_mut()
        .entity_mut(button)
        .insert(InteractionDisabled);
    assert_eq!(click(&mut app, button, PointerButton::Primary), 1);
}
