//! A scripted widget outside a board: `mount_script` renders it where the app puts it, with
//! pictures and the app's own elements built through its hooks, handlers that take a value,
//! and a failure that keeps the last good picture.

#![cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]

use std::cell::RefCell;
use std::rc::Rc;

use remedy_ui_core::Size;
use remedy_ui_core::reactive::Signal;
use remedy_ui_engine::script::{
    Action, Language, Limits, Node, ScriptError, ScriptWidget, SettingSpec, describe_with, serde_json,
};
use remedy_ui_engine::view::{El, FailurePhase, Ui};
use remedy_ui_text::FontCollection;
use remedy_ui_widgets::board::*;
use serde_json::{Map, Value, json};

fn ui() -> Ui {
    let theme = remedy_ui_widgets::themes::ThemeChoice::default().resolve(None, false);
    let mut fonts = FontCollection::new();
    for face in remedy_ui_fonts::all() {
        let _ = fonts.add_static(face.data);
    }
    Ui::new(theme.clone(), remedy_ui_widgets::themes::sheet(&theme), fonts)
}

fn frame(ui: &Ui) {
    let _ = ui.frame(Size::new(800.0, 600.0), 1.0);
    let _ = ui.frame(Size::new(800.0, 600.0), 1.0);
}

fn texts(ui: &Ui) -> Vec<String> {
    let mut out = Vec::new();
    for layer in ui.layers() {
        let mut stack = vec![layer];
        while let Some(e) = stack.pop() {
            stack.extend(e.child_elements());
            if let Some(n) = e.info().and_then(|i| i.semantics).and_then(|s| s.name().map(str::to_owned)) {
                out.push(n);
            }
        }
    }
    out
}

/// A widget whose description is JSON kept by the test, recording what its handlers got.
struct Fixed {
    tree: Rc<RefCell<Value>>,
    got: Rc<RefCell<Vec<(Value, Value)>>>,
    last: Option<remedy_ui_engine::script::Described>,
}

impl ScriptWidget for Fixed {
    fn name(&self) -> &str {
        "Fixed"
    }
    fn settings(&self) -> &[SettingSpec] {
        &[]
    }
    fn limits(&self) -> Limits {
        Limits::default()
    }
    fn language(&self) -> Language {
        Language::new("test")
    }
    fn render(&mut self, _: &Map<String, Value>, host: &Value) -> Result<Node, ScriptError> {
        if host.get("fail").is_some() {
            return Err(ScriptError::Runtime("asked to fail".into()));
        }
        let d = describe_with(&self.tree.borrow(), &Limits::default(), &|k| k == "dial")?;
        let node = d.node.clone();
        self.last = Some(d);
        Ok(node)
    }
    fn act(&mut self, action: Action) -> Result<(), ScriptError> {
        self.act_with(action, &Value::Null)
    }
    fn act_with(&mut self, action: Action, value: &Value) -> Result<(), ScriptError> {
        let on = self
            .last
            .as_ref()
            .ok_or_else(|| ScriptError::Shape("nothing shown".into()))?
            .handler(action)?
            .clone();
        self.got.borrow_mut().push((on, value.clone()));
        Ok(())
    }
    fn memory_used(&self) -> usize {
        0
    }
}

#[test]
fn a_mounted_script_builds_pictures_and_app_elements_and_survives_a_failure() {
    let ui = ui();
    let tree = Rc::new(RefCell::new(json!({ "kind": "column", "children": [
        { "kind": "text", "text": "Hello" },
        { "kind": "image", "src": "art/sun.png", "alt": "The sun" },
        { "kind": "dial", "label": "Volume", "on_change": "turned" },
    ] })));
    let got = Rc::new(RefCell::new(Vec::new()));
    let widget: SharedWidget =
        Rc::new(RefCell::new(Box::new(Fixed { tree: tree.clone(), got: got.clone(), last: None })));
    let stops = Rc::new(RefCell::new(Vec::<(FailurePhase, String)>::new()));
    let fire: Rc<RefCell<Option<HandlerFn>>> = Rc::default();
    let (s2, f2) = (stops.clone(), fire.clone());
    let hooks = ScriptHooks::new(|_| {}, move |phase, e| s2.borrow_mut().push((phase, e.to_string())))
        .picture(|ui, src| remedy_ui_widgets::base::text(ui, format!("picture of {src}")))
        .element(move |ui, el: AppElement| {
            *f2.borrow_mut() = el.handler("on_change");
            let label = el.props.get("label").and_then(Value::as_str).unwrap_or_default().to_owned();
            remedy_ui_widgets::base::button(ui, label, || {})
        });
    let host = Signal::new(json!({}));
    let el: El = mount_script(&ui, widget, Map::new(), host, hooks);
    let _ = ui.root().child(el);
    frame(&ui);
    let seen = texts(&ui);
    assert!(seen.iter().any(|t| t == "Hello"), "{seen:?}");
    assert!(seen.iter().any(|t| t == "The sun"), "the picture is described: {seen:?}");
    assert!(seen.iter().any(|t| t == "Volume"), "the app built its element: {seen:?}");

    // The element's handler runs the script's with the value given, then renders again.
    if let Some(t) = tree.borrow_mut().pointer_mut("/children/0/text") {
        *t = json!("Turned");
    }
    let Some(f) = fire.borrow().clone() else { unreachable!("the dial has its handler") };
    f(json!(0.5));
    frame(&ui);
    assert_eq!(got.borrow().as_slice(), &[(json!("turned"), json!(0.5))]);
    assert!(texts(&ui).iter().any(|t| t == "Turned"));

    // A failed render is reported and the last good picture stays.
    host.set(json!({ "fail": true }));
    frame(&ui);
    assert_eq!(stops.borrow().len(), 1);
    assert_eq!(stops.borrow().first().map(|s| s.0), Some(FailurePhase::Build));
    assert!(texts(&ui).iter().any(|t| t == "Turned"), "still shown");
}

#[test]
fn a_deeply_nested_description_is_built_a_few_levels_deep_and_keeps_its_content() {
    let ui = ui();
    // As deep as a script's limits allow: laid out level for level it would stall the window.
    let mut tree = json!({ "kind": "column", "children": [
        { "kind": "text", "text": "Bottom" },
        { "kind": "button", "label": "Press", "on": "pressed" },
    ] });
    for level in 0..40 {
        let kind = if level % 2 == 0 { "row" } else { "column" };
        let said = json!({ "kind": "text", "text": format!("Level {level}") });
        tree = json!({ "kind": kind, "children": [said, tree] });
    }
    let got = Rc::new(RefCell::new(Vec::new()));
    let fixed = Fixed { tree: Rc::new(RefCell::new(tree)), got: got.clone(), last: None };
    let widget: SharedWidget = Rc::new(RefCell::new(Box::new(fixed)));
    let hooks = ScriptHooks::new(|_| {}, |_, _| {});
    let el = mount_script(&ui, widget, Map::new(), Signal::new(json!({})), hooks);
    let _ = ui.root().child(el.clone());
    frame(&ui);
    let seen = texts(&ui);
    for said in ["Bottom", "Press", "Level 0", "Level 39"] {
        assert!(seen.iter().any(|t| t == said), "{said}: {seen:?}");
    }
    let mut deepest = 0;
    let mut rest = vec![(el.clone(), 0)];
    while let Some((e, depth)) = rest.pop() {
        deepest = deepest.max(depth);
        rest.extend(e.child_elements().into_iter().map(|c| (c, depth + 1)));
    }
    // The mount's holder, twelve levels, and what a button or a text is made of.
    assert!(deepest <= 16, "{deepest} levels");

    // Pressing with the keyboard renders again: the button built in its place has the focus.
    let button = |ui: &Ui| {
        let mut rest: Vec<El> = ui.layers().into();
        while let Some(e) = rest.pop() {
            let named = e.info().and_then(|i| i.semantics).and_then(|s| s.name().map(str::to_owned));
            if named.as_deref() == Some("Press") && e.info().is_some_and(|i| i.widget == "button") {
                return Some(e);
            }
            rest.extend(e.child_elements());
        }
        None
    };
    let Some(press) = button(&ui) else { unreachable!("the button is there") };
    press.focus();
    let enter = remedy_ui_core::input::KeyEvent::press(remedy_ui_core::input::Key::Enter).with_text(None);
    let _ = ui.key(&enter);
    frame(&ui);
    assert_eq!(got.borrow().len(), 1, "the handler ran");
    let Some(again) = button(&ui) else { unreachable!("the button is there again") };
    assert!(again.id() != press.id() && again.is_focused(), "the new button has the focus");
}

/// The first element under the root that is turned in 3D, and its turn about the vertical axis.
fn turn_y(ui: &Ui) -> Option<f32> {
    let mut stack: Vec<El> = ui.layers().to_vec();
    while let Some(e) = stack.pop() {
        if let Some(t) = e.transform_3d_now() {
            return Some(t.rotate_y);
        }
        stack.extend(e.child_elements());
    }
    None
}

#[test]
fn a_scripted_preserve3d_lets_the_children_share_the_3d_space_and_can_be_turned_off() {
    let ui = ui();
    let tree = Rc::new(RefCell::new(json!({ "kind": "column", "rotate_x": -20, "preserve3d": true,
        "children": [{ "kind": "text", "text": "Front", "depth": 40 }] })));
    let fixed = Fixed { tree: tree.clone(), got: Rc::default(), last: None };
    let widget: SharedWidget = Rc::new(RefCell::new(Box::new(fixed)));
    let host = Signal::new(json!({ "n": 0 }));
    let el = mount_script(&ui, widget, Map::new(), host, ScriptHooks::new(|_| {}, |_, _| {}));
    let _ = ui.root().child(el);
    frame(&ui);
    let preserving = |ui: &Ui| {
        let mut stack: Vec<El> = ui.layers().to_vec();
        let mut found = Vec::new();
        while let Some(e) = stack.pop() {
            if e.transform_3d_now().is_some() {
                found.push(e.preserves_3d());
            }
            stack.extend(e.child_elements());
        }
        found
    };
    let seen = preserving(&ui);
    assert!(
        seen.contains(&true) && seen.len() == 2,
        "the column preserves 3D, its turned text does not: {seen:?}"
    );
    if let Some(t) = tree.borrow_mut().pointer_mut("/preserve3d") {
        *t = json!(false);
    }
    host.set(json!({ "n": 1 }));
    frame(&ui);
    assert!(!preserving(&ui).contains(&true), "a later render turns it off");
}

#[test]
fn a_scripted_turn_with_a_motion_eases_to_its_new_value_and_one_without_jumps() {
    for (motion, eases) in [(json!("emphasized"), true), (Value::Null, false)] {
        let ui = ui();
        let tree = Rc::new(RefCell::new(json!({ "kind": "column", "rotate_y": 0, "motion": motion,
            "children": [{ "kind": "text", "text": "Card" }] })));
        let fixed = Fixed { tree: tree.clone(), got: Rc::default(), last: None };
        let widget: SharedWidget = Rc::new(RefCell::new(Box::new(fixed)));
        let host = Signal::new(json!({ "n": 0 }));
        let el = mount_script(&ui, widget, Map::new(), host, ScriptHooks::new(|_| {}, |_, _| {}));
        let _ = ui.root().child(el);
        frame(&ui);
        assert_eq!(turn_y(&ui), Some(0.0));
        // The script turns the card over; the host renders it again.
        if let Some(t) = tree.borrow_mut().pointer_mut("/rotate_y") {
            *t = json!(180);
        }
        host.set(json!({ "n": 1 }));
        let mut seen = Vec::new();
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_secs(3) {
            let _ = ui.frame(Size::new(800.0, 600.0), 1.0);
            let y = turn_y(&ui).unwrap_or(f32::NAN);
            seen.push(y);
            if (y - 180.0).abs() < 0.01 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        let between = seen.iter().any(|y| *y > 1.0 && *y < 179.0);
        assert_eq!(between, eases, "{motion}: {seen:?}");
        let end = seen.last().copied().unwrap_or(f32::NAN);
        assert!((end - 180.0).abs() < 0.01, "{motion}: it arrives: {seen:?}");
    }
}
