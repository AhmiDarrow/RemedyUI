//! A tree of any shape and styles (flex, grid, block; wild sizes, insets, tracks; right to
//! left) laid out, changed and laid out again: no panic, and every box is a number.
#![no_main]
use libfuzzer_sys::arbitrary::{Result, Unstructured};
use libfuzzer_sys::fuzz_target;
use remedy_ui_core::Insets;
use remedy_ui_core::layout::{
    Align, Axis, Direction, Display, Justify, LayoutNode, LayoutStyle, LayoutTree, Length, Position, Repeat,
    Track,
};

fn num(u: &mut Unstructured<'_>) -> Result<f32> {
    Ok(if u.ratio(1, 8)? { f32::from_bits(u.arbitrary()?) } else { f32::from(u.int_in_range(-50i16..=400)?) })
}

fn length(u: &mut Unstructured<'_>) -> Result<Length> {
    Ok(match u.int_in_range(0..=3)? {
        0 => Length::Auto,
        1 => Length::Px(num(u)?),
        2 => Length::Percent(num(u)? / 100.0),
        _ => Length::Ch(num(u)? / 10.0),
    })
}

fn track(u: &mut Unstructured<'_>, depth: u8) -> Result<Track> {
    Ok(match u.int_in_range(0..=6)? {
        0 => Track::Px(num(u)?),
        1 => Track::Percent(num(u)? / 100.0),
        2 => Track::Fr(num(u)? / 10.0),
        3 => Track::MinContent,
        4 if depth < 2 => Track::MinMax(Box::new(track(u, depth + 1)?), Box::new(track(u, depth + 1)?)),
        5 if depth == 0 => {
            let count = u.arbitrary()?;
            let n = *u.choose(&[Repeat::Count(count), Repeat::AutoFill, Repeat::AutoFit])?;
            let tracks = (0..u.int_in_range(1..=3)?).map(|_| track(u, 1)).collect::<Result<_>>()?;
            Track::Repeat(n, tracks)
        }
        _ => Track::MaxContent,
    })
}

fn insets(u: &mut Unstructured<'_>) -> Result<Insets> {
    Ok(Insets { top: num(u)?, end: num(u)?, bottom: num(u)?, start: num(u)? })
}

fn style(u: &mut Unstructured<'_>) -> Result<LayoutStyle> {
    let mut s = LayoutStyle::default();
    s.display = *u.choose(&[Display::Flex, Display::Grid, Display::Block, Display::None])?;
    s.direction = *u.choose(&[Direction::Inherit, Direction::Ltr, Direction::Rtl])?;
    s.axis = *u.choose(&[Axis::Row, Axis::Column])?;
    s.reverse = u.arbitrary()?;
    s.wrap = u.arbitrary()?;
    s.width = length(u)?;
    s.height = length(u)?;
    s.min_width = length(u)?;
    s.max_height = length(u)?;
    if u.ratio(1, 4)? {
        s.aspect_ratio = Some(num(u)? / 50.0);
    }
    s.padding = insets(u)?;
    s.margin = insets(u)?;
    s.gap = (num(u)?, num(u)?);
    s.grow = num(u)? / 50.0;
    s.shrink = num(u)? / 50.0;
    s.basis = length(u)?;
    s.align_items = *u.choose(&[Align::Start, Align::Center, Align::End, Align::Stretch, Align::Baseline])?;
    s.justify = *u.choose(&[
        Justify::Start,
        Justify::Center,
        Justify::End,
        Justify::SpaceBetween,
        Justify::SpaceAround,
    ])?;
    s.position = *u.choose(&[Position::Relative, Position::Absolute, Position::Sticky])?;
    s.inset = insets(u)?;
    if s.display == Display::Grid {
        s.columns = (0..u.int_in_range(0..=4)?).map(|_| track(u, 0)).collect::<Result<_>>()?;
        s.rows = (0..u.int_in_range(0..=3)?).map(|_| track(u, 0)).collect::<Result<_>>()?;
    }
    if u.ratio(1, 4)? {
        s.grid_column = Some((u.arbitrary()?, u.int_in_range(0..=5)?));
    }
    Ok(s)
}

fn run(u: &mut Unstructured<'_>) -> Result<()> {
    let mut t = LayoutTree::new();
    let first = style(u)?;
    let Ok(root) = t.node(&first) else { return Ok(()) };
    let mut nodes: Vec<LayoutNode> = vec![root];
    // What each node was given (with its parent), for the message when a box comes out wrong.
    let mut given = vec![(0usize, first)];
    for _ in 0..u.int_in_range(0..=40)? {
        let p = u.choose_index(nodes.len())?;
        let s = style(u)?;
        let Ok(n) = t.node(&s) else { continue };
        let _ = t.add_child(nodes[p], n);
        nodes.push(n);
        given.push((p, s));
    }
    if std::env::var_os("LAYOUT_DUMP").is_some() {
        for (i, (p, s)) in given.iter().enumerate() {
            eprintln!(
                "{i} <- {p}: {:?} {:?} {:?}x{:?} cols {:?} rows {:?} pos {:?} grid_col {:?}",
                s.display, s.axis, s.width, s.height, s.columns, s.rows, s.position, s.grid_column
            );
        }
    }
    for round in 0..2 {
        let w = if u.arbitrary()? { Some(num(u)?) } else { None };
        let h = if u.arbitrary()? { Some(num(u)?) } else { None };
        if t.compute(root, w, h).is_ok() {
            for (i, &n) in nodes.iter().enumerate() {
                if let Some(r) = t.rect(n) {
                    let ok = [r.min.x, r.min.y, r.max.x, r.max.y].iter().all(|v| !v.is_nan());
                    assert!(ok, "round {round}: node {i} at {r:?}, in {w:?} x {h:?}, from {given:#?}");
                }
            }
        }
        // Then change some styles and lay out again (incremental layout).
        for _ in 0..u.int_in_range(0..=4)? {
            let i = u.choose_index(nodes.len())?;
            let s = style(u)?;
            let _ = t.set_style(nodes[i], &s);
            if let Some(g) = given.get_mut(i) {
                g.1 = s;
            }
        }
    }
    Ok(())
}

fuzz_target!(|data: &[u8]| {
    let _ = run(&mut Unstructured::new(data));
});
