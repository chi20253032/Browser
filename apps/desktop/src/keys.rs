//! winit keys to the Windows virtual-key codes Chromium expects on every system.
use cef::{KeyEvent, KeyEventType};
use winit::event::{ElementState, KeyEvent as WinitKey};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::platform::scancode::PhysicalKeyExtScancode;

pub fn modifiers(m: ModifiersState) -> u32 {
    (m.shift_key() as u32) << 1 | (m.control_key() as u32) << 2 | (m.alt_key() as u32) << 3 | (m.super_key() as u32) << 7
}

fn named(k: NamedKey) -> i32 {
    use NamedKey::*;
    match k {
        Backspace => 0x08, Tab => 0x09, Enter => 0x0D, Shift => 0x10, Control => 0x11, Alt => 0x12,
        Pause => 0x13, CapsLock => 0x14, Escape => 0x1B, Space => 0x20, PageUp => 0x21, PageDown => 0x22,
        End => 0x23, Home => 0x24, ArrowLeft => 0x25, ArrowUp => 0x26, ArrowRight => 0x27, ArrowDown => 0x28,
        Insert => 0x2D, Delete => 0x2E, Super => 0x5B, ContextMenu => 0x5D,
        F1 => 0x70, F2 => 0x71, F3 => 0x72, F4 => 0x73, F5 => 0x74, F6 => 0x75, F7 => 0x76, F8 => 0x77,
        F9 => 0x78, F10 => 0x79, F11 => 0x7A, F12 => 0x7B,
        _ => 0,
    }
}

fn physical(code: KeyCode) -> i32 {
    use KeyCode::*;
    match code {
        Semicolon => 0xBA, Equal => 0xBB, Comma => 0xBC, Minus => 0xBD, Period => 0xBE, Slash => 0xBF,
        Backquote => 0xC0, BracketLeft => 0xDB, Backslash => 0xDC, BracketRight => 0xDD, Quote => 0xDE,
        IntlRo => 0xE2, IntlYen => 0xDC,
        Digit0 => 0x30, Digit1 => 0x31, Digit2 => 0x32, Digit3 => 0x33, Digit4 => 0x34, Digit5 => 0x35,
        Digit6 => 0x36, Digit7 => 0x37, Digit8 => 0x38, Digit9 => 0x39,
        _ => 0,
    }
}

fn virtual_key(e: &WinitKey) -> i32 {
    match &e.logical_key {
        Key::Named(n) => named(*n),
        Key::Character(s) => match s.chars().next() {
            Some(c) if c.is_ascii_alphabetic() => c.to_ascii_uppercase() as i32,
            _ => match e.physical_key {
                PhysicalKey::Code(c) => physical(c),
                _ => 0,
            },
        },
        _ => 0,
    }
}

/// The Chromium events for one key press or release, in order.
pub fn translate(e: &WinitKey, m: ModifiersState) -> Vec<KeyEvent> {
    let scan = e.physical_key.to_scancode().unwrap_or(0) as i32;
    let base = KeyEvent {
        modifiers: modifiers(m),
        windows_key_code: virtual_key(e),
        native_key_code: if cfg!(target_os = "linux") { scan + 8 } else { scan },
        ..Default::default()
    };
    if e.state == ElementState::Released {
        return vec![KeyEvent { type_: KeyEventType::KEYUP, ..base }];
    }
    let mut out = vec![KeyEvent { type_: KeyEventType::RAWKEYDOWN, ..base.clone() }];
    let command = if cfg!(target_os = "macos") { m.super_key() } else { m.control_key() && !m.alt_key() };
    if !command {
        for unit in e.text.iter().flat_map(|t| t.encode_utf16()) {
            out.push(KeyEvent {
                type_: KeyEventType::CHAR,
                // On Linux Chromium derives `event.key` from this, elsewhere from the character.
                windows_key_code: if cfg!(target_os = "linux") { base.windows_key_code } else { unit as i32 },
                character: unit as _,
                unmodified_character: unit as _,
                ..base.clone()
            });
        }
    }
    out
}
