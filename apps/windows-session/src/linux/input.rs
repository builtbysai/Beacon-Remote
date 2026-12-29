//! Mouse and keyboard of an X11 session through its own test extension: no administrator rights and no virtual device.
use beacon_remote_core::{ControlError, Display, Input, InputBackend, MouseButton};
use std::collections::BTreeSet;
use x11rb::{
    connection::Connection,
    protocol::{
        xproto::{
            AtomEnum, ConnectionExt as _, Window, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT,
            KEY_PRESS_EVENT, KEY_RELEASE_EVENT, MOTION_NOTIFY_EVENT,
        },
        xtest::ConnectionExt as _,
    },
    rust_connection::RustConnection,
};

const SHIFT: u8 = 50;

/// The name is the one the shared code knows.
pub struct WindowsInput {
    display: Display,
    screen: Option<(RustConnection, Window)>,
    keys: BTreeSet<u8>,
    buttons: BTreeSet<u8>,
    /// Parts of a wheel step not yet turned: across, up and down.
    wheel: (i32, i32),
}
impl WindowsInput {
    pub fn new(display: Display) -> Self {
        Self {
            display,
            screen: crate::capture::connect().ok(),
            keys: BTreeSet::new(),
            buttons: BTreeSet::new(),
            wheel: (0, 0),
        }
    }
    fn screen(&self) -> Result<(&RustConnection, Window), ControlError> {
        self.screen
            .as_ref()
            .map(|(connection, root)| (connection, *root))
            .ok_or(ControlError::PlatformUnavailable)
    }
    fn fake(&self, kind: u8, detail: u8, at: (i16, i16)) -> Result<(), ControlError> {
        let (connection, root) = self.screen()?;
        connection
            .xtest_fake_input(kind, detail, 0, root, at.0, at.1, 0)
            .map_err(|_| ControlError::PlatformUnavailable)?
            .check()
            .map_err(|_| ControlError::PlatformUnavailable)
    }
    /// Presses, unless it would reach Beacon's own window: only the person here answers its questions (as on Windows,
    /// `own_windows`). The screen is held meanwhile, so no window can come in between.
    fn press(&self, kind: u8, detail: u8) -> Result<bool, ControlError> {
        let (connection, root) = self.screen()?;
        connection
            .grab_server()
            .map_err(|_| ControlError::PlatformUnavailable)?;
        let done = match target(connection, root, kind == BUTTON_PRESS_EVENT) {
            Ok(true) => Ok(false),
            Ok(false) => self.fake(kind, detail, (0, 0)).map(|()| true),
            Err(error) => Err(error),
        };
        let _ = connection.ungrab_server();
        let _ = connection.flush();
        done
    }
    fn key(&mut self, code: u8, down: bool) -> Result<(), ControlError> {
        if down {
            if self.press(KEY_PRESS_EVENT, code)? {
                self.keys.insert(code);
            }
        } else if self.keys.contains(&code) {
            self.fake(KEY_RELEASE_EVENT, code, (0, 0))?;
            self.keys.remove(&code);
        }
        Ok(())
    }
    fn button(&mut self, button: u8, down: bool) -> Result<(), ControlError> {
        if down {
            if self.press(BUTTON_PRESS_EVENT, button)? {
                self.buttons.insert(button);
            }
        } else if self.buttons.contains(&button) {
            self.fake(BUTTON_RELEASE_EVENT, button, (0, 0))?;
            self.buttons.remove(&button);
        }
        Ok(())
    }
    fn turn(&mut self, steps: i32, forward: u8, back: u8) -> Result<(), ControlError> {
        let button = if steps > 0 { forward } else { back };
        for _ in 0..steps.unsigned_abs().min(30) {
            self.button(button, true)?;
            self.button(button, false)?;
        }
        Ok(())
    }
    fn type_character(&mut self, character: char) -> Result<(), ControlError> {
        let lost = |_| ControlError::PlatformUnavailable;
        let (connection, root) = self.screen()?;
        let (first, last) = (
            connection.setup().min_keycode,
            connection.setup().max_keycode,
        );
        let map = connection
            .get_keyboard_mapping(first, last - first + 1)
            .map_err(lost)?
            .reply()
            .map_err(|_| ControlError::PlatformUnavailable)?;
        let state = connection
            .query_pointer(root)
            .map_err(lost)?
            .reply()
            .map_err(|_| ControlError::PlatformUnavailable)?
            .mask;
        let width = usize::from(map.keysyms_per_keycode);
        let (group, caps) = (
            usize::from(u16::from(state) >> 13 & 3),
            u16::from(state) & 2 != 0,
        );
        let wanted = keysym(character);
        if let Some((index, mut shift)) = find(&map.keysyms, width, group, wanted) {
            shift ^= caps && character.is_alphabetic();
            let code = first + index as u8;
            if shift {
                self.key(SHIFT, true)?;
            }
            let pressed = self.key(code, true).and_then(|()| self.key(code, false));
            if shift {
                self.key(SHIFT, false)?;
            }
            return pressed;
        }
        // Not on this keyboard: a key that has no meaning gets this one for a moment.
        let Some(free) = map
            .keysyms
            .chunks_exact(width.max(1))
            .rposition(|symbols| symbols.iter().all(|symbol| *symbol == 0))
        else {
            return Ok(());
        };
        let code = first + free as u8;
        let give = |symbol: u32| -> Result<(), ControlError> {
            connection
                .change_keyboard_mapping(1, code, map.keysyms_per_keycode, &vec![symbol; width])
                .map_err(lost)?
                .check()
                .map_err(|_| ControlError::PlatformUnavailable)?;
            std::thread::sleep(std::time::Duration::from_millis(15));
            Ok(())
        };
        give(wanted)?;
        let pressed = self.press(KEY_PRESS_EVENT, code);
        let released = self.fake(KEY_RELEASE_EVENT, code, (0, 0));
        // Programs look the key up when they get to it.
        std::thread::sleep(std::time::Duration::from_millis(25));
        give(0)?;
        pressed?;
        released
    }
}

/// Whether the window that would get this press belongs to the program that started this one.
fn target(connection: &RustConnection, root: Window, button: bool) -> Result<bool, ControlError> {
    let look = || -> Result<bool, x11rb::errors::ReplyError> {
        let atom = connection.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
        let own = |window: Window| -> Result<bool, x11rb::errors::ReplyError> {
            let answer = connection
                .get_property(false, window, atom, AtomEnum::CARDINAL, 0, 1)?
                .reply()?;
            let program = answer.value32().and_then(|mut values| values.next());
            Ok(program.is_some_and(|program| {
                rustix::process::getppid()
                    .is_some_and(|parent| parent.as_raw_nonzero().get() as u32 == program)
            }))
        };
        if button {
            // From the outermost window under the pointer inwards.
            let mut window = root;
            loop {
                let child = connection.query_pointer(window)?.reply()?.child;
                if child == x11rb::NONE {
                    return Ok(false);
                }
                if own(child)? {
                    return Ok(true);
                }
                window = child;
            }
        }
        // From the window that has the keyboard outwards.
        let mut window = connection.get_input_focus()?.reply()?.focus;
        while window > 1 && window != root {
            if own(window)? {
                return Ok(true);
            }
            window = connection.query_tree(window)?.reply()?.parent;
        }
        Ok(false)
    };
    // A window that closed while being asked has gone; look once more, then refuse.
    look()
        .or_else(|_| look())
        .map_err(|_| ControlError::PlatformUnavailable)
}

fn keysym(character: char) -> u32 {
    match character as u32 {
        code @ (0x20..=0x7e | 0xa0..=0xff) => code,
        code => 0x0100_0000 | code,
    }
}

/// The key, counted from the first, and whether Shift is needed, in the layout in use or else the first one.
fn find(symbols: &[u32], width: usize, group: usize, wanted: u32) -> Option<(usize, bool)> {
    if width == 0 {
        return None;
    }
    [group, 0].into_iter().find_map(|group| {
        [false, true].into_iter().find_map(|shift| {
            let column = group * 2 + usize::from(shift);
            if column >= width {
                return None;
            }
            symbols
                .chunks_exact(width)
                .position(|key| key[column] == wanted)
                .map(|index| (index, shift))
        })
    })
}

/// The key of a scan code as Windows and the viewer name it. X11 counts them as Linux does, eight higher.
fn key_code(scan: u16, extended: bool) -> Option<u8> {
    let linux = if extended {
        match scan {
            0x1c => 96,
            0x1d => 97,
            0x35 => 98,
            0x37 => 99,
            0x38 => 100,
            0x47 => 102,
            0x48 => 103,
            0x49 => 104,
            0x4b => 105,
            0x4d => 106,
            0x4f => 107,
            0x50 => 108,
            0x51 => 109,
            0x52 => 110,
            0x53 => 111,
            0x5b => 125,
            0x5c => 126,
            0x5d => 127,
            0x20 => 113,
            0x2e => 114,
            0x30 => 115,
            0x19 => 163,
            0x22 => 164,
            0x10 => 165,
            0x24 => 166,
            0x46 => 119,
            _ => return None,
        }
    } else {
        match scan {
            1..=0x53 | 0x56..=0x58 => scan as u8,
            0x54 => 99,
            0x59 => 117,
            0x70 => 93,
            0x73 => 89,
            0x79 => 92,
            0x7b => 94,
            0x7d => 124,
            0x7e => 121,
            _ => return None,
        }
    };
    Some(linux + 8)
}

impl InputBackend for WindowsInput {
    fn inject(&mut self, input: &Input) -> Result<(), ControlError> {
        if !crate::capture::desktop_receives_input() {
            return Err(ControlError::PlatformUnavailable);
        }
        input.validate()?;
        // A changed display layout ends control; nothing goes to a place that has moved.
        let current = crate::capture::display(Some(&self.display.id))
            .map_err(|_| ControlError::PlatformUnavailable)?;
        if (
            current.width,
            current.height,
            current.origin_x,
            current.origin_y,
        ) != (
            self.display.width,
            self.display.height,
            self.display.origin_x,
            self.display.origin_y,
        ) {
            return Err(ControlError::PlatformUnavailable);
        }
        match input {
            Input::MovePointer { display_id, x, y } => {
                if display_id != &self.display.id
                    || *x >= self.display.width
                    || *y >= self.display.height
                {
                    return Err(ControlError::InvalidInput);
                }
                let at = (
                    (self.display.origin_x + *x as i32) as i16,
                    (self.display.origin_y + *y as i32) as i16,
                );
                self.fake(MOTION_NOTIFY_EVENT, 0, at)
            }
            Input::Button { button, down } => self.button(
                match button {
                    MouseButton::Left => 1,
                    MouseButton::Middle => 2,
                    MouseButton::Right => 3,
                },
                *down,
            ),
            Input::Key {
                scan_code,
                extended,
                down,
            } => match key_code(*scan_code, *extended) {
                Some(code) => self.key(code, *down),
                None => Ok(()),
            },
            Input::Scroll {
                horizontal,
                vertical,
            } => {
                const STEP: i32 = 120;
                self.wheel.0 += horizontal;
                self.wheel.1 += vertical;
                let (across, up) = (self.wheel.0 / STEP, self.wheel.1 / STEP);
                self.wheel.0 -= across * STEP;
                self.wheel.1 -= up * STEP;
                self.turn(up, 4, 5)?;
                self.turn(across, 7, 6)
            }
            Input::TypeText { text } => {
                for character in text.chars() {
                    self.type_character(character)?;
                }
                Ok(())
            }
            Input::KeepAlive | Input::ClipboardRead => Ok(()),
            Input::Touch { .. } | Input::Pen { .. } | Input::MoveRelative { .. } => {
                Err(ControlError::InvalidInput)
            }
            Input::ReleaseAll => {
                self.release_all();
                if self.keys.is_empty() && self.buttons.is_empty() {
                    Ok(())
                } else {
                    Err(ControlError::PlatformUnavailable)
                }
            }
        }
    }
    fn release_all(&mut self) {
        for code in std::mem::take(&mut self.keys) {
            if self.fake(KEY_RELEASE_EVENT, code, (0, 0)).is_err() {
                self.keys.insert(code);
            }
        }
        for button in std::mem::take(&mut self.buttons) {
            if self.fake(BUTTON_RELEASE_EVENT, button, (0, 0)).is_err() {
                self.buttons.insert(button);
            }
        }
    }
}
impl Drop for WindowsInput {
    fn drop(&mut self) {
        self.release_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_codes_name_the_same_keys_as_on_windows() {
        // A, F11, Enter on the number pad, the right arrow and the Windows key, as X11 numbers them.
        assert_eq!(key_code(0x1e, false), Some(38));
        assert_eq!(key_code(0x57, false), Some(95));
        assert_eq!(key_code(0x1c, true), Some(104));
        assert_eq!(key_code(0x4d, true), Some(114));
        assert_eq!(key_code(0x5b, true), Some(133));
        assert_eq!(key_code(0x7f, false), None);
    }

    #[test]
    fn a_character_is_looked_up_in_the_layout_in_use_first() {
        // Two keys, two layouts: q/Q with я/Я, and a key without a second layout.
        let keys = [
            0x71, 0x51, 0x100_044f, 0x100_042f, //
            0x77, 0x57, 0, 0,
        ];
        assert_eq!(find(&keys, 4, 1, keysym('я')), Some((0, false)));
        assert_eq!(find(&keys, 4, 1, keysym('Я')), Some((0, true)));
        assert_eq!(find(&keys, 4, 0, keysym('W')), Some((1, true)));
        assert_eq!(find(&keys, 4, 0, keysym('€')), None);
    }
}
