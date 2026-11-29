use remedy_ui_core::{Color, style::Theme};

/// Applies the palette in a RemedyOS `REMEDY|theme` frame to an app theme.
/// The first occurrence of each field wins. Missing and invalid colors keep the
/// base value. Explicit desktop colors take precedence over the home palette.
pub fn from_remedyos_wire(frame: &str, base: &Theme) -> Option<Theme> {
    let line = frame.split(['\r', '\n']).next()?;
    let mut fields = line.split('|');
    if fields.next()? != "REMEDY" || fields.next()? != "theme" {
        return None;
    }
    let value =
        |key: &str| fields.clone().filter_map(|f| f.split_once('=')).find(|(k, _)| *k == key).map(|(_, v)| v);
    let color = |key| {
        let rgb = value(key)?;
        if rgb.len() != 6 || !rgb.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let v = u32::from_str_radix(rgb, 16).ok()?;
        Some(Color::rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8))
    };
    let mut theme = base.clone();
    if let Some(name) = value("name").filter(|v| !v.is_empty()) {
        theme.name = name.to_owned();
    }
    let c = &mut theme.colors;
    for (dst, desktop, home) in [
        (&mut c.bg, "desk_bg1", "bg"),
        (&mut c.card, "panel2", "bg2"),
        (&mut c.panel, "panel", "glass"),
        (&mut c.text, "desk_text", "text"),
        (&mut c.muted, "desk_dim", "dim"),
        (&mut c.accent, "acc", "teal"),
    ] {
        if let Some(v) = color(desktop).or_else(|| color(home)) {
            *dst = v;
        }
    }
    c.line = color("line").or(c.line);
    c.warn = color("amber").unwrap_or(c.warn);
    c.on_accent = color("ink").unwrap_or(c.on_accent);
    Some(theme)
}
