//! Timing systems, by wrapping each in one that notes when it ran.

use std::any::TypeId;

use bevy::{
    ecs::{
        change_detection::{CheckChangeTicks, Tick},
        schedule::{ApplyDeferred, InternedSystemSet, SystemWithAccess},
        system::{RunSystemError, SystemAccess, SystemStateFlags},
        world::{DeferredWorld, unsafe_world_cell::UnsafeWorldCell},
    },
    prelude::*,
    utils::prelude::DebugName,
};

use super::{
    area::Lane,
    record::{add, is_on, now, source},
};

/// Puts what `wrap` makes of every system in `world`'s schedules in its
/// place, given the system's name, its schedule's and itself. Only of
/// schedules that haven't run yet: one that has has taken its systems out
/// of its graph. Those that only run other schedules are left as they are
/// (their time is all of what they ran).
pub fn rewrap(
    world: &mut World,
    mut wrap: impl FnMut(&str, &str, SystemWithAccess) -> Box<dyn System<In = (), Out = ()>>,
) {
    let Some(mut schedules) = world.get_resource_mut::<Schedules>() else {
        return;
    };
    for (label, schedule) in schedules.iter_mut() {
        if schedule.systems().is_ok() {
            continue;
        }
        let label = format!("{label:?}");
        let systems = &mut schedule.graph_mut().systems;
        let keys: Vec<_> = systems.iter().map(|(key, ..)| key).collect();
        for key in keys {
            let Some(slot) = systems.get_mut(key) else {
                continue;
            };
            let name = slot.name().to_string();
            // An `ApplyDeferred` is found by its type, to sync commands at
            // it, so it can't be wrapped.
            if runs_schedules(&name) || slot.system_type() == TypeId::of::<ApplyDeferred>() {
                continue;
            }
            let placeholder: Box<dyn System<In = (), Out = ()>> =
                Box::new(IntoSystem::into_system(|| {}));
            let inner = std::mem::replace(slot, SystemWithAccess::new(placeholder));
            *slot = SystemWithAccess::new(wrap(&name, &label, inner));
        }
    }
}

/// Whether a system is one that only runs other schedules: the main
/// schedule's, the fixed loop's and the render world's.
fn runs_schedules(name: &str) -> bool {
    [
        "::run_main",
        "::run_fixed_main",
        "::run_fixed_main_schedule",
        "::run_render_schedule",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix))
}

/// Has every system of `world` note when it runs, whenever recording's on,
/// as `lane`'s. Call once every plugin has added its systems, before any
/// has run.
pub fn time_systems(world: &mut World, lane: Lane) {
    rewrap(world, |name, schedule, inner| {
        let lane = match lane {
            Lane::Render if schedule.contains("ExtractSchedule") => Lane::Extract,
            lane => lane,
        };
        Box::new(Timed {
            runs: source(name.to_owned(), name, lane),
            applies: source(format!("{name} (its commands)"), name, lane),
            inner,
        })
    });
}

/// A system that notes when the one in it ran, and when its commands were
/// applied, which is often what takes long: spawning and despawning, and
/// every observer of it.
struct Timed {
    runs: u32,
    applies: u32,
    inner: SystemWithAccess,
}

#[expect(
    unsafe_code,
    reason = "a system's `run_unsafe` is: the only way to time its commands \
              is to be a system, and this one only passes the call on"
)]
impl System for Timed {
    type In = ();
    type Out = ();

    fn name(&self) -> DebugName {
        self.inner.name()
    }

    fn system_type(&self) -> TypeId {
        self.inner.system_type()
    }

    fn flags(&self) -> SystemStateFlags {
        self.inner.flags()
    }

    unsafe fn run_unsafe(
        &mut self,
        input: (),
        world: UnsafeWorldCell,
    ) -> Result<(), RunSystemError> {
        let start = is_on().then(now);
        // SAFETY: what the caller promises for this system is what the one
        // in it needs: they have the same access and flags.
        let result = unsafe { self.inner.run_unsafe(input, world) };
        if let Some(start) = start {
            add(self.runs, start);
        }
        result
    }

    fn apply_deferred(&mut self, world: &mut World) {
        let start = is_on().then(now);
        self.inner.apply_deferred(world);
        if let Some(start) = start {
            add(self.applies, start);
        }
    }

    fn queue_deferred(&mut self, world: DeferredWorld) {
        self.inner.queue_deferred(world);
    }

    fn initialize(&mut self, world: &mut World) -> SystemAccess {
        self.inner.initialize(world)
    }

    fn check_change_tick(&mut self, check: CheckChangeTicks) {
        self.inner.check_change_tick(check);
    }

    fn default_system_sets(&self) -> Vec<InternedSystemSet> {
        self.inner.default_system_sets()
    }

    fn get_last_run(&self) -> Tick {
        self.inner.get_last_run()
    }

    fn set_last_run(&mut self, last_run: Tick) {
        self.inner.set_last_run(last_run);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Area, catch_up, history, mark_frame, set_on};
    use super::*;
    use std::time::Duration;

    #[derive(Component)]
    struct Slow;

    #[derive(Resource, Default)]
    struct Ran(u32);

    fn slow_to_spawn(mut commands: Commands, mut ran: ResMut<Ran>) {
        ran.0 += 1;
        commands.spawn(Slow);
    }

    fn sleepy() {
        std::thread::sleep(Duration::from_millis(3));
    }

    /// Wrapped systems run as they did, in their order, and while it's on,
    /// each frame has the time they took, their commands' (observers and
    /// all) apart from their own. (All in one test: recording is the
    /// process's.)
    #[test]
    fn systems_and_their_commands_are_timed_while_its_on() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Ran>()
            .add_observer(|_: On<Add<Slow>>| std::thread::sleep(Duration::from_millis(5)))
            .add_systems(First, |_: &mut World| mark_frame())
            .add_systems(Update, (slow_to_spawn, sleepy.after(slow_to_spawn)).chain());
        time_systems(app.world_mut(), Lane::Game);
        app.update();
        catch_up();
        assert!(history().frames.is_empty(), "off");

        set_on(true);
        for _ in 0..3 {
            app.update();
        }
        catch_up();
        assert_eq!(app.world().resource::<Ran>().0, 4);
        {
            let history = history();
            assert_eq!(history.frames.len(), 2);
            for frame in &history.frames {
                let systems = frame.systems();
                let of = |end: &str| {
                    let found = systems.iter().find(|(name, _)| name.ends_with(end));
                    found.unwrap_or_else(|| panic!("no {end} in {systems:?}")).1
                };
                assert!(of("slow_to_spawn (its commands)") >= 5.0, "{systems:?}");
                assert!(of("::sleepy") >= 3.0, "{systems:?}");
                let whole: f32 = frame.areas().iter().map(|(_, ms)| ms).sum();
                assert!((whole - frame.ms).abs() < 0.01, "{frame:?}");
                assert!(frame.areas().iter().any(|(area, _)| *area == Area::World));
            }
        }
        set_on(false);
        app.update();
        catch_up();
        assert_eq!(history().frames.len(), 2, "stopped");
        set_on(true);
        assert!(history().frames.is_empty(), "started over");
        set_on(false);
    }
}
