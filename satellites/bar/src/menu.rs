//! The right-click menu of a tray icon: the app's entries come over `com.canonical.dbusmenu`, we draw them.
//! shortcut: the layout is read once per opening, there is no scrolling and no icons; add when a menu needs them.
use std::collections::HashMap;

use seiza_common::{
    draw::{Canvas, Text},
    palette::{palette, rgba},
};
use zbus::{
    blocking::Connection,
    zvariant::{Dict, OwnedValue, Value},
};

const IFACE: &str = "com.canonical.dbusmenu";
const ROW: f32 = 28.0;
const SEP: f32 = 9.0;
const PAD: f32 = 6.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub separator: bool,
    pub checked: bool,
    pub children: Vec<Entry>,
}

/// One child of a layout node: `(id, properties, children)`. Hidden entries give None.
fn entry(v: &Value) -> Option<Entry> {
    let v = match v {
        Value::Value(inner) => inner,
        v => v,
    };
    let Value::Structure(s) = v else { return None };
    let [Value::I32(id), Value::Dict(props), Value::Array(kids)] = s.fields() else { return None };
    fn text(props: &Dict, k: &str) -> String {
        props.get::<&str, &str>(&k).ok().flatten().unwrap_or_default().to_string()
    }
    let flag = |k: &str| props.get::<&str, bool>(&k).ok().flatten().unwrap_or(true);
    if !flag("visible") {
        return None;
    }
    Some(Entry {
        id: *id,
        label: mnemonic(&text(props, "label")),
        enabled: flag("enabled"),
        separator: text(props, "type") == "separator",
        checked: props.get::<&str, i32>(&"toggle-state").ok().flatten() == Some(1),
        children: kids.iter().filter_map(entry).collect(),
    })
}

/// "_Quit" is "Quit" with a keyboard mnemonic; "__" is a real underscore.
fn mnemonic(label: &str) -> String {
    let mut out = String::new();
    let mut chars = label.chars();
    while let Some(c) = chars.next() {
        match c {
            '_' => out.extend(chars.next()),
            c => out.push(c),
        }
    }
    out
}

type Layout = (u32, (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>));

pub fn fetch(conn: &Connection, dest: &str, path: &str) -> zbus::Result<Vec<Entry>> {
    let _ = conn.call_method(Some(dest), path, Some(IFACE), "AboutToShow", &0i32); // lets the app fill it in
    let reply = conn.call_method(Some(dest), path, Some(IFACE), "GetLayout", &(0i32, -1i32, Vec::<&str>::new()))?;
    let (_, (_, _, kids)): Layout = reply.body().deserialize()?;
    Ok(kids.iter().filter_map(|k| entry(k)).collect())
}

pub fn clicked(conn: &Connection, dest: &str, path: &str, id: i32) {
    let _ = conn.call_method(Some(dest), path, Some(IFACE), "Event", &(id, "clicked", Value::I32(0), 0u32));
}

/// What a press on the open menu means.
#[derive(Debug, PartialEq)]
pub enum Press {
    Close,
    Stay,
    Send(i32), // tell the app, then close
}

pub struct Menu {
    pub dest: String,
    pub path: String,
    entries: Vec<Entry>,
    open: Vec<usize>, // the submenus gone into
    anchor: f32,      // screen x the menu is centred under
    top: f32,
    hover: Option<usize>,
}

enum Line<'a> {
    Back,
    Item(&'a Entry),
}

impl Menu {
    pub fn new(dest: String, path: String, entries: Vec<Entry>, anchor: f32, top: f32) -> Menu {
        Menu { dest, path, entries, open: Vec::new(), anchor, top, hover: None }
    }

    /// The lines on show, each with its top and height.
    fn lines(&self) -> Vec<(f32, f32, Line<'_>)> {
        let shown = self.open.iter().fold(&self.entries, |list, &i| &list[i].children);
        let back = (!self.open.is_empty()).then_some(Line::Back);
        let mut y = self.top + PAD;
        back.into_iter()
            .chain(shown.iter().map(Line::Item))
            .map(|l| {
                let h = if matches!(l, Line::Item(e) if e.separator) { SEP } else { ROW };
                y += h;
                (y - h, h, l)
            })
            .collect()
    }

    /// (x, y, width, height) on a screen `screen` wide.
    fn frame(&self, text: &mut Text, screen: f32) -> (f32, f32, f32, f32) {
        let lines = self.lines();
        let widest = lines.iter().map(|(_, _, l)| if let Line::Item(e) = l { text.width(&e.label) } else { 0.0 }).fold(0.0, f32::max);
        let w = (widest + 64.0).clamp(160.0, 320.0);
        let h = lines.iter().map(|l| l.1).sum::<f32>() + 2.0 * PAD;
        ((self.anchor - w / 2.0).clamp(8.0, (screen - w - 8.0).max(8.0)), self.top, w, h)
    }

    fn line_at(&self, y: f32) -> Option<usize> {
        self.lines().iter().position(|&(top, h, _)| y >= top && y < top + h)
    }

    /// The pointer moved; true if the picture changed.
    pub fn motion(&mut self, text: &mut Text, screen: f32, px: f32, py: f32) -> bool {
        let (x, _, w, _) = self.frame(text, screen);
        let hover = self.line_at(py).filter(|_| px >= x && px < x + w);
        std::mem::replace(&mut self.hover, hover) != hover
    }

    pub fn press(&mut self, text: &mut Text, screen: f32, px: f32, py: f32) -> Press {
        let (x, y, w, h) = self.frame(text, screen);
        if px < x || px >= x + w || py < y || py >= y + h {
            return Press::Close;
        }
        let Some(i) = self.line_at(py) else { return Press::Stay };
        let back = usize::from(!self.open.is_empty());
        let (submenu, send) = match &self.lines()[i].2 {
            Line::Back => (None, None),
            Line::Item(e) if !e.enabled || e.separator => return Press::Stay,
            Line::Item(e) if e.children.is_empty() => (None, Some(e.id)),
            Line::Item(_) => (Some(i - back), None),
        };
        match (submenu, send) {
            (_, Some(id)) => return Press::Send(id),
            (Some(n), _) => self.open.push(n),
            _ => drop(self.open.pop()),
        }
        self.hover = None;
        Press::Stay
    }

    pub fn draw(&self, cv: &mut Canvas, text: &mut Text) {
        let p = palette();
        let (x, y, w, h) = self.frame(text, cv.w as f32);
        cv.round_rect(x, y, w, h, 14.0, rgba(p.text, 0.11));
        cv.round_rect(x + 1.0, y + 1.0, w - 2.0, h - 2.0, 13.0, rgba(p.panel, 0.96));
        for (i, (top, lh, line)) in self.lines().into_iter().enumerate() {
            let base = top + lh / 2.0 + 5.0;
            let (label, enabled, checked, sub) = match line {
                Line::Item(e) if e.separator => {
                    cv.round_rect(x + 14.0, top + lh / 2.0, w - 28.0, 1.0, 0.5, rgba(p.text, 0.16));
                    continue;
                }
                Line::Item(e) => (e.label.as_str(), e.enabled, e.checked, !e.children.is_empty()),
                Line::Back => ("‹ back", true, false, false),
            };
            if enabled && self.hover == Some(i) {
                cv.round_rect(x + 5.0, top, w - 10.0, lh, 9.0, rgba(p.star, 0.12));
            }
            let ink = rgba(p.text, if enabled { 0.95 } else { 0.4 });
            if checked {
                cv.round_rect(x + 12.0, top + lh / 2.0 - 3.0, 6.0, 6.0, 3.0, rgba(p.star, 1.0));
            }
            let mut label = label.to_string();
            if text.width(&label) > w - 52.0 {
                while !label.is_empty() && text.width(&label) > w - 62.0 {
                    label.pop();
                }
                label.push('…');
            }
            text.draw(cv, x + 24.0, base, &label, ink);
            if sub {
                text.draw(cv, x + w - 20.0, base, "›", ink);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seiza_common::draw::shared_font;
    use zbus::zvariant::{Array, Signature, StructureBuilder};

    fn node(id: i32, props: &[(&str, Value<'static>)], kids: Vec<Value<'static>>) -> Value<'static> {
        let props: HashMap<String, Value> = props.iter().map(|(k, v)| (k.to_string(), v.try_clone().unwrap())).collect();
        let mut list = Array::new(&Signature::Variant);
        for k in kids {
            list.append(Value::Value(Box::new(k))).unwrap();
        }
        Value::Structure(StructureBuilder::new().add_field(id).add_field(props).append_field(Value::Array(list)).build().unwrap())
    }

    #[test]
    fn reads_labels_states_and_submenus() {
        let v = node(1, &[("label", "_Games".into())], vec![
            node(2, &[("label", "a__b".into()), ("toggle-state", 1i32.into()), ("enabled", false.into())], vec![]),
            node(3, &[("visible", false.into())], vec![]),
            node(4, &[("type", "separator".into())], vec![]),
        ]);
        let e = entry(&v).unwrap();
        assert_eq!((e.id, e.label.as_str(), e.enabled, e.children.len()), (1, "Games", true, 2));
        assert_eq!((e.children[0].label.as_str(), e.children[0].checked, e.children[0].enabled), ("a_b", true, false));
        assert!(e.children[1].separator);
    }

    #[test]
    fn presses_go_into_submenus_back_and_out() {
        let item = |id, label: &str| Entry { id, label: label.into(), enabled: true, ..Entry::default() };
        let sub = Entry { children: vec![item(9, "deep")], ..item(1, "more") };
        let off = Entry { enabled: false, ..item(2, "off") };
        let mut m = Menu::new("d".into(), "/p".into(), vec![sub, off], 500.0, 50.0);
        let mut text = Text::new(shared_font(), 15.0);
        let row = |n: f32| 50.0 + PAD + ROW * n + 1.0;
        assert_eq!(m.press(&mut text, 1000.0, 500.0, row(1.0)), Press::Stay, "disabled");
        assert_eq!(m.press(&mut text, 1000.0, 500.0, row(0.0)), Press::Stay, "into the submenu");
        assert_eq!(m.press(&mut text, 1000.0, 500.0, row(1.0)), Press::Send(9));
        assert_eq!(m.press(&mut text, 1000.0, 500.0, row(0.0)), Press::Stay, "back");
        assert_eq!(m.lines().len(), 2);
        assert_eq!(m.press(&mut text, 1000.0, 10.0, 500.0), Press::Close);
    }
}
