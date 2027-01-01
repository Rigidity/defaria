//! Each rock has its own continuous field. Interpolating scores, rather
//! than material ids, lets a boundary cross a chunk at any angle.
use super::{biome::name_hash, *};
use defaria_core::{
    content::{Noise3, schema::RockRegionDef},
    perlin::Perlin,
};

pub(super) struct Geology {
    noise: Noise3,
    region_scale: f32,
    deposit_weight: f32,
    deep_deposit_weight: f32,
    intrusion_weight: f32,
    sea: f32,
    depth: f32,
    fields: Vec<RockField>,
}
struct RockField {
    noise: Perlin,
    offset: Vec3,
    rock: RockRegionDef,
    table: Vec<BlockState>,
}

impl Geology {
    pub(super) fn new(seed: u64, strata: &content::Strata, sea: i32) -> Self {
        let fields = strata
            .materials
            .iter()
            .map(|(id, table)| {
                let key = seed ^ name_hash(&id.material);
                let phase = splitmix64(&mut (key ^ 0x5E01_09A7));
                let shift = |bits: u64| (bits & 65535) as f32 / 65536.0;
                let offset = Vec3::new(shift(phase), shift(phase >> 16), shift(phase >> 32));
                RockField {
                    noise: Perlin::new(key),
                    offset,
                    rock: id.clone(),
                    table: table.clone(),
                }
            })
            .collect();
        Self {
            noise: strata.noise,
            region_scale: strata.region_scale,
            depth: strata.depth,
            sea: sea as f32,
            deposit_weight: strata.deposit_weight,
            deep_deposit_weight: strata.deep_deposit_weight,
            intrusion_weight: strata.intrusion_weight,
            fields,
        }
    }

    // Shared by all heights in a column. The loader caps each planet at 32 rocks.
    pub(super) fn region(&self, density: &Density, at: IVec2) -> [f32; 32] {
        let [inland, erosion, rugged, river] = match density {
            Density::Land { shape, .. } => shape.rock_factors(at),
            Density::Masses { .. } => [0.; 4],
        };
        let p = (at.as_vec2() + 0.5) / self.region_scale;
        let mut scores = [0.; 32];
        for (v, f) in scores.iter_mut().zip(&self.fields) {
            let r = &f.rock;
            *v = f.noise.get(p.x + f.offset.x, p.y + f.offset.z)
                + r.bias
                + r.inland * inland
                + r.erosion * erosion
                + r.rugged * rugged
                + r.river * river;
        }
        scores
    }

    fn scores<'a>(&'a self, pos: IVec3, region: &'a [f32; 32]) -> impl Iterator<Item = f32> + 'a {
        let n = self.noise;
        let p = (pos.as_vec3() + 0.5) * Vec3::new(1.0, n.squash, 1.0) / n.scale;
        let depth = ((self.sea - pos.y as f32) / self.depth).clamp(0., 1.);
        let weight = self.deposit_weight.lerp(self.deep_deposit_weight, depth);
        self.fields.iter().zip(region).map(move |(f, base)| {
            let q = p + f.offset;
            let v = f.noise.fbm3(q.x, q.y, q.z, n.octaves);
            // Strong local peaks can break through even inside a region.
            base + f.rock.deep * depth + v * (weight + self.intrusion_weight * v * v)
        })
    }

    pub(super) fn distant(&self, block: BlockState, pos: IVec3, region: &[f32; 32]) -> BlockState {
        self.fields[winner(self.scores(pos, region))].table[block.0 as usize]
    }
}

fn winner(scores: impl Iterator<Item = f32>) -> usize {
    let mut best = f32::NEG_INFINITY;
    let mut index = 0;
    for (i, v) in scores.enumerate() {
        if v > best {
            best = v;
            index = i;
        }
    }
    index
}

pub(super) struct Section<'a> {
    origin: IVec3,
    geology: Option<&'a Geology>,
    corners: Vec<[f32; 8]>,
    uniform: Option<usize>,
}

impl Terrain {
    pub(super) fn section(&self, pos: IVec3) -> Section<'_> {
        let size = CHUNK_SIZE as i32;
        let origin = pos.div_euclid(IVec3::splat(size)) * size;
        let geology = self.strata.as_ref();
        let mut corners = Vec::new();
        let mut uniform = None;
        if let Some(g) = geology {
            corners.resize(g.fields.len(), [0.0; 8]);
            for j in [0, 1, 4, 5] {
                let region = g.region(
                    &self.density,
                    IVec2::new(origin.x + (j & 1) * size, origin.z + (j >> 2) * size),
                );
                for i in [j, j + 2] {
                    let offset = IVec3::new(i & 1, (i >> 1) & 1, i >> 2) * size;
                    for (values, score) in
                        corners.iter_mut().zip(g.scores(origin + offset, &region))
                    {
                        values[i as usize] = score;
                    }
                    let index = winner(corners.iter().map(|v| v[i as usize]));
                    if i == 0 {
                        uniform = Some(index);
                    } else if uniform != Some(index) {
                        uniform = None;
                    }
                }
            }
        }
        Section {
            origin,
            geology,
            corners,
            uniform,
        }
    }
}

impl Section<'_> {
    pub(super) fn uniform(&self) -> bool {
        self.geology.is_none() || self.uniform.is_some()
    }

    pub(super) fn at(&self, block: BlockState, pos: IVec3) -> BlockState {
        let Some(g) = self.geology else { return block };
        let index = self.uniform.unwrap_or_else(|| {
            let t = (pos - self.origin).as_vec3() / CHUNK_SIZE as f32;
            winner(self.corners.iter().map(|v| {
                let xy = |i: usize| {
                    v[i].lerp(v[i + 1], t.x)
                        .lerp(v[i + 2].lerp(v[i + 3], t.x), t.y)
                };
                xy(0).lerp(xy(4), t.z)
            }))
        });
        g.fields[index].table[block.0 as usize]
    }
}
