//! How long the GPU takes to draw each frame: its clock read as it starts
//! on the frame's commands and as it ends them, which it answers a few
//! frames later. Bevy's own (`RenderDiagnosticsPlugin`) can't be turned
//! off while the game runs, and adds up passes rather than timing it all.

use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

use bevy::{
    prelude::*,
    render::{
        ExtractSchedule, RenderApp,
        render_resource::{
            Buffer, BufferDescriptor, BufferUsages, CommandEncoderDescriptor, MapMode, WgpuFeatures,
        },
        renderer::{
            PendingCommandBuffers, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue,
        },
    },
};
use wgpu::{QUERY_SIZE, QuerySet, QuerySetDescriptor, QueryType};

use defaria_core::profile;

/// The answer's two times.
const SIZE: u64 = 2 * QUERY_SIZE as u64;
/// How many frames may wait for their answers; more go untimed.
const WAITING: usize = 6;

pub struct GpuTimePlugin;

impl Plugin for GpuTimePlugin {
    fn build(&self, app: &mut App) {
        // Reading the GPU's clock between passes makes frames flicker on
        // macOS (bevyengine/bevy#22257).
        if cfg!(target_os = "macos") {
            return;
        }
        let Some(render) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render
            .add_systems(ExtractSchedule, note_frame.run_if(profile::is_on))
            .add_systems(
                RenderGraph,
                (
                    make_timer
                        .run_if(not(resource_exists::<GpuTimer>))
                        .before(RenderGraphSystems::Begin),
                    begin.in_set(RenderGraphSystems::Begin),
                    end.after(RenderGraphSystems::Render)
                        .before(RenderGraphSystems::Submit),
                    read.in_set(RenderGraphSystems::Finish),
                )
                    .run_if(profile::is_on),
            );
    }
}

/// The number of the frame being drawn.
#[derive(Resource)]
struct Drawn(u64);

/// Before the client's next frame begins.
fn note_frame(mut commands: Commands) {
    commands.insert_resource(Drawn(profile::frame_number()));
}

/// What times frames, or None where the GPU can't.
#[derive(Resource)]
struct GpuTimer(Option<Timer>);

struct Timer {
    times: QuerySet,
    resolved: Buffer,
    answers: Vec<Answer>,
    /// The answer that this frame's times go to, once it has begun.
    timing: Option<usize>,
    /// How many nanoseconds the GPU's clock ticks in.
    period: f32,
}

struct Answer {
    buffer: Buffer,
    state: Arc<AtomicU8>,
    frame: u64,
}

const FREE: u8 = 0;
const SENT: u8 = 1;
const READY: u8 = 2;
const FAILED: u8 = 3;

fn make_timer(mut commands: Commands, device: Res<RenderDevice>, queue: Res<RenderQueue>) {
    let needs = WgpuFeatures::TIMESTAMP_QUERY | WgpuFeatures::TIMESTAMP_QUERY_INSIDE_ENCODERS;
    if !device.features().contains(needs) {
        commands.insert_resource(GpuTimer(None));
        return;
    }
    let buffer = |usage| {
        device.create_buffer(&BufferDescriptor {
            label: Some("frame profiler"),
            size: SIZE,
            usage,
            mapped_at_creation: false,
        })
    };
    commands.insert_resource(GpuTimer(Some(Timer {
        times: device.wgpu_device().create_query_set(&QuerySetDescriptor {
            label: Some("frame profiler"),
            ty: QueryType::Timestamp,
            count: 2,
        }),
        resolved: buffer(BufferUsages::QUERY_RESOLVE | BufferUsages::COPY_SRC),
        answers: (0..WAITING)
            .map(|_| Answer {
                buffer: buffer(BufferUsages::COPY_DST | BufferUsages::MAP_READ),
                state: Arc::new(AtomicU8::new(FREE)),
                frame: 0,
            })
            .collect(),
        timing: None,
        period: queue.get_timestamp_period(),
    })));
}

fn begin(
    mut timer: ResMut<GpuTimer>,
    drawn: Option<Res<Drawn>>,
    device: Res<RenderDevice>,
    mut pending: ResMut<PendingCommandBuffers>,
) {
    let (Some(timer), Some(drawn)) = (&mut timer.0, drawn) else {
        return;
    };
    timer.timing =
        (timer.answers.iter()).position(|answer| answer.state.load(Ordering::Acquire) == FREE);
    let Some(timing) = timer.timing else {
        return;
    };
    timer.answers[timing].frame = drawn.0;
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
    encoder.write_timestamp(&timer.times, 0);
    pending.push_encoder(encoder, "frame profiler: begin");
}

fn end(
    timer: Res<GpuTimer>,
    device: Res<RenderDevice>,
    mut pending: ResMut<PendingCommandBuffers>,
) {
    let Some(timer) = &timer.0 else {
        return;
    };
    let Some(timing) = timer.timing else {
        return;
    };
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
    encoder.write_timestamp(&timer.times, 1);
    encoder.resolve_query_set(&timer.times, 0..2, &timer.resolved, 0);
    let answer = &timer.answers[timing].buffer;
    encoder.copy_buffer_to_buffer(&timer.resolved, 0, answer, 0, SIZE);
    pending.push_encoder(encoder, "frame profiler: end");
}

/// Asks for this frame's times, now that its commands are sent, and passes
/// on those that have come.
fn read(mut timer: ResMut<GpuTimer>) {
    let Some(timer) = &mut timer.0 else {
        return;
    };
    if let Some(timing) = timer.timing.take() {
        let answer = &timer.answers[timing];
        answer.state.store(SENT, Ordering::Release);
        let state = answer.state.clone();
        (answer.buffer.slice(..)).map_async(MapMode::Read, move |mapped| {
            let now = if mapped.is_ok() { READY } else { FAILED };
            state.store(now, Ordering::Release);
        });
    }
    for answer in &timer.answers {
        match answer.state.load(Ordering::Acquire) {
            READY => {
                if let Ok(data) = answer.buffer.slice(..).get_mapped_range() {
                    let time = |at: usize| {
                        let bytes = data[at..at + 8].try_into().expect("eight bytes");
                        u64::from_le_bytes(bytes)
                    };
                    let ticks = time(8).saturating_sub(time(0));
                    let ms = ticks as f64 * f64::from(timer.period) / 1e6;
                    profile::gpu_time(answer.frame, ms as f32);
                }
                answer.buffer.unmap();
                answer.state.store(FREE, Ordering::Release);
            }
            FAILED => answer.state.store(FREE, Ordering::Release),
            _ => {}
        }
    }
}
