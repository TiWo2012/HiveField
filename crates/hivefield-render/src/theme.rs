//! Colours and themes.
//!
//! Colours are stored as linear RGBA so shader output is correct on an sRGB
//! swapchain; hex theme values are converted once when the theme is built.

use hivefield_term::Color as TermColor;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn from_rgb8(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
    }

    pub fn from_hex(hex: &str) -> Self {
        let h = hex.trim_start_matches('#');
        let parse = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0);
        let (r, g, b) = if h.len() >= 6 {
            (parse(0), parse(2), parse(4))
        } else {
            (0, 0, 0)
        };
        let a = if h.len() >= 8 {
            parse(6) as f32 / 255.0
        } else {
            1.0
        };
        Self::from_srgb8(r, g, b, a)
    }

    /// sRGB 8-bit channels converted to linear light.
    pub fn from_srgb8(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: srgb_to_linear(r as f32 / 255.0),
            g: srgb_to_linear(g as f32 / 255.0),
            b: srgb_to_linear(b as f32 / 255.0),
            a,
        }
    }

    pub fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }

    pub fn scale_rgb(self, k: f32) -> Self {
        Self {
            r: self.r * k,
            g: self.g * k,
            b: self.b * k,
            a: self.a,
        }
    }

    pub fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    pub fn to_srgb8(self) -> [u8; 4] {
        [
            (linear_to_srgb(self.r) * 255.0).round().clamp(0.0, 255.0) as u8,
            (linear_to_srgb(self.g) * 255.0).round().clamp(0.0, 255.0) as u8,
            (linear_to_srgb(self.b) * 255.0).round().clamp(0.0, 255.0) as u8,
            (self.a.clamp(0.0, 1.0) * 255.0).round() as u8,
        ]
    }

    /// Alpha-composite `self` over `dst` (both linear, straight alpha).
    pub fn over(self, dst: Rgba) -> Rgba {
        let a = self.a + dst.a * (1.0 - self.a);
        if a <= 1e-6 {
            return Rgba::new(0.0, 0.0, 0.0, 0.0);
        }
        let mix = |s: f32, d: f32| (s * self.a + d * dst.a * (1.0 - self.a)) / a;
        Rgba::new(
            mix(self.r, dst.r),
            mix(self.g, dst.g),
            mix(self.b, dst.b),
            a,
        )
    }
}

pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: String,
    pub fg: Rgba,
    pub bg: Rgba,
    pub cursor: Rgba,
    pub selection: Rgba,
    /// ANSI colours 0..15.
    pub palette: [Rgba; 16],
    /// Chrome colours.
    pub chrome_bg: Rgba,
    pub chrome_fg: Rgba,
    pub accent: Rgba,
    pub border: Rgba,
}

impl Theme {
    #[allow(clippy::too_many_arguments)]
    fn build(
        name: &str,
        bg: &str,
        fg: &str,
        cursor: &str,
        selection: &str,
        palette: [&str; 16],
        chrome_bg: &str,
        chrome_fg: &str,
        accent: &str,
        border: &str,
    ) -> Self {
        Self {
            name: name.to_string(),
            fg: Rgba::from_hex(fg),
            bg: Rgba::from_hex(bg),
            cursor: Rgba::from_hex(cursor),
            selection: Rgba::from_hex(selection),
            palette: palette.map(Rgba::from_hex),
            chrome_bg: Rgba::from_hex(chrome_bg),
            chrome_fg: Rgba::from_hex(chrome_fg),
            accent: Rgba::from_hex(accent),
            border: Rgba::from_hex(border),
        }
    }

    /// Resolve an ANSI index (0..255) to a linear colour.
    pub fn indexed(&self, index: u8) -> Rgba {
        let i = index as usize;
        if i < 16 {
            return self.palette[i];
        }
        if i < 232 {
            let n = i - 16;
            let steps = [0u8, 95, 135, 175, 215, 255];
            let r = steps[(n / 36) % 6];
            let g = steps[(n / 6) % 6];
            let b = steps[n % 6];
            return Rgba::from_srgb8(r, g, b, 1.0);
        }
        let v = (8 + (i - 232) * 10) as u8;
        Rgba::from_srgb8(v, v, v, 1.0)
    }

    pub fn resolve(&self, color: TermColor, default: Rgba) -> Rgba {
        match color {
            TermColor::Default => default,
            TermColor::Indexed(i) => self.indexed(i),
            TermColor::Rgb(r, g, b) => Rgba::from_srgb8(r, g, b, 1.0),
        }
    }

    pub fn dark() -> Self {
        Self::build(
            "Hive Dark",
            "#1e1e2e",
            "#cdd6f4",
            "#f5e0dc",
            "#585b70b3",
            [
                "#45475a", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7", "#94e2d5",
                "#bac2de", "#585b70", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7",
                "#94e2d5", "#a6adc8",
            ],
            "#181825",
            "#bac2de",
            "#89b4fa",
            "#313244",
        )
    }

    pub fn light() -> Self {
        Self::build(
            "Hive Light",
            "#eff1f5",
            "#4c4f69",
            "#dc8a78",
            "#acb0be99",
            [
                "#5c5f77", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#ea76cb", "#179299",
                "#acb0be", "#6c6f85", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#ea76cb",
                "#179299", "#bcc0cc",
            ],
            "#e6e9ef",
            "#4c4f69",
            "#1e66f5",
            "#bcc0cc",
        )
    }

    pub fn nord() -> Self {
        Self::build(
            "Nord",
            "#2e3440",
            "#d8dee9",
            "#d8dee9",
            "#434c5ecc",
            [
                "#3b4252", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#88c0d0",
                "#e5e9f0", "#4c566a", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead",
                "#8fbcbb", "#eceff4",
            ],
            "#272c36",
            "#d8dee9",
            "#88c0d0",
            "#3b4252",
        )
    }

    pub fn gruvbox() -> Self {
        Self::build(
            "Gruvbox Dark",
            "#282828",
            "#ebdbb2",
            "#fe8019",
            "#665c54cc",
            [
                "#282828", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286", "#689d6a",
                "#a89984", "#928374", "#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b",
                "#8ec07c", "#ebdbb2",
            ],
            "#1d2021",
            "#ebdbb2",
            "#fabd2f",
            "#3c3836",
        )
    }

    pub fn dracula() -> Self {
        Self::build(
            "Dracula",
            "#282a36",
            "#f8f8f2",
            "#f8f8f2",
            "#44475acc",
            [
                "#21222c", "#ff5555", "#50fa7b", "#f1fa8c", "#bd93f9", "#ff79c6", "#8be9fd",
                "#f8f8f2", "#6272a4", "#ff6e6e", "#69ff94", "#ffffa5", "#d0a9f5", "#ff92df",
                "#a4ffff", "#ffffff",
            ],
            "#21222c",
            "#f8f8f2",
            "#bd93f9",
            "#44475a",
        )
    }

    pub fn monokai() -> Self {
        Self::build(
            "Monokai",
            "#272822",
            "#f8f8f2",
            "#f8f8f0",
            "#49483ecc",
            [
                "#272822", "#f92672", "#a6e22e", "#f4bf75", "#66d9ef", "#ae81ff", "#a1efe4",
                "#f8f8f2", "#75715e", "#f92672", "#a6e22e", "#f4bf75", "#66d9ef", "#ae81ff",
                "#a1efe4", "#f9f8f5",
            ],
            "#1e1f1c",
            "#f8f8f2",
            "#a6e22e",
            "#3e3d32",
        )
    }

    pub fn one_dark() -> Self {
        Self::build(
            "One Dark",
            "#282c34",
            "#abb2bf",
            "#528bff",
            "#3e4451cc",
            [
                "#282c34", "#e06c75", "#98c379", "#e5c07b", "#61afef", "#c678dd", "#56b6c2",
                "#abb2bf", "#5c6370", "#e06c75", "#98c379", "#e5c07b", "#61afef", "#c678dd",
                "#56b6c2", "#ffffff",
            ],
            "#21252b",
            "#abb2bf",
            "#61afef",
            "#3e4451",
        )
    }

    pub fn tokyo_night() -> Self {
        Self::build(
            "Tokyo Night",
            "#1a1b26",
            "#c0caf5",
            "#c0caf5",
            "#33467ccc",
            [
                "#15161e", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff",
                "#a9b1d6", "#414868", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7",
                "#7dcfff", "#c0caf5",
            ],
            "#16161e",
            "#c0caf5",
            "#7aa2f7",
            "#292e42",
        )
    }

    pub fn high_contrast_dark() -> Self {
        Self::build(
            "High Contrast Dark",
            "#000000",
            "#ffffff",
            "#ffffff",
            "#ffff0080",
            [
                "#000000", "#ff0000", "#00ff00", "#ffff00", "#0000ff", "#ff00ff", "#00ffff",
                "#ffffff", "#808080", "#ff8080", "#80ff80", "#ffff80", "#8080ff", "#ff80ff",
                "#80ffff", "#ffffff",
            ],
            "#000000",
            "#ffffff",
            "#ffff00",
            "#808080",
        )
    }

    pub fn high_contrast_light() -> Self {
        Self::build(
            "High Contrast Light",
            "#ffffff",
            "#000000",
            "#000000",
            "#0000ff66",
            [
                "#000000", "#c00000", "#008000", "#808000", "#0000c0", "#800080", "#008080",
                "#000000", "#404040", "#ff0000", "#00a000", "#a0a000", "#0000ff", "#a000a0",
                "#00a0a0", "#000000",
            ],
            "#ffffff",
            "#000000",
            "#0000c0",
            "#000000",
        )
    }

    /// All built-in themes in display order.
    pub fn all() -> Vec<Theme> {
        vec![
            Self::dark(),
            Self::light(),
            Self::nord(),
            Self::gruvbox(),
            Self::dracula(),
            Self::monokai(),
            Self::one_dark(),
            Self::tokyo_night(),
            Self::high_contrast_dark(),
            Self::high_contrast_light(),
        ]
    }

    pub fn by_name(name: &str) -> Option<Theme> {
        Self::all()
            .into_iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
    }

    pub fn next(&self) -> Theme {
        let all = Self::all();
        let idx = all.iter().position(|t| t.name == self.name).unwrap_or(0);
        all[(idx + 1) % all.len()].clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrips_through_linear_and_srgb() {
        for hex in ["#1e1e2e", "#cdd6f4", "#000000", "#ffffff", "#f38ba8"] {
            let c = Rgba::from_hex(hex);
            let [r, g, b, a] = c.to_srgb8();
            assert_eq!(a, 255);
            assert_eq!(format!("#{:02x}{:02x}{:02x}", r, g, b), hex);
        }
        let c = Rgba::from_hex("#80808080");
        assert!((c.a - 128.0 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn linear_conversion_matches_known_values() {
        assert!((srgb_to_linear(0.0)).abs() < 1e-6);
        assert!((srgb_to_linear(1.0) - 1.0).abs() < 1e-6);
        assert!((srgb_to_linear(0.5) - 0.21404114).abs() < 1e-4);
        assert!((linear_to_srgb(srgb_to_linear(0.37)) - 0.37).abs() < 1e-4);
        // sRGB 128 is ~0.2158 linear, not 0.5.
        let c = Rgba::from_srgb8(128, 128, 128, 1.0);
        assert!((c.r - 0.2158).abs() < 1e-3);
    }

    #[test]
    fn alpha_compositing_over() {
        let red = Rgba::new(1.0, 0.0, 0.0, 0.5);
        let blue = Rgba::new(0.0, 0.0, 1.0, 1.0);
        let out = red.over(blue);
        assert!((out.r - 0.5).abs() < 1e-6);
        assert!((out.b - 0.5).abs() < 1e-6);
        assert!((out.a - 1.0).abs() < 1e-6);
    }

    #[test]
    fn indexed_palette_covers_ansi_256() {
        let theme = Theme::dark();
        assert_eq!(theme.indexed(1), theme.palette[1]);
        // 16 = black in the 6x6x6 cube, 21 = pure blue (0,0,255), 196 = red, 231 = white.
        assert_eq!(theme.indexed(16), Rgba::from_srgb8(0, 0, 0, 1.0));
        assert_eq!(theme.indexed(21), Rgba::from_srgb8(0, 0, 255, 1.0));
        assert_eq!(theme.indexed(196), Rgba::from_srgb8(255, 0, 0, 1.0));
        assert_eq!(theme.indexed(231), Rgba::from_srgb8(255, 255, 255, 1.0));
        // Grayscale ramp 232..255.
        assert_eq!(theme.indexed(232), Rgba::from_srgb8(8, 8, 8, 1.0));
        assert_eq!(theme.indexed(255), Rgba::from_srgb8(238, 238, 238, 1.0));
    }

    #[test]
    fn built_in_themes_have_unique_names_and_valid_colours() {
        let all = Theme::all();
        assert!(all.len() >= 10);
        let mut names = std::collections::HashSet::new();
        for t in &all {
            assert!(names.insert(t.name.clone()), "duplicate theme {}", t.name);
            for c in [
                t.fg,
                t.bg,
                t.cursor,
                t.selection,
                t.chrome_bg,
                t.chrome_fg,
                t.accent,
                t.border,
            ]
            .into_iter()
            .chain(t.palette.iter().copied())
            {
                assert!(
                    c.r.is_finite() && c.g.is_finite() && c.b.is_finite() && c.a.is_finite(),
                    "{} has non-finite colour",
                    t.name
                );
                assert!(
                    (0.0..=1.0).contains(&c.r)
                        && (0.0..=1.0).contains(&c.g)
                        && (0.0..=1.0).contains(&c.b),
                    "{} colour out of range",
                    t.name
                );
            }
        }
        // High contrast themes really are black/white extremes.
        let hc = Theme::high_contrast_dark();
        assert_eq!(hc.bg, Rgba::new(0.0, 0.0, 0.0, 1.0));
        assert_eq!(hc.fg, Rgba::new(1.0, 1.0, 1.0, 1.0));
    }

    #[test]
    fn themes_cycle_and_lookup() {
        let all = Theme::all();
        assert!(all.len() >= 4);
        let first = &all[0];
        let second = first.next();
        assert_eq!(second.name, all[1].name);
        let last = all.last().unwrap();
        assert_eq!(last.next().name, first.name);
        assert_eq!(Theme::by_name("Nord").unwrap().name, "Nord");
        assert_eq!(Theme::by_name("dracula").unwrap().name, "Dracula");
        assert_eq!(
            Theme::by_name("High Contrast Light").unwrap().name,
            "High Contrast Light"
        );
        assert!(Theme::by_name("nope").is_none());
    }

    #[test]
    fn theme_parse_helpers_handle_bad_input() {
        // Not a crash, just black.
        let c = Rgba::from_hex("zzzzzz");
        assert_eq!(c, Rgba::new(0.0, 0.0, 0.0, 1.0));
    }
}
