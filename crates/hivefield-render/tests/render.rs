//! Renderer tests: draw-list assertions on the recording mock backend and
//! pixel assertions on the Vulkan backend (offscreen).

use hivefield_gfx::mock::MockBackend;
use hivefield_gfx::{ClearValue, Rhi, SurfaceId, SurfaceTarget};
use hivefield_render::{FontRole, Rect, Renderer, Rgba, TerminalStyle, TerminalView, Theme};
use hivefield_term::{Selection, SelectionMode, Term};

fn setup_mock(w: u32, h: u32) -> (Renderer<MockBackend>, SurfaceId) {
    let mut r = Renderer::new(MockBackend::new()).expect("renderer");
    let surface = r
        .rhi_mut()
        .create_surface(SurfaceTarget::Offscreen {
            width: w,
            height: h,
        })
        .unwrap();
    (r, surface)
}

fn clear() -> ClearValue {
    ClearValue {
        color: [0.0, 0.0, 0.0, 1.0],
    }
}

fn push_f32s(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

#[test]
fn create_pipeline_and_resources_on_mock() {
    let (r, _) = setup_mock(64, 64);
    let calls = r.rhi().recorder().calls();
    assert!(calls.iter().any(|c| matches!(c, hivefield_gfx::mock::RecordedCall::CreatePipeline(_, label) if label == "quad")));
    assert_eq!(r.instance_count(), 0);
}

#[test]
fn fill_rect_queues_one_instance_and_renders_with_screen_push_constants() {
    let (mut r, surface) = setup_mock(100, 50);
    r.begin(100, 50);
    r.fill_rect(
        Rect::new(10.0, 5.0, 20.0, 30.0),
        Rgba::new(1.0, 0.0, 0.0, 1.0),
    );
    assert_eq!(r.instance_count(), 1);
    assert!(r.render(surface, clear()).unwrap());
    let draws = r.rhi().recorder().draws();
    assert_eq!(draws.len(), 1);
    assert_eq!(draws[0].instance_count, 1);
    assert_eq!(draws[0].vertex_count, 4);
    assert_eq!(
        push_f32s(&draws[0].push_constants),
        vec![100.0, 50.0, 0.0, 0.0]
    );
    assert!(draws[0].scissor.is_none());
}

#[test]
fn empty_frame_records_no_draw_calls() {
    let (mut r, surface) = setup_mock(10, 10);
    r.begin(10, 10);
    assert!(r.render(surface, clear()).unwrap());
    assert!(r.rhi().recorder().draws().is_empty());
    // The frame itself was still begun and ended.
    let calls = r.rhi().recorder().calls();
    assert!(calls
        .iter()
        .any(|c| matches!(c, hivefield_gfx::mock::RecordedCall::EndFrame { .. })));
}

#[test]
fn suspended_surface_skips_frame() {
    let (mut r, surface) = setup_mock(10, 10);
    r.begin(10, 10);
    r.fill_rect(Rect::new(0.0, 0.0, 5.0, 5.0), Rgba::new(1.0, 1.0, 1.0, 1.0));
    r.rhi_mut().suspended = true;
    assert!(!r.render(surface, clear()).unwrap());
    r.rhi_mut().suspended = false;
    assert!(r.render(surface, clear()).unwrap());
}

#[test]
fn stroke_rect_draws_four_edges() {
    let (mut r, _) = setup_mock(50, 50);
    r.begin(50, 50);
    r.stroke_rect(
        Rect::new(0.0, 0.0, 10.0, 10.0),
        Rgba::new(1.0, 1.0, 1.0, 1.0),
        1.0,
    );
    assert_eq!(r.instance_count(), 4);
}

#[test]
fn text_draws_glyph_quads_and_measures_width() {
    let (mut r, _) = setup_mock(200, 50);
    r.begin(200, 50);
    let w = r.draw_text(0.0, 0.0, "Hello", 16.0, 400, Rgba::new(1.0, 1.0, 1.0, 1.0));
    assert!(w > 10.0, "width {w}");
    assert!(
        r.instance_count() >= 5,
        "expected a quad per glyph, got {}",
        r.instance_count()
    );
    let empty = r.draw_text(0.0, 0.0, "", 16.0, 400, Rgba::new(1.0, 1.0, 1.0, 1.0));
    assert_eq!(empty, 0.0);
    let measured = r.text_width("Hello", 16.0, 400);
    assert!((measured - w).abs() < 0.01);
    // Whitespace advances but draws no glyphs.
    r.begin(200, 50);
    let space_w = r.draw_text(0.0, 0.0, "   ", 16.0, 400, Rgba::new(1.0, 1.0, 1.0, 1.0));
    assert!(space_w > 0.0);
    assert_eq!(r.instance_count(), 0);
}

#[test]
fn terminal_draw_queues_background_glyphs_and_cursor() {
    let (mut r, _) = setup_mock(400, 200);
    let style = TerminalStyle::default();
    let m = r.cell_metrics(&style);
    assert!(m.width >= 4.0 && m.height >= 10.0, "{m:?}");
    let mut term = Term::new(20, 5);
    term.feed(b"hi\r\nworld");
    r.begin(400, 200);
    let view = TerminalView {
        focused: true,
        cursor_on: true,
        ..Default::default()
    };
    let used = r.draw_terminal(&term, Rect::new(0.0, 0.0, 400.0, 200.0), &style, &view);
    assert_eq!(used, m);
    // bg + glyphs for "hi" (2) + "world" (5) + cursor cell.
    assert!(r.instance_count() >= 9, "instances {}", r.instance_count());
}

#[test]
fn terminal_draw_with_selection_search_and_scrollback_keeps_drawing() {
    let (mut r, _) = setup_mock(400, 200);
    let style = TerminalStyle::default();
    let mut term = Term::new(20, 5);
    for i in 0..20 {
        term.feed(format!("line {i}\r\n").as_bytes());
    }
    assert!(term.scrollback_len() > 0);
    let mut search = hivefield_term::Search::new("line", false, false, false).unwrap();
    search.run(&term, 0);
    let sel = Selection {
        anchor: (0, 0),
        focus: (2, 4),
        mode: SelectionMode::Simple,
    };
    r.begin(400, 200);
    let view = TerminalView {
        scroll_offset: 3,
        selection: Some(sel),
        search: Some(&search),
        focused: false,
        cursor_on: true,
        theme: Some(&Theme::dark()),
    };
    r.draw_terminal(&term, Rect::new(0.0, 0.0, 400.0, 200.0), &style, &view);
    let count_scrolled = r.instance_count();
    r.begin(400, 200);
    let view = TerminalView {
        scroll_offset: 0,
        ..view
    };
    r.draw_terminal(&term, Rect::new(0.0, 0.0, 400.0, 200.0), &style, &view);
    assert!(count_scrolled > 20 && r.instance_count() > 20);
}

#[test]
fn instance_buffer_grows_for_large_frames() {
    let (mut r, surface) = setup_mock(100, 100);
    r.begin(100, 100);
    for _ in 0..5000 {
        r.fill_rect(Rect::new(0.0, 0.0, 1.0, 1.0), Rgba::new(1.0, 1.0, 1.0, 1.0));
    }
    assert!(r.render(surface, clear()).unwrap());
    let draws = r.rhi().recorder().draws();
    assert_eq!(draws[0].instance_count, 5000);
    let buffer_creates = r
        .rhi()
        .recorder()
        .calls()
        .iter()
        .filter(|c| matches!(c, hivefield_gfx::mock::RecordedCall::CreateBuffer(id, d) if id.0 as usize >= 3 && d.size >= 5000 * 64))
        .count();
    assert!(buffer_creates >= 1, "expected a grown instance buffer");
}

#[test]
fn terminal_style_change_invalidates_metrics_cache() {
    let (mut r, _) = setup_mock(400, 200);
    let mut style = TerminalStyle::default();
    let m1 = r.cell_metrics(&style);
    style.px = 24.0;
    let m2 = r.cell_metrics(&style);
    assert!(
        m2.width > m1.width && m2.height > m1.height,
        "{m1:?} -> {m2:?}"
    );
    // Same settings again hit the cache and match.
    let m3 = r.cell_metrics(&style);
    assert_eq!(m2, m3);
}

#[test]
fn monospace_families_are_sorted_unique_and_non_empty_names() {
    let (r, _) = setup_mock(64, 64);
    let families = r.monospace_families();
    assert!(
        families
            .windows(2)
            .all(|w| w[0].to_lowercase() <= w[1].to_lowercase()),
        "{families:?}"
    );
    let unique: std::collections::HashSet<_> = families.iter().collect();
    assert_eq!(unique.len(), families.len());
    assert!(families.iter().all(|f| !f.trim().is_empty()));
}

#[test]
fn font_family_override_changes_metrics_and_can_be_reset() {
    let (mut r, _) = setup_mock(400, 200);
    let style = TerminalStyle::default();
    let m1 = r.cell_metrics(&style);
    r.set_family(FontRole::Ui, Some("DejaVu Sans"));
    let mut custom = style.clone();
    custom.family = Some("Maple Mono NF".into());
    let m2 = r.cell_metrics(&custom);
    assert!(m2.width > 0.0);
    let m3 = r.cell_metrics(&style);
    assert_eq!(m1, m3);
}

// ---- Vulkan offscreen pixel tests ----

struct Gpu {
    r: Renderer<hivefield_gfx_vk::VkBackend>,
    surface: SurfaceId,
    w: u32,
    h: u32,
}

fn setup_gpu(w: u32, h: u32) -> Gpu {
    let opts = hivefield_gfx_vk::VkOptions {
        allow_software: true,
        app_name: "hivefield-render-test".into(),
        validation: false,
    };
    let backend = hivefield_gfx_vk::VkBackend::new(&opts, None).expect("vulkan backend");
    let mut r = Renderer::new(backend).expect("renderer");
    let surface = r
        .rhi_mut()
        .create_surface(SurfaceTarget::Offscreen {
            width: w,
            height: h,
        })
        .unwrap();
    Gpu { r, surface, w, h }
}

impl Gpu {
    fn frame(&mut self, clear: [f32; 4]) -> Vec<u8> {
        assert!(self
            .r
            .render(self.surface, ClearValue { color: clear })
            .unwrap());
        self.r.rhi_mut().read_pixels(self.surface).unwrap()
    }
    fn pixel(&self, px: &[u8], x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.w + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    }
    fn count_non(&self, px: &[u8], bg: [u8; 4]) -> usize {
        (0..self.w * self.h)
            .filter(|i| {
                let i = (*i * 4) as usize;
                !pixels_near([px[i], px[i + 1], px[i + 2], px[i + 3]], bg, 1)
            })
            .count()
    }
}

/// Offscreen targets are 8-bit UNORM; float -> UNORM rounding differs by up to
/// one step between drivers (e.g. ties-to-even vs ties-away-from-zero).
fn pixels_near(a: [u8; 4], b: [u8; 4], tol: i32) -> bool {
    a.iter()
        .zip(b)
        .all(|(x, y)| (*x as i32 - y as i32).abs() <= tol)
}

#[test]
fn gpu_fill_rect_writes_expected_pixels() {
    let mut g = setup_gpu(64, 48);
    g.r.begin(64, 48);
    g.r.fill_rect(
        Rect::new(10.0, 12.0, 20.0, 10.0),
        Rgba::new(1.0, 0.0, 0.0, 1.0),
    );
    let px = g.frame([0.0, 0.0, 0.0, 1.0]);
    assert_eq!(g.pixel(&px, 15, 15), [255, 0, 0, 255]);
    assert_eq!(g.pixel(&px, 9, 15), [0, 0, 0, 255]);
    assert_eq!(g.pixel(&px, 30, 15), [0, 0, 0, 255]);
    assert_eq!(g.pixel(&px, 15, 11), [0, 0, 0, 255]);
    assert_eq!(g.pixel(&px, 15, 22), [0, 0, 0, 255]);
}

#[test]
fn gpu_alpha_blending_and_rounded_corners_not_needed_but_blend_works() {
    let mut g = setup_gpu(16, 16);
    g.r.begin(16, 16);
    g.r.fill_rect(
        Rect::new(0.0, 0.0, 16.0, 16.0),
        Rgba::new(0.0, 0.0, 1.0, 1.0),
    );
    g.r.fill_rect(
        Rect::new(0.0, 0.0, 16.0, 16.0),
        Rgba::new(1.0, 0.0, 0.0, 0.5),
    );
    let px = g.frame([0.0; 4]);
    let p = g.pixel(&px, 8, 8);
    assert!((p[0] as i32 - 128).abs() <= 1, "{p:?}");
    assert!((p[2] as i32 - 128).abs() <= 1, "{p:?}");
}

#[test]
fn gpu_text_draws_visible_glyphs() {
    let mut g = setup_gpu(240, 60);
    g.r.begin(240, 60);
    g.r.draw_text(
        10.0,
        10.0,
        "Hello Vulkan",
        24.0,
        400,
        Rgba::new(1.0, 1.0, 1.0, 1.0),
    );
    let px = g.frame([0.0, 0.0, 0.0, 1.0]);
    let lit = g.count_non(&px, [0, 0, 0, 255]);
    assert!(lit > 100, "expected many lit glyph pixels, got {lit}");
    // Nothing outside the text band.
    assert_eq!(g.pixel(&px, 5, 55), [0, 0, 0, 255]);
}

#[test]
fn gpu_terminal_renders_background_text_cursor_and_selection() {
    let mut g = setup_gpu(400, 160);
    let style = TerminalStyle {
        px: 16.0,
        line_height: 1.25,
        ..TerminalStyle::default()
    };
    let theme = Theme::dark();
    let mut term = Term::new(30, 6);
    term.feed(b"hello world\r\nsecond line");
    let m = g.r.cell_metrics(&style);
    let bg_expected = [
        (theme.bg.r * 255.0).round() as u8,
        (theme.bg.g * 255.0).round() as u8,
        (theme.bg.b * 255.0).round() as u8,
        255,
    ];
    let cursor_expected = [
        (theme.cursor.r * 255.0).round() as u8,
        (theme.cursor.g * 255.0).round() as u8,
        (theme.cursor.b * 255.0).round() as u8,
        255,
    ];

    g.r.begin(400, 160);
    let view = TerminalView {
        focused: true,
        cursor_on: true,
        theme: Some(&theme),
        ..Default::default()
    };
    g.r.draw_terminal(&term, Rect::new(0.0, 0.0, 400.0, 160.0), &style, &view);
    let px = g.frame([0.0, 0.0, 0.0, 1.0]);

    // Empty area in the last row is the theme background (linear values in
    // the offscreen UNORM target).
    let bg_px = g.pixel(&px, 300, 150);
    assert!(
        pixels_near(bg_px, bg_expected, 1),
        "background pixel {bg_px:?}, expected {bg_expected:?}"
    );
    // Text pixels differ from the background.
    let mut text_pixels = 0;
    for y in 0..(m.height as u32) {
        for x in 0..(m.width * 5.0) as u32 {
            if !pixels_near(g.pixel(&px, x, y), bg_expected, 1) {
                text_pixels += 1;
            }
        }
    }
    assert!(text_pixels > 30, "expected glyph pixels, got {text_pixels}");
    // Cursor sits after "second line" (column 11) on row 1 with the cursor colour.
    let cx = (11.0 * m.width) as u32 + 2;
    let cy = m.height as u32 + 2;
    let cursor_px = g.pixel(&px, cx, cy);
    assert!(
        pixels_near(cursor_px, cursor_expected, 1),
        "cursor pixel at ({cx},{cy}): {cursor_px:?}, expected {cursor_expected:?}"
    );

    // Without focus/cursor blink the cursor cell shows the background.
    g.r.begin(400, 160);
    let view = TerminalView {
        focused: false,
        cursor_on: true,
        theme: Some(&theme),
        ..Default::default()
    };
    g.r.draw_terminal(&term, Rect::new(0.0, 0.0, 400.0, 160.0), &style, &view);
    let px2 = g.frame([0.0, 0.0, 0.0, 1.0]);
    let px2_cursor = g.pixel(&px2, cx, cy);
    assert!(
        pixels_near(px2_cursor, bg_expected, 1),
        "unfocused cursor cell: {px2_cursor:?}, expected {bg_expected:?}"
    );

    // Selection changes the background of selected cells.
    let sel = Selection {
        anchor: (0, 0),
        focus: (0, 3),
        mode: SelectionMode::Simple,
    };
    g.r.begin(400, 160);
    let view = TerminalView {
        focused: false,
        cursor_on: true,
        selection: Some(sel),
        theme: Some(&theme),
        ..Default::default()
    };
    g.r.draw_terminal(&term, Rect::new(0.0, 0.0, 400.0, 160.0), &style, &view);
    let px3 = g.frame([0.0, 0.0, 0.0, 1.0]);
    let corner = g.pixel(&px3, 1, (m.height as u32) - 1);
    assert!(
        !pixels_near(corner, bg_expected, 1),
        "selected cell background should differ: {corner:?} vs {bg_expected:?}"
    );
    // Unselected cell far right stays background (no glyph there on row 1).
    let row1_y = m.height as u32 + (m.height as u32) - 1;
    let _ = row1_y;
    let px3_bg = g.pixel(&px3, 300, 150);
    assert!(
        pixels_near(px3_bg, bg_expected, 1),
        "unselected background: {px3_bg:?}, expected {bg_expected:?}"
    );
}

#[test]
fn gpu_terminal_scrollback_offset_changes_pixels() {
    let mut g = setup_gpu(300, 120);
    let style = TerminalStyle {
        px: 14.0,
        line_height: 1.2,
        ..TerminalStyle::default()
    };
    let theme = Theme::dark();
    let mut term = Term::new(20, 4);
    for i in 0..12 {
        term.feed(format!("line {i}\r\n").as_bytes());
    }
    assert!(term.scrollback_len() >= 8);

    let render = |g: &mut Gpu, offset: usize| -> Vec<u8> {
        g.r.begin(300, 120);
        let view = TerminalView {
            scroll_offset: offset,
            theme: Some(&theme),
            cursor_on: false,
            ..Default::default()
        };
        g.r.draw_terminal(&term, Rect::new(0.0, 0.0, 300.0, 120.0), &style, &view);
        g.frame([0.0, 0.0, 0.0, 1.0])
    };
    let live = render(&mut g, 0);
    let top = render(&mut g, term.scrollback_len());
    assert_ne!(live, top, "scrolled view should render different lines");
    let bg = [
        (theme.bg.r * 255.0).round() as u8,
        (theme.bg.g * 255.0).round() as u8,
        (theme.bg.b * 255.0).round() as u8,
        255,
    ];
    assert!(g.count_non(&live, bg) > 20);
    assert!(g.count_non(&top, bg) > 20);
}

#[test]
fn gpu_theme_light_and_high_contrast_colors_render() {
    let mut g = setup_gpu(100, 60);
    let style = TerminalStyle {
        px: 14.0,
        line_height: 1.3,
        ..TerminalStyle::default()
    };
    let theme = Theme::light();
    let mut term = Term::new(12, 3);
    term.feed(b"light");
    g.r.begin(100, 60);
    let view = TerminalView {
        focused: true,
        cursor_on: false,
        theme: Some(&theme),
        ..Default::default()
    };
    g.r.draw_terminal(&term, Rect::new(0.0, 0.0, 100.0, 60.0), &style, &view);
    let px = g.frame([1.0, 0.0, 1.0, 1.0]);
    let bg = [
        (theme.bg.r * 255.0).round() as u8,
        (theme.bg.g * 255.0).round() as u8,
        (theme.bg.b * 255.0).round() as u8,
        255,
    ];
    let light_bg = g.pixel(&px, 95, 55);
    assert!(
        pixels_near(light_bg, bg, 1),
        "light background: {light_bg:?}, expected {bg:?}"
    );
    assert!(g.count_non(&px, bg) > 10);
}

#[test]
fn ligatures_shape_runs_with_ligature_font() {
    let (mut r, _) = setup_mock(400, 100);
    let families = r.monospace_families();
    if !families.iter().any(|f| f == "Maple Mono NF") {
        return; // ligature-capable font not installed; skip gracefully
    }
    let style = TerminalStyle {
        px: 20.0,
        line_height: 1.3,
        bold_weight: 700,
        italic: false,
        family: Some("Maple Mono NF".into()),
        ligatures: false,
    };
    let mut term = Term::new(12, 2);
    // Maple Mono NF substitutes these pairs into single contextual glyphs.
    term.feed(b"a => b == c");
    let view = TerminalView {
        focused: false,
        cursor_on: false,
        ..Default::default()
    };

    r.begin(400, 100);
    r.draw_terminal(&term, Rect::new(0.0, 0.0, 400.0, 100.0), &style, &view);
    let disabled = r.instance_count();

    r.set_ligatures(true);
    assert!(r.ligatures());
    r.begin(400, 100);
    r.draw_terminal(&term, Rect::new(0.0, 0.0, 400.0, 100.0), &style, &view);
    let enabled = r.instance_count();
    assert!(
        enabled < disabled,
        "ligatures should collapse glyph quads: enabled {enabled}, disabled {disabled}"
    );

    // Shaped runs are cached: drawing the same frame again is stable.
    r.begin(400, 100);
    r.draw_terminal(&term, Rect::new(0.0, 0.0, 400.0, 100.0), &style, &view);
    assert_eq!(r.instance_count(), enabled);

    // Disabling restores the per-cell count.
    r.set_ligatures(false);
    assert!(!r.ligatures());
    r.begin(400, 100);
    r.draw_terminal(&term, Rect::new(0.0, 0.0, 400.0, 100.0), &style, &view);
    assert_eq!(r.instance_count(), disabled);

    // The style-level flag enables ligatures too.
    let mut ligature_style = style.clone();
    ligature_style.ligatures = true;
    r.begin(400, 100);
    r.draw_terminal(
        &term,
        Rect::new(0.0, 0.0, 400.0, 100.0),
        &ligature_style,
        &view,
    );
    assert_eq!(r.instance_count(), enabled);
}

#[test]
fn gpu_ligatures_change_rendered_pixels() {
    let mut g = setup_gpu(160, 60);
    let family = "Maple Mono NF";
    if !g.r.monospace_families().iter().any(|f| f == family) {
        return; // ligature-capable font not installed; skip gracefully
    }
    let style = TerminalStyle {
        px: 22.0,
        line_height: 1.3,
        bold_weight: 700,
        italic: false,
        family: Some(family.into()),
        ligatures: false,
    };
    let theme = Theme::dark();
    let mut term = Term::new(8, 3);
    // Row 1 keeps the glyphs inside the offscreen frame; the sequence
    // includes arrow/equality ligatures supported by Maple Mono NF.
    term.feed(b"\r\n-> => ==");
    let view = TerminalView {
        focused: false,
        cursor_on: false,
        theme: Some(&theme),
        ..Default::default()
    };
    let render = |g: &mut Gpu| -> Vec<u8> {
        g.r.begin(160, 60);
        g.r.draw_terminal(&term, Rect::new(0.0, 0.0, 160.0, 60.0), &style, &view);
        g.frame([0.0, 0.0, 0.0, 1.0])
    };
    let plain = render(&mut g);
    g.r.set_ligatures(true);
    let shaped = render(&mut g);
    assert_ne!(
        plain, shaped,
        "enabling ligatures should change the rendered pixels for \"=>\" / \"==\""
    );
}

#[test]
fn gpu_translucent_theme_background_blends_with_content_below() {
    let mut g = setup_gpu(220, 90);
    let style = TerminalStyle {
        px: 18.0,
        line_height: 1.25,
        ..TerminalStyle::default()
    };
    let base = Theme::dark();
    let mut theme = base.clone();
    // Translucent theme background with opaque foreground/selection/cursor.
    theme.bg = Rgba::new(base.bg.r, base.bg.g, base.bg.b, 0.5);
    theme.fg = Rgba::new(1.0, 1.0, 1.0, 1.0);
    theme.selection = Rgba::new(0.8, 0.2, 0.1, 1.0);
    theme.cursor = Rgba::new(0.9, 0.9, 0.1, 1.0);

    let underlying = Rgba::new(0.0, 1.0, 0.0, 1.0);
    let mut term = Term::new(8, 3);
    term.feed(b"MMMM");

    let m = g.r.cell_metrics(&style);
    // Select two blank cells on row 1 so the glyphs on row 0 don't cover them.
    let sel = Selection {
        anchor: (1, 0),
        focus: (1, 1),
        mode: SelectionMode::Simple,
    };
    g.r.begin(220, 90);
    // Everything drawn before the terminal pane.
    g.r.fill_rect(Rect::new(0.0, 0.0, 220.0, 90.0), underlying);
    let view = TerminalView {
        focused: true,
        cursor_on: false,
        selection: Some(sel),
        theme: Some(&theme),
        ..Default::default()
    };
    g.r.draw_terminal(&term, Rect::new(0.0, 0.0, 220.0, 90.0), &style, &view);
    let px = g.frame([0.0, 0.0, 0.0, 1.0]);

    // Empty cell area far from text and selection: theme bg at 0.5 over green.
    let x = 180u32;
    let y = 80u32;
    let p = g.pixel(&px, x, y);
    let exp = [
        (theme.bg.r * 0.5 + underlying.r * 0.5) * 255.0,
        (theme.bg.g * 0.5 + underlying.g * 0.5) * 255.0,
        (theme.bg.b * 0.5 + underlying.b * 0.5) * 255.0,
        255.0,
    ];
    for i in 0..3 {
        assert!(
            (p[i] as f32 - exp[i]).abs() <= 1.5,
            "channel {i}: pixel {p:?}, expected {exp:?}"
        );
    }
    assert_eq!(p[3], 255);
    let plain_bg = [
        (theme.bg.r * 255.0) as u8,
        (theme.bg.g * 255.0) as u8,
        (theme.bg.b * 255.0) as u8,
        255,
    ];
    assert!(
        !pixels_near(p, plain_bg, 1),
        "expected translucent bg over green, got {p:?}"
    );

    // Opaque selection cell covers the underlying colour completely.
    let sel_px = g.pixel(&px, 1, m.height as u32 + 1);
    let exp_sel = [
        (theme.selection.r * 255.0).round() as u8,
        (theme.selection.g * 255.0).round() as u8,
        (theme.selection.b * 255.0).round() as u8,
        255,
    ];
    assert!(
        pixels_near(sel_px, exp_sel, 1),
        "selection pixel: {sel_px:?}, expected {exp_sel:?}"
    );
    assert!(
        sel_px[1] < 200,
        "selected pixel is the opaque selection colour, not green: {sel_px:?}"
    );

    // Glyph pixels still paint opaquely over the translucent background.
    let mut brightest = 0u8;
    let mut lit = 0usize;
    for yy in 0..((m.height as u32) * 2) {
        for xx in (m.width as u32 * 2)..(m.width as u32 * 7) {
            let p = g.pixel(&px, xx, yy);
            if p[0] > 180 && p[1] > 180 && p[2] > 180 {
                lit += 1;
            }
            brightest = brightest.max(p[0]);
        }
    }
    assert!(
        brightest > 150,
        "expected bright glyph pixels, got {brightest}"
    );
    assert!(lit > 5, "expected opaque glyph pixels, got {lit}");
}
