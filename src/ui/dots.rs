//! Round dots, thousands at a time. They are one mesh with one small picture of a dot, which is far cheaper than separate circles.

use egui::emath::Rot2;
use egui::{Color32, ColorImage, Id, Mesh, Painter, Pos2, Rect, Shape, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2};

/// The picture is this many pixels wide. The dot in it has a margin, so its edge stays soft.
const PICTURE: usize = 12;
const MARGIN: f32 = 1.0;

pub struct Dots(Mesh);

impl Dots {
    pub fn new(ui: &Ui, count: usize) -> Self {
        let id = Id::unique("dot");
        let ctx = ui.ctx();
        let texture = ctx.data(|d| d.get_temp::<TextureHandle>(id)).unwrap_or_else(|| {
            let texture = ctx.load_texture("dot", picture(), TextureOptions::LINEAR);
            ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
            texture
        });
        let mut mesh = Mesh::with_texture(texture.id());
        mesh.vertices.reserve(count * 4);
        mesh.indices.reserve(count * 6);
        Self(mesh)
    }

    pub fn add(&mut self, at: Pos2, radius: f32, color: Color32) {
        const WHOLE: Rect = Rect { min: Pos2::ZERO, max: pos2(1.0, 1.0) };
        let width = radius * 2.0 * PICTURE as f32 / (PICTURE as f32 - 2.0 * MARGIN);
        self.0.add_rect_with_uv(Rect::from_center_size(at, Vec2::splat(width)), WHOLE, color);
    }

    /// A dot that is squeezed and turned. `turn` is in radians.
    pub fn add_petal(&mut self, at: Pos2, radius: f32, squeezed: f32, turn: f32, color: Color32) {
        let from = self.0.vertices.len();
        self.add(at, radius, color);
        let turn = Rot2::from_angle(turn);
        for corner in &mut self.0.vertices[from..] {
            let away = corner.pos - at;
            corner.pos = at + turn * vec2(away.x, away.y * squeezed);
        }
    }

    pub fn show(self, painter: &Painter) {
        painter.add(Shape::mesh(self.0));
    }
}

fn picture() -> ColorImage {
    let middle = PICTURE as f32 / 2.0;
    let pixels = (0..PICTURE * PICTURE).map(|i| {
        let away = vec2((i % PICTURE) as f32 + 0.5 - middle, (i / PICTURE) as f32 + 0.5 - middle).length();
        Color32::from_white_alpha(((middle - MARGIN - away + 0.5).clamp(0.0, 1.0) * 255.0) as u8)
    });
    ColorImage::new([PICTURE, PICTURE], pixels.collect())
}
