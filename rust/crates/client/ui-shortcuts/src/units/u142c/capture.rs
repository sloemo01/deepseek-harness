use std::{collections::BTreeSet, rc::Rc};

use dsh_ui_prelude::gpui::{KeyDownEvent, KeyUpEvent, Keystroke, Modifiers};

use super::{Chord, Down, Key, Modifier, Platform, Recorder, Runtime};

pub struct KeyIdentity {
    pub code: String,
    pub logical: String,
    pub composition: bool,
    pub alt_graph: bool,
}

pub type KeyResolver = Rc<dyn Fn(&Keystroke) -> KeyIdentity>;

pub fn gpui_key_identity(key: &Keystroke) -> KeyIdentity {
    let key_name = key.key.as_str();
    let code = match key_name {
        "escape" => "Escape",
        "tab" => "Tab",
        "enter" => "Enter",
        "space" | " " => "Space",
        "control" => "ControlLeft",
        "shift" => "ShiftLeft",
        "alt" | "option" => "AltLeft",
        "meta" | "cmd" | "command" | "super" => "MetaLeft",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "insert" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "-" => "Minus",
        "=" => "Equal",
        "[" => "BracketLeft",
        "]" => "BracketRight",
        "\\" => "Backslash",
        ";" => "Semicolon",
        "'" => "Quote",
        "`" => "Backquote",
        "," => "Comma",
        "." => "Period",
        "/" => "Slash",
        "dead" => "Dead",
        _ => "",
    };
    let shifted_digit = |key_name: &str| match key_name {
        ")" => Some('0'),
        "!" => Some('1'),
        "@" => Some('2'),
        "#" => Some('3'),
        "$" => Some('4'),
        "%" => Some('5'),
        "^" => Some('6'),
        "&" => Some('7'),
        "*" => Some('8'),
        "(" => Some('9'),
        _ => None,
    };
    let shifted_punctuation = |key_name: &str| match key_name {
        "_" => Some("Minus"),
        "+" => Some("Equal"),
        "{" => Some("BracketLeft"),
        "}" => Some("BracketRight"),
        "|" => Some("Backslash"),
        ":" => Some("Semicolon"),
        "\"" => Some("Quote"),
        "~" => Some("Backquote"),
        "<" => Some("Comma"),
        ">" => Some("Period"),
        "?" => Some("Slash"),
        _ => None,
    };
    let code = if !code.is_empty() {
        code.to_owned()
    } else if key_name.len() == 1 && key_name.as_bytes()[0].is_ascii_alphabetic() {
        format!("Key{}", key_name.to_ascii_uppercase())
    } else if key_name.len() == 1 && key_name.as_bytes()[0].is_ascii_digit() {
        format!("Digit{key_name}")
    } else if let Some(digit) = shifted_digit(key_name) {
        format!("Digit{digit}")
    } else if let Some(punctuation) = shifted_punctuation(key_name) {
        punctuation.to_owned()
    } else if key_name
        .strip_prefix('f')
        .and_then(|value| value.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n))
    {
        key_name.to_ascii_uppercase()
    } else {
        String::new()
    };
    KeyIdentity {
        logical: if matches!(code.as_str(), "Escape" | "Tab" | "Dead") {
            code.clone()
        } else {
            key.key.clone()
        },
        code,
        composition: matches!(key_name, "compose" | "process"),
        alt_graph: key_name == "altgraph",
    }
}

fn modifiers(value: Modifiers) -> BTreeSet<Modifier> {
    [
        (value.control, Modifier::Control),
        (value.alt, Modifier::Alt),
        (value.shift, Modifier::Shift),
        (value.platform, Modifier::Meta),
    ]
    .into_iter()
    .filter_map(|(held, key)| held.then_some(key))
    .collect()
}

fn modifier_code(modifier: Modifier) -> &'static str {
    match modifier {
        Modifier::Control => "ControlLeft",
        Modifier::Alt => "AltLeft",
        Modifier::Shift => "ShiftLeft",
        Modifier::Meta => "MetaLeft",
    }
}

pub struct Capture {
    recorder: Recorder,
    last_modifiers: BTreeSet<Modifier>,
    resolve: KeyResolver,
}

impl Capture {
    pub fn new(platform: Platform, resolve: KeyResolver) -> Self {
        Self::for_runtime(Runtime::Desktop, platform, resolve)
    }

    pub fn for_runtime(runtime: Runtime, platform: Platform, resolve: KeyResolver) -> Self {
        Self {
            recorder: Recorder::for_runtime(runtime, platform),
            last_modifiers: BTreeSet::new(),
            resolve,
        }
    }

    pub fn desktop_chords(&self) -> bool {
        self.recorder.desktop_chords()
    }

    pub fn reset(&mut self) {
        self.last_modifiers.clear();
        self.recorder.reset();
    }

    pub fn down(&mut self, event: &KeyDownEvent, focused: bool, writing: bool) -> Down {
        let identity = (self.resolve)(&event.keystroke);
        let modifiers = modifiers(event.keystroke.modifiers);
        self.last_modifiers = modifiers.clone();
        self.recorder.down(
            Key {
                code: &identity.code,
                logical: &identity.logical,
                modifiers,
                composition: identity.composition,
                alt_graph: identity.alt_graph,
                repeat: event.is_held,
            },
            focused,
            writing,
            |chord| (!chord.code.is_empty()).then_some(chord),
        )
    }

    pub fn up(&mut self, event: &KeyUpEvent) -> Option<Chord> {
        self.recorder.up(&(self.resolve)(&event.keystroke).code)
    }

    pub fn modifiers_changed(&mut self, next: Modifiers) -> Option<Chord> {
        let next = modifiers(next);
        let previous = std::mem::replace(&mut self.last_modifiers, next.clone());
        let binding = previous.difference(&next).fold(None, |binding, modifier| {
            let released = self.recorder.up(modifier_code(*modifier));
            binding.or(released)
        });
        if binding.is_none() && next.difference(&previous).next().is_some() {
            self.recorder.reset();
        }
        binding
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releasing_a_modifier_commits_once_even_if_the_main_key_releases_later() {
        let mut capture = Capture::new(Platform::Mac, Rc::new(gpui_key_identity));
        let key = Keystroke {
            key: "k".into(),
            modifiers: Modifiers {
                platform: true,
                ..Default::default()
            },
            key_char: None,
        };
        assert!(matches!(
            capture.down(
                &KeyDownEvent {
                    keystroke: key.clone(),
                    is_held: false
                },
                true,
                false
            ),
            Down::Preview(_)
        ));
        let binding = capture.modifiers_changed(Modifiers::default()).unwrap();
        assert_eq!(binding.code, "KeyK");
        assert_eq!(binding.modifiers, BTreeSet::from([Modifier::Meta]));
        assert!(capture.up(&KeyUpEvent { keystroke: key }).is_none());
    }
}
