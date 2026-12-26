//! What the dots show. Every page has a picture of its own, and it always shows something real from that page.
//!
//! Places are measured from the middle of the ground the picture stands on, so up is negative.
//! `height` and heights in general are positive.

use std::f32::consts::{PI, TAU};

use egui::{Color32, Vec2, lerp, vec2};

use super::theme::Theme;

/// Distance between two dots.
pub const PITCH: f32 = 4.2;
const ROW: f32 = PITCH * 0.866;
/// The hole in the ring, as a part of its radius.
pub const HOLE: f32 = 0.54;
/// How far the faint dots around the ring reach.
const HALO: f32 = 1.62;
const TILES: f32 = 15.0;
/// How far from the top the animal goes on something round, as a part of its radius.
const ROUND_REACH: f32 = 0.717;

/// Distance from one tower to the next, and how many dots wide a tower is.
const STREET: f32 = 23.0;
const TOWER: usize = 4;
const FLOOR: f32 = 4.6;

/// How flat the disc lies.
const TILT: f32 = 0.4;

const WAVE_STEP: f32 = 4.0;

const ROAD_STEP: f32 = 4.8;
const ROAD_ROWS: usize = 34;
/// Half its width, in lanes.
const ROAD_HALF: f32 = 2.1;

const STREAMS: usize = 17;

/// The light that flies into the dial or out of it: in how many places, and how many dots long each one is.
const RAYS: usize = 130;
const TRAIL: usize = 9;

/// How large the dial is. That leaves room for the figures around it.
pub fn dial(room: Vec2) -> f32 {
    (room.y - 20.0).min(room.x * 0.7)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Subject {
    /// The drive, from empty at the left to full at the right. Shares: in use, and how much of that can go.
    Ring,
    /// Dust. Parts: how big the heap is. Shares: how much of it is chosen.
    Heap,
    /// A tower for each file. Parts: their heights.
    City,
    /// The drive, spinning. Shares: in use, and how much of that is for hibernation.
    Disc,
    /// A ball for each app. Parts: their sizes.
    Planets,
    /// A ray for each app that can start with Windows. Parts: their lengths, or 0 for those that are off.
    Sun,
    /// A line for each running app, the first one at the back. Parts: their memory, and then how busy they are.
    Waves,
    /// Shares: 1 at full speed.
    Road,
    /// Shares: 1 while connected.
    Globe,
    /// Air that flows around the animal. Shares: how much of it is fast.
    Wind,
    /// Speed. Shares: how far it is on the scale, and 1 while data goes out instead of in. Parts: 1 while data moves.
    Dial,
}

/// What a picture shows. All parts and shares go from 0 to 1.
pub struct Picture {
    pub kind: Subject,
    pub parts: Vec<f32>,
    pub shares: [f32; 2],
    /// Something is still being looked up, or going on.
    pub busy: bool,
}

impl Picture {
    pub fn new(kind: Subject) -> Self {
        Self { kind, parts: Vec::new(), shares: [0.0; 2], busy: false }
    }

    pub fn parts(self, parts: impl IntoIterator<Item = f32>) -> Self {
        Self { parts: parts.into_iter().map(|p| p.clamp(0.0, 1.0)).collect(), ..self }
    }

    pub fn shares(self, first: f32, second: f32) -> Self {
        Self { shares: [first.clamp(0.0, 1.0), second.clamp(0.0, 1.0)], ..self }
    }

    pub fn busy(self, busy: bool) -> Self {
        Self { busy, ..self }
    }
}

/// One dot of a picture. What `a` and `b` mean depends on the picture.
pub struct Spot {
    pub home: Vec2,
    pub a: f32,
    pub b: f32,
    pub part: u16,
}

/// How a dot looks right now. A size of 0 hides it.
#[derive(Clone, Copy)]
pub struct Look {
    pub at: Vec2,
    pub size: f32,
    pub color: Color32,
}

/// Everything that changes from frame to frame.
pub struct Moment<'a> {
    pub t: &'a Theme,
    pub clock: f32,
    /// How far the road or the air has come.
    pub ride: f32,
    /// Where the light comes from.
    pub lamp: [f32; 3],
    /// The middle of the animal.
    pub pet: Vec2,
    /// The part under the pointer.
    pub picked: Option<usize>,
    pub parts: &'a [f32],
    pub shares: [f32; 2],
    pub busy: bool,
}

/// A ball or a tower.
struct Body {
    middle: Vec2,
    size: f32,
}

/// A picture whose dots have been laid out.
pub struct Model {
    pub kind: Subject,
    /// Half the width and the whole height. For the ring, the radius.
    pub room: Vec2,
    /// The parts it was laid out for.
    pub built_for: Vec<f32>,
    bodies: Vec<Body>,
}

impl Model {
    pub fn new(picture: &Picture, room: Vec2) -> (Self, Vec<Spot>) {
        let mut model = Self { kind: picture.kind, room, built_for: picture.parts.clone(), bodies: Vec::new() };
        let mut spots = Vec::new();
        match picture.kind {
            Subject::Ring => lay_ring(room.x, &mut spots),
            Subject::Heap => {
                let size = picture.parts.first().copied().unwrap_or_default();
                lay_where(room, &mut spots, |x, up| {
                    let top = heap(x / room.x, size) * room.y;
                    (up < top).then(|| (up / top, grain(x as i32, up as i32), 0))
                });
            }
            Subject::City => model.lay_city(&picture.parts, &mut spots),
            Subject::Disc => model.lay_disc(&mut spots),
            Subject::Planets => model.lay_planets(&picture.parts, &mut spots),
            Subject::Sun => model.lay_sun(&picture.parts, &mut spots),
            Subject::Waves => {
                let columns = model.wave_columns();
                for row in 0..picture.parts.len() / 2 {
                    for column in 0..columns {
                        let x = column as f32 * WAVE_STEP - room.x;
                        spots.push(Spot { home: vec2(x, 0.0), a: x / room.x, b: 0.0, part: row as u16 });
                    }
                }
            }
            Subject::Road => {
                for _ in 0..ROAD_ROWS {
                    for column in 0..model.road_columns() {
                        let x = room.x - column as f32 * ROAD_STEP;
                        spots.push(Spot { home: vec2(x, 0.0), a: x, b: 0.0, part: 0 });
                    }
                }
            }
            Subject::Globe => model.lay_globe(&mut spots),
            Subject::Dial => {
                lay_ring(dial(room), &mut spots);
                spots.retain(|s| s.part == 0);
                for i in 0..RAYS * TRAIL {
                    let ray = (i / TRAIL) as i32;
                    spots.push(Spot { home: Vec2::ZERO, a: (grain(ray, 3) * 0.94 + 0.03) * PI, b: grain(ray, 11), part: 1 + (i % TRAIL) as u16 });
                }
            }
            Subject::Wind => {
                let columns = (room.x * 2.7 / 5.0) as usize;
                for stream in 0..STREAMS {
                    for column in 0..columns {
                        let x = room.x - column as f32 * 5.0;
                        spots.push(Spot { home: vec2(x, 0.0), a: x, b: (stream as f32 + 0.6) / STREAMS as f32, part: stream as u16 });
                    }
                }
            }
        }
        (model, spots)
    }

    /// Whether the dots have to be laid out again to show this.
    pub fn is_built_for(&self, picture: &Picture, room: Vec2) -> bool {
        self.kind == picture.kind && self.room == room && match self.kind {
            Subject::Heap | Subject::City | Subject::Planets | Subject::Sun => self.built_for == picture.parts,
            _ => self.built_for.len() == picture.parts.len(),
        }
    }

    /// Whether it moves by itself, so it needs more frames to look smooth.
    pub fn flows(&self) -> bool {
        matches!(self.kind, Subject::Waves | Subject::Road | Subject::Globe | Subject::Wind | Subject::Disc)
    }

    // ---- Where the animal can stand -------------------------------------------------------

    /// How high the picture is at `x`. None where there is nothing to stand on.
    pub fn height(&self, x: f32, m: &Moment) -> Option<f32> {
        let round = |radius: f32, flat: f32, up: f32| (x.abs() < radius).then(|| up + flat * (radius * radius - x * x).sqrt() - 1.0);
        match self.kind {
            Subject::Ring => round(self.room.x, 1.0, 0.0),
            Subject::Dial => round(dial(self.room), 1.0, 0.0),
            Subject::Heap => (x.abs() < self.room.x).then(|| heap(x / self.room.x, self.built_for.first().copied().unwrap_or_default()) * self.room.y),
            Subject::City => self.bodies.iter().find(|b| (b.middle.x - x).abs() <= STREET / 2.0).map(|b| b.size),
            Subject::Disc => {
                let (radius, middle) = self.disc();
                round(radius, TILT, middle)
            }
            Subject::Planets => {
                let tops = self.bodies.iter().filter(|b| (x - b.middle.x).abs() < b.size).map(|b| (b.size.powi(2) - (x - b.middle.x).powi(2)).sqrt() - b.middle.y);
                tops.reduce(f32::max)
            }
            Subject::Sun => round(self.sun(), 1.0, 0.0),
            Subject::Waves => (x.abs() < self.room.x).then(|| {
                let rows = m.parts.len() / 2;
                (0..rows).map(|row| self.wave(x / self.room.x, row, rows, m)).fold(0.0, f32::max)
            }),
            Subject::Road => (x.abs() < self.room.x).then_some(7.0),
            Subject::Globe => {
                let (radius, middle) = self.globe();
                round(radius, 1.0, middle)
            }
            Subject::Wind => (x.abs() < self.room.x).then_some(0.0),
        }
    }

    /// How far from the middle it goes by itself.
    pub fn reach(&self) -> f32 {
        match self.kind {
            Subject::Ring => self.room.x * ROUND_REACH,
            Subject::Dial => dial(self.room) * ROUND_REACH,
            Subject::Heap => self.room.x * 0.6,
            Subject::City => self.bodies.len() as f32 * STREET / 2.0 - STREET / 2.0,
            Subject::Disc => self.disc().0 * 0.75,
            Subject::Planets => self.bodies.iter().map(|b| b.middle.x.abs()).fold(20.0, f32::max),
            Subject::Sun => self.sun() * ROUND_REACH,
            Subject::Waves => self.room.x * 0.6,
            Subject::Road => 14.0,
            Subject::Globe => self.globe().0 * 0.6,
            Subject::Wind => self.room.x * 0.7,
        }
    }

    /// A good place to stand close to `x`.
    pub fn settle(&self, x: f32) -> f32 {
        let x = x.clamp(-self.reach(), self.reach());
        match self.kind {
            Subject::City => self.bodies.iter().map(|b| b.middle.x).min_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs())).unwrap_or(x),
            _ => x,
        }
    }

    /// Where the animal wants to be, if this picture has such a place. On the dial it runs up to the speed.
    pub fn goal(&self, m: &Moment) -> Option<f32> {
        (self.kind == Subject::Dial).then(|| self.settle(-(m.shares[0] * PI).cos() * dial(self.room)))
    }

    /// Which part is at this place.
    pub fn pick(&self, at: Vec2, m: &Moment) -> Option<usize> {
        match self.kind {
            Subject::City => self.bodies.iter().position(|b| (b.middle.x - at.x).abs() <= STREET / 2.0 && (0.0..b.size + 6.0).contains(&-at.y)),
            Subject::Planets => self.bodies.iter().position(|b| (b.middle - at).length() <= b.size),
            Subject::Sun => {
                let (count, away) = (self.built_for.len(), at.length());
                let along = 1.0 - (-at.y).atan2(at.x) / PI;
                (at.y < 0.0 && away > self.sun() && away < self.sun() + 70.0).then(|| ((along * count as f32) as usize).min(count.saturating_sub(1)))
            }
            Subject::Waves => {
                let rows = m.parts.len() / 2;
                // The front ones hide those behind them.
                (0..rows).rev().find(|&row| at.x.abs() < self.room.x && at.y < 0.0 && self.wave(at.x / self.room.x, row, rows, m) + 3.0 >= -at.y)
            }
            _ => None,
        }
    }

    // ---- What it looks like ---------------------------------------------------------------

    pub fn look(&self, spots: &[Spot], m: &Moment, looks: &mut Vec<Look>) {
        looks.clear();
        looks.reserve(spots.len());
        match self.kind {
            Subject::Ring => looks.extend(spots.iter().map(|s| look_ring(s, m))),
            Subject::Heap => looks.extend(spots.iter().map(|s| self.look_heap(s, m))),
            Subject::City => looks.extend(spots.iter().map(|s| look_city(s, m))),
            Subject::Disc => looks.extend(spots.iter().map(|s| self.look_disc(s, m))),
            Subject::Planets => looks.extend(spots.iter().map(|s| look_planet(s, m))),
            Subject::Sun => looks.extend(spots.iter().map(|s| look_sun(s, m))),
            Subject::Waves => self.look_waves(spots, m, looks),
            Subject::Road => self.look_road(spots, m, looks),
            Subject::Globe => looks.extend(spots.iter().map(|s| self.look_globe(s, m))),
            Subject::Wind => looks.extend(spots.iter().map(|s| self.look_wind(s, m))),
            Subject::Dial => looks.extend(spots.iter().map(|s| self.look_dial(s, m))),
        }
    }

    fn look_heap(&self, s: &Spot, m: &Moment) -> Look {
        let size = self.built_for.first().copied().unwrap_or_default();
        let q = s.home.x / self.room.x;
        let slope = (heap(q + 0.02, size) - heap(q - 0.02, size)) * self.room.y / (0.04 * self.room.x);
        let steep = (1.0 + slope * slope).sqrt();
        let side = ((-slope * m.lamp[0] - m.lamp[1]) / steep).max(0.0);
        let glint = if s.b > 0.93 { 0.35 * (m.clock * 2.0 + s.b * 900.0).sin().max(0.0) } else { 0.0 };
        let scan = if m.busy { 0.5 * wave((q * 0.5 + 0.5) - (m.clock * 0.6).fract() * 1.4 + 0.2, 0.12) } else { 0.0 };
        let bright = (0.12 + 0.88 * side) * (0.22 + 0.78 * s.a.powf(1.4)) * (0.78 + 0.32 * s.b) + glint + scan;
        // The dust that was chosen lies on top.
        let chosen = if s.a > 1.0 - m.shares[0] { 1.0 } else { 0.0 };
        shaded(m.t, s.home, bright.min(1.0), chosen)
    }

    fn look_disc(&self, s: &Spot, m: &Moment) -> Look {
        let (radius, middle) = self.disc();
        match s.part {
            0 => {
                let (away, angle) = (s.a, s.b);
                if away > 0.955 || (0.2..0.24).contains(&away) {
                    return shaded(m.t, s.home, 0.8, 0.0);
                }
                let shine = (2.0 * (angle - 0.75 + m.lamp[0] * 0.5)).cos().max(0.0).powi(6);
                let groove = 0.85 + 0.15 * (away * 46.0).sin();
                if away < 0.2 {
                    return shaded(m.t, s.home, 0.35 + 0.6 * shine, 0.0);
                }
                let turn = (angle / TAU + m.ride * 0.004).rem_euclid(1.0);
                let bright = (0.28 + 0.72 * shine) * groove;
                match () {
                    _ if turn >= m.shares[0] => faint(m.t, s.home, 0.24 + 0.3 * shine),
                    _ if turn >= m.shares[0] - m.shares[1] => shaded(m.t, s.home, bright.max(0.4), 1.0),
                    _ => shaded(m.t, s.home, bright, 0.0),
                }
            }
            1 => shaded(m.t, s.home, 0.14 + 0.3 * (1.0 - (s.home.x / radius).abs()), 0.0),
            _ => {
                // The arm reads closer to the middle and further out by turns.
                let head = radius * (0.56 + 0.22 * (m.ride * 0.03).sin());
                let (from, to) = (vec2(radius * 1.04, -26.0), vec2(head * 0.94, -middle + TILT * head * 0.34));
                let along = to - from;
                let side = along.normalized().rot90() * s.b * lerp(6.5..=3.0, s.a);
                shaded(m.t, from + along * s.a + side + vec2(0.0, -7.0), 1.0 - 0.45 * s.b.abs(), if s.a > 0.93 { 1.0 } else { 0.0 })
            }
        }
    }

    fn look_waves(&self, spots: &[Spot], m: &Moment, looks: &mut Vec<Look>) {
        let (rows, columns) = (m.parts.len() / 2, self.wave_columns());
        if rows == 0 {
            return;
        }
        // From the front to the back: what is lower than something in front of it can't be seen.
        looks.resize(spots.len(), Look { at: Vec2::ZERO, size: 0.0, color: Color32::TRANSPARENT });
        for column in 0..columns {
            let mut hidden = -1.0f32;
            for row in (0..rows).rev() {
                let i = row * columns + column;
                let s = &spots[i];
                let up = self.wave(s.a, row, rows, m);
                let base = self.wave_base(row, rows);
                let rise = ((up - base) / (self.room.y * 0.5)).clamp(0.0, 1.0);
                let ends = smooth(1.0, 0.8, s.a.abs());
                let heat = if m.picked == Some(row) { 1.0 } else { m.parts[rows + row].min(1.0) * smooth(0.02, 0.2, rise) };
                let bright = 0.16 + 0.84 * smooth(0.0, 0.5, rise);
                let mut look = shaded(m.t, vec2(s.home.x, -up), bright, heat);
                look.size = (1.0 + 0.75 * bright) * if up > hidden + 2.0 { 1.0 } else { 0.0 };
                look.color = look.color.gamma_multiply(ends);
                looks[i] = look;
                hidden = hidden.max(up);
            }
        }
    }

    fn look_road(&self, spots: &[Spot], m: &Moment, looks: &mut Vec<Look>) {
        const LANE: f32 = 30.0;
        let columns = self.road_columns();
        let (whole, part) = ((m.ride * 0.05).floor(), (m.ride * 0.05).fract());
        let (lane, boost) = (LANE * self.room.x / 200.0, m.shares[0]);
        looks.resize(spots.len(), Look { at: Vec2::ZERO, size: 0.0, color: Color32::TRANSPARENT });
        for column in 0..columns {
            let mut hidden = -1.0f32;
            // From the front to the back, like the waves.
            for row in 0..ROAD_ROWS {
                let i = row * columns + column;
                let x = spots[i].a;
                let deep = row as f32 + 1.0 - part;
                let near = 1.0 / (1.0 + deep * 0.2);
                let (across, world) = (x / (lane * near), row as f32 + whole);
                let hill = smooth(ROAD_HALF + 0.3, 8.5, across.abs()) * (0.12 + 1.15 * hills(across * 0.3, world * 0.3).powf(1.4));
                let up = 4.0 + self.room.y * (0.5 * (1.0 - near) + 0.66 * hill * near.powf(0.5));
                let half_dot = 0.5 * ROAD_STEP / (lane * near);
                let edge = (across.abs() - ROAD_HALF).abs() <= half_dot;
                let middle = across.abs() <= half_dot && (world as i32).rem_euclid(4) < 2;
                let seen = up > hidden + 1.6 && (edge || middle || across.abs() > ROAD_HALF);
                hidden = hidden.max(up);
                if !seen {
                    continue;
                }
                // At full speed, light runs along the ground towards the viewer.
                let run = boost * wave((world * 0.11).fract() - 0.5, 0.2);
                let line = edge || middle;
                let bright = if line { 1.0 } else { 0.14 + 0.9 * hill + 0.25 * run };
                let heat = boost * if line { 1.0 } else { smooth(0.3, 0.75, hill).max(0.7 * run) };
                let fog = smooth(ROAD_ROWS as f32, ROAD_ROWS as f32 * 0.6, deep) * smooth(0.0, 1.0, deep);
                let mut look = shaded(m.t, vec2(x, -up), bright, heat);
                look.size = (0.75 + 0.95 * near) * if line { 1.25 } else { 0.8 + 0.35 * bright.min(1.0) };
                look.color = look.color.gamma_multiply(fog * self.veil(x));
                looks[i] = look;
            }
        }
    }

    fn look_globe(&self, s: &Spot, m: &Moment) -> Look {
        let (radius, middle) = self.globe();
        let turn = m.clock * 0.09 + 0.3;
        if s.part > 0 {
            // A message on its way from one place to another.
            let (from, to) = CITIES[(s.part as usize - 1) % CITIES.len()];
            let (from, to) = (on_globe(from, turn), on_globe(to, turn));
            let mut at = [0, 1, 2].map(|i| lerp(from[i]..=to[i], s.a));
            let length = at.iter().map(|v| v * v).sum::<f32>().sqrt().max(0.01);
            let lift = 1.0 + 0.34 * (s.a * PI).sin();
            at = at.map(|v| v / length * lift);
            let place = vec2(at[0] * radius, -middle - at[1] * radius);
            let behind = at[2] < 0.0 && at[0].hypot(at[1]) < 1.0;
            let run = (m.clock * 0.35 + s.part as f32 * 0.37).fract() * 1.5;
            let trail = if s.a < run { (1.0 - (run - s.a) * 2.6).max(0.0) } else { 0.0 };
            let mut look = shaded(m.t, place, 0.4 + 0.6 * trail, 1.0);
            look.size = if behind || place.y > -1.0 { 0.0 } else { (0.75 + 1.1 * trail) * m.shares[0] };
            look.color = look.color.gamma_multiply(0.35 + 0.65 * trail);
            return look;
        }
        let out = (1.0 - s.a * s.a - s.b * s.b).max(0.0).sqrt();
        let shine = (s.a * m.lamp[0] - s.b * m.lamp[1] + out * m.lamp[2]).max(0.0);
        let (sin, cos) = LEAN.sin_cos();
        let (up, front) = (s.b * cos + out * sin, out * cos - s.b * sin);
        let (east, north) = (s.a.atan2(front) - turn, up.clamp(-1.0, 1.0).asin());
        if is_land(east, north) {
            return shaded(m.t, s.home, 0.22 + 0.78 * shine, 0.0);
        }
        let edge = smooth(0.9, 1.0, s.a.hypot(s.b));
        faint(m.t, s.home, 0.13 + 0.16 * shine + 0.4 * edge)
    }

    fn look_wind(&self, s: &Spot, m: &Moment) -> Look {
        const AROUND: f32 = 30.0;
        // Every stream bends around the animal, wherever it is.
        let (start, x) = (s.b * self.room.y, s.a - m.pet.x);
        let far = start + m.pet.y;
        let far = if far.abs() < 0.5 { 0.5 } else { far };
        let mut up = far;
        for _ in 0..5 {
            up = far + AROUND * AROUND * up / (x * x + up * up).max(AROUND * AROUND * 0.6);
        }
        let place = vec2(s.a, m.pet.y - up);
        // The streams at the top are the slow ones, as many as there are slow settings.
        let fast = smooth(0.0, 0.06, m.shares[0] - (s.part as f32 + 0.5) / STREAMS as f32);
        let own = grain(s.part as i32, 7);
        let along = (s.a / lerp(70.0..=190.0, fast) - m.ride * lerp(0.0012..=0.012, fast) * (0.8 + 0.4 * own) + own * 9.0).rem_euclid(1.0);
        let gust = along.powf(2.2) * smooth(1.0, 0.985, along);
        let press = smooth(20.0, 0.0, (up - far).abs()).mul_add(-0.35, 0.35);
        let mut look = shaded(m.t, place, (0.08 + gust * lerp(0.4..=0.95, fast) + press * gust).min(1.0), fast * smooth(0.15, 0.6, gust));
        look.size = 0.7 + 1.15 * gust;
        look.color = look.color.gamma_multiply(self.veil(s.a) * lerp(0.55..=1.0, gust));
        look
    }

    fn look_dial(&self, s: &Spot, m: &Moment) -> Look {
        let (share, flow) = (m.shares[0], m.parts.first().copied().unwrap_or_default());
        if s.part > 0 {
            // Light on its way in or out. The faster the line, the quicker it is.
            let behind = (s.part - 1) as f32 / TRAIL as f32;
            let along = (s.b * 7.0 + m.ride * 0.004 * (0.7 + 0.6 * s.b)).fract() - behind * lerp(0.05..=0.16, share);
            let away = lerp(lerp(2.3..=1.17, along)..=lerp(1.17..=2.3, along), m.shares[1]);
            let place = vec2(-s.a.cos(), -s.a.sin()) * away * dial(self.room);
            let strength = flow * smooth(0.0, 0.12, along) * smooth(1.0, 0.92, along) * (1.0 - 0.85 * behind) * self.veil(place.x);
            let mut look = shaded(m.t, place, 1.0, smooth(0.0, 0.3, behind));
            look.size = if strength < 0.02 { 0.0 } else { (1.0 + 0.95 * (away - 1.17)) * (1.0 - 0.45 * behind) };
            look.color = look.color.gamma_multiply(strength);
            return look;
        }
        // Three tiles from one figure to the next.
        let bright = light(s.home.normalized(), s.b, m.lamp) * seams(s.a * 21.0 / TILES, s.b, 0.0);
        if s.a >= share {
            // Before any data moves, it sends out rings like a sonar.
            let ring = if m.busy { wave(s.b * 0.5 + 0.5 - (m.clock * 0.9).fract() * 1.7 + 0.35, 0.3) * (1.0 - flow) } else { 0.0 };
            return Look { at: s.home, size: 0.85 + 1.0 * ring, color: mix(m.t.bg, m.t.ink, 0.2 + 0.55 * ring) };
        }
        let tip = smooth(0.05, 0.0, share - s.a);
        let glint = if m.busy { wave(s.a - (m.clock * 0.8).fract() * (share + 0.3), 0.09) } else { 0.0 };
        let look = shaded(m.t, s.home, bright + 0.35 * glint + 0.3 * tip, 1.0);
        Look { size: look.size.max(1.65), color: mix(look.color, m.t.ink, 0.55 * tip * flow), ..look }
    }

    /// The wide pictures fade out towards the text at the left, and at the edge of the page.
    fn veil(&self, x: f32) -> f32 {
        let q = x / self.room.x;
        smooth(-1.25, -0.55, q) * smooth(1.02, 0.86, q)
    }

    // ---- Shapes ---------------------------------------------------------------------------

    fn lay_city(&mut self, heights: &[f32], spots: &mut Vec<Spot>) {
        let count = heights.len().min(self.towers());
        // Mixed up, because a row of ever smaller towers looks like a chart.
        let step = [7, 5, 3, 11, 1].into_iter().find(|s| !count.is_multiple_of(*s)).unwrap_or(1);
        for (i, share) in heights.iter().take(count).enumerate() {
            let place = (count / 2 + i * step) % count;
            let x = (place as f32 - (count as f32 - 1.0) / 2.0) * STREET;
            let floors = ((share * self.room.y / FLOOR) as usize).max(2);
            for floor in 0..floors {
                for column in 0..TOWER {
                    let home = vec2(x + (column as f32 - (TOWER as f32 - 1.0) / 2.0) * FLOOR, -(floor as f32 + 0.5) * FLOOR);
                    let b = if floor + 1 == floors { -1.0 } else { floor as f32 };
                    spots.push(Spot { home, a: column as f32, b, part: i as u16 });
                }
            }
            self.bodies.push(Body { middle: vec2(x, 0.0), size: floors as f32 * FLOOR });
        }
    }

    /// How many towers fit.
    pub fn towers(&self) -> usize {
        towers(self.room.x)
    }

    fn disc(&self) -> (f32, f32) {
        let radius = (self.room.x * 0.86).min((self.room.y - 10.0) / (2.0 * TILT));
        (radius, radius * TILT + 10.0)
    }

    fn lay_disc(&self, spots: &mut Vec<Spot>) {
        let (radius, middle) = self.disc();
        lay_where(vec2(radius + 2.0, middle * 2.0), spots, |x, up| {
            let (across, deep) = (x / radius, (up - middle) / (radius * TILT));
            let away = across.hypot(deep);
            if away <= 1.0 {
                return (away > 0.07).then(|| (away, deep.atan2(across), 0));
            }
            // The side of the disc, below its front edge.
            let edge = middle - TILT * (radius * radius - x * x).max(0.0).sqrt();
            (across.abs() < 1.0 && up < edge && up > edge - 8.0).then_some((0.0, 0.0, 1))
        });
        for along in 0..30 {
            for across in -1..=1 {
                spots.push(Spot { home: Vec2::ZERO, a: along as f32 / 29.0, b: across as f32, part: 2 });
            }
        }
    }

    /// Drops one ball after the other, each to the lowest place where it fits.
    fn lay_planets(&mut self, sizes: &[f32], spots: &mut Vec<Spot>) {
        let most = (self.room.y * 0.4).min(self.room.x * 0.32);
        for share in sizes {
            let size = (most * share).max(8.0);
            let mut places = vec![vec2(-self.room.x * 0.12, -size)];
            for (i, a) in self.bodies.iter().enumerate() {
                let side = ((a.size + size).powi(2) - (-size - a.middle.y).powi(2)).max(0.0).sqrt();
                places.extend([vec2(a.middle.x - side, -size), vec2(a.middle.x + side, -size)]);
                for b in &self.bodies[..i] {
                    let (between, (ra, rb)) = (b.middle - a.middle, (a.size + size, b.size + size));
                    let apart = between.length();
                    let along = (ra * ra - rb * rb + apart * apart) / (2.0 * apart);
                    let aside = ra * ra - along * along;
                    if aside > 0.0 {
                        let (foot, out) = (a.middle + between / apart * along, between.rot90() / apart * aside.sqrt());
                        places.extend([foot + out, foot - out]);
                    }
                }
            }
            let fits = |p: &Vec2| {
                p.x.abs() + size <= self.room.x && p.y <= 0.1 - size && size - p.y <= self.room.y && self.bodies.iter().all(|b| (b.middle - *p).length() >= b.size + size - 0.1)
            };
            let cost = |p: &Vec2| -p.y + 0.22 * p.x.abs();
            let Some(middle) = places.into_iter().filter(fits).min_by(|a, b| cost(a).total_cmp(&cost(b))) else { continue };
            let part = self.bodies.len() as u16;
            let rows = (size / ROW) as i32 + 1;
            for row in -rows..=rows {
                for column in -rows - 1..=rows + 1 {
                    let shift = if row % 2 == 0 { 0.0 } else { 0.5 };
                    let from = vec2((column as f32 + shift) * PITCH, row as f32 * ROW);
                    // A little smaller than it is, so the balls stay apart.
                    let (a, b) = (from.x / (size - 1.2), -from.y / (size - 1.2));
                    if a.hypot(b) <= 1.0 {
                        spots.push(Spot { home: middle + from, a, b, part });
                    }
                }
            }
            self.bodies.push(Body { middle, size });
        }
    }

    fn sun(&self) -> f32 {
        (self.room.y * 0.62).min(self.room.x * 0.5)
    }

    fn lay_sun(&self, rays: &[f32], spots: &mut Vec<Spot>) {
        let radius = self.sun();
        lay_where(vec2(radius + 1.0, radius), spots, |x, up| {
            let (up, away) = (up / radius, x.hypot(up) / radius);
            // Slits that get wider towards the ground.
            let slit = up < 0.62 && (up * 7.0).fract() < 0.16 + 0.4 * (1.0 - up / 0.62);
            (away <= 1.0 && !slit).then_some((up, away, 0))
        });
        let count = rays.len();
        for (i, length) in rays.iter().enumerate() {
            let angle = PI * (1.0 - (i as f32 + 0.5) / count as f32);
            let out = vec2(angle.cos(), -angle.sin());
            let dots = if *length > 0.0 { 3 + (length * (self.room.y - radius - 14.0).max(20.0) / 4.8) as usize } else { 1 };
            for dot in 0..dots {
                spots.push(Spot { home: out * (radius + 11.0 + dot as f32 * 4.8), a: dot as f32, b: *length, part: i as u16 + 1 });
            }
        }
    }

    fn road_columns(&self) -> usize {
        (self.room.x * 2.6 / ROAD_STEP) as usize
    }

    fn wave_columns(&self) -> usize {
        (self.room.x * 2.0 / WAVE_STEP) as usize + 1
    }

    fn wave_base(&self, row: usize, rows: usize) -> f32 {
        5.0 + (rows - 1 - row) as f32 * (self.room.y * 0.42 / rows as f32)
    }

    /// How high the line of an app is.
    fn wave(&self, q: f32, row: usize, rows: usize, m: &Moment) -> f32 {
        let own = row as f32;
        let hill = 0.5 + 0.5 * (q * 6.3 + own * 2.4 + m.clock * 0.5).sin();
        let peaks = 0.5 + 0.5 * (q * 14.0 - own * 1.7 - m.clock * 0.8).sin();
        let small = 0.5 + 0.5 * (q * 27.0 + own * 5.1 + m.clock * 1.2).sin();
        let shiver = m.parts[rows + row] * 0.3 * (q * 45.0 + m.clock * 9.0).sin();
        let shape = 0.12 + 0.5 * hill * peaks + 0.28 * peaks * small + 0.22 * hill + shiver;
        self.wave_base(row, rows) + self.room.y * 0.72 * m.parts[row] * shape.max(0.0) * (-(q / 0.46).powi(2)).exp()
    }

    /// The radius of the globe, and how high its middle is. The lower half is behind what it stands on.
    fn globe(&self) -> (f32, f32) {
        let radius = (self.room.y * 0.84).min(self.room.x * 0.8);
        (radius, self.room.y - radius)
    }

    fn lay_globe(&self, spots: &mut Vec<Spot>) {
        let (radius, middle) = self.globe();
        lay_where(vec2(radius, self.room.y), spots, |x, up| {
            let (a, b) = (x / radius, (up - middle) / radius);
            (a.hypot(b) <= 1.0).then_some((a, b, 0))
        });
        for part in 0..CITIES.len() {
            for i in 0..44 {
                spots.push(Spot { home: Vec2::ZERO, a: i as f32 / 43.0, b: 0.0, part: part as u16 + 1 });
            }
        }
    }
}

/// How many towers fit next to each other.
pub fn towers(half_width: f32) -> usize {
    (half_width * 2.0 / STREET) as usize
}

/// Puts dots on an even grid wherever `inside` wants one. It gets the place and says what to remember.
fn lay_where(room: Vec2, spots: &mut Vec<Spot>, inside: impl Fn(f32, f32) -> Option<(f32, f32, u16)>) {
    let columns = (room.x / PITCH) as i32 + 1;
    for row in 0..=(room.y / ROW) as i32 {
        for column in -columns..=columns {
            let shift = if row % 2 == 0 { 0.0 } else { 0.5 };
            let (x, up) = ((column as f32 + shift) * PITCH, (row as f32 + 0.5) * ROW);
            if let Some((a, b, part)) = inside(x, up) {
                spots.push(Spot { home: vec2(x, -up), a, b, part });
            }
        }
    }
}

// ---- The ring ------------------------------------------------------------------------------

/// The ring is part 0: `a` goes from 0 at the left to 1 at the right, `b` from -1 at the hole to 1 at the outside.
/// The halo is part 1: `a` is how strong a dot is, and `b` its size.
fn lay_ring(radius: f32, spots: &mut Vec<Spot>) {
    let (inner, outer) = (radius * HOLE, radius * HALO);
    for row in 0..(outer / ROW) as i32 {
        let columns = (outer / PITCH) as i32;
        for column in -columns..=columns {
            let shift = if row % 2 == 0 { 0.0 } else { 0.5 };
            let mut home = vec2((column as f32 + shift) * PITCH, -(row as f32 + 0.5) * ROW);
            let away = home.length();
            if (inner..=radius).contains(&away) {
                spots.push(Spot { home, a: 1.0 - (-home.y).atan2(home.x) / PI, b: (away - inner) / (radius - inner) * 2.0 - 1.0, part: 0 });
                continue;
            }
            // Two bands around the ring: a fine one close by and a coarse one further out.
            let band = (away / radius - 1.0) / (HALO - 1.0);
            let hill = |middle: f32, width: f32| (-((band - middle) / width).powi(2)).exp();
            let fine = band < 0.36;
            if band < 0.05 || !(fine || row % 2 == 0 && column % 2 == 0) {
                continue;
            }
            let strength = if fine { 0.2 * hill(0.2, 0.09) } else { 0.27 * hill(0.64, 0.17) } * smooth(0.02, 0.4, -home.y / away);
            if strength < 0.015 {
                continue;
            }
            let jitter = if fine { 1.2 } else { 3.2 };
            home += vec2(grain(column, row) - 0.5, grain(row, column) - 0.5) * jitter;
            spots.push(Spot { home, a: strength, b: if fine { 0.75 } else { 1.05 }, part: 1 });
        }
    }
}

fn look_ring(s: &Spot, m: &Moment) -> Look {
    let t = m.t;
    if s.part == 1 {
        return Look { at: s.home, size: s.b, color: t.ink.gamma_multiply(s.a) };
    }
    let [used, clearable] = m.shares;
    let turn = m.clock * if m.busy { 1.2 } else { 0.05 };
    let bright = light(s.home.normalized(), s.b, m.lamp) * seams(s.a, s.b, turn);
    if m.busy {
        let near = wave(s.a - (m.clock * 0.7).fract() * 1.4 + 0.2, 0.14);
        let tone = if t.dark { bright } else { 1.0 - 0.8 * bright };
        return Look { at: s.home, size: 0.8 + (PITCH * (0.2 + 0.31 * tone.sqrt()) - 0.8) * near, color: mix(t.bg, t.ink, 0.16 + 0.6 * near * tone) };
    }
    match () {
        _ if s.a >= used => Look { at: s.home, size: 0.8, color: mix(t.bg, t.ink, 0.2) },
        _ if s.a >= used - clearable => {
            let look = shaded(t, s.home, bright, 1.0);
            Look { size: look.size.max(1.65), ..look }
        }
        _ => shaded(t, s.home, bright, 0.0),
    }
}

/// How bright a spot on the ring is, seen as a round tube with a lip around the hole.
pub fn light(outward: Vec2, across: f32, lamp: [f32; 3]) -> f32 {
    let up = (1.0 - across * across).max(0.0).sqrt();
    let shine = outward.x * across * lamp[0] + outward.y * across * lamp[1] + up * lamp[2];
    let lip = 0.55 * smooth(0.84, 0.93, -across);
    (0.05 + 0.95 * shine.max(0.0) + lip).min(1.0)
}

/// The ring is made of tiles. The dark lines between them show that it turns.
fn seams(along: f32, across: f32, turn: f32) -> f32 {
    let tile = (along * TILES + turn).rem_euclid(1.0);
    if tile < 0.09 || (across - 0.28).abs() < 0.045 { 0.42 } else { 1.0 }
}

// ---- Towers, balls and the sun -------------------------------------------------------------

fn look_city(s: &Spot, m: &Moment) -> Look {
    let picked = m.picked == Some(s.part as usize);
    let side: f32 = [0.86, 0.4, 0.34, 0.2][(s.a as usize).min(3)];
    if s.b < 0.0 {
        return shaded(m.t, s.home, 1.0, if picked { 1.0 } else { 0.0 });
    }
    // Lights go on and off in the windows.
    let window = s.a == 1.0 || s.a == 2.0;
    let own = grain(s.part as i32 * 31 + s.a as i32, s.b as i32);
    let hour = (m.clock * 0.12 + own * 7.0).floor() as i32;
    let lit = window && s.b as i32 % 2 == 1 && grain(s.part as i32 + hour * 13, s.b as i32 * 7 + s.a as i32) < 0.42;
    let search = if m.busy { 0.7 * wave(s.home.x / 400.0 + 0.5 - (m.clock * 0.7).fract() * 1.4 + 0.2, 0.1) } else { 0.0 };
    match () {
        _ if picked => shaded(m.t, s.home, side.max(0.6), 1.0),
        _ if lit => shaded(m.t, s.home, 0.85, 1.0),
        _ => shaded(m.t, s.home, side + search, 0.0),
    }
}

fn look_planet(s: &Spot, m: &Moment) -> Look {
    let out = (1.0 - s.a * s.a - s.b * s.b).max(0.0).sqrt();
    let shine = (s.a * m.lamp[0] - s.b * m.lamp[1] + out * m.lamp[2]).max(0.0);
    let kind = s.part % 4;
    // Bands, or spots that turn with the ball. Both show that it is round.
    let own = s.part as f32 * 1.7;
    let (sin, cos) = (own * 0.37 - 0.5).sin_cos();
    let (up, side) = (s.b * cos + s.a * sin, s.a * cos - s.b * sin);
    let turn = side.atan2(out) + m.clock * (0.12 + 0.05 * (s.part % 3) as f32) + own;
    let mark = match kind {
        1 => (up * 7.0 + 0.25 * (turn * 3.0).sin()).sin() > 0.25,
        2 => (turn * 2.0).sin() * (up * 5.0 + own).cos() > 0.45,
        3 => up.abs() < 0.16,
        _ => false,
    };
    let bright = 0.03 + 0.97 * shine.powf(0.9) * if mark { 0.5 } else { 1.0 } + 0.5 * shine.powi(14);
    let picked = m.picked == Some(s.part as usize) || m.picked.is_none() && s.part.is_multiple_of(5);
    shaded(m.t, s.home, bright.min(1.0), if picked { 1.0 } else { 0.0 })
}

fn look_sun(s: &Spot, m: &Moment) -> Look {
    if s.part == 0 {
        let heat = 0.42 + 0.5 * s.a + 0.12 * (s.home.x * 0.05 + m.clock * 1.4 - s.a * 9.0).sin();
        return shaded(m.t, s.home, heat.min(1.0), 1.0);
    }
    let picked = m.picked == Some(s.part as usize - 1);
    if s.b <= 0.0 {
        return if picked { shaded(m.t, s.home, 1.0, 1.0) } else { faint(m.t, s.home, 0.35) };
    }
    let pulse = wave((s.a * 0.09 - m.clock * 0.55 + s.part as f32 * 0.13).rem_euclid(1.0) - 0.5, 0.3);
    shaded(m.t, s.home, 0.35 + 0.65 * pulse, if picked { 1.0 } else { 0.0 })
}

/// The outline of the heap, from 0 to 1. `q` goes from -1 at the left to 1 at the right.
fn heap(q: f32, size: f32) -> f32 {
    let bump = |middle: f32, width: f32| (-((q - middle) / width).powi(2)).exp();
    let spread = 0.55 + 0.45 * size;
    let shape = 0.86 * bump(-0.04, 0.3 * spread) + 0.34 * bump(-0.5 * spread, 0.2) + 0.42 * bump(0.44 * spread, 0.2) + 0.12 * bump(0.0, 0.7);
    (shape * (0.1 + 0.9 * size) + 0.02).min(1.0) * smooth(1.0, 0.8, q.abs())
}

// ---- The world -----------------------------------------------------------------------------

/// How far the globe leans towards the viewer.
const LEAN: f32 = 0.42;

/// East and north, in degrees. Far apart, so the lines go all around.
const CITIES: [((f32, f32), (f32, f32)); 9] = [
    ((-74.0, 41.0), (0.0, 51.0)), ((0.0, 51.0), (55.0, 25.0)), ((55.0, 25.0), (104.0, 1.0)), ((104.0, 1.0), (140.0, 36.0)), ((140.0, 36.0), (-122.0, 38.0)),
    ((-122.0, 38.0), (-74.0, 41.0)), ((-46.0, -23.0), (-9.0, 39.0)), ((28.0, -26.0), (19.0, 50.0)), ((151.0, -34.0), (104.0, 1.0)),
];

fn on_globe((east, north): (f32, f32), turn: f32) -> [f32; 3] {
    let (east, north) = (east.to_radians() + turn, north.to_radians());
    let (x, up, front) = (north.cos() * east.sin(), north.sin(), north.cos() * east.cos());
    let (sin, cos) = LEAN.sin_cos();
    [x, up * cos - front * sin, front * cos + up * sin]
}

/// In radians.
fn is_land(east: f32, north: f32) -> bool {
    let row = ((0.5 - north / PI) * 60.0) as usize;
    let column = ((east / TAU + 0.5).rem_euclid(1.0) * 120.0) as u32;
    LAND[row.min(59)] >> column.min(119) & 1 == 1
}

/// The world, three degrees to a step: a number for each row from north to south, with the lowest bit at the far west.
#[rustfmt::skip]
const LAND: [u128; 60] = [
    0x000000000000000000000000000000, 0x000000000000000000000000000000, 0x000000000000000003e01c00000000, 0x00000000000004003fffffc0000000,
    0x000000f0020000003fffc7c0000000, 0x000007ff018000001ffe0000000000, 0x00ffffffd04030001ffc1f63e00780, 0xfffffffffff9fe0003fc78ffffffe0,
    0xfffffffffffff780607870ffffffe0, 0x7ffffffffffffbc000300c3fffffe0, 0x06fffffffffff3c000007c1fffc380, 0x0303fffffffff98c0000fcffff0000,
    0x010ffffffffffffe0001fdfffe0000, 0x000ffffffffffff80000fffffc0000, 0x0003fffffffffff800007ffff80000, 0x0009ffffffde3ff800003ffff80000,
    0x00007fffffdffb1e00001ffff80000, 0x00045fffffdfe00e000007fff80000, 0x00064fffffff00fc000007fff00000, 0x00001fffffff83fe000003ffe00000,
    0x00001fffffffffff0000013f800000, 0x00000fffffdfffff8000000f000000, 0x000007fff8ffffff8000020e000000, 0x000000f9f07fffffc000144e000000,
    0x000010f8f03fffffc0000078000000, 0x000010e0600fffffc00000c0000000, 0x000030c0601fffff80007880000000, 0x00002000001fffff0001fe00000000,
    0x00000c00000fffc60007fc00000000, 0x00000e000007ff800007fc00000000, 0x00011e600003ff80001ffe00000000, 0x000f10400003ff80007ffe00000000,
    0x003c03800001ff0001fffe00000000, 0x000000000001ff0000fffc00000000, 0x000b00000013ff00007ffc00000000, 0x000bc0000019ff00007ff800000000,
    0x001ff0000018ff00007ff000000000, 0x003ffc000008ff00003fe000000000, 0x007ffc000000fe00001ff000000000, 0x007ffc0000007e00000ff000000000,
    0x007ffc0000003c000007f000000000, 0x007e080000001c000003f000000000, 0x40380000000000000001f000000000, 0x400000000000000000007800000000,
    0x100000000000000000007800000000, 0x100000000000000000003800000000, 0x000000000000000000003800000000, 0x000000000000000000001000000000,
    0x000000000000000000000000000000, 0x000000000000000000000000000000, 0x000000000000000000000000000000, 0x000000000000000000000000000000,
    0x00007fffffe0000000010000000000, 0x07ffffffffffffffffff0000000000, 0xffffffffffffffffffff003fffffff, 0xffffffffffffffffffffffffffffff,
    0xffffffffffffffffffffffffffffff, 0xffffffffffffffffffffffffffffff, 0xffffffffffffffffffffffffffffff, 0xffffffffffffffffffffffffffffff,
];

// ---- Light and color -----------------------------------------------------------------------

/// A dot of something solid. `heat` turns it from ink into the accent color.
fn shaded(t: &Theme, at: Vec2, bright: f32, heat: f32) -> Look {
    let bright = bright.clamp(0.0, 1.0);
    // Ink on paper: in a light theme, the shade is where the dots are big.
    let tone = if t.dark { bright } else { 1.0 - 0.8 * bright };
    let share = lerp(0.26 + 0.7 * tone..=0.55 + 0.45 * tone, heat);
    Look { at, size: PITCH * (0.2 + 0.31 * tone.sqrt()), color: mix(t.bg, mix(t.ink, t.accent, heat), share) }
}

/// A dot that only hints at something.
fn faint(t: &Theme, at: Vec2, strength: f32) -> Look {
    Look { at, size: 0.8 + 0.5 * strength, color: mix(t.bg, t.ink, strength) }
}

pub fn smooth(from: f32, to: f32, value: f32) -> f32 {
    let share = ((value - from) / (to - from)).clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}

/// 1 in the middle, and 0 further away than `width`.
fn wave(from_middle: f32, width: f32) -> f32 {
    (1.0 - from_middle.abs() / width).max(0.0)
}

pub fn mix(from: Color32, to: Color32, share: f32) -> Color32 {
    from.lerp_to_gamma(to, share.clamp(0.0, 1.0))
}

/// Rolling hills, from 0 to 1.
fn hills(x: f32, y: f32) -> f32 {
    let (left, top) = (x.floor(), y.floor());
    let (along, down) = (smooth(0.0, 1.0, x - left), smooth(0.0, 1.0, y - top));
    let corner = |i: i32, j: i32| grain(left as i32 + i, top as i32 + j);
    lerp(lerp(corner(0, 0)..=corner(1, 0), along)..=lerp(corner(0, 1)..=corner(1, 1), along), down)
}

/// Always the same number from 0 to 1 for the same two.
fn grain(a: i32, b: i32) -> f32 {
    let mut n = (a as u32).wrapping_mul(0x9E37_79B1) ^ (b as u32).wrapping_mul(0x85EB_CA77);
    n = (n ^ n >> 15).wrapping_mul(0x2C1B_3C6D);
    n = (n ^ n >> 12).wrapping_mul(0x297A_2D39);
    ((n ^ n >> 15) >> 8) as f32 / (1u32 << 24) as f32
}
