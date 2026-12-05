//! Deceptive text: hidden controls, look-alikes, and pathological input.

use remedy_ui_text::*;

#[test]
fn bidi_controls_are_revealed_and_emoji_joiners_left_alone() {
    let s = "a\u{202E}b\u{2066}c\u{2069}";
    assert!(has_hidden_controls(s, Reveal::default()));
    assert_eq!(reveal_controls(s, Reveal::default()), "a⟨RLO⟩b⟨LRI⟩c⟨PDI⟩");
    let family = "\u{1F468}\u{200D}\u{1F469}";
    assert!(!has_hidden_controls(family, Reveal { zero_width: true }), "ZWJ is part of emoji");
    let hidden_space = "pass\u{200B}word";
    assert!(!has_hidden_controls(hidden_space, Reveal::default()));
    assert_eq!(reveal_controls(hidden_space, Reveal { zero_width: true }), "pass⟨ZWSP⟩word");
}

#[test]
fn look_alike_names_are_caught() {
    assert!(looks_like("admin", "\u{0430}dmin"), "Cyrillic a");
    assert!(looks_like("rn", "m") || skeleton("rn") == skeleton("m"));
    assert!(!looks_like("alice", "bob"));
    assert_eq!(skeleton("\u{0430}"), skeleton("a"));
}

#[test]
fn piles_of_combining_marks_lay_out_in_linear_time() {
    let mut fonts = FontCollection::new();
    for face in remedy_ui_fonts::all() {
        assert!(fonts.add_static(face.data).is_ok());
    }
    let mut e = TextEngine::new(fonts);
    let zalgo: String = std::iter::once('a').chain(std::iter::repeat_n('\u{0301}', 20_000)).collect();
    let t = std::time::Instant::now();
    let p = e.layout(&RichText::plain(zalgo), &TextStyle::default(), {
        let mut v_ = ParagraphOptions::default();
        v_.max_width = Some(300.0);
        v_
    });
    // Measured at about 4 ms in release and well under a second in debug; the bound leaves
    // room for slow CI machines while catching anything worse than linear.
    assert!(t.elapsed().as_secs_f32() < 2.0, "{:?}", t.elapsed());
    assert_eq!(p.lines().len(), 1, "one grapheme stays on one line");
}

#[test]
fn a_font_slow_to_hint_costs_its_setup_once_and_still_draws() {
    // Found by the font_file fuzz target: a few bytes off Inter, whose autohinter styles take
    // about a second to work out. They are worked out once for the face, not for every size.
    let data =
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fuzz/slow-autohint-styles.woff"))
            .unwrap_or_else(|e| unreachable!("{e}"));
    let file = FontFile::from_vec(data).unwrap_or_else(|e| unreachable!("{e:?}"));
    let mut fonts = FontCollection::new();
    let families = fonts.add_file(&file).unwrap_or_else(|e| unreachable!("{e:?}"));
    let mut style = TextStyle::default();
    style.families = families;
    let p = TextEngine::new(fonts).layout(&RichText::plain("Hello"), &style, ParagraphOptions::default());
    let run = p.glyph_runs().first().cloned().unwrap_or_else(|| unreachable!("a run"));
    let mut raster = GlyphRasterizer::new();
    let glyph = run.glyphs.first().map(|g| g.id).unwrap_or_else(|| unreachable!("a glyph"));
    let first = std::time::Instant::now();
    let image = raster.rasterize(&run.font, glyph, 24.0, 0, Hinting::Full, Antialias::Grayscale);
    let first = first.elapsed();
    assert!(image.is_some(), "the glyph is drawn");
    // Twenty more sizes, each a new hinting instance: together far less than the first. Every
    // glyph hinting draws, as it draws unhinted (a face given up is drawn unhinted, not blank).
    let rest = std::time::Instant::now();
    for size in 10..30 {
        for g in &run.glyphs {
            let drawn =
                raster.rasterize(&run.font, g.id, size as f32, 0, Hinting::Full, Antialias::Grayscale);
            let plain =
                raster.rasterize(&run.font, g.id, size as f32, 0, Hinting::None, Antialias::Grayscale);
            assert_eq!(drawn.is_some(), plain.is_some(), "glyph {} at {size} px is drawn as unhinted", g.id);
        }
    }
    let rest = rest.elapsed();
    assert!(
        rest < first / 2 + std::time::Duration::from_millis(200),
        "first {first:?}, twenty more sizes {rest:?}"
    );
}
