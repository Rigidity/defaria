//! Stopping as the system asks: `SIGTERM` (`kill`, `systemctl stop`,
//! `docker stop`, logging out) and `SIGHUP` (the terminal closing) exit the
//! app as the game's own ways out do, so the world is saved. Without this
//! they end the process at once, losing what changed since the last
//! autosave. Ctrl-C (`SIGINT`) is Bevy's `TerminalCtrlCHandlerPlugin`'s,
//! whose `ctrlc` could take these too (its `termination` feature), but would
//! have `nohup` no longer keep a server going.
//!
//! Asking again while it saves changes nothing: `SIGKILL` is there for
//! those who won't wait.
//!
//! A terminal that closed takes nothing more: what's still said on the way
//! out goes nowhere, and mustn't stop the save ([`log_plugin`]).
//!
//! Only on Unix. Windows ends a console's programs by other means, which
//! this doesn't hear.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use bevy::{
    log::{LogPlugin, tracing_subscriber::fmt},
    prelude::*,
};

/// Bevy's log, for a process that may outlive its terminal: a line that
/// can't be written is dropped. Bevy's own then prints that it couldn't be,
/// which panics when that can't be written either, partway through a save.
pub fn log_plugin() -> LogPlugin {
    LogPlugin {
        fmt_layer: |_| {
            let layer = fmt::Layer::default()
                .with_writer(std::io::stderr)
                .log_internal_errors(false);
            Some(Box::new(layer))
        },
        ..default()
    }
}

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
        let (started, starting) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("signals".into())
            .spawn(move || {
                // Here, so that without the thread the signals still end the
                // process, rather than go unheard.
                let mut signals = match Signals::new(heard) {
                    Ok(signals) => signals,
                    Err(error) => {
                        let _ = started.send(Err(error));
                        return;
                    }
                };
                let _ = started.send(Ok(()));
                smol::block_on(async {
                    while let Some(Ok(signal)) = signals.next().await {
                        if !asked.swap(true, Ordering::Relaxed) {
                            info!("stopping, asked to by a signal ({signal:?})");
                        }
                    }
                });
            })?;
        starting
            .recv()
            .unwrap_or_else(|error| Err(io::Error::other(error)))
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

/// Held by tests that send the process signals, and those with apps that one
/// would stop too early: with `cargo test` they all share it.
#[cfg(test)]
pub(crate) static SIGNALLED: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(all(test, unix))]
mod tests {
    use std::{
        sync::PoisonError,
        time::{Duration, Instant},
    };

    use rustix::process::{Signal, getpid, kill_process};

    use super::*;

    /// Either signal exits the app, rather than ending the process.
    #[test]
    fn signals_exit_the_app() {
        let _signalled = SIGNALLED.lock().unwrap_or_else(PoisonError::into_inner);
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

    /// A process started by `nohup`, which has `SIGHUP` ignored, is seen to
    /// be.
    #[test]
    #[expect(unsafe_code, reason = "no safe way to ignore a signal")]
    fn an_ignored_hangup_is_seen() {
        let _signalled = SIGNALLED.lock().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: neither action set is a handler of this test's, `before` is
        // valid zeroed, and is put back whole: `signal` would lose its flags.
        unsafe {
            let mut before: libc::sigaction = std::mem::zeroed();
            libc::sigaction(libc::SIGHUP, std::ptr::null(), &mut before);
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
            let ignored = unix::ignores_hangups();
            libc::signal(libc::SIGHUP, libc::SIG_DFL);
            let heard = !unix::ignores_hangups();
            libc::sigaction(libc::SIGHUP, &before, std::ptr::null_mut());
            assert!(ignored && heard);
        }
    }
}
