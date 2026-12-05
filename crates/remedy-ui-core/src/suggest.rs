//! "Did you mean": the known name a mistyped one is a slip of the keyboard away from, so an
//! error can point at the fix (`no element is called `buton``; did you mean `button`?).
//! Shared by the style parser, `.rui` markup, scripts and effects.
//!
//! ```
//! use remedy_ui_core::suggest::{closest, did_you_mean};
//! assert_eq!(closest("buton", ["button", "row", "column"]), Some("button"));
//! assert_eq!(closest("slider", ["button", "row"]), None);
//! assert_eq!(did_you_mean("colum", ["row", "column"]).as_deref(), Some("did you mean `column`?"));
//! ```

/// The candidate closest to `name` when it is near enough to be a slip of the keyboard: at
/// most one edit for names of four letters or fewer, two for longer ones (insertions,
/// deletions, substitutions and swapped neighbours count one each; letter case counts
/// nothing). Ties go to the first in alphabetical order; `name` itself is never suggested.
pub fn closest<'a>(name: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let limit = if name.chars().count() <= 4 { 1 } else { 2 };
    let lower = name.to_lowercase();
    candidates
        .into_iter()
        .filter(|c| *c != name)
        .map(|c| (edit_distance(&lower, &c.to_lowercase()), c))
        .filter(|(d, _)| *d <= limit)
        .min_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(b.1)))
        .map(|(_, c)| c)
}

/// "did you mean `x`?" for the [`closest`] candidate, if one is close enough.
pub fn did_you_mean<'a>(name: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<String> {
    closest(name, candidates).map(|c| format!("did you mean `{c}`?"))
}

/// `message`, with "; did you mean `x`?" after it when a candidate is close to `name`.
pub fn with_suggestion<'a>(
    message: String,
    name: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> String {
    match did_you_mean(name, candidates) {
        Some(d) => format!("{message}; {d}"),
        None => message,
    }
}

/// Optimal string alignment distance between `a` and `b` (`usize::MAX` when their lengths
/// differ by more than two, or either is longer than 64 letters: never a slip).
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > 2 || a.len() > 64 || b.len() > 64 {
        return usize::MAX;
    }
    let w = b.len() + 1;
    let mut d = vec![0usize; (a.len() + 1) * w];
    let at = |i: usize, j: usize| i * w + j;
    for i in 0..=a.len() {
        if let Some(c) = d.get_mut(at(i, 0)) {
            *c = i;
        }
    }
    for j in 0..=b.len() {
        if let Some(c) = d.get_mut(at(0, j)) {
            *c = j;
        }
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let get = |d: &[usize], i, j| d.get(at(i, j)).copied().unwrap_or(usize::MAX - 1);
            let cost = usize::from(a.get(i - 1) != b.get(j - 1));
            let mut v = (get(&d, i - 1, j) + 1).min(get(&d, i, j - 1) + 1).min(get(&d, i - 1, j - 1) + cost);
            if i > 1 && j > 1 && a.get(i - 1) == b.get(j - 2) && a.get(i - 2) == b.get(j - 1) {
                v = v.min(get(&d, i - 2, j - 2) + 1);
            }
            if let Some(c) = d.get_mut(at(i, j)) {
                *c = v;
            }
        }
    }
    d.get(at(a.len(), b.len())).copied().unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slips_are_found_and_strangers_are_not() {
        let known = ["button", "column", "row", "text", "image", "divider"];
        for (typed, want) in [
            ("buton", Some("button")),
            ("butotn", Some("button")),
            ("colunm", Some("column")),
            ("Text", Some("text")),
            ("rwo", Some("row")),
            ("imgae", Some("image")),
            ("slider", None),
            ("x", None),
            ("", None),
        ] {
            assert_eq!(closest(typed, known), want, "{typed}");
        }
        assert_eq!(closest("row", known), None, "a known name suggests nothing");
        assert_eq!(edit_distance(&"a".repeat(100), &"a".repeat(100)), usize::MAX);
    }
}
