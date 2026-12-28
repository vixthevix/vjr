
use embassy_time::{
    Duration,
    Instant
};

use esp_hal::{
    gpio:: {
        Input,
        InputConfig,
        InputPin,
        Pull
    },
};


pub struct ButtonPinout<'a> {
    pub a: esp_hal::peripherals::GPIO34<'a>, 
    pub b: esp_hal::peripherals::GPIO35<'a>,
}

// Macro for initialising a ButtonPinout from peripheral pins.
#[macro_export]
macro_rules! button_pinout_new {
    ($p:expr) => {
        ButtonPinout {
            a: $p.GPIO34,
            b: $p.GPIO35,
        }
    };
}

pub struct Button<'a> {
    pin: Input<'a>,
    raw: bool,
    stable: bool,
    last: bool,
    last_debounce_time: Instant,
}

const DEBOUNCE_MS: u8 = 15;

impl<'a> Button<'a> {
    // Returns all possible face buttons in use, minus the Home Button
    pub fn new(pinout: ButtonPinout<'a>) -> (Self, Self) {
        // A Button
        let pin = Input::new(pinout.a, InputConfig::default().with_pull(Pull::Up));
        let state = pin.is_low();
        let last_debounce_time = Instant::now();
        let a_button = Self {
            pin,
            raw: state,
            stable: state,
            last: state,
            last_debounce_time,
        };
        
        // B Button
        let pin = Input::new(pinout.b, InputConfig::default().with_pull(Pull::Up));
        let state = pin.is_low();
        let last_debounce_time = Instant::now();
        let b_button = Self {
            pin,
            raw: state,
            stable: state,
            last: state,
            last_debounce_time,
        };
        
        // Return
        (
            a_button,
            b_button
        )
    }
    
    // Called once a frame
    pub fn update(&mut self) {
        // Save the last stable state
        self.last = self.stable;
        
        // Check the pin
        let cur_state = self.pin.is_low();

        if cur_state != self.raw { // A change just happened
            self.raw = cur_state;
            self.last_debounce_time = Instant::now();
        }
        // No longer debouncing, so considered stable
        else if self.last_debounce_time.elapsed() >= Duration::from_millis(DEBOUNCE_MS as u64) {
            self.stable = cur_state;
        }
    }

    pub fn is_pressed(&self) -> bool {
        self.stable
    }
    pub fn just_pressed(&self) -> bool {
        self.stable && !self.last
    }
    pub fn just_released(&self) -> bool {
        !self.stable && self.last
    }

}

pub struct HomeButtonPinout<'a> {
    pub button: esp_hal::peripherals::GPIO36<'a>, 
}

// Macro for initialising a HomeButtonPinout from peripheral pins.
#[macro_export]
macro_rules! homebutton_pinout_new {
    ($p:expr) => {
        HomeButtonPinout {
            button: $p.GPIO36,
        }
    };
}
