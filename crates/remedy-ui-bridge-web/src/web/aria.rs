//! The accessibility mirror: the engine's AccessKit tree as ARIA elements over the canvas.
//!
//! AccessKit has no web adapter, so the bridge keeps its own: one element per node, nested as
//! the tree is, laid over the window at each node's bounds (so touch exploration finds them
//! where they are drawn), invisible and letting the pointer through to the canvas. Each
//! element carries the node's role, name, value and states; live regions are announced by
//! the browser. The engine's focus is the element's focus, so screen readers follow it, and
//! keys pressed there still reach the window. A screen reader's click and focus come back to
//! the engine as AccessKit actions.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use remedy_ui_core::host::accesskit::{Action, ActionRequest, Node, NodeId, Rect, TreeId, TreeUpdate};
use remedy_ui_core::host::{AccessibilityEvent, HostEvent, WindowId};
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

use super::dom::{self, Listener};
use super::post;
use crate::convert;

struct Entry {
    el: HtmlElement,
    node: Node,
    placement: Option<Placement>,
}

#[derive(Clone, Copy, PartialEq)]
enum Placement {
    Flow,
    Absolute { x: f64, y: f64, width: f64, height: f64 },
}

/// One window's mirror.
pub(crate) struct Mirror {
    window: WindowId,
    root_el: HtmlElement,
    nodes: RefCell<HashMap<NodeId, Entry>>,
    root: Cell<Option<NodeId>>,
    tree: Cell<TreeId>,
    focus: Cell<Option<NodeId>>,
    /// The bridge is moving focus itself.
    pub(crate) moving_focus: Cell<bool>,
    listeners: RefCell<Vec<Listener>>,
}

impl Mirror {
    pub(crate) fn new(root_el: HtmlElement, window: WindowId) -> Mirror {
        dom::style(
            &root_el,
            &[
                ("position", "absolute"),
                ("left", "0"),
                ("top", "0"),
                ("width", "100%"),
                ("height", "100%"),
                ("overflow", "hidden"),
                ("pointer-events", "none"),
                ("color", "transparent"),
                ("background", "transparent"),
                ("font-size", "1px"),
                ("white-space", "pre"),
            ],
        );
        let _ = root_el.set_attribute("data-remedy-a11y", "");
        Mirror {
            window,
            root_el,
            nodes: RefCell::new(HashMap::new()),
            root: Cell::new(None),
            tree: Cell::new(TreeId::ROOT),
            focus: Cell::new(None),
            moving_focus: Cell::new(false),
            listeners: RefCell::new(Vec::new()),
        }
    }

    /// Listens for screen readers' clicks and focus moves on the mirror.
    pub(crate) fn attach(&self) {
        let window = self.window;
        let click = Listener::new(&self.root_el, "click", move |e| {
            // A modified click on a link opens it in a new tab.
            let modified = e
                .dyn_ref::<web_sys::MouseEvent>()
                .is_some_and(|m| m.ctrl_key() || m.meta_key() || m.shift_key());
            let Some(w) = super::driver().and_then(|d| d.window(window)) else { return };
            if let Some((id, href)) = w.aria.target(e.target(), Action::Click) {
                e.prevent_default();
                if modified && let Some(href) = href {
                    dom::open_link(&href);
                } else {
                    action(window, id, Action::Click);
                }
            }
        });
        // A middle click on a link opens it in a new tab too.
        let middle = Listener::new(&self.root_el, "auxclick", move |e| {
            let is_middle = e.dyn_ref::<web_sys::MouseEvent>().is_some_and(|m| m.button() == 1);
            if is_middle
                && let Some(w) = super::driver().and_then(|d| d.window(window))
                && let Some((_, Some(href))) = w.aria.target(e.target(), Action::Click)
            {
                e.prevent_default();
                dom::open_link(&href);
            }
        });
        let focus = Listener::new(&self.root_el, "focusin", move |e| {
            let Some(w) = super::driver().and_then(|d| d.window(window)) else { return };
            if w.aria.moving_focus.get() {
                return;
            }
            if let Some((id, _)) = w.aria.target(e.target(), Action::Focus)
                && w.aria.focus.get() != Some(id)
            {
                action(window, id, Action::Focus);
            }
        });
        *self.listeners.borrow_mut() = vec![click, middle, focus];
    }

    // DOM attributes are locators. The live mirror entry determines the action and URL.
    fn target(
        &self,
        target: Option<web_sys::EventTarget>,
        action: Action,
    ) -> Option<(NodeId, Option<String>)> {
        let el = target?.dyn_into::<web_sys::Element>().ok()?.closest("[data-node]").ok()??;
        let id = NodeId(el.get_attribute("data-node")?.parse().ok()?);
        let nodes = self.nodes.borrow();
        let entry = nodes.get(&id)?;
        let node = &entry.node;
        if &el != entry.el.unchecked_ref::<web_sys::Element>()
            || node.is_hidden()
            || (action == Action::Click && node.is_disabled())
            || !node.supports_action(action)
            || el.closest("[inert]").ok().flatten().is_some()
        {
            return None;
        }
        let href = (action == Action::Click)
            .then(|| node.url().filter(|url| convert::link_href_allowed(url)).map(str::to_owned))
            .flatten();
        Some((id, href))
    }

    /// The name of the node with focus, for the hidden text field that stands in for it.
    pub(crate) fn focused_label(&self) -> Option<String> {
        let id = self.focus.get()?;
        self.nodes.borrow().get(&id).and_then(|e| e.node.label().map(str::to_owned))
    }

    /// The element of the node with focus.
    pub(crate) fn focused_element(&self) -> Option<HtmlElement> {
        let id = self.focus.get()?;
        self.nodes.borrow().get(&id).map(|e| e.el.clone())
    }

    /// Applies an update: new and changed nodes, their children's order, nodes no longer in
    /// the tree, and the focus.
    pub(crate) fn update(&self, update: TreeUpdate) {
        let root_changed = update.tree.as_ref().is_some_and(|info| self.root.get() != Some(info.root));
        if let Some(info) = &update.tree {
            self.root.set(Some(info.root));
            self.tree.set(update.tree_id);
        }
        // Asked before pruning: a removed node that had focus (a menu entry closing) leaves the
        // page's focus on the body, and it must still come back to the window.
        let window = super::driver().and_then(|d| d.window(self.window));
        let active = window.as_ref().and_then(|_| dom::active_element());
        let inside =
            window.as_ref().is_some_and(|w| active.as_ref().is_some_and(|a| w.frame.contains(Some(a))));
        let mirror_had_focus = active.as_ref().is_some_and(|a| self.root_el.contains(Some(a)));
        let mut reordered = Vec::new();
        let mut reposition = root_changed;
        {
            let mut nodes = self.nodes.borrow_mut();
            for (id, node) in update.nodes {
                // A link is a real `<a href>`, so the browser opens it in a new tab.
                let tag = if node.url().is_some() { "A" } else { "DIV" };
                match nodes.get_mut(&id) {
                    Some(e) if e.node.url().is_some() == node.url().is_some() => {
                        if e.node.children() != node.children() {
                            if e.node.children().is_empty() {
                                // The old leaf's text would otherwise sit beside the new children.
                                e.el.set_text_content(None);
                            }
                            reordered.push(id);
                            reposition = true;
                        }
                        if e.node.bounds() != node.bounds() {
                            reposition = true;
                            // Bounds alone do not change any role, text or other DOM attribute.
                            if let Some(bounds) = node.bounds() {
                                e.node.set_bounds(bounds);
                            } else {
                                e.node.clear_bounds();
                            }
                        }
                        if e.node != node {
                            apply(&e.el, &node);
                        }
                        e.node = node;
                    }
                    old => {
                        let Some(el) = dom::element::<HtmlElement>(&tag.to_ascii_lowercase()) else {
                            continue;
                        };
                        // The canvas draws the focus ring. Keep browser focus on the mirror
                        // without letting the browser paint a second ring over it.
                        dom::style(&el, &[("margin", "0"), ("padding", "0"), ("outline", "none")]);
                        let _ = el.set_attribute("data-node", &id.0.to_string());
                        apply(&el, &node);
                        if tag == "A" {
                            let _ = el.set_attribute("rel", "noopener noreferrer");
                        }
                        if let Some(old) = old {
                            // It became a link or stopped being one: same place, new tag.
                            let _ = old.el.replace_with_with_node_1(&el);
                        }
                        nodes.insert(id, Entry { el, node, placement: None });
                        reordered.push(id);
                        reposition = true;
                    }
                }
            }
        }
        if root_changed || !reordered.is_empty() {
            self.arrange(&reordered);
            self.prune();
        }
        if reposition {
            self.place_tree();
        }
        self.set_focus(update.focus, inside);
        // Replacing, removing or reparenting the focused mirror node can leave the page's
        // body focused, even if the engine's focus id did not change. Keep keys in the app.
        if let Some(w) = window
            && mirror_had_focus
            && !w.text.active()
            && dom::active_element().is_none_or(|a| matches!(a.tag_name().as_str(), "BODY" | "HTML"))
        {
            self.moving_focus.set(true);
            dom::focus(&w.surface);
            self.moving_focus.set(false);
        }
    }

    /// Puts each changed node's children in its element, in order.
    fn arrange(&self, changed: &[NodeId]) {
        let nodes = self.nodes.borrow();
        if let Some(root) = self.root.get().and_then(|r| nodes.get(&r))
            && root.el.parent_node().as_ref() != Some(self.root_el.unchecked_ref())
        {
            let _ = self.root_el.append_child(&root.el);
        }
        for id in changed {
            let Some(parent) = nodes.get(id) else { continue };
            let children: Vec<&Entry> = parent.node.children().iter().filter_map(|c| nodes.get(c)).collect();
            let current = parent.el.children();
            let in_order = current.length() as usize == children.len()
                && children
                    .iter()
                    .enumerate()
                    .all(|(i, c)| current.item(i as u32).as_ref() == Some(c.el.unchecked_ref()));
            if !in_order {
                for c in &children {
                    let _ = parent.el.append_child(&c.el);
                }
            }
        }
    }

    /// Carry the nearest positioned ancestor's origin down the tree. A static
    /// intermediary's children still measure from that positioned ancestor.
    fn place_tree(&self) {
        let Some(root) = self.root.get() else { return };
        let mut nodes = self.nodes.borrow_mut();
        let mut pending = vec![(root, None)];
        let mut seen = HashSet::with_capacity(nodes.len());
        while let Some((id, parent)) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(e) = nodes.get_mut(&id) else { continue };
            let bounds = e.node.bounds();
            let placement = Placement::relative(bounds, parent);
            if e.placement != Some(placement) {
                placement.apply(&e.el, e.placement);
                e.placement = Some(placement);
            }
            pending.extend(e.node.children().iter().map(|&child| (child, bounds.or(parent))));
        }
    }

    /// Drops the elements of nodes no longer reachable from the root.
    fn prune(&self) {
        let Some(root) = self.root.get() else { return };
        let mut nodes = self.nodes.borrow_mut();
        let mut seen: HashSet<NodeId> = HashSet::with_capacity(nodes.len());
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            if seen.insert(id)
                && let Some(e) = nodes.get(&id)
            {
                stack.extend(e.node.children().iter().copied());
            }
        }
        if seen.len() == nodes.len() {
            return;
        }
        nodes.retain(|id, e| {
            let keep = seen.contains(id);
            if !keep {
                e.el.remove();
            }
            keep
        });
    }

    fn set_focus(&self, id: NodeId, inside: bool) {
        if self.focus.replace(Some(id)) == Some(id) {
            return;
        }
        let Some(w) = super::driver().and_then(|d| d.window(self.window)) else { return };
        // A field that edits holds focus in the hidden text field instead, named after it.
        if w.text.active() {
            let label = self.nodes.borrow().get(&id).and_then(|e| e.node.label().map(str::to_owned));
            w.text.set_label(label.as_deref());
            return;
        }
        let el = self.nodes.borrow().get(&id).map(|e| e.el.clone());
        let Some(el) = el else { return };
        // Focus moves only within a window that has it: the engine's focus never pulls the
        // page's away from another window or the page's own content.
        if inside {
            self.moving_focus.set(true);
            el.set_tab_index(-1);
            dom::focus(&el);
            self.moving_focus.set(false);
        }
    }

    /// The window lost its screen reader's interest (it closed): empty the mirror.
    pub(crate) fn clear(&self) {
        for (_, e) in self.nodes.borrow_mut().drain() {
            e.el.remove();
        }
        self.root.set(None);
        self.focus.set(None);
    }
}

/// Shows a node: its role and ARIA attributes, its text, and whether actions find it.
fn apply(el: &HtmlElement, node: &Node) {
    dom::attr(el, "role", convert::aria_role(node.role()));
    if el.tag_name() == "A" {
        dom::attr(el, "href", node.url().filter(|u| convert::link_href_allowed(u)));
    }
    for (name, value) in convert::aria_attributes(node) {
        dom::attr(el, name, value.as_deref());
    }
    // Hidden from assistive technology (behind an open modal, or decorative) is inert too:
    // not focusable or clickable, as the rest of a page is behind a modal `<dialog>`.
    dom::attr(el, "inert", node.is_hidden().then_some(""));
    if node.children().is_empty() {
        let text = convert::text_content(node);
        if el.text_content() != text {
            el.set_text_content(text.as_deref());
        }
    }
    // Elements a screen reader may move to: those the engine can focus or activate.
    let operable = node.supports_action(Action::Focus) || node.supports_action(Action::Click);
    if operable && el.get_attribute("tabindex").as_deref() != Some("-1") {
        el.set_tab_index(-1);
    } else if !operable && el.has_attribute("tabindex") {
        let _ = el.remove_attribute("tabindex");
    }
}

impl Placement {
    fn relative(bounds: Option<Rect>, parent: Option<Rect>) -> Self {
        let Some(b) = bounds else { return Self::Flow };
        let (px, py) = parent.map_or((0.0, 0.0), |p| (p.x0, p.y0));
        Self::Absolute {
            x: b.x0 - px,
            y: b.y0 - py,
            width: (b.x1 - b.x0).max(0.0),
            height: (b.y1 - b.y0).max(0.0),
        }
    }

    fn apply(self, el: &HtmlElement, previous: Option<Self>) {
        let Self::Absolute { x, y, width, height } = self else {
            dom::style(el, &[("position", "static"), ("width", "auto"), ("height", "auto")]);
            return;
        };
        let style = el.style();
        let previous = match previous {
            Some(Self::Absolute { x, y, width, height }) => [Some(x), Some(y), Some(width), Some(height)],
            _ => {
                let _ = style.set_property("position", "absolute");
                [None; 4]
            }
        };
        for ((name, value), old) in
            [("left", x), ("top", y), ("width", width), ("height", height)].into_iter().zip(previous)
        {
            if old != Some(value) {
                let _ = style.set_property(name, &format!("{value}px"));
            }
        }
    }
}

fn action(window: WindowId, target: NodeId, action: Action) {
    let tree = super::driver().and_then(|d| d.window(window)).map_or(TreeId::ROOT, |w| w.aria.tree.get());
    let request = ActionRequest { action, target_tree: tree, target_node: target, data: None };
    post(HostEvent::Accessibility(window, AccessibilityEvent::Action(request)));
}

#[cfg(test)]
mod tests {
    use remedy_ui_core::host::accesskit::{Role, TreeInfo};
    use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

    use super::*;

    wasm_bindgen_test_configure!(run_in_browser);

    #[wasm_bindgen_test]
    fn actions_use_live_mirror_entries_and_the_model_url() {
        let root_el = dom::element::<HtmlElement>("div").unwrap_or_else(|| unreachable!("mirror root"));
        let mirror = Mirror::new(root_el.clone(), WindowId(1));
        let (root_id, link_id) = (NodeId(1), NodeId(2));
        let mut root = Node::new(Role::Window);
        root.set_children(vec![link_id]);
        let mut link = Node::new(Role::Link);
        link.set_url("#/settings");
        link.add_action(Action::Click);
        mirror.update(TreeUpdate {
            nodes: vec![(root_id, root), (link_id, link.clone())],
            tree: Some(TreeInfo::new(root_id)),
            tree_id: TreeId::ROOT,
            focus: link_id,
        });
        let el = mirror.focused_element().unwrap_or_else(|| unreachable!("mirrored link"));
        assert_eq!(el.get_attribute("tabindex").as_deref(), Some("-1"));
        let _ = el.set_attribute("href", "#/other");
        assert_eq!(
            mirror.target(Some(el.clone().unchecked_into()), Action::Click),
            Some((link_id, Some("#/settings".into())))
        );
        let unrelated = dom::element::<HtmlElement>("a").unwrap_or_else(|| unreachable!("test anchor"));
        let _ = unrelated.set_attribute("data-node", "2");
        let _ = root_el.append_child(&unrelated);
        assert!(mirror.target(Some(unrelated.unchecked_into()), Action::Click).is_none());

        link.set_disabled();
        mirror.update(TreeUpdate {
            nodes: vec![(link_id, link)],
            tree: None,
            tree_id: TreeId::ROOT,
            focus: link_id,
        });
        assert!(mirror.target(Some(el.unchecked_into()), Action::Click).is_none());
    }

    #[wasm_bindgen_test]
    fn moving_an_ancestor_repositions_unchanged_descendants_through_static_nodes() {
        let mirror = Mirror::new(
            dom::element::<HtmlElement>("div").unwrap_or_else(|| unreachable!("test mirror root")),
            WindowId(1),
        );
        let (root_id, group_id, item_id) = (NodeId(1), NodeId(2), NodeId(3));
        let mut root = Node::new(Role::Window);
        root.set_bounds(Rect::new(0.0, 20.0, 100.0, 120.0));
        root.set_children(vec![group_id]);
        let mut group = Node::new(Role::Group);
        group.set_children(vec![item_id]);
        let mut item = Node::new(Role::Button);
        item.set_label("Item");
        item.add_action(Action::Focus);
        item.set_bounds(Rect::new(10.0, 30.0, 50.0, 60.0));

        mirror.update(TreeUpdate {
            nodes: vec![(root_id, root.clone()), (group_id, group), (item_id, item)],
            tree: Some(TreeInfo::new(root_id)),
            tree_id: TreeId::ROOT,
            focus: item_id,
        });
        let el = mirror.focused_element().unwrap_or_else(|| unreachable!("mirrored button"));
        assert_eq!(el.get_attribute("tabindex").as_deref(), Some("-1"));
        assert_eq!(el.style().get_property_value("top").ok().as_deref(), Some("10px"));
        assert_eq!(el.parent_element().and_then(|p| p.get_attribute("data-node")).as_deref(), Some("2"));

        root.set_bounds(Rect::new(0.0, 15.0, 100.0, 115.0));
        mirror.update(TreeUpdate {
            nodes: vec![(root_id, root)],
            tree: None,
            tree_id: TreeId::ROOT,
            focus: item_id,
        });
        assert_eq!(el.style().get_property_value("top").ok().as_deref(), Some("15px"));
        assert_eq!(el.get_attribute("aria-label").as_deref(), Some("Item"));
        assert_eq!(mirror.focused_element().as_ref(), Some(&el));
    }
}
