use anyhow::{Context, Result, anyhow};
use fontdue::{Font, FontSettings, Metrics};
use sdl2::{
    pixels::{Color, PixelFormatEnum},
    rect::Rect,
    render::{BlendMode, ScaleMode, Texture, TextureCreator, WindowCanvas},
    rwops::RWops,
    surface::Surface,
    video::WindowContext,
};
use std::collections::HashMap;

struct Label<'a> {
    value: String,
    size: u16,
    width: u32,
    texture: Texture<'a>,
}
const LABEL_LIMIT: usize = 96;

pub fn icon() -> Result<Surface<'static>> {
    let mut data = RWops::from_bytes(include_bytes!("../packaging/featherdroid.bmp"))
        .map_err(anyhow::Error::msg)?;
    Surface::load_bmp_rw(&mut data).map_err(anyhow::Error::msg)
}

pub struct Text<'a> {
    creator: &'a TextureCreator<WindowContext>,
    labels: Vec<Label<'a>>,
    frame: Option<Texture<'a>>,
    font: Font,
    bold: Option<Font>,
    logo: Texture<'a>,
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
        let bold = paths
            .iter()
            .map(|p| p.replace("-Regular", "").replace(".ttf", "-Bold.ttf"))
            .find_map(|path| {
                Font::from_bytes(std::fs::read(path).ok()?, FontSettings::default()).ok()
            });
        let mut logo = creator.create_texture_from_surface(icon()?)?;
        logo.set_scale_mode(ScaleMode::Linear);
        Ok(Self {
            logo,
            bold,
            creator,
            labels: Vec::new(),
            frame: None,
            font,
            glyphs: HashMap::new(),
        })
    }
    pub fn logo(&self, c: &mut WindowCanvas, rect: Rect) -> Result<()> {
        c.copy(&self.logo, None, rect).map_err(anyhow::Error::msg)
    }
    pub fn screen(&mut self, w: u32, h: u32, format: PixelFormatEnum) -> Result<&mut Texture<'a>> {
        if self.frame.as_ref().is_none_or(|tex| {
            let q = tex.query();
            (q.width, q.height, q.format) != (w, h, format)
        }) {
            let mut tex = self.creator.create_texture_streaming(format, w, h)?;
            let mode = if format == PixelFormatEnum::ABGR8888 {
                ScaleMode::Linear
            } else {
                ScaleMode::Nearest
            };
            tex.set_scale_mode(mode);
            self.frame = Some(tex);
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
                .map(|c| self.font.metrics(c, size.into()).advance_width)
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
        let mut pen = 1.0_f32;
        let font = if size >= 16 {
            self.bold.as_ref().unwrap_or(&self.font)
        } else {
            &self.font
        };
        let value = fit_label(font, s, size.into(), width);
        for c in value.chars() {
            let (m, alpha) = self
                .glyphs
                .entry((c, size))
                .or_insert_with(|| font.rasterize(c, size.into()));
            let left = pen.round() as i32 + m.xmin;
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
            pen += m.advance_width;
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

fn fit_label<'a>(font: &Font, text: &'a str, size: f32, width: usize) -> std::borrow::Cow<'a, str> {
    let max = width.saturating_sub(2) as f32;
    let ellipsis = font.metrics('…', size).advance_width;
    let mut used = 0.;
    let mut truncate = 0;
    for (idx, ch) in text.char_indices() {
        used += font.metrics(ch, size).advance_width;
        if used + ellipsis <= max {
            truncate = idx + ch.len_utf8();
        }
        if used > max {
            return format!("{}…", text[..truncate].trim_end()).into();
        }
    }
    text.into()
}
