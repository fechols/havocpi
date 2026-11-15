//! Input devices to the game's three controllers (`havoc::game::DeviceSample`): the first and second
//! gamepads stand where the C64's joysticks in ports 2 and 1 did, and the keyboard is the keyboard.
//! The game seats the players itself: whichever device presses fire first flies the first ship, and
//! another device's fire brings the second in.
//!
//! Keyboard: W/A/S/D or the arrows, Space to fire, either Shift for the afterburner. Gamepad (Xbox and
//! everything else in SDL's mapping database): D-pad or left stick, A to fire, B, X, the right shoulder
//! or the right trigger for the afterburner. Gamepads are hot-plugged.
use havoc::game::{BOOST, DOWN, DeviceSample, FIRE, LEFT, RIGHT, UP};
use sdl3::GamepadSubsystem;
use sdl3::Sdl;
use sdl3::event::Event;
use sdl3::gamepad::{Axis, Button, Gamepad};
use sdl3::joystick::JoystickId;
use sdl3::keyboard::{KeyboardState, Scancode};

/// Stick deflection (of 32767) that counts as a direction, and trigger travel that counts as pressed.
const STICK_THRESHOLD: i16 = 10_000;
const TRIGGER_THRESHOLD: i16 = 8_000;
/// The game's device slots.
const PAD_ONE: usize = 0;
const PAD_TWO: usize = 1;
const KEYBOARD: usize = 2;

pub struct Inputs {
    subsystem: GamepadSubsystem,
    pads: Vec<Gamepad>,
    held: [u8; 3],
}

impl Inputs {
    /// Opens every gamepad already attached.
    pub fn new(sdl: &Sdl) -> Result<Inputs, String> {
        let subsystem = sdl.gamepad().map_err(|e| e.to_string())?;
        let mut inputs = Inputs { subsystem, pads: Vec::new(), held: [0; 3] };
        for id in inputs.subsystem.gamepads().map_err(|e| e.to_string())? {
            inputs.open(id);
        }
        Ok(inputs)
    }

    fn open(&mut self, id: JoystickId) {
        match self.subsystem.open(id) {
            Ok(pad) => {
                println!("gamepad {}: {}", self.pads.len(), pad.name().unwrap_or_else(|| "unnamed".into()));
                self.pads.push(pad);
            }
            Err(e) => eprintln!("gamepad {id:?} could not be opened: {e}"),
        }
    }

    /// Tracks gamepads coming and going.
    pub fn handle(&mut self, event: &Event) {
        match event {
            Event::GamepadAdded { which, .. } if !self.pads.iter().any(|p| p.id().ok() == Some(*which)) => self.open(*which),
            Event::GamepadRemoved { which, .. } => self.pads.retain(|p| p.id().ok() != Some(*which)),
            _ => {}
        }
    }

    pub fn gamepad_count(&self) -> usize { self.pads.len() }

    /// The buttons held at the last sample, by device.
    pub fn held(&self) -> [u8; 3] { self.held }

    /// Samples every device at `ms` on the game's millisecond clock; `pressed` are the buttons that
    /// went down since the previous sample.
    pub fn sample(&mut self, keys: &KeyboardState, ms: u16) -> DeviceSample {
        let mut bits = [0u8; 3];
        bits[PAD_ONE] = self.pads.first().map_or(0, gamepad_bits);
        bits[PAD_TWO] = self.pads.get(1).map_or(0, gamepad_bits);
        bits[KEYBOARD] = keyboard_bits(keys);
        let pressed = std::array::from_fn(|i| bits[i] & !self.held[i]);
        self.held = bits;
        DeviceSample { bits, pressed, ms }
    }
}

fn keyboard_bits(keys: &KeyboardState) -> u8 {
    let held = |a: Scancode, b: Scancode| keys.is_scancode_pressed(a) || keys.is_scancode_pressed(b);
    let mut bits = 0;
    if held(Scancode::W, Scancode::Up) { bits |= UP; }
    if held(Scancode::S, Scancode::Down) { bits |= DOWN; }
    if held(Scancode::A, Scancode::Left) { bits |= LEFT; }
    if held(Scancode::D, Scancode::Right) { bits |= RIGHT; }
    if keys.is_scancode_pressed(Scancode::Space) { bits |= FIRE; }
    if held(Scancode::LShift, Scancode::RShift) { bits |= BOOST; }
    bits
}

fn gamepad_bits(pad: &Gamepad) -> u8 {
    let mut bits = 0;
    let (x, y) = (pad.axis(Axis::LeftX), pad.axis(Axis::LeftY));
    if pad.button(Button::DPadUp) || y < -STICK_THRESHOLD { bits |= UP; }
    if pad.button(Button::DPadDown) || y > STICK_THRESHOLD { bits |= DOWN; }
    if pad.button(Button::DPadLeft) || x < -STICK_THRESHOLD { bits |= LEFT; }
    if pad.button(Button::DPadRight) || x > STICK_THRESHOLD { bits |= RIGHT; }
    if pad.button(Button::South) { bits |= FIRE; }
    if pad.button(Button::East) || pad.button(Button::West) || pad.button(Button::RightShoulder) || pad.axis(Axis::TriggerRight) > TRIGGER_THRESHOLD {
        bits |= BOOST;
    }
    bits
}
