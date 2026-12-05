//! The text editor under any sequence of edits, moves, selections, undo and redo: its
//! selection stays inside the text, on character boundaries, and undoing everything brings
//! back the text it started with.
#![no_main]
use libfuzzer_sys::arbitrary::{Result, Unstructured};
use libfuzzer_sys::fuzz_target;
use remedy_ui_text::TextEditor;

const PIECES: &[&str] =
    &["a", "é", "e\u{301}", "👍🏽", "👨‍👩‍👧", "\n", "\r\n", "مرحبا", "日本", " ", "\u{200f}", "word "];

fn run(u: &mut Unstructured<'_>) -> Result<()> {
    let start: String =
        (0..u.int_in_range(0..=6)?).map(|_| u.choose(PIECES).copied()).collect::<Result<_>>()?;
    let mut e = TextEditor::new(&start);
    let mut now = 0u64;
    for _ in 0..u.int_in_range(0..=64)? {
        now += u.int_in_range(0..=2_000)?;
        match u.int_in_range(0..=15)? {
            0 => e.insert(u.choose(PIECES)?, now),
            1 => {
                let n = u.int_in_range(0..=16)?;
                e.paste(&String::from_utf8_lossy(u.bytes(n)?), now);
            }
            2 => e.backspace(now),
            3 => e.delete_forward(now),
            4 => e.delete_word(u.arbitrary()?, now),
            5 => {
                let _ = e.cut(now);
            }
            6 => e.move_char(u.arbitrary()?, u.arbitrary()?),
            7 => e.move_word(u.arbitrary()?, u.arbitrary()?),
            8 => e.move_to_edge(u.arbitrary()?, u.arbitrary()?),
            9 => {
                let len = e.len() + 2;
                e.set_selection(u.int_in_range(0..=len)?, u.int_in_range(0..=len)?);
            }
            10 => e.select_all(),
            11 => {
                let _ = e.undo();
            }
            12 => {
                let _ = e.redo();
            }
            13 => e.begin_group(),
            14 => e.end_group(),
            _ => {
                let _ = e.word_at(u.int_in_range(0..=e.len() + 1)?);
                let _ = e.line_range(u.int_in_range(0..=e.line_count() + 1)?);
            }
        }
        let text = e.text();
        assert_eq!(text.len(), e.len());
        let r = e.selection().range();
        assert!(
            r.end <= text.len() && text.is_char_boundary(r.start) && text.is_char_boundary(r.end),
            "{r:?} in {text:?}"
        );
        let _ = e.take_changes();
    }
    e.end_group();
    while e.undo() {}
    assert_eq!(e.text(), start, "undoing everything brings back the start");
    Ok(())
}

fuzz_target!(|data: &[u8]| {
    let _ = run(&mut Unstructured::new(data));
});
