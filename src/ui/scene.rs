//! Draws the pictures made of dots, the specks in the air, and the animal on top.
//! Dots get out of the pointer's way and come back. When the page changes, they fly from one picture to the next.
//! Once the pointer has been still for a while everything rests, and the picture costs nothing.

use std::collections::HashMap;
use std::f32::consts::PI;
use std::time::{Duration, Instant};

use egui::{Align2, Color32, CursorIcon, Mesh, Pos2, Rect, Sense, Shape, Ui, Vec2, lerp, pos2, vec2};

use super::animals::Animal;
use super::dots::Dots;
use super::pet::{Doing, Ground, News, PIXEL, Pet, paint, quad};
use super::pictures::{HOLE, Subject, Look, Model, Moment, PITCH, Picture, Spot, light, mix};
use super::theme::{Theme, theme};
use super::widgets as w;

/// Seconds without the pointer moving before everything comes to rest.
const REST_AFTER: f32 = 10.0;
/// How far from the pointer dots are pushed.
const REACH: f32 = 25.0;

/// How a dot has been moved from its place.
struct Motion {
    off: Vec2,
    speed: Vec2,
    /// Some are quicker than others, so they don't all arrive at once.
    haste: f32,
}

/// A dot that has no place in the picture any more.
struct Ghost {
    at: Vec2,
    speed: Vec2,
    left: f32,
    size: f32,
    color: Color32,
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

/// The top of a page: its name at the left and its picture at the right, which stands on whatever comes next.
pub struct Stage<'a> {
    pub title: &'a str,
    pub lead: &'a str,
    /// What just happened. Takes no space when empty.
    pub news: &'a str,
    pub picture: Picture,
    /// Space to leave at the right.
    pub margin: f32,
}

pub struct Scene {
    model: Option<Model>,
    spots: Vec<Spot>,
    motions: Vec<Motion>,
    looks: Vec<Look>,
    ghosts: Vec<Ghost>,
    /// What is shown right now, on its way to what the picture says.
    parts: Vec<f32>,
    shares: [f32; 2],
    busy: bool,
    ride: f32,
    lamp: [f32; 3],
    picked: Option<usize>,
    specks: Vec<Speck>,
    crumbs: Vec<Crumb>,
    pet: Pet,
    dice: Dice,
    /// The middle of the ground in the window, if this frame has a picture.
    center: Option<Pos2>,
    last_center: Option<Pos2>,
    pointer: Option<Pos2>,
    stirred: Instant,
    last: Instant,
    clock: f32,
    seconds: f32,
    /// 1 while awake, 0 at rest.
    pace: f32,
    animate: bool,
    /// Dots are on their way somewhere.
    pub moving: bool,
}

impl Default for Scene {
    fn default() -> Self {
        let mut dice = Dice(0x9E37_79B9);
        let specks = (0..80).map(|_| Speck { at: vec2(dice.roll(), dice.roll()), depth: dice.roll().powi(2), drift: dice.between(-1.0, 1.0) }).collect();
        Self {
            model: None,
            spots: Vec::new(),
            motions: Vec::new(),
            looks: Vec::new(),
            ghosts: Vec::new(),
            parts: Vec::new(),
            shares: [0.0; 2],
            busy: false,
            ride: 0.0,
            lamp: lamp(Vec2::ZERO),
            picked: None,
            specks,
            crumbs: Vec::new(),
            pet: Pet::new(),
            dice,
            center: None,
            last_center: None,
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
        self.center = None;
        self.moving = false;
        let (focused, stirred) = ui.input(|i| (i.focused, i.pointer.is_moving() || i.pointer.any_down() || !i.events.is_empty()));
        if focused && stirred {
            self.stirred = now;
        }
        let awake = animate && (self.is_measuring() || focused && self.stirred.elapsed().as_secs_f32() < REST_AFTER);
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
        let shown = self.center.is_some();
        let lively = shown && (self.moving || self.is_measuring() || !self.crumbs.is_empty() || !self.ghosts.is_empty() || self.pet.is_busy());
        let flows = shown && self.model.as_ref().is_some_and(Model::flows);
        let wait = match () {
            _ if lively => 14,
            _ if self.pace > 0.0 && flows => 22,
            _ if self.pace > 0.0 => 45,
            _ => return,
        };
        ui.ctx().request_repaint_after(Duration::from_millis(wait));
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

    /// The top of a page. `name` says what a part of the picture stands for. Returns where the picture stands, and its room.
    pub fn show_stage(&mut self, ui: &mut Ui, stage: &Stage, name: impl Fn(usize) -> Option<String>) -> (Pos2, Vec2) {
        const FOOT: f32 = 20.0;
        let t = theme(ui);
        let height = (ui.ctx().content_rect().height() * 0.27).clamp(166.0, 214.0).round();
        let area = w::block(ui, height).with_max_x(ui.max_rect().right() - stage.margin);
        let half = (area.width() * 0.27).clamp(130.0, 270.0).round();
        let center = pos2((area.right() - half - 4.0).round(), area.bottom());
        let room = vec2(half, height - 36.0);
        self.show(ui, center, room, &stage.picture);

        let width = area.width() - half * 2.0 - 24.0;
        let title = w::wrapped(ui, stage.title, w::STAGE_TITLE, t.ink, width);
        let lead = w::wrapped(ui, stage.lead, w::LEAD, t.muted, width);
        let news = (!stage.news.is_empty()).then(|| w::wrapped(ui, stage.news, w::STRONG, t.ink, width));
        let mut foot = area.bottom() - FOOT;
        if let Some(news) = news {
            let news = w::put(ui, Align2::LEFT_BOTTOM, pos2(area.left(), foot), news);
            w::announce(&news);
            foot = news.rect.top() - 8.0;
        }
        let lead = w::put(ui, Align2::LEFT_BOTTOM, pos2(area.left(), foot), lead);
        w::put(ui, Align2::LEFT_BOTTOM, pos2(area.left(), lead.rect.top() - 4.0), title);

        let place = Rect::from_min_max(pos2(center.x - half, area.top()), pos2(center.x + half, center.y));
        let place = ui.interact(place, ui.scope_id().with("picture"), Sense::hover());
        if let Some(name) = self.picked.filter(|_| place.hovered()).and_then(name) {
            place.on_hover_text_at_pointer(name);
        }
        (center, room)
    }

    /// Draws a picture that stands on `center`.
    pub fn show(&mut self, ui: &Ui, center: Pos2, room: Vec2, picture: &Picture) {
        let t = theme(ui);
        let pointer = ui.input(|i| i.pointer.latest_pos()).filter(|_| self.animate && !ui.ctx().any_popup_open());
        let lean = pointer.map_or(Vec2::ZERO, |p| ((p - center) / 900.0).clamp(Vec2::splat(-0.4), Vec2::splat(0.4)));
        self.lamp = lamp(lean);
        self.busy = picture.busy;
        if self.is_measuring() {
            self.stirred = Instant::now(); // worth watching without touching anything
        }
        self.center = Some(center);
        if !self.model.as_ref().is_some_and(|m| m.is_built_for(picture, room)) {
            self.change(t, center, room, picture);
        }
        self.last_center = Some(center);
        self.follow(picture);
        self.look(t);
        self.push_dots(pointer, center);
        let inside = pointer.filter(|p| ui.clip_rect().contains(*p)).map(|p| p - center);
        self.picked = inside.and_then(|at| self.model.as_ref()?.pick(at, &self.moment(t)));

        let mut dots = Dots::new(ui, self.looks.len() + self.ghosts.len());
        for (look, motion) in self.looks.iter().zip(&self.motions).filter(|(look, _)| look.size > 0.0) {
            dots.add(center + look.at + motion.off, look.size, look.color);
        }
        for ghost in &mut self.ghosts {
            ghost.speed.y += 500.0 * self.seconds;
            ghost.at += ghost.speed * self.seconds;
            ghost.left -= self.seconds;
            dots.add(center + ghost.at, ghost.size, ghost.color.gamma_multiply((ghost.left * 2.5).clamp(0.0, 1.0)));
        }
        self.ghosts.retain(|g| g.left > 0.0);
        dots.show(ui.painter());
    }

    /// The dial with a test on its way.
    fn is_measuring(&self) -> bool {
        self.busy && self.model.as_ref().is_some_and(|m| m.kind == Subject::Dial)
    }

    /// Dots jump up, and the animal turns a somersault.
    pub fn cheer(&mut self) {
        if !self.animate {
            return;
        }
        for (look, motion) in self.looks.iter().zip(&mut self.motions) {
            motion.speed += look.at.normalized() * self.dice.between(80.0, 620.0);
        }
        self.crumble(self.pet.at, 45, 520.0);
        if matches!(self.pet.doing, Doing::Sits(_) | Doing::Hops(_)) {
            let to = self.model.as_ref().map_or(0.0, |m| m.settle(self.pet.at.x));
            self.pet.leap(self.pet.at, to);
        }
    }

    fn moment<'a>(&'a self, t: &'a Theme) -> Moment<'a> {
        Moment {
            t, clock: self.clock, ride: self.ride, lamp: self.lamp, pet: self.pet.body(), picked: self.picked, parts: &self.parts, shares: self.shares, busy: self.busy,
        }
    }

    fn look(&mut self, t: &Theme) {
        let mut looks = std::mem::take(&mut self.looks);
        if let Some(model) = &self.model {
            model.look(&self.spots, &self.moment(t), &mut looks);
        }
        self.looks = looks;
    }

    /// Lays out another picture, and sends the dots there from wherever they are.
    fn change(&mut self, t: &Theme, center: Pos2, room: Vec2, picture: &Picture) {
        let shift = self.last_center.map_or(Vec2::ZERO, |last| last - center);
        let old: Vec<(Vec2, Vec2, Look)> = self.looks.iter().zip(&self.motions).map(|(look, m)| (look.at + shift, m.off, *look)).collect();
        let (model, spots) = Model::new(picture, room);
        let before = self.model.replace(model);
        let same_kind = before.as_ref().is_some_and(|b| b.kind == picture.kind);
        let resized = same_kind && before.as_ref().is_some_and(|b| b.room != room);
        self.spots = spots;
        self.picked = None;
        self.parts.clone_from(&picture.parts);
        if !same_kind {
            self.shares = if self.animate { [0.0; 2] } else { picture.shares };
        }
        self.look(t);
        let dice = &mut self.dice;
        self.motions = self.spots.iter().map(|_| Motion { off: Vec2::ZERO, speed: Vec2::ZERO, haste: dice.between(0.72, 1.35) }).collect();
        if !self.animate || resized {
            self.ghosts.clear();
            if resized {
                self.pet.sit(self.model.as_ref().map_or(0.0, |m| m.settle(self.pet.at.x)), 1.0);
            }
            return;
        }
        if same_kind {
            self.rebuild(&old);
            return;
        }

        // Both sorted from left to right, roughly, so they move like a swarm and don't all cross over.
        let order = |places: &mut dyn Iterator<Item = f32>, dice: &mut Dice| {
            let mut order: Vec<(f32, usize)> = places.enumerate().map(|(i, x)| (x + dice.between(-50.0, 50.0), i)).collect();
            order.sort_by(|a, b| a.0.total_cmp(&b.0));
            order
        };
        let seen: Vec<Vec2> = old.iter().filter(|(_, _, look)| look.size > 0.0).map(|(at, off, _)| *at + *off).collect();
        let from = order(&mut seen.iter().map(|at| at.x), dice);
        let to = order(&mut self.looks.iter().map(|l| l.at.x), dice);
        for (n, (_, i)) in to.iter().enumerate() {
            let home = self.looks[*i].at;
            let motion = &mut self.motions[*i];
            motion.off = match from.get(n * from.len() / to.len()) {
                Some((_, old)) => seen[*old] + vec2(dice.between(-3.0, 3.0), dice.between(-3.0, 3.0)) - home,
                // The very first picture comes together out of nothing.
                None => home.normalized() * dice.between(10.0, 150.0) + vec2(dice.between(-40.0, 40.0), dice.between(-40.0, 40.0)),
            };
            motion.speed = motion.off.rot90() * dice.between(-1.6, 1.6);
        }
        self.ghosts.clear();
        let model = self.model.as_ref();
        let to = dice.between(-0.6, 0.45);
        let to = model.map_or(0.0, |m| m.settle(to * m.reach()));
        match self.pet.doing {
            _ if from.is_empty() => self.pet.sit(to, 1.5),
            Doing::Away(_) => {}
            _ => self.pet.leap(self.pet.at + shift, to),
        }
    }

    /// The same picture with other parts. Dots that still fit stay where they are, new ones fall into place.
    fn rebuild(&mut self, old: &[(Vec2, Vec2, Look)]) {
        let key = |at: Vec2| ((at.x * 4.0).round() as i32, (at.y * 4.0).round() as i32);
        let mut free: HashMap<(i32, i32), usize> = old.iter().enumerate().map(|(i, (at, ..))| (key(*at), i)).collect();
        for (look, motion) in self.looks.iter().zip(&mut self.motions) {
            motion.off = match free.remove(&key(look.at)) {
                Some(i) => old[i].1,
                None => vec2(self.dice.between(-14.0, 14.0), self.dice.between(-170.0, -50.0)),
            };
        }
        // The others are blown away.
        for i in free.into_values().take(700) {
            let (at, off, look) = old[i];
            let speed = vec2(self.dice.between(-170.0, 170.0), self.dice.between(-330.0, -60.0));
            self.ghosts.push(Ghost { at: at + off, speed, left: self.dice.between(0.3, 0.9), size: look.size, color: look.color });
        }
        if let (Some(model), Doing::Sits(_)) = (&self.model, &self.pet.doing) {
            let to = model.settle(self.pet.at.x);
            self.pet.sit(to, 0.8);
        }
    }

    /// Lets everything that is shown come closer to what the picture says.
    fn follow(&mut self, picture: &Picture) {
        let Some(model) = &self.model else { return };
        let speed = match model.kind {
            Subject::Road => lerp(16.0..=170.0, self.shares[0]),
            Subject::Disc => if picture.busy { 170.0 } else { 14.0 },
            Subject::Wind => 180.0,
            Subject::Dial => lerp(40.0..=330.0, self.shares[0]),
            _ => 0.0,
        };
        self.ride += speed * self.seconds * self.pace;
        if !self.animate {
            self.parts.clone_from(&picture.parts);
            self.shares = picture.shares;
            return;
        }
        if model.kind == Subject::Ring && !picture.busy {
            // Dots that have been cleared are blown away before they come back empty.
            let [used, clearable] = picture.shares;
            if self.shares[1] - clearable > 0.01 && self.shares[0] > used {
                for (spot, motion) in self.spots.iter().zip(&mut self.motions) {
                    if spot.part == 0 && (used..self.shares[0]).contains(&spot.a) {
                        motion.speed += spot.home.normalized() * self.dice.between(200.0, 900.0) + vec2(self.dice.between(-200.0, 200.0), 0.0);
                    }
                }
                self.shares = picture.shares;
            }
        }
        if model.kind == Subject::Dial && picture.shares[0] + 0.15 < self.shares[0] {
            // The next step starts at zero again, so what was lit flies off.
            for (spot, motion) in self.spots.iter().zip(&mut self.motions) {
                if spot.part == 0 && (picture.shares[0]..self.shares[0]).contains(&spot.a) {
                    motion.speed += spot.home.normalized() * self.dice.between(150.0, 800.0);
                }
            }
            self.shares[0] = picture.shares[0];
        }
        let part = 1.0 - (-5.0 * self.seconds).exp();
        let mut left = 0.0f32;
        for (now, target) in self.shares.iter_mut().zip(picture.shares).chain(self.parts.iter_mut().zip(picture.parts.iter().copied())) {
            *now += (target - *now) * part;
            left = left.max((target - *now).abs());
        }
        if left > 0.002 {
            self.moving = true;
        } else {
            self.shares = picture.shares;
            self.parts.clone_from(&picture.parts);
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
        for (look, dot) in self.looks.iter().zip(&mut self.motions) {
            let at = look.at + dot.off;
            let mut rest = Vec2::ZERO;
            if let Some((_, b)) = path {
                let from = look.at - b;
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
            dot.speed += ((rest - dot.off) * 42.0 * dot.haste * dot.haste - dot.speed * 9.0 * dot.haste) * seconds;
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
        for (look, motion) in self.looks.iter().zip(&mut self.motions) {
            let from = look.at + motion.off - at;
            let near = 1.0 - from.length() / 34.0;
            if near > 0.0 {
                motion.speed += from.normalized() * near * force * self.dice.between(0.4, 1.4);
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
        self.play(ui, center, room, t);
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

    fn play(&mut self, ui: &mut Ui, center: Pos2, room: Rect, t: &Theme) {
        let animal: &Animal = t.animal;
        let seconds = self.seconds;
        let body = Rect::from_center_size(center + self.pet.body(), vec2(44.0, 42.0));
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
        let mut pet = std::mem::replace(&mut self.pet, Pet::new());
        let mut dice = Dice(self.dice.0);
        let news = self.model.as_ref().and_then(|model| {
            let moment = self.moment(t);
            let ground = Ground {
                height: &|x| model.height(x, &moment),
                reach: model.reach(),
                settle: &|x| model.settle(x),
                runs: model.kind == Subject::Road && self.shares[0] > 0.5,
                goal: model.goal(&moment),
            };
            pet.live(seconds, self.pace, &ground, room.translate(-center.to_vec2()), animal, &mut dice)
        });
        (self.pet, self.dice) = (pet, dice);
        if seconds > 0.0 {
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

/// The light follows the pointer a little.
fn lamp(lean: Vec2) -> [f32; 3] {
    let lamp = [lean.x - 0.35, lean.y - 0.8, 0.62];
    let length = lamp.iter().map(|v| v * v).sum::<f32>().sqrt();
    lamp.map(|v| v / length)
}

/// Which part of the ring a point is over, as a share of the whole drive.
pub fn share_at(center: Pos2, radius: f32, point: Pos2) -> Option<f32> {
    let away = point - center;
    (away.y <= 0.0 && (radius * HOLE..=radius).contains(&away.length())).then(|| 1.0 - (-away.y).atan2(away.x) / PI)
}

/// Good enough to scatter dots with.
pub struct Dice(pub u32);

impl Dice {
    pub fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }

    pub fn between(&mut self, from: f32, to: f32) -> f32 {
        lerp(from..=to, self.roll())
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
    use crate::ui::theme::Look as Style;

    fn every_picture() -> Vec<Picture> {
        let some = |n: usize| (0..n).map(|i| 1.0 / (1.0 + i as f32 * 0.4)).collect::<Vec<_>>();
        vec![
            Picture::new(Subject::Ring).shares(0.8, 0.1),
            Picture::new(Subject::Heap).parts([0.6]).shares(0.3, 0.0),
            Picture::new(Subject::City).parts(some(18)),
            Picture::new(Subject::Disc).shares(0.8, 0.1),
            Picture::new(Subject::Planets).parts(some(20)),
            Picture::new(Subject::Sun).parts(some(12)),
            Picture::new(Subject::Waves).parts(some(24)),
            Picture::new(Subject::Road).shares(1.0, 0.0),
            Picture::new(Subject::Globe).shares(1.0, 0.0),
            Picture::new(Subject::Wind).shares(0.5, 0.0),
            Picture::new(Subject::Dial).shares(0.6, 0.0).parts([1.0]).busy(true),
        ]
    }

    fn room(kind: Subject) -> Vec2 {
        if kind == Subject::Ring { vec2(160.0, 160.0) } else { vec2(220.0, 172.0) }
    }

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
        let mut scene = Scene { seconds: 0.016, animate: false, ..Default::default() };
        scene.change(Style::Dust.theme(true), pos2(400.0, 300.0), vec2(160.0, 160.0), &Picture::new(Subject::Ring));
        let mut run = |frames: i32, pointer: &dyn Fn(i32) -> Option<Pos2>| {
            for i in 0..frames {
                scene.moving = false;
                scene.push_dots(pointer(i), pos2(400.0, 300.0));
            }
            (scene.moving, scene.motions.iter().filter(|d| d.off != Vec2::ZERO).count())
        };
        let (moving, away) = run(20, &|i| Some(pos2(300.0 + 5.0 * i as f32, 180.0)));
        assert!(moving && away > 100, "a moving pointer scatters them");
        let (moving, away) = run(250, &|_| Some(pos2(395.0, 180.0)));
        assert!(!moving, "a still pointer must not keep the app busy");
        assert!((20..250).contains(&away), "{away} dots make room");
        assert_eq!(run(250, &|_| None), (false, 0), "all are back in their place");
    }

    #[test]
    fn dots_fly_from_every_picture_to_every_other_one_and_arrive() {
        let t = Style::Night.theme(true);
        for from in every_picture() {
            for to in every_picture() {
                let mut scene = Scene { seconds: 0.016, ..Default::default() };
                for (picture, center) in [(&from, pos2(400.0, 300.0)), (&to, pos2(700.0, 220.0))] {
                    scene.change(t, center, room(picture.kind), picture);
                    scene.last_center = Some(center);
                    let dots = scene.spots.len();
                    assert!((400..6500).contains(&dots), "{:?} has {dots} dots", picture.kind);
                    assert!(scene.motions.iter().any(|m| m.off != Vec2::ZERO), "{:?} comes from somewhere", picture.kind);
                    for _ in 0..260 {
                        scene.moving = false;
                        scene.follow(picture);
                        scene.push_dots(None, center);
                    }
                    assert!(!scene.moving, "{:?} never comes to rest", picture.kind);
                    scene.look(t);
                    let seen: Vec<_> = scene.looks.iter().filter(|l| l.size > 0.0).collect();
                    assert!(seen.len() > 200 && seen.iter().all(|l| l.size < 6.0 && l.at.is_finite()), "{:?}", picture.kind);
                }
            }
        }
    }

    #[test]
    fn a_thrown_animal_always_comes_back() {
        for look in Style::ALL {
            throw(look.theme(true));
        }
    }

    fn throw(t: &Theme) {
        for picture in every_picture() {
            let mut scene = Scene { seconds: 0.0, animate: false, ..Default::default() };
            scene.change(t, Pos2::ZERO, room(picture.kind), &picture);
            scene.follow(&picture);
            let (model, moment) = (scene.model.as_ref().unwrap(), scene.moment(t));
            let ground = Ground { height: &|x| model.height(x, &moment), reach: model.reach(), settle: &|x| model.settle(x), runs: false, goal: model.goal(&moment) };
            let (mut pet, mut dice) = (Pet::new(), Dice(7));
            let room = Rect::from_min_max(pos2(-420.0, -240.0), pos2(420.0, 480.0));
            for (x, y) in [(1500.0, -1500.0), (-1500.0, 200.0), (0.0, -1500.0), (900.0, 1500.0), (0.0, 0.0)] {
                pet.at = vec2(20.0, -220.0);
                pet.speed = vec2(x, y);
                pet.doing = Doing::Falls;
                let mut seconds = 0.0;
                while pet.is_busy() {
                    pet.live(0.016, 1.0, &ground, room, t.animal, &mut dice);
                    seconds += 0.016;
                    assert!(seconds < 30.0, "thrown at {x}, {y} on {:?}, it never landed", picture.kind);
                }
                assert!((ground.height)(pet.at.x).is_some(), "{:?}: it sits on something", picture.kind);
            }
        }
    }
}
