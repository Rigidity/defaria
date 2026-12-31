use super::*;
use defaria_core::{
    content::{BlockState, FULL_FLUID, block, fixture},
    world::VoxelFluid,
};

const HERE: ChunkCoord = ChunkCoord(IVec3::ZERO);
const NEXT: ChunkCoord = ChunkCoord(IVec3::X);
const AT: IVec3 = IVec3::new(8, 8, 8);

fn refresh(
    tints: &mut Tints,
    content: &Content,
    here: &Chunk,
    next: Option<&Chunk>,
    changed: ChunkCoord,
) -> HashSet<ChunkCoord> {
    let mut dirty = HashSet::new();
    tints.refresh(
        content,
        false,
        [changed].into_iter().collect(),
        |coord| coord == HERE || (coord == NEXT && next.is_some()),
        |coord| match coord {
            HERE => Some(here),
            NEXT => next,
            _ => None,
        },
        &mut dirty,
    );
    dirty
}

fn read(tints: &Tints, pos: IVec3) -> Sample {
    let (coord, local) = ChunkCoord::split(pos);
    Sample::at(Light::new(15, [0; 3]), tints.get(coord), local)
}

#[test]
fn hue_follows_peak_across_a_chunk_border_without_extending_reach() {
    let mut chunk = Chunk::default();
    let mut content = fixture().clone();
    let lamp = block("lamp");
    chunk.put(AT, lamp);
    for rgb in [[3, 7, 15], [15, 11, 5], [6, 4, 2]] {
        content.states[lamp.0 as usize].light = rgb;
        let mut tints = Tints::default();
        refresh(&mut tints, &content, &chunk, Some(&Chunk::default()), HERE);
        let peak = *rgb.iter().max().unwrap();
        for d in 0..=15 {
            let levels = read(&tints, AT + IVec3::X * d).levels(0);
            assert_eq!(levels[0], 255);
            let remaining = peak.saturating_sub(d as u8);
            assert_eq!(*levels[1..].iter().max().unwrap(), remaining * 17);
            for (channel, value) in rgb.into_iter().enumerate() {
                let measured = super::super::power(f32::from(levels[channel + 1]) / 17.);
                let expected = brightness(remaining) * brightness(value) / brightness(peak);
                assert!(
                    (measured - expected).abs() < 0.007,
                    "{rgb:?} at {d}, {measured} vs {expected}"
                );
            }
        }
    }
}

#[test]
fn removing_a_lamp_restores_the_other_color_even_across_chunks() {
    let mut here = Chunk::default();
    let mut next = Chunk::default();
    let mut tints = Tints::default();
    here.put(AT, block("red_lamp"));
    refresh(&mut tints, fixture(), &here, Some(&next), HERE);
    let p = AT + 7 * IVec3::X;
    let red = read(&tints, p);
    let other = AT - 2 * IVec3::X;
    next.put(other, block("blue_lamp"));
    let dirty = refresh(&mut tints, fixture(), &here, Some(&next), NEXT);
    assert!(dirty.contains(&HERE));
    let mix = read(&tints, p).levels(0);
    assert_eq!(mix[1], mix[3]);
    assert!(mix[3] > red.levels(0)[3]);
    next.put(other, BlockState::AIR);
    refresh(&mut tints, fixture(), &here, Some(&next), NEXT);
    assert_eq!(read(&tints, p), red);
    next.put(other, block("blue_lamp"));
    refresh(&mut tints, fixture(), &here, Some(&next), NEXT);
    refresh(&mut tints, fixture(), &here, None, NEXT);
    assert_eq!(read(&tints, p), red);
    here.put(AT, BlockState::AIR);
    refresh(&mut tints, fixture(), &here, None, HERE);
    assert!(tints.field.is_empty());
}

#[test]
fn a_covered_tunnel_stops_color_and_partial_water_filters_before_mixing() {
    let mut here = Chunk::filled(block("stone"));
    for dx in -4..=4 {
        here.put(AT + dx * IVec3::X, BlockState::AIR);
    }
    here.put(AT - 4 * IVec3::X, block("red_lamp"));
    here.put(AT + 4 * IVec3::X, block("blue_lamp"));
    let mut tints = Tints::default();
    here.set_fluid_at(
        AT,
        VoxelFluid::of(block("water"), FULL_FLUID / 2),
        FULL_FLUID,
    );
    refresh(&mut tints, fixture(), &here, None, HERE);
    let light = read(&tints, AT);
    assert_eq!(light.levels(0), [255, 187, light.levels(0)[2], 187]);
    assert_eq!(light.levels(1), [238, 170, light.levels(1)[2], 170]);
    assert_eq!(read(&tints, AT + IVec3::X).levels(0)[1], 9 * 17);
    here.fill_fluid_at(AT, block("water"));
    refresh(&mut tints, fixture(), &here, None, HERE);
    assert_eq!(read(&tints, AT).levels(0)[1], 9 * 17);
    here.set_fluid_at(AT, None, FULL_FLUID);
    here.put(AT, block("stone"));
    refresh(&mut tints, fixture(), &here, None, HERE);
    assert_eq!(read(&tints, AT).levels(0), [255, 0, 0, 0]);
    assert!(read(&tints, AT + IVec3::X).levels(0)[1] < 2 * 17);
    assert_eq!(read(&tints, AT + IVec3::Y).levels(0), [255, 0, 0, 0]);
}

#[test]
fn refreshing_a_border_keeps_light_from_two_chunks_away() {
    let far = ChunkCoord(2 * IVec3::X);
    let mut chunks = [Chunk::default(), Chunk::default(), Chunk::default()];
    chunks[0].put(AT, block("red_lamp"));
    chunks[2].put(AT - 7 * IVec3::X, block("blue_lamp"));
    let mut tints = Tints::default();
    let mut draw = |changed, chunks: &[Chunk; 3]| {
        tints.refresh(
            fixture(),
            false,
            changed,
            |c| c == HERE || c == NEXT || c == far,
            |c| match c {
                HERE => Some(&chunks[0]),
                NEXT => Some(&chunks[1]),
                c if c == far => Some(&chunks[2]),
                _ => None,
            },
            &mut HashSet::new(),
        );
        let sample = read(&tints, NEXT.origin() + AT - 3 * IVec3::X);
        assert_eq!(
            super::super::sampled_color(LinearRgba::WHITE, sample).to_linear(),
            LinearRgba::WHITE
        );
        sample.levels(0)
    };
    let both = draw([HERE, NEXT, far].into_iter().collect(), &chunks);
    chunks[0].put(AT, BlockState::AIR);
    let blue = draw([HERE].into_iter().collect(), &chunks);
    assert!(both[1] > blue[1]);
    assert!(both[3] > 0);
    assert_eq!(both[3], blue[3]);
    assert_eq!(blue, draw([HERE, NEXT, far].into_iter().collect(), &chunks));
}

#[test]
fn a_thin_fall_filters_borrowed_air_by_its_own_depth() {
    let mut chunk = Chunk::default();
    chunk.put(AT, block("lamp"));
    let mut tints = Tints::default();
    refresh(&mut tints, fixture(), &chunk, None, HERE);
    let beside = read(&tints, AT + 3 * IVec3::X);
    let borrowed = beside.borrowed(4);
    assert_eq!(borrowed.levels(0), beside.levels(0));
    assert_eq!(borrowed.levels(4)[1], 8 * 17);
    assert!(borrowed.levels(4)[2] < beside.levels(0)[2]);
    assert_eq!(beside.borrowed(12).levels(12)[1..], [0; 3]);
}

#[test]
fn primary_reaches_across_two_borders_only_with_the_middle_loaded() {
    let mut content = fixture().clone();
    let lamp = block("lamp");
    content.states[lamp.0 as usize].extended_light = true;
    content.states[lamp.0 as usize].light = [15, 0, 0];
    let source = IVec3::new(15, 8, 8);
    let mut here = Chunk::default();
    here.put(source, lamp);
    let air = Chunk::default();
    let far = ChunkCoord(IVec3::X * 2);
    let mut tints = Tints::default();
    let mut update = |here: &Chunk, loaded, changed| {
        let mut dirty = HashSet::new();
        tints.refresh(
            &content,
            false,
            [changed].into_iter().collect(),
            |c| c == HERE || c == far || (loaded && c == NEXT),
            |c| {
                if c == HERE {
                    Some(here)
                } else if c == far || (loaded && c == NEXT) {
                    Some(&air)
                } else {
                    None
                }
            },
            &mut dirty,
        );
        let red = |d| read(&tints, source + IVec3::X * d).levels(0)[1];
        (red(18), red(20), red(22), dirty.contains(&far))
    };
    assert_eq!(update(&here, false, HERE), (0, 0, 0, false));
    assert_eq!(update(&here, true, NEXT), (34, 17, 0, true));
    assert_eq!(update(&here, false, NEXT), (0, 0, 0, true));
    assert_eq!(update(&here, true, NEXT), (34, 17, 0, true));
    here.put(source, BlockState::AIR);
    assert_eq!(update(&here, true, HERE), (0, 0, 0, true));
}

#[test]
fn a_dim_glow_can_win_nearby_then_lose_to_the_longer_tail() {
    let mut content = fixture().clone();
    let bright = block("red_lamp");
    let dim = block("blue_lamp");
    content.states[bright.0 as usize].extended_light = true;
    content.states[bright.0 as usize].light = [15, 0, 0];
    content.states[dim.0 as usize].light = [10, 0, 2];
    let mut here = Chunk::default();
    here.put(AT - 6 * IVec3::X, bright);
    here.put(AT, dim);
    let mut tints = Tints::default();
    refresh(&mut tints, &content, &here, None, HERE);
    let beside = read(&tints, AT + IVec3::Z).levels(0);
    assert_eq!(beside[1], 9 * 17);
    assert!(beside[3] > 0);
    assert_eq!(read(&tints, AT + 6 * IVec3::Z).levels(0)[1], 85);
}

#[test]
fn extension_depends_on_the_source_even_at_low_peaks() {
    let mut content = fixture().clone();
    let lamp = block("lamp");
    let mut chunk = Chunk::default();
    chunk.put(AT, lamp);
    for peak in [1, 4, 7, 8, 12, 15] {
        for extended in [false, true] {
            let state = &mut content.states[lamp.0 as usize];
            state.light = [peak; 3];
            state.extended_light = extended;
            let mut tints = Tints::default();
            refresh(&mut tints, &content, &chunk, Some(&Chunk::default()), HERE);
            if !extended {
                assert!(tints.field.is_empty());
                continue;
            }
            let end = i32::from(peak + peak.min(7));
            for d in 0..=22 {
                let level = (f32::from(peak) - d as f32)
                    .max((end - d) as f32 / 2.)
                    .max(0.);
                let measured = read(&tints, AT + IVec3::X * d).levels(0);
                assert!(
                    (f32::from(measured[1]) - 17. * level).abs() <= 0.51,
                    "{peak} at {d}"
                );
            }
        }
    }
}

#[test]
fn merging_floods_matches_writing_together_above_and_under_water() {
    let mut together = Colors::new();
    let mut first = Colors::new();
    let mut second = Colors::new();
    // Different row orders, a shared row, a shared wet voxel and a row
    // lit only by the second batch. Include both falloff curves.
    for (batch, indices, rgb, extended) in [
        (&mut first, [32, 1, 2], [255, 20, 60], false),
        (&mut second, [2, 3, 48], [10, 70, 255], true),
    ] {
        for index in indices {
            let dim = if index == 2 || index == 48 { 3 } else { 0 };
            batch.put(index, rgb, 11, dim, extended);
            together.put(index, rgb, 11, dim, extended);
        }
    }
    first.merge(second);
    for i in 0..CHUNK_VOLUME {
        assert_eq!(first.at(i), together.at(i), "voxel {i}");
    }
}

#[test]
fn a_large_refresh_matches_isolated_pairs_after_border_lamps_are_removed() {
    ComputeTaskPool::get_or_init(|| bevy::tasks::TaskPoolBuilder::new().num_threads(2).build());
    let mut here = Chunk::default();
    let mut next = Chunk::default();
    here.put(AT + IVec3::X * 7, block("red_lamp"));
    next.put(AT - IVec3::X * 8, block("blue_lamp"));
    let mut all = Tints::default();
    let mut pair = Tints::default();
    for right in [&next, &Chunk::default()] {
        // Even after removal there are enough source chunks for two batches.
        let coords: HashSet<_> = (0..36)
            .flat_map(|z| [0, 1].map(|x| ChunkCoord(IVec3::new(x, 0, z * 3))))
            .collect();
        all.refresh(
            fixture(),
            false,
            coords.clone(),
            |c| coords.contains(&c),
            |c| {
                coords
                    .contains(&c)
                    .then_some(if c.0.x == 0 { &here } else { right })
            },
            &mut HashSet::new(),
        );
        refresh(&mut pair, fixture(), &here, Some(right), HERE);
        refresh(&mut pair, fixture(), &here, Some(right), NEXT);
        for coord in coords {
            let expected = ChunkCoord(IVec3::X * coord.0.x);
            for i in 0..CHUNK_VOLUME {
                let p = Chunk::position_of(i);
                assert_eq!(
                    read(&all, coord.origin() + p),
                    read(&pair, expected.origin() + p)
                );
            }
        }
    }
}
