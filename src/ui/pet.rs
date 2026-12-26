//! The animal: where it sits, how it hops and falls, and how it is drawn.

use egui::{Color32, Mesh, Pos2, Rect, Vec2, vec2};

use super::animals::Animal;
use super::pictures::mix;
use super::scene::Dice;
use super::theme::Theme;

pub const PIXEL: f32 = 2.0;

pub enum Doing {
    /// With the seconds left.
    Sits(f32),
    Hops(Hop),
    Held,
    Falls,
    /// Out of sight, for this many seconds.
    Away(f32),
}

pub struct Hop {
    from: Vec2,
    to: f32,
    /// How far along it is, how long it takes, and how high it goes.
    done: f32,
    seconds: f32,
    height: f32,
    /// Whole turns in the air.
    turns: f32,
}

pub enum News {
    Step,
    Bump(f32),
    Trail,
    Splash,
}

/// What it stands on.
pub struct Ground<'a> {
    pub height: &'a dyn Fn(f32) -> Option<f32>,
    /// How far from the middle it goes by itself.
    pub reach: f32,
    /// The best place to stand close to another one.
    pub settle: &'a dyn Fn(f32) -> f32,
    /// It runs on the spot, because the ground moves.
    pub runs: bool,
    /// Where it wants to go, if there is such a place.
    pub goal: Option<f32>,
}

impl Ground<'_> {
    fn at(&self, x: f32) -> Vec2 {
        vec2(x, -(self.height)(x).unwrap_or_default())
    }

    /// How steep it is, in radians. Up to the left is positive, like a turn to the right.
    fn slope(&self, x: f32) -> f32 {
        let (left, right) = ((self.height)(x - 6.0), (self.height)(x + 6.0));
        left.zip(right).map_or(0.0, |(left, right)| ((left - right) / 12.0).atan())
    }

    fn lean(&self, x: f32) -> f32 {
        (self.slope(x) * 0.7).clamp(-0.6, 0.6)
    }
}

pub struct Pet {
    pub doing: Doing,
    /// Where its feet are, from the middle of the ground.
    pub at: Vec2,
    pub speed: Vec2,
    pub angle: f32,
    pub spin: f32,
    faces_left: bool,
    /// Where it sits.
    spot: f32,
    /// In seconds, for its wings.
    age: f32,
}

impl Pet {
    pub fn new() -> Self {
        Self { doing: Doing::Sits(1.5), at: Vec2::ZERO, speed: Vec2::ZERO, angle: 0.0, spin: 0.0, faces_left: false, spot: 0.0, age: 0.0 }
    }

    pub fn is_busy(&self) -> bool {
        !matches!(self.doing, Doing::Sits(_))
    }

    pub fn is_away(&self) -> bool {
        matches!(self.doing, Doing::Away(_))
    }

    /// The middle of its body.
    pub fn body(&self) -> Vec2 {
        self.at + vec2(0.0, -16.0)
    }

    pub fn sit(&mut self, spot: f32, seconds: f32) {
        self.spot = spot;
        self.doing = Doing::Sits(seconds);
    }

    /// Jumps in a big arc, from wherever it is.
    pub fn leap(&mut self, from: Vec2, to: f32) {
        let turns = if to < from.x { -1.0 } else { 1.0 };
        self.faces_left = turns < 0.0;
        self.at = from;
        self.doing = Doing::Hops(Hop { from, to, done: 0.0, seconds: 0.62, height: 70.0, turns });
    }

    pub fn live(&mut self, seconds: f32, pace: f32, ground: &Ground, room: Rect, animal: &Animal, dice: &mut Dice) -> Option<News> {
        self.age += seconds;
        match &mut self.doing {
            Doing::Sits(left) => {
                *left -= seconds * pace;
                let done = *left <= 0.0;
                self.at = ground.at(self.spot);
                let lean = ground.lean(self.spot);
                self.angle += (lean - self.angle) * (1.0 - (-14.0 * seconds).exp());
                if done {
                    let edge = ground.reach * 0.88;
                    if dice.roll() < 0.3 || self.spot.abs() > edge {
                        self.faces_left = self.spot > 0.0;
                    }
                    let step = match ground.goal {
                        Some(goal) => (goal - self.spot).clamp(-38.0, 38.0),
                        None if ground.runs => 0.0,
                        None => dice.between(20.0, 34.0) * if self.faces_left { -1.0 } else { 1.0 },
                    };
                    if ground.goal.is_some() && step.abs() > 3.0 {
                        self.faces_left = step < 0.0;
                    }
                    let to = (ground.settle)(self.spot + step);
                    let height = animal.hop.0 + 0.4 * (ground.at(to).y - self.at.y).abs();
                    self.doing = Doing::Hops(Hop { from: self.at, to, done: 0.0, seconds: animal.hop.1, height, turns: 0.0 });
                }
            }
            Doing::Hops(hop) => {
                hop.done = (hop.done + seconds / hop.seconds).min(1.0);
                let (share, to) = (hop.done, hop.to);
                let end = ground.at(to);
                self.at = hop.from + (end - hop.from) * share - vec2(0.0, hop.height * 4.0 * share * (1.0 - share));
                if hop.turns == 0.0 {
                    // Over whatever is in the way.
                    self.at.y = self.at.y.min(ground.at(self.at.x).y);
                }
                self.angle = ground.lean(to) * share + hop.turns * std::f32::consts::TAU * share;
                if share >= 1.0 {
                    let far = hop.turns != 0.0;
                    let hurries = ground.runs || ground.goal.is_some_and(|goal| (goal - to).abs() > 6.0);
                    let pause = if hurries { 0.02 } else if far { 0.9 } else if dice.roll() < 0.55 { 0.12 } else { dice.between(1.0, 3.2) };
                    self.angle = ground.lean(to);
                    self.sit(to, pause);
                    return Some(if far { News::Bump(330.0) } else { News::Step });
                }
            }
            Doing::Held => {
                let swing = (self.speed.x * 0.0012).clamp(-0.9, 0.9);
                self.angle += (swing - self.angle) * (1.0 - (-10.0 * seconds).exp());
            }
            Doing::Falls => {
                let before = self.at;
                self.speed.y += animal.weight * seconds;
                self.speed *= (-animal.drag * seconds).exp();
                self.at += self.speed * seconds;
                self.angle += self.spin * seconds;
                if self.at.x < room.left() + 16.0 && self.speed.x < 0.0 || self.at.x > room.right() - 16.0 && self.speed.x > 0.0 {
                    self.speed.x *= -0.55;
                    self.spin *= -0.7;
                    return Some(News::Bump(200.0));
                }
                if self.at.y > room.bottom() {
                    self.at.y = room.bottom();
                    self.doing = Doing::Away(0.7);
                    return Some(News::Splash);
                }
                let was_above = (ground.height)(before.x).is_none_or(|up| before.y <= 4.0 - up);
                if was_above && let Some(up) = (ground.height)(self.at.x) && self.at.y > -up {
                    let slope = ground.slope(self.at.x);
                    let out = vec2(slope.sin(), -slope.cos());
                    let hit = -self.speed.dot(out);
                    self.at.y = -up;
                    if self.at.x.abs() > ground.reach * 1.2 + 8.0 {
                        // Too steep to stand on, or too close to the edge: it slides off.
                        self.speed += out * (hit.max(0.0) + 60.0) + vec2(self.at.x.signum() * 90.0, 0.0);
                    } else if hit > 420.0 {
                        self.speed = (self.speed + out * hit * 1.35) * 0.8;
                        self.spin = self.speed.x * 0.02;
                    } else {
                        self.sit((ground.settle)(self.at.x), 1.2);
                    }
                    return Some(News::Bump(hit.clamp(120.0, 700.0)));
                }
                if self.speed.length() > 500.0 && dice.roll() < seconds * 40.0 {
                    return Some(News::Trail);
                }
            }
            Doing::Away(left) => {
                *left -= seconds;
                if *left <= 0.0 {
                    let x = dice.between(-0.5, 0.5) * ground.reach;
                    self.at = vec2(x, room.top().min(ground.at(x).y) - 40.0);
                    (self.speed, self.angle, self.spin) = (Vec2::ZERO, 0.0, 0.0);
                    self.doing = Doing::Falls;
                }
            }
        }
        None
    }

    pub fn paint(&self, mesh: &mut Mesh, center: Pos2, t: &Theme, clock: f32, asleep: bool) {
        let sits = matches!(self.doing, Doing::Sits(_));
        let animal = t.animal;
        let picture = match animal.flying {
            _ if asleep && sits => animal.asleep,
            [] => animal.awake,
            _ if sits => animal.awake,
            frames => frames[(self.age * animal.flaps) as usize % frames.len()],
        };
        // In the air it stretches, and while it sits it breathes.
        let stretch = match self.doing {
            Doing::Hops(..) | Doing::Falls if animal.flying.is_empty() => 1.1,
            Doing::Held => 1.14,
            _ if asleep => 1.0,
            _ => 1.0 + 0.02 * (clock * 3.0).sin(),
        };
        let blinks = sits && !asleep && clock.rem_euclid(3.7) < 0.13;
        let (sin, cos) = self.angle.sin_cos();
        let place = |x: f32, y: f32| {
            let x = if self.faces_left { -x } else { x } * (2.0 - stretch);
            let y = y * stretch;
            // It turns around its feet on the ring, and around its middle in the air.
            let pivot = if sits || matches!(self.doing, Doing::Hops(..)) { 0.0 } else { -16.0 };
            center + self.at + vec2(x * cos - (y - pivot) * sin, x * sin + (y - pivot) * cos + pivot)
        };
        paint(mesh, picture, t, PIXEL, blinks, place);
    }
}

/// Paints an animal block by block. `place` says where a point goes, measured from between its feet.
pub fn paint(mesh: &mut Mesh, picture: &[&str], t: &Theme, size: f32, blinks: bool, place: impl Fn(f32, f32) -> Pos2) {
    for (row, line) in picture.iter().enumerate() {
        let top = (row as f32 - picture.len() as f32) * size;
        let line = line.as_bytes();
        let mut from = 0;
        while from < line.len() {
            let to = from + line[from..].iter().take_while(|k| **k == line[from]).count();
            // A closed eye looks like what is next to it.
            let kind = if line[from] == b'k' && blinks && from > 0 { line[from - 1] } else { line[from] };
            let color = match kind {
                b'l' => t.fur,
                b'h' => mix(t.fur, Color32::WHITE, 0.6),
                b'd' => mix(t.fur, Color32::BLACK, 0.3),
                b'w' => t.trim,
                b'b' => t.blush,
                b'k' => t.eye,
                _ => Color32::TRANSPARENT,
            };
            if color != Color32::TRANSPARENT {
                let middle = line.len() as f32 / 2.0;
                let (left, right) = ((from as f32 - middle) * size, (to as f32 - middle) * size);
                // A little overlap hides the joints when it is turned.
                let (bottom, right) = (top + size + 0.15, right + 0.15);
                quad(mesh, [place(left, top), place(right, top), place(right, bottom), place(left, bottom)], color);
            }
            from = to;
        }
    }
}

pub fn quad(mesh: &mut Mesh, corners: [Pos2; 4], color: Color32) {
    let first = mesh.vertices.len() as u32;
    for corner in corners {
        mesh.colored_vertex(corner, color);
    }
    mesh.add_triangle(first, first + 1, first + 2);
    mesh.add_triangle(first, first + 2, first + 3);
}
