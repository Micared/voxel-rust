use glam::{IVec2, IVec3, Vec2, Vec2Swizzles, Vec3};

/// Smooth, repeatable randomness: the same seed and position always give the same value.
#[derive(Clone, Copy)]
pub struct Noise {
    seed: u32,
    /// How many times its slopes have turned round, which slowly changes its shape.
    turn: f64,
}

impl Noise {
    pub fn new(seed: u32) -> Self {
        Self { seed, turn: 0.0 }
    }

    /// The same noise after it has changed for a while. Every slope turns at its own pace, so
    /// it never repeats, and a small turn makes a small difference.
    pub fn turned(self, turn: f64) -> Self {
        Self { turn, ..self }
    }

    /// Gradient noise, roughly between -0.7 and 0.7, with features about one unit across.
    /// Also gives its slope in each direction.
    fn perlin_with_slope(&self, p: Vec2) -> (f32, Vec2) {
        let cell = p.floor();
        let f = p - cell;
        let cell = cell.as_ivec2();
        let corner = |x, y| {
            let offset = IVec2::new(x, y);
            let gradient = self.gradient(cell + offset);
            (gradient.dot(f - offset.as_vec2()), gradient)
        };
        let (a, slope_a) = corner(0, 0);
        let (b, slope_b) = corner(1, 0);
        let (c, slope_c) = corner(0, 1);
        let (d, slope_d) = corner(1, 1);

        let t = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
        let dt = 30.0 * f * f * (f * (f - 2.0) + 1.0);
        let twist = a - b - c + d;
        let value = a + t.x * (b - a) + t.y * (c - a) + t.x * t.y * twist;
        let slope = slope_a
            + t.x * (slope_b - slope_a)
            + t.y * (slope_c - slope_a)
            + t.x * t.y * (slope_a - slope_b - slope_c + slope_d)
            + dt * (t.yx() * twist + Vec2::new(b - a, c - a));
        (value, slope)
    }

    /// Layers of noise, each with finer and fainter detail than the last.
    pub fn fractal(&self, p: Vec2, octaves: u32) -> f32 {
        self.layers(p, octaves, 0.0, |value| value)
    }

    /// Like `fractal`, but slopes stay smooth while flats keep their detail, as if
    /// loose material had been washed downhill.
    pub fn eroded(&self, p: Vec2, octaves: u32) -> f32 {
        self.layers(p, octaves, 1.0, |value| value)
    }

    /// Sharp crests with worn slopes between them, from 0 to 1.
    pub fn ridges(&self, p: Vec2, octaves: u32) -> f32 {
        self.layers(p, octaves, 0.5, |value| (1.0 - 2.2 * value.abs()).max(0.0))
    }

    fn layers(&self, mut p: Vec2, octaves: u32, wear: f32, shape: impl Fn(f32) -> f32) -> f32 {
        // Turning each layer stops their grid lines from coinciding.
        let turn = Vec2::new(0.8, 0.6);
        let mut total = 0.0;
        let mut amplitude = 1.0;
        let mut amplitude_sum = 0.0;
        let mut slope = Vec2::ZERO;
        for _ in 0..octaves {
            let (value, layer_slope) = self.perlin_with_slope(p);
            slope += layer_slope;
            total += shape(value) * amplitude / (1.0 + wear * slope.length_squared());
            amplitude_sum += amplitude;
            amplitude *= 0.5;
            p = turn.rotate(p) * 2.0 + Vec2::new(37.2, 17.9);
        }
        total / amplitude_sum
    }

    /// Gradient noise in three dimensions, between -1 and 1 but mostly near zero.
    pub fn perlin3(&self, p: Vec3) -> f32 {
        let cell = p.floor();
        let f = p - cell;
        let cell = cell.as_ivec3();
        let corner = |x, y, z| {
            let offset = IVec3::new(x, y, z);
            let c = cell + offset;
            let hash = self.hash3(c);
            // Slopes point at the twelve edges of a cube.
            let d = f - offset.as_vec3();
            let (a, b) = match hash % 3 {
                0 => (d.x, d.y),
                1 => (d.y, d.z),
                _ => (d.z, d.x),
            };
            let sign = |bit: u32| if hash >> bit & 1 == 0 { 1.0 } else { -1.0 };
            a * sign(16) + b * sign(17)
        };
        let t = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let row = |y, z| mix(corner(0, y, z), corner(1, y, z), t.x);
        let layer = |z| mix(row(0, z), row(1, z), t.y);
        mix(layer(0), layer(1), t.z)
    }

    fn gradient(&self, cell: IVec2) -> Vec2 {
        let hash = self.hash(cell);
        let mut turn = hash as f32 / u32::MAX as f32;
        if self.turn != 0.0 {
            let pace = 0.5 + (hash >> 9 & 0xFF) as f64 / 255.0;
            let pace = if hash >> 17 & 1 == 0 { pace } else { -pace };
            turn += (self.turn * pace).rem_euclid(1.0) as f32;
        }
        Vec2::from_angle(turn * std::f32::consts::TAU)
    }

    /// Like `hash`, for cells in three dimensions.
    pub fn hash3(&self, cell: IVec3) -> u32 {
        self.hash(IVec2::new(self.hash(IVec2::new(cell.x, cell.z)) as i32, cell.y))
    }

    /// A random number that is always the same for the same cell.
    pub fn hash(&self, cell: IVec2) -> u32 {
        let mut h = self
            .seed
            .wrapping_add((cell.x as u32).wrapping_mul(0x9E37_79B1))
            .wrapping_add((cell.y as u32).wrapping_mul(0x85EB_CA77));
        h = (h ^ (h >> 16)).wrapping_mul(0x7FEB_352D);
        h = (h ^ (h >> 15)).wrapping_mul(0x846C_A68B);
        h ^ (h >> 16)
    }
}
