use crate::sprite::IndexedSprite;
use lc_io::JagFile;
use std::sync::{Arc, OnceLock};

pub(crate) const TEXTURES: usize = 50;

/// The texture images as stored, before brightness is applied.
pub struct TextureSet(Vec<Option<IndexedSprite>>);

impl TextureSet {
    pub fn load(jag: &JagFile) -> Self {
        TextureSet((0..TEXTURES).map(|id| IndexedSprite::load(jag, &id.to_string(), 0)).collect())
    }
}

/// Texels at four shades, 64 or 128 wide depending on [`Palette::low_detail`].
pub(crate) struct Texels {
    pub data: Vec<u32>,
    /// No texel is transparent.
    pub opaque: bool,
}

/// Colours for one brightness: the HSL table and the textures. Immutable, so sessions can share it.
pub struct Palette {
    colours: Vec<u32>,
    textures: Arc<TextureSet>,
    /// Built on first use, because a scene shows few of them and each takes 256 KB.
    texels: [OnceLock<Option<Texels>>; TEXTURES],
    brightness: f64,
    low_detail: bool,
}

const TEXEL_MASK: u32 = 0xf8f8ff;

fn gamma(rgb: u32, gamma: f64) -> u32 {
    let channel = |shift: u32| (((rgb >> shift & 0xff) as f64 / 256.0).powf(gamma) * 256.0) as u32;
    channel(16) << 16 | channel(8) << 8 | channel(0)
}

fn hsl_to_rgb(hue: f64, saturation: f64, lightness: f64) -> u32 {
    let q = if lightness < 0.5 { lightness * (saturation + 1.0) } else { lightness + saturation - lightness * saturation };
    let p = lightness * 2.0 - q;
    let channel = |t: f64| {
        let v = if t * 6.0 < 1.0 {
            p + (q - p) * 6.0 * t
        } else if t * 2.0 < 1.0 {
            q
        } else if t * 3.0 < 2.0 {
            p + (q - p) * (0.6666666666666666 - t) * 6.0
        } else {
            p
        };
        (v * 256.0) as u32
    };
    let (mut r, mut b) = (hue + 0.3333333333333333, hue - 0.3333333333333333);
    if r > 1.0 {
        r -= 1.0;
    }
    if b < 0.0 {
        b += 1.0;
    }
    // Added, not or-ed: a channel can reach 256.
    (channel(r) << 16) + (channel(hue) << 8) + channel(b)
}

impl Palette {
    /// `brightness` is a gamma exponent; the client offers 0.9 (dark) to 0.6 (bright) and adds up to
    /// 0.015 of noise. `low_detail` halves the texture resolution.
    pub fn new(textures: Arc<TextureSet>, brightness: f64, low_detail: bool) -> Self {
        let colours = (0..0x10000)
            .map(|hsl: u32| {
                let hue = (hsl >> 10) as f64 / 64.0 + 0.0078125;
                let saturation = (hsl >> 7 & 7) as f64 / 8.0 + 0.0625;
                gamma(hsl_to_rgb(hue, saturation, (hsl & 0x7f) as f64 / 128.0), brightness)
            })
            .collect();
        Palette { colours, textures, texels: [const { OnceLock::new() }; TEXTURES], brightness, low_detail }
    }

    pub fn low_detail(&self) -> bool {
        self.low_detail
    }

    /// The colour of a packed HSL value: 6 bits of hue, 3 of saturation, 7 of lightness.
    #[inline(always)]
    pub fn rgb(&self, hsl: i32) -> u32 {
        self.colours.get(hsl as usize).copied().unwrap_or(0)
    }

    /// The texels of a texture at its four shades, one after the other.
    pub fn texels(&self, id: usize) -> Option<&[u32]> {
        self.texture(id).map(|t| &t.data[..])
    }

    pub(crate) fn texture(&self, id: usize) -> Option<&Texels> {
        self.texels.get(id)?.get_or_init(|| self.build(id)).as_ref()
    }

    fn build(&self, id: usize) -> Option<Texels> {
        let mut image = self.textures.0[id].clone()?;
        if self.low_detail && image.frame.full_width == 128 {
            image.halve();
        } else {
            image.trim();
        }
        let palette = self.texture_colours(&image);
        // Indices are signed in the original, so the upper half of a palette is out of reach.
        let lookup = |at: usize| {
            let i = image.pixels.get(at).copied().unwrap_or(0xff);
            if i < 0x80 { palette.get(i as usize).copied().unwrap_or(0) & TEXEL_MASK } else { 0 }
        };
        let base: Vec<u32> = if self.low_detail {
            (0..64 * 64).map(lookup).collect()
        } else if image.frame.width == 64 {
            (0..128 * 128).map(|i| lookup(((i & 0x7f) >> 1) + ((i >> 8) << 6))).collect()
        } else {
            (0..128 * 128).map(lookup).collect()
        };
        let mut data = Vec::with_capacity(base.len() * 4);
        data.extend_from_slice(&base);
        data.extend(base.iter().map(|c| (c - (c >> 3)) & TEXEL_MASK));
        data.extend(base.iter().map(|c| (c - (c >> 2)) & TEXEL_MASK));
        data.extend(base.iter().map(|c| (c - (c >> 2) - (c >> 3)) & TEXEL_MASK));
        Some(Texels { opaque: base.iter().all(|&c| c != 0), data })
    }
}

impl Palette {
    /// Stands for everything that decides its colours.
    pub(crate) fn version(&self) -> [u64; 2] {
        [Arc::as_ptr(&self.textures) as usize as u64, self.brightness.to_bits() ^ self.low_detail as u64]
    }

    /// The palette of a texture at this brightness.
    fn texture_colours(&self, image: &IndexedSprite) -> Vec<u32> {
        let mut colours: Vec<u32> = image.palette.iter().map(|&c| gamma(c, self.brightness)).collect();
        for c in colours.iter_mut().skip(1).filter(|c| **c & TEXEL_MASK == 0) {
            *c = 1; // keeps black opaque
        }
        colours
    }

    /// What a texture looks like from afar: the mean of its palette, darkened. 0 if there is none.
    pub(crate) fn texture_average(&self, id: usize) -> u32 {
        let Some(image) = self.textures.0.get(id).and_then(Option::as_ref) else { return 0 };
        let colours = self.texture_colours(image);
        let mean = |shift: u32| colours.iter().map(|c| c >> shift & 0xff).sum::<u32>() / colours.len().max(1) as u32;
        gamma(mean(16) << 16 | mean(8) << 8 | mean(0), 1.4).max(1)
    }

    /// Height of a texture as stored.
    pub(crate) fn source_height(&self, id: usize) -> Option<usize> {
        self.textures.0.get(id)?.as_ref().map(|t| t.frame.full_height)
    }
}
