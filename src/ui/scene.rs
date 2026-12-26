//! The picture on the Overview: the drive as half a ring made of dots, specks in the air, and an animal on top.
//! Dots get out of the pointer's way and come back. The animal can be picked up and thrown.
//! Once the pointer has been still for a while everything rests, and the picture costs nothing.

use std::f32::consts::PI;
use std::time::{Duration, Instant};

use egui::{Color32, CursorIcon, Mesh, Pos2, Rect, Sense, Shape, Ui, Vec2, lerp, vec2};

use super::animals::Animal;
use super::dots::Dots;
use super::theme::{Theme, theme};

/// Distance between two dots.
const PITCH: f32 = 4.2;
/// The hole in the ring, as a part of its radius.
const HOLE: f32 = 0.54;
/// How far the faint dots around the ring reach.
const HALO: f32 = 1.62;
const TILES: f32 = 15.0;
/// Seconds without the pointer moving before everything comes to rest.
const REST_AFTER: f32 = 10.0;
/// How far from the pointer dots are pushed.
const REACH: f32 = 25.0;

/// What the ring shows, as shares of the whole drive.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Fill {
    pub used: f32,
    /// The last stretch of `used`, which can be cleared.
    pub clearable: f32,
}

enum Part {
    /// `along` goes from 0 at the left to 1 at the right, `across` from -1 at the hole to 1 at the outside.
    Ring { along: f32, across: f32 },
    Halo { strength: f32, size: f32 },
}

/// Places are measured from the middle of the ring.
struct Dot {
    home: Vec2,
    off: Vec2,
    speed: Vec2,
    part: Part,
}

struct Speck {
    /// As shares of the window.
    at: Vec2,
    /// 0 is far away, 1 is close.
    depth: f32,
    drift: f32,
}

impl Speck {
    fn add_to(&self, dots: &mut Dots, window: Rect, t: &Theme, clock: f32) {
        let own = self.drift * 40.0; // so they don't all swing and flicker together
        let sway = t.air.sway * (clock * (0.4 + 0.8 * self.depth) + own).sin();
        let light = 1.0 - t.air.twinkle * (0.5 + 0.5 * (clock * 1.7 + own).sin());
        let at = window.min + (self.at + vec2(sway, 0.0)) * window.size();
        let (size, color) = ((0.6 + 0.9 * self.depth) * t.air.size, t.air.color.gamma_multiply((0.14 + 0.5 * self.depth) * light));
        if t.air.petals {
            // They tumble, so they look narrow now and then.
            let tumble = clock * (0.5 + self.depth) + own;
            dots.add_petal(at, size, 0.35 + 0.25 * tumble.sin(), own + 0.6 * (tumble * 0.7).sin(), color);
        } else {
            dots.add(at, size, color);
        }
    }
}

struct Crumb {
    at: Vec2,
    speed: Vec2,
    left: f32,
}

pub struct Scene {
    radius: f32,
    dots: Vec<Dot>,
    specks: Vec<Speck>,
    crumbs: Vec<Crumb>,
    pet: Pet,
    dice: Dice,
    fill: Fill,
    known: bool,
    /// The middle of the ring in the window, once it has been drawn.
    center: Option<Pos2>,
    pointer: Option<Pos2>,
    stirred: Instant,
    last: Instant,
    clock: f32,
    seconds: f32,
    /// 1 while awake, 0 at rest.
    pace: f32,
    animate: bool,
    /// Dots or the ring are on their way somewhere.
    pub moving: bool,
}

impl Default for Scene {
    fn default() -> Self {
        let mut dice = Dice(0x9E37_79B9);
        let specks = (0..80).map(|_| Speck { at: vec2(dice.roll(), dice.roll()), depth: dice.roll().powi(2), drift: dice.between(-1.0, 1.0) }).collect();
        Self {
            radius: 0.0,
            dots: Vec::new(),
            specks,
            crumbs: Vec::new(),
            pet: Pet::new(),
            dice,
            fill: Fill::default(),
            known: false,
            center: None,
            pointer: None,
            stirred: Instant::now(),
            last: Instant::now(),
            clock: 0.0,
            seconds: 0.0,
            pace: 1.0,
            animate: true,
            moving: true,
        }
    }
}

impl Scene {
    /// Moves time on. Call it once for each frame, before anything is drawn.
    pub fn tick(&mut self, ui: &Ui, animate: bool) {
        let now = Instant::now();
        self.animate = animate;
        self.seconds = if animate { (now - self.last).as_secs_f32().min(0.05) } else { 0.0 };
        self.last = now;
        let (focused, stirred) = ui.input(|i| (i.focused, i.pointer.is_moving() || i.pointer.any_down() || !i.events.is_empty()));
        if focused && stirred {
            self.stirred = now;
        }
        let awake = animate && focused && self.stirred.elapsed().as_secs_f32() < REST_AFTER;
        // Slowing down looks better than freezing.
        let change = self.seconds / if awake { 0.4 } else { 1.2 };
        self.pace = if !animate { 0.0 } else if awake { (self.pace + change).min(1.0) } else { (self.pace - change).max(0.0) };
        self.clock += self.seconds * self.pace;
    }

    /// Only as often as it takes: a calm picture needs fewer frames than flying dots.
    pub fn ask_for_next_frame(&self, ui: &Ui) {
        if !self.animate {
            return;
        }
        let lively = self.moving || !self.crumbs.is_empty() || self.pet.is_busy();
        if lively {
            ui.ctx().request_repaint_after(Duration::from_millis(14));
        } else if self.pace > 0.0 {
            ui.ctx().request_repaint_after(Duration::from_millis(45));
        }
    }

    /// The specks in the air, behind everything else.
    pub fn show_specks(&mut self, ui: &Ui, window: Rect) {
        let t = theme(ui);
        let step = self.seconds * self.pace;
        let mut dots = Dots::new(ui, self.specks.len());
        for speck in &mut self.specks {
            speck.at += vec2(speck.drift * 0.004, (0.004 + 0.012 * speck.depth) * t.air.fall) * step;
            speck.at = vec2(speck.at.x.rem_euclid(1.0), speck.at.y.rem_euclid(1.0));
            speck.add_to(&mut dots, window, t, self.clock);
        }
        dots.show(ui.painter());
    }

    /// Draws the ring with its middle at `center`. Without a `fill` it is still being looked up.
    pub fn show_ring(&mut self, ui: &Ui, center: Pos2, radius: f32, fill: Option<Fill>) {
        let t = theme(ui);
        if self.radius != radius {
            // The first time, the dots fly in. After a change of size they are simply there.
            let fly = self.animate && self.radius == 0.0;
            self.lay_out(radius, fly);
        }
        self.center = Some(center);
        self.follow(fill.unwrap_or_default(), fill.is_some());
        let pointer = ui.input(|i| i.pointer.latest_pos()).filter(|_| self.animate && !ui.ctx().any_popup_open());
        self.push_dots(pointer, center);

        let lean = self.pointer.map_or(Vec2::ZERO, |p| ((p - center) / 900.0).clamp(Vec2::splat(-0.4), Vec2::splat(0.4)));
        let lamp = [lean.x - 0.35, lean.y - 0.8, 0.62];
        let length = lamp.iter().map(|v| v * v).sum::<f32>().sqrt();
        let lamp = lamp.map(|v| v / length);
        let turn = self.clock * if self.known { 0.05 } else { 1.2 };
        let wave = (self.clock * 0.7).fract() * 1.4 - 0.2;
        let clearable_from = self.fill.used - self.fill.clearable;
        let mut dots = Dots::new(ui, self.dots.len());
        for dot in &self.dots {
            let (color, size) = match dot.part {
                Part::Halo { strength, size } => (t.ink.gamma_multiply(strength), size),
                Part::Ring { along, across } => {
                    let bright = light(dot.home.normalized(), across, lamp) * seams(along, across, turn);
                    // Ink on paper: in the light theme, the shade is where the dots are big.
                    let tone = if t.dark { bright } else { 1.0 - 0.8 * bright };
                    let size = PITCH * (0.2 + 0.31 * tone.sqrt());
                    if !self.known {
                        let near = (1.0 - (along - wave).abs() * 7.0).max(0.0);
                        (mix(t.bg, t.ink, 0.16 + 0.6 * near * tone), 0.8 + (size - 0.8) * near)
                    } else if along >= self.fill.used {
                        (mix(t.bg, t.ink, 0.2), 0.8)
                    } else if along >= clearable_from {
                        (mix(t.bg, t.accent, 0.62 + 0.38 * tone), size.max(1.65))
                    } else {
                        (mix(t.bg, t.ink, 0.26 + 0.7 * tone), size)
                    }
                }
            };
            dots.add(center + dot.home + dot.off, size, color);
        }
        dots.show(&ui.painter().with_clip_rect(ui.clip_rect().with_max_y(center.y)));
    }

    fn lay_out(&mut self, radius: f32, fly: bool) {
        self.radius = radius;
        self.dots.clear();
        let (inner, outer) = (radius * HOLE, radius * HALO);
        let rows = (outer / (PITCH * 0.866)) as i32;
        let columns = (outer / PITCH) as i32;
        for row in 0..rows {
            for column in -columns..=columns {
                let shift = if row % 2 == 0 { 0.0 } else { 0.5 };
                let mut home = vec2((column as f32 + shift) * PITCH, -(row as f32 + 0.5) * PITCH * 0.866);
                let away = home.length();
                let part = if (inner..=radius).contains(&away) {
                    Part::Ring { along: 1.0 - (-home.y).atan2(home.x) / PI, across: (away - inner) / (radius - inner) * 2.0 - 1.0 }
                } else {
                    // Two bands around the ring: a fine one close by and a coarse one further out.
                    let band = (away / radius - 1.0) / (HALO - 1.0);
                    let hill = |middle: f32, width: f32| (-((band - middle) / width).powi(2)).exp();
                    let fine = band < 0.36;
                    if band < 0.05 || !(fine || row % 2 == 0 && column % 2 == 0) {
                        continue;
                    }
                    let strength = if fine { 0.2 * hill(0.2, 0.09) } else { 0.27 * hill(0.64, 0.17) };
                    let low = smooth(0.02, 0.4, -home.y / away);
                    if strength * low < 0.015 {
                        continue;
                    }
                    let jitter = if fine { 0.6 } else { 1.6 };
                    home += vec2(self.dice.between(-jitter, jitter), self.dice.between(-jitter, jitter));
                    Part::Halo { strength: strength * low, size: if fine { 0.75 } else { 1.05 } }
                };
                let off = if fly && matches!(part, Part::Ring { .. }) {
                    home.normalized() * self.dice.between(10.0, 150.0) + vec2(self.dice.between(-40.0, 40.0), self.dice.between(-40.0, 40.0))
                } else {
                    Vec2::ZERO
                };
                self.dots.push(Dot { home, off, speed: Vec2::ZERO, part });
            }
        }
    }

    /// Lets the ring fill up or empty. Dots that have been cleared are blown away before they come back empty.
    fn follow(&mut self, target: Fill, known: bool) {
        if !known {
            self.moving = false;
            return;
        }
        let first = !self.known;
        self.known = true;
        if !self.animate {
            self.fill = target;
            self.moving = false;
            return;
        }
        if !first && self.fill.clearable - target.clearable > 0.01 && self.fill.used > target.used {
            for dot in &mut self.dots {
                if let Part::Ring { along, .. } = dot.part && (target.used..self.fill.used).contains(&along) {
                    dot.speed += dot.home.normalized() * self.dice.between(200.0, 900.0) + vec2(self.dice.between(-200.0, 200.0), 0.0);
                }
            }
            self.fill = target;
        }
        let part = 1.0 - (-5.0 * self.seconds).exp();
        self.fill.used += (target.used - self.fill.used) * part;
        self.fill.clearable += (target.clearable - self.fill.clearable) * part;
        self.moving = (target.used - self.fill.used).abs() + (target.clearable - self.fill.clearable).abs() > 0.002;
        if !self.moving {
            self.fill = target;
        }
    }

    /// Dots near the pointer make room for it. While it moves they scatter, and once it is still they settle around it.
    fn push_dots(&mut self, now: Option<Pos2>, center: Pos2) {
        let before = self.pointer.or(now);
        self.pointer = now;
        let seconds = self.seconds;
        if seconds == 0.0 {
            return;
        }
        // The whole way since the last frame, so a quick pointer leaves no dots behind.
        let path = now.zip(before).map(|(now, before)| (before - center, now - center));
        let blow = path.map_or(Vec2::ZERO, |(a, b)| ((b - a) / seconds).clamp(Vec2::splat(-900.0), Vec2::splat(900.0)));
        for dot in &mut self.dots {
            let at = dot.home + dot.off;
            let mut rest = Vec2::ZERO;
            if let Some((_, b)) = path {
                let from = dot.home - b;
                let distance = from.length();
                if distance < REACH {
                    rest = if distance > 0.1 { from / distance * (REACH - distance) } else { vec2(0.0, -REACH) };
                }
            }
            if let Some((a, b)) = path && a != b && at.x > a.x.min(b.x) - REACH && at.x < a.x.max(b.x) + REACH {
                let way = b - a;
                let share = ((at - a).dot(way) / way.length_sq()).clamp(0.0, 1.0);
                let from = at - (a + way * share);
                let distance = from.length();
                if distance < REACH {
                    let out = if distance > 0.1 { from / distance } else { vec2(0.0, -1.0) };
                    let force = 1.0 - distance / REACH;
                    dot.off += out * (REACH - distance) * 0.5;
                    dot.speed += (out * 260.0 + blow * 0.25) * force * self.dice.between(0.3, 1.3);
                }
            }
            if dot.off == rest && dot.speed == Vec2::ZERO {
                continue;
            }
            dot.speed += ((rest - dot.off) * 42.0 - dot.speed * 9.0) * seconds;
            dot.off += dot.speed * seconds;
            if (dot.off - rest).length_sq() < 0.04 && dot.speed.length_sq() < 9.0 {
                (dot.off, dot.speed) = (rest, Vec2::ZERO);
            } else {
                self.moving = true;
            }
        }
    }

    /// Dots jump aside where the animal comes down.
    fn dent(&mut self, at: Vec2, force: f32) {
        for dot in &mut self.dots {
            let from = dot.home + dot.off - at;
            let near = 1.0 - from.length() / 34.0;
            if near > 0.0 {
                dot.speed += from.normalized() * near * force * self.dice.between(0.4, 1.4);
            }
        }
    }

    fn crumble(&mut self, at: Vec2, count: usize, force: f32) {
        for _ in 0..count.min(140 - self.crumbs.len().min(140)) {
            let speed = vec2(self.dice.between(-0.8, 0.8), self.dice.between(-1.0, 0.1)) * force;
            self.crumbs.push(Crumb { at: at + vec2(self.dice.between(-12.0, 12.0), self.dice.between(-22.0, 0.0)), speed, left: self.dice.between(0.5, 1.3) });
        }
    }

    /// The animal and its crumbs, on top of the page. `room` is where it can fly.
    pub fn show_pet(&mut self, ui: &mut Ui, room: Rect) {
        let Some(center) = self.center else { return };
        let t = theme(ui);
        self.play(ui, center, room, t.animal);
        let mut mesh = Mesh::default();
        let mut dots = Dots::new(ui, if t.animal.round_crumbs { self.crumbs.len() } else { 0 });
        for crumb in &self.crumbs {
            let color = t.crumb.gamma_multiply((crumb.left * 3.0).min(1.0));
            if t.animal.round_crumbs {
                dots.add(center + crumb.at, 1.2 + 1.6 * crumb.left, color);
                continue;
            }
            let along = crumb.speed.normalized() * 3.0;
            let side = along.rot90() * 0.45;
            let at = center + crumb.at;
            quad(&mut mesh, [at - along - side, at + along - side, at + along + side, at - along + side], color);
        }
        if !self.pet.is_away() {
            self.pet.paint(&mut mesh, center, t, self.clock, self.pace < 0.05 && self.animate);
        }
        let painter = ui.painter().with_clip_rect(ui.max_rect());
        dots.show(&painter);
        painter.add(Shape::mesh(mesh));
    }

    fn play(&mut self, ui: &mut Ui, center: Pos2, room: Rect, animal: &Animal) {
        let seconds = self.seconds;
        let body = Rect::from_center_size(center + self.pet.at + vec2(0.0, -16.0), vec2(44.0, 42.0));
        if self.animate && !self.pet.is_away() && ui.clip_rect().contains(body.center()) {
            // Only for the pointer: there is nothing here that a keyboard or a screen reader would miss.
            let held = ui.interact(body, ui.scope_id().with("pet"), Sense::DRAG);
            if held.dragged() || held.hovered() {
                ui.ctx().set_cursor_icon(if held.dragged() { CursorIcon::Grabbing } else { CursorIcon::Grab });
            }
            if held.drag_stopped() {
                let speed = ui.input(|i| i.pointer.velocity()).clamp(Vec2::splat(-1500.0), Vec2::splat(1500.0));
                self.pet.doing = Doing::Falls;
                self.pet.speed = speed;
                self.pet.spin = speed.x * 0.006;
            } else if held.dragged() && let Some(p) = held.interact_pointer_pos() {
                self.pet.doing = Doing::Held;
                self.pet.speed = ui.input(|i| i.pointer.velocity());
                self.pet.at = p - center + vec2(0.0, 14.0);
            }
        }
        if seconds > 0.0 {
            let news = self.pet.live(seconds, self.pace, self.radius, room.translate(-center.to_vec2()), animal, &mut self.dice);
            match news {
                Some(News::Step) => self.dent(self.pet.at, 90.0),
                Some(News::Bump(force)) => {
                    self.dent(self.pet.at, force * 0.9);
                    self.crumble(self.pet.at, (force / 45.0) as usize, force * 0.6);
                }
                Some(News::Trail) => self.crumble(self.pet.at, 1, 60.0),
                Some(News::Splash) => self.crumble(self.pet.at, 26, 620.0),
                None => {}
            }
            for crumb in &mut self.crumbs {
                crumb.speed.y += animal.crumb_weight * seconds;
                crumb.at += crumb.speed * seconds;
                crumb.left -= seconds;
            }
            self.crumbs.retain(|c| c.left > 0.0);
        }
    }
}

/// How bright a spot on the ring is, seen as a round tube with a lip around the hole.
fn light(outward: Vec2, across: f32, lamp: [f32; 3]) -> f32 {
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

fn smooth(from: f32, to: f32, value: f32) -> f32 {
    let share = ((value - from) / (to - from)).clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}

fn mix(from: Color32, to: Color32, share: f32) -> Color32 {
    from.lerp_to_gamma(to, share.clamp(0.0, 1.0))
}

fn quad(mesh: &mut Mesh, corners: [Pos2; 4], color: Color32) {
    let first = mesh.vertices.len() as u32;
    for corner in corners {
        mesh.colored_vertex(corner, color);
    }
    mesh.add_triangle(first, first + 1, first + 2);
    mesh.add_triangle(first, first + 2, first + 3);
}

/// Which part of the ring a point is over, as a share of the whole drive.
pub fn share_at(center: Pos2, radius: f32, point: Pos2) -> Option<f32> {
    let away = point - center;
    (away.y <= 0.0 && (radius * HOLE..=radius).contains(&away.length())).then(|| 1.0 - (-away.y).atan2(away.x) / PI)
}

/// Good enough to scatter dots with.
struct Dice(u32);

impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }

    fn between(&mut self, from: f32, to: f32) -> f32 {
        lerp(from..=to, self.roll())
    }
}

// ---- The animal ----------------------------------------------------------------------------

const PIXEL: f32 = 2.0;
/// How far from the top of the ring it goes, in radians.
const EDGE: f32 = 0.8;

enum Doing {
    /// With the seconds left.
    Sits(f32),
    /// From and to these places on the ring, and how far along.
    Hops(f32, f32, f32),
    Held,
    Falls,
    /// Out of sight, for this many seconds.
    Away(f32),
}

enum News {
    Step,
    Bump(f32),
    Trail,
    Splash,
}

struct Pet {
    doing: Doing,
    /// Where its feet are, from the middle of the ring.
    at: Vec2,
    speed: Vec2,
    angle: f32,
    spin: f32,
    faces_left: bool,
    /// Where it sits on the ring, in radians from the top.
    spot: f32,
    /// In seconds, for its wings.
    age: f32,
}

impl Pet {
    fn new() -> Self {
        Self { doing: Doing::Sits(1.5), at: Vec2::ZERO, speed: Vec2::ZERO, angle: 0.0, spin: 0.0, faces_left: false, spot: -0.42, age: 0.0 }
    }

    fn is_busy(&self) -> bool {
        !matches!(self.doing, Doing::Sits(_))
    }

    fn is_away(&self) -> bool {
        matches!(self.doing, Doing::Away(_))
    }

    fn sit(&mut self, spot: f32, seconds: f32) {
        self.spot = spot;
        self.angle = spot * 0.7;
        self.doing = Doing::Sits(seconds);
    }

    fn live(&mut self, seconds: f32, pace: f32, radius: f32, room: Rect, animal: &Animal, dice: &mut Dice) -> Option<News> {
        self.age += seconds;
        let on_ring = |spot: f32| vec2(spot.sin(), -spot.cos()) * (radius - 1.0);
        match &mut self.doing {
            Doing::Sits(left) => {
                *left -= seconds * pace;
                let done = *left <= 0.0;
                self.at = on_ring(self.spot);
                self.angle = self.spot * 0.7;
                if done {
                    if dice.roll() < 0.3 || self.spot.abs() > EDGE - 0.1 {
                        self.faces_left = self.spot > 0.0;
                    }
                    let step = dice.between(0.12, 0.2) * if self.faces_left { -1.0 } else { 1.0 };
                    self.doing = Doing::Hops(self.spot, (self.spot + step).clamp(-EDGE, EDGE), 0.0);
                }
            }
            Doing::Hops(from, to, done) => {
                *done = (*done + seconds / animal.hop.1).min(1.0);
                let (spot, share, to) = (lerp(*from..=*to, *done), *done, *to);
                self.at = on_ring(spot) * (1.0 + animal.hop.0 / radius * (4.0 * share * (1.0 - share)));
                self.angle = spot * 0.7;
                if share >= 1.0 {
                    let pause = if dice.roll() < 0.55 { 0.12 } else { dice.between(1.0, 3.2) };
                    self.sit(to, pause);
                    return Some(News::Step);
                }
            }
            Doing::Held => {
                let swing = (self.speed.x * 0.0012).clamp(-0.9, 0.9);
                self.angle += (swing - self.angle) * (1.0 - (-10.0 * seconds).exp());
            }
            Doing::Falls => {
                let before = self.at.length();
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
                if before >= radius - 4.0 && self.at.length() < radius && self.at.y < 0.0 {
                    let out = self.at.normalized();
                    let spot = out.x.atan2(-out.y);
                    let hit = -self.speed.dot(out);
                    self.at = on_ring(spot);
                    if spot.abs() > EDGE + 0.25 {
                        // Too steep to stand on: it slides off.
                        self.speed += out * (hit.max(0.0) + 60.0);
                    } else if hit > 420.0 {
                        self.speed = (self.speed + out * hit * 1.35) * 0.8;
                        self.spin = self.speed.x * 0.02;
                    } else {
                        self.sit(spot.clamp(-EDGE, EDGE), 1.2);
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
                    self.at = vec2(dice.between(-0.4, 0.4) * radius, room.top().min(-radius) - 40.0);
                    (self.speed, self.angle, self.spin) = (Vec2::ZERO, 0.0, 0.0);
                    self.doing = Doing::Falls;
                }
            }
        }
        None
    }

    fn paint(&self, mesh: &mut Mesh, center: Pos2, t: &Theme, clock: f32, asleep: bool) {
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
fn paint(mesh: &mut Mesh, picture: &[&str], t: &Theme, size: f32, blinks: bool, place: impl Fn(f32, f32) -> Pos2) {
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

/// A small view of a theme, in its own colors. With a `time` in seconds, the animal hops.
pub fn show_sample(ui: &Ui, area: Rect, t: &Theme, time: Option<f32>) {
    const RADIUS: f32 = 74.0;
    let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    let center = area.center_bottom() + vec2(0.0, 6.0);
    let clock = time.unwrap_or(0.0);
    let mut dots = Dots::new(ui, 700);
    let mut dice = Dice(0x51F1_5EED ^ u32::from_le_bytes(t.air.color.to_array())); // so no two themes look alike
    for _ in 0..26 {
        let speck = Speck { at: vec2(dice.roll(), dice.roll()), depth: dice.roll(), drift: dice.between(-1.0, 1.0) };
        speck.add_to(&mut dots, area, t, clock);
    }
    let inner = RADIUS * HOLE;
    for row in 0..(RADIUS / (PITCH * 0.866)) as i32 {
        for column in -20..=20 {
            let shift = if row % 2 == 0 { 0.0 } else { 0.5 };
            let home = vec2((column as f32 + shift) * PITCH, -(row as f32 + 0.5) * PITCH * 0.866);
            let away = home.length();
            if !(inner..=RADIUS).contains(&away) {
                continue;
            }
            let (along, across) = (1.0 - (-home.y).atan2(home.x) / PI, (away - inner) / (RADIUS - inner) * 2.0 - 1.0);
            let bright = light(home / away, across, [-0.33, -0.75, 0.57]);
            let tone = if t.dark { bright } else { 1.0 - 0.8 * bright };
            let (ink, share) = if along > 0.68 { (t.accent, 0.62 + 0.38 * tone) } else { (t.ink, 0.26 + 0.7 * tone) };
            dots.add(center + home, PITCH * (0.24 + 0.27 * tone.sqrt()), mix(t.bg, ink, share));
        }
    }
    dots.show(&painter);

    let animal = t.animal;
    let hop = time.map_or(0.0, |time| (time / animal.hop.1 * PI * 0.7).sin().abs() * animal.hop.0.min(20.0) * 0.8);
    let picture = if time.is_some() && !animal.flying.is_empty() { animal.flying[(clock * animal.flaps) as usize % animal.flying.len()] } else { animal.awake };
    let mut mesh = Mesh::default();
    paint(&mut mesh, picture, t, PIXEL * 1.5, false, |x, y| center + vec2(x, y - RADIUS - hop + 1.0));
    painter.add(Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::Look;
    use egui::pos2;

    #[test]
    fn a_point_on_the_ring_tells_its_share() {
        let center = pos2(500.0, 400.0);
        let share = |x: f32, y: f32| share_at(center, 100.0, center + vec2(x, y));
        assert!(share(-80.0, -0.1).unwrap() < 0.01);
        assert!((share(0.0, -80.0).unwrap() - 0.5).abs() < 0.001);
        assert!(share(80.0, -0.1).unwrap() > 0.99);
        assert_eq!(share(0.0, -30.0), None, "the hole");
        assert_eq!(share(0.0, -120.0), None, "outside");
        assert_eq!(share(0.0, 80.0), None, "there is no lower half");
    }

    #[test]
    fn dots_settle_around_a_still_pointer_and_come_back_without_one() {
        let mut scene = Scene { seconds: 0.016, ..Default::default() };
        scene.lay_out(160.0, false);
        let mut run = |frames: i32, pointer: &dyn Fn(i32) -> Option<Pos2>| {
            for i in 0..frames {
                scene.moving = false;
                scene.push_dots(pointer(i), pos2(400.0, 300.0));
            }
            (scene.moving, scene.dots.iter().filter(|d| d.off != Vec2::ZERO).count())
        };
        let (moving, away) = run(20, &|i| Some(pos2(300.0 + 5.0 * i as f32, 180.0)));
        assert!(moving && away > 100, "a moving pointer scatters them");
        let (moving, away) = run(200, &|_| Some(pos2(395.0, 180.0)));
        assert!(!moving, "a still pointer must not keep the app busy");
        assert!((20..250).contains(&away), "{away} dots make room");
        assert_eq!(run(200, &|_| None), (false, 0), "all are back in their place");
    }

    #[test]
    fn a_thrown_animal_always_comes_back() {
        for look in Look::ALL {
            throw(look.theme(true).animal);
        }
    }

    fn throw(animal: &Animal) {
        let (mut pet, mut dice) = (Pet::new(), Dice(7));
        let room = Rect::from_min_max(pos2(-420.0, -240.0), pos2(420.0, 480.0));
        for (x, y) in [(1500.0, -1500.0), (-1500.0, 200.0), (0.0, -1500.0), (900.0, 1500.0), (0.0, 0.0)] {
            pet.at = vec2(20.0, -220.0);
            pet.speed = vec2(x, y);
            pet.doing = Doing::Falls;
            let mut seconds = 0.0;
            while pet.is_busy() {
                pet.live(0.016, 1.0, 160.0, room, animal, &mut dice);
                seconds += 0.016;
                assert!(seconds < 20.0, "thrown at {x}, {y}, it never landed");
            }
            assert!(pet.spot.abs() <= EDGE);
        }
    }
}
