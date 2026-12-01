

use esp_hal::{
    {
        DriverMode,
        Async,
    },
    gpio::{
        Level,
        Output,
        OutputConfig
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

use log::info;

use embedded_hal_async::delay::DelayNs;

use embassy_time::Delay;

use sdio::{
    DefaultBlockDevice,
    Addressable,
    MmcBus,
    MmcError,
    sd::Card,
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

// pub type SdioInterface = DefaultBlockDevice<T: Addressable, B: MmcBus, D: DelayNs>;
pub type SdioInterface<T, B, D> = DefaultBlockDevice<T, B, D>;

pub struct Sdio<'a> {
    interface: SdioInterface<Card, Slot<'a, 1, Async>, Delay> 
}

impl<'a> Sdio<'a> {
    pub async fn new(pinout: SdioPinout<'a>, controller: &'a SdHostController<'_>) -> Result<Self, MmcError> {
        // Use the controller to create a Slot, a configuration for SDIO that is generic.
        let slot = controller.slot(SlotConfig::default()).unwrap()
            .with_cmd(pinout.cmd)
            .with_clk(pinout.clk)
            // .with_card_detect(pinout.det)
            .with_data0(pinout.dat0)
            .into_async();
        
        embassy_time::Timer::after_millis(250).await;
        info!("card present: {}", slot.is_card_present());
        // For the block device, use embassy's Delay and 25 MHz Default bus speed
        let block_device = DefaultBlockDevice::new(slot, Delay, 25_000_000).await?; 
        
        Ok(
            Self {
                interface: block_device,
            }
        )
    }
}


