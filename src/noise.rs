use glam::{IVec2, Vec2, Vec2Swizzles};

/// Smooth, repeatable randomness: the same seed and position always give the same value.
#[derive(Clone, Copy)]
pub struct Noise {
    seed: u32,
}

impl Noise {
    pub fn new(seed: u32) -> Self {
        Self { seed }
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

    fn gradient(&self, cell: IVec2) -> Vec2 {
        let turn = self.hash(cell) as f32 / u32::MAX as f32;
        Vec2::from_angle(turn * std::f32::consts::TAU)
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
