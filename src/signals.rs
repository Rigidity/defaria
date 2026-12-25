//! Stopping as the system asks: `SIGTERM` (`kill`, `systemctl stop`,
//! `docker stop`, logging out) and `SIGHUP` (the terminal closing) exit the
//! app as the game's own ways out do, so the world is saved. Without this
//! they end the process at once, losing what changed since the last
//! autosave. Ctrl-C (`SIGINT`) is Bevy's `TerminalCtrlCHandlerPlugin`'s.
//!
//! Asking again while it saves changes nothing: `SIGKILL` is there for
//! those who won't wait.
//!
//! Only on Unix. Windows ends a console's programs by other means, which
//! this doesn't hear.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use bevy::prelude::*;

/// Exits the app, successfully, once the process is sent `SIGTERM` or
/// `SIGHUP`. (A `SIGHUP` the process was started to ignore, as `nohup` has
/// it, stays ignored.)
pub struct StopSignalsPlugin;

impl Plugin for StopSignalsPlugin {
    fn build(&self, app: &mut App) {
        let asked = AskedToStop::default();
        #[cfg(unix)]
        if let Err(error) = unix::listen(asked.0.clone()) {
            warn!("can't save the world if asked to stop by a signal: {error}");
        }
        app.insert_resource(asked).add_systems(Update, stop);
    }
}

/// Whether a signal has asked the process to stop.
#[derive(Resource, Default)]
struct AskedToStop(Arc<AtomicBool>);

fn stop(asked: Res<AskedToStop>, mut exits: MessageWriter<AppExit>) {
    if asked.0.load(Ordering::Relaxed) {
        exits.write(AppExit::Success);
    }
}

#[cfg(unix)]
mod unix {
    use std::{
        io,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };

    use async_signal::{Signal, Signals};
    use bevy::log::info;
    use smol::stream::StreamExt;

    /// Sets `asked` once one of the signals comes, from a thread of its own.
    pub fn listen(asked: Arc<AtomicBool>) -> io::Result<()> {
        let mut heard = vec![Signal::Term];
        if !ignores_hangups() {
            heard.push(Signal::Hup);
        }
        let mut signals = Signals::new(heard)?;
        std::thread::Builder::new()
            .name("signals".into())
            .spawn(move || {
                smol::block_on(async {
                    while let Some(Ok(signal)) = signals.next().await {
                        if !asked.swap(true, Ordering::Relaxed) {
                            info!("stopping, asked to by a signal ({signal:?})");
                        }
                    }
                });
            })?;
        Ok(())
    }

    /// Whether the process was started with `SIGHUP` ignored (by `nohup`),
    /// to go on once its terminal closes.
    #[expect(unsafe_code, reason = "no safe way to ask what a signal does")]
    pub fn ignores_hangups() -> bool {
        // SAFETY: with no new action, `sigaction` only writes the old one to
        // `old`, which is valid zeroed.
        unsafe {
            let mut old: libc::sigaction = std::mem::zeroed();
            libc::sigaction(libc::SIGHUP, std::ptr::null(), &mut old) == 0
                && old.sa_sigaction == libc::SIG_IGN
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::{Duration, Instant};

    use rustix::process::{Signal, getpid, kill_process};

    use super::*;

    /// Either signal exits the app, rather than ending the process.
    #[test]
    fn signals_exit_the_app() {
        let mut heard = vec![Signal::TERM];
        if !unix::ignores_hangups() {
            heard.push(Signal::HUP);
        }
        for signal in heard {
            let mut app = App::new();
            app.add_plugins((MinimalPlugins, StopSignalsPlugin));
            app.update();
            assert_eq!(app.should_exit(), None);
            kill_process(getpid(), signal).unwrap();
            let start = Instant::now();
            while app.should_exit().is_none() {
                assert!(start.elapsed() < Duration::from_secs(60), "{signal:?}");
                std::thread::sleep(Duration::from_millis(1));
                app.update();
            }
            assert_eq!(app.should_exit(), Some(AppExit::Success));
        }
    }
}
