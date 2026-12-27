//! Where frames' time goes, for finding why one was slow: the recorder
//! behind the client's frame profiler (`defaria_client::profiler`) and the
//! headless `profile` command.
//!
//! Every system of the client, of its render world and of the server in
//! the same process is wrapped as its app is built ([`time_systems`]) in
//! one that notes when it ran and on which thread, and when its commands
//! were applied. While it's off ([`set_on`]) that costs an atomic load a
//! system; while it's on, two clock readings and a push to a list of the
//! thread's own. Work handed to other threads notes itself with [`task`].
//! They're all [`Span`]s ([`record`]).
//!
//! A frame's systems run on many threads at once, so their times don't add
//! up to the frame's. Instead each moment of the frame goes to what held
//! it up then ([`split`]): what the game itself was running; or, with the
//! game done and waiting to hand the next frame over, what the last one's
//! drawing was running or waiting for. A moment with nothing running is
//! said to be [`Area::Unknown`]. The areas ([`Area`]) so add up to the
//! frame, and are named for people.
//!
//! The server's frames (its ticks) are split likewise, apart from the
//! client's, as it runs on its own thread in single player.
//!
//! A thread of its own ([`history`]) does the splitting and keeps the last
//! [`KEPT`] of both, so that the frames being measured don't pay for it. It
//! can be held as it is ([`hold`]), as it is while the player's in a menu.
//! It's all in statics, since it's about the process: the client's and the
//! servers' apps, and the threads they share.

mod area;
mod file;
mod history;
mod record;
mod split;
mod wrap;

pub use area::{Area, Lane};
pub use file::{Counts, recording};
pub use history::{Frame, History, KEPT, catch_up, history, hold};
#[cfg(any(test, feature = "test-support"))]
pub use record::timed;
pub use record::{Tick, frame_number, gpu_time, is_on, mark_frame, part, restart, set_on, task};
pub use wrap::{rewrap, time_systems};
