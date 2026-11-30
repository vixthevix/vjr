
use esp_hal::{
    {
        DriverMode,
        Async,
    },
    peripherals::{
        Interrupt, 
        SDHOST,
    },
    sdmmc::{
        SdHostController,
        Slot,
        Config,
        SlotConfig,
        ConfigError,
    }
};

/*
Container struct for SDIO pinout
*/
pub struct SdioPinout<'a> {
    pub cmd   : esp_hal::peripherals::GPIO15<'a>,
    pub clk   : esp_hal::peripherals::GPIO14<'a>,
    pub det   : esp_hal::peripherals::GPIO27<'a>,
    pub dat0  : esp_hal::peripherals::GPIO2 <'a>,
}

// Macro for initialising a SdioPinout from peripheral pins.
#[macro_export]
macro_rules! sdio_pinout_new {
    ($p:expr) => {
        SdioPinout {
            cmd   : $p.GPIO15,
            clk   : $p.GPIO14,
            det   : $p.GPIO27,
            dat0  : $p.GPIO2 ,
        }
    };
}

pub type SdioInterface<'a> = Slot<'a, 1, Async>;

pub struct Sdio<'a> {
    // controller: SdHostController<'a>,
    interface: SdioInterface<'a>,
}

impl<'a> Sdio<'a> {
    pub fn new(controller: &'a SdHostController<'a>, pinout: SdioPinout<'a>) -> Self {
        // Use the controller to create a Slot, a configuration for SDIO that is generic.
        let slot = controller.slot(SlotConfig::default()).unwrap()
            .with_cmd(pinout.cmd)
            .with_clk(pinout.clk)
            .with_card_detect(pinout.det)
            .with_data0(pinout.dat0)
            .into_async();
        
        Self {
            // controller,
            interface: slot,
        }
    }
}


