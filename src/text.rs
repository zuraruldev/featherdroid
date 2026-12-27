use anyhow::{Context, Result, anyhow};
use fontdue::{Font, FontSettings, Metrics};
use sdl2::{
    pixels::{Color, PixelFormatEnum},
    rect::Rect,
    render::{BlendMode, Texture, TextureCreator, WindowCanvas},
    video::WindowContext,
};
use std::collections::HashMap;

struct Label<'a> {
    value: String,
    size: u16,
    width: u32,
    texture: Texture<'a>,
}
const LABEL_LIMIT: usize = 24;
pub struct Text<'a> {
    creator: &'a TextureCreator<WindowContext>,
    labels: Vec<Label<'a>>,
    frame: Option<Texture<'a>>,
    font: Font,
    glyphs: HashMap<(char, u16), (Metrics, Vec<u8>)>,
}
impl<'a> Text<'a> {
    pub fn load(creator: &'a TextureCreator<WindowContext>) -> Result<Self> {
        let paths = [
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        ];
        let bytes = paths
            .iter()
            .find_map(|p| std::fs::read(p).ok())
            .context("Install DejaVu Sans or Noto Sans for the player window")?;
        let font = Font::from_bytes(bytes, FontSettings::default()).map_err(anyhow::Error::msg)?;
        Ok(Self {
            creator,
            labels: Vec::new(),
            frame: None,
            font,
            glyphs: HashMap::new(),
        })
    }
    pub fn screen(&mut self, w: u32, h: u32) -> Result<&mut Texture<'a>> {
        if self.frame.as_ref().is_none_or(|tex| {
            let q = tex.query();
            (q.width, q.height) != (w, h)
        }) {
            self.frame = Some(self.creator.create_texture_streaming(
                PixelFormatEnum::RGB888,
                w,
                h,
            )?);
        }
        self.frame.as_mut().context("framebuffer unavailable")
    }
    pub fn clear_screen(&mut self) {
        self.frame = None;
    }
    pub fn lines(&self, body: &str, size: u16, width: u32) -> Vec<String> {
        let mut out = Vec::new();
        let mut line = String::new();
        let mut used = 0.;
        for word in body.split_inclusive(' ') {
            let length = word
                .chars()
                .map(|c| self.font.metrics(c, size.into()).advance_width.round())
                .sum::<f32>();
            if !line.is_empty() && used + length + 3. > width as f32 {
                out.push(std::mem::take(&mut line));
                used = 0.;
            }
            used += length;
            line.push_str(word);
        }
        out.push(line);
        out
    }
    fn bitmap(&mut self, s: &str, size: u16, width: usize) -> Vec<u8> {
        let mut pixels = vec![0; width * (size as usize + 10) * 4];
        let mut pen = 1i32;
        for c in s.chars() {
            let (m, alpha) = self
                .glyphs
                .entry((c, size))
                .or_insert_with(|| self.font.rasterize(c, size.into()));
            let left = pen + m.xmin;
            let top = i32::from(size) - m.ymin - m.height as i32;
            if left + m.width as i32 > width as i32 {
                break;
            }
            if left >= 0 && top >= 0 {
                for (index, a) in alpha.iter().enumerate() {
                    let x = left as usize + index % m.width;
                    let y = top as usize + index / m.width;
                    let offset = (y * width + x) * 4;
                    if let Some(pixel) = pixels.get_mut(offset..offset + 4) {
                        pixel.copy_from_slice(&[255, 255, 255, *a]);
                    }
                }
            }
            pen += m.advance_width.round() as i32;
        }
        pixels
    }
    pub fn label(
        &mut self,
        c: &mut WindowCanvas,
        s: &str,
        at: (i32, i32),
        size: u16,
        width: u32,
        color: Color,
    ) -> Result<()> {
        let h = u32::from(size) + 10;
        let index = if let Some(i) = self
            .labels
            .iter()
            .position(|l| l.size == size && l.width == width && l.value == s)
        {
            i
        } else {
            if self.labels.len() == LABEL_LIMIT {
                self.labels.remove(0);
            }
            let mut texture =
                self.creator
                    .create_texture_streaming(PixelFormatEnum::RGBA32, width, h)?;
            texture.set_blend_mode(BlendMode::BLEND);
            texture.update(
                None,
                &self.bitmap(s, size, width as usize),
                width as usize * 4,
            )?;
            self.labels.push(Label {
                value: s.to_owned(),
                size,
                width,
                texture,
            });
            self.labels.len() - 1
        };
        let tex = &mut self.labels[index].texture;
        tex.set_color_mod(color.r, color.g, color.b);
        c.copy(tex, None, Rect::new(at.0, at.1, width, h))
            .map_err(|e| anyhow!(e))
    }
}
