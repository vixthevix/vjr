#![no_std]
#![no_main]
#![deny(
    clippy::mem_forget,
    reason = "mem::forget is generally not safe to do with esp_hal types, especially those \
    holding buffers for the duration of a data transfer."
)]
#![deny(clippy::large_stack_frames)]

use embassy_executor::Spawner;
use embassy_time::{Duration, Ticker, Instant};
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use log::info;

use embedded_graphics_core::{
    pixelcolor::{
        RgbColor, // Trait
        Rgb565 as RGB, // We are only really dealing with rgb565
        raw::RawU16,
    },
    prelude::RawData
};

use esp_hal::{
    sdmmc,
    gpio::{
        Level,
        Output,
        OutputConfig,
        Input,
        InputConfig,
        Pull,
    }
};

use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicBool, Ordering};

//use embassy_sync::{
//    channel::{
//        Channel,
//        Receiver,
//        Sender
//    },
//    blocking_mutex::raw::NoopRawMutex
//};

//use embassy_futures::*;

use static_cell::StaticCell;

// vjr modules
pub mod video;
pub mod trig;
pub mod matrix;
pub mod sdio;
pub mod input;

// vjr crates
use crate::{
    video::{
        display::{
            Display,
            DisplayPinout,
            DISPLAY_CMD_BUFFER_SIZE,
        },
        sprite::*,
        renderer::*,
        pusher::*,
        scene::*,
    },
    sdio::{
        prelude::{
            Sdio,
            SdioPinout,
            WriteMode,
        },
        asset::*
    },
    matrix::{
        camera::*,
        projection::*,
    },
    trig::{
        sine::*,
    },
    input::{
        button::*
    }
};



extern crate alloc;

// This creates a default app-descriptor required by the esp-idf bootloader.
// For more information see: <https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-reference/system/app_image_format.html#application-description>
esp_bootloader_esp_idf::esp_app_desc!();

/*
Example of wrapper for sending messages between async tasks.
*/
//enum ChannelMessage {
//    Even(u16),
//    Odd(u16),
//}

/*
Examples of async tasks, utilising wrapper messages
*/

//#[embassy_executor::task]
//async fn tx_even_task(tx: Sender<'static, NoopRawMutex, ChannelMessage, 5>) -> ! {
//    let mut count: u16 = 0;
//    loop {
//        tx.send(ChannelMessage::Even(count)).await;
//        Timer::after(Duration::from_millis(500)).await;
//        count += 2;
//    }
//}
//#[embassy_executor::task]
//async fn tx_odd_task(tx: Sender<'static, NoopRawMutex, ChannelMessage, 5>) -> ! {
//    let mut count: u16 = 1;
//    loop {
//        tx.send(ChannelMessage::Odd(count)).await;
//        Timer::after(Duration::from_millis(1000)).await;
//        count += 2;
//    }
//}
//
//#[embassy_executor::task]
//async fn rx_task(rx: Receiver<'static, NoopRawMutex, ChannelMessage, 5>) -> ! {
//    loop {
//        let msg = rx.receive().await;
//        match msg {
//            ChannelMessage::Even(n) => info!("Even received: {n}"),
//            ChannelMessage::Odd(n)  => info!("Odd received: {n}"),
//        }
//    }
//}


// Specific video buffer pusher for Home menu
struct HomePusher<'a> {
    display: *mut Display<'a>,
}

impl<'a> Pusher for HomePusher<'a> {
    fn prepare(&mut self) {
        unsafe {
            (*self.display).write_prepare();
        }
    }

    // async fn push(&mut self, buffer: &[u8], y_offset: u16) {
    async fn push(&mut self, buffer: &[u8]) {
        // Use SPI DMA to bush buffer to display.
        unsafe {
            // let display = self.display;
            // (*display).write_buffer(buffer, y_offset).await;
            (*self.display).write_buffer(buffer).await;

        }
    }

    fn finish(&mut self) {
        unsafe {
            (*self.display).write_finish();
        }
    }
} 

impl<'a> HomePusher<'a> {
    pub fn new(display: &mut Display<'a>) -> Self {
        Self {
            display: display as *mut Display
        }
    }
}


// Example Memory Pin for async task communication channel.
// static CHANNEL: StaticCell<Channel<NoopRawMutex, ChannelMessage, 5>> = StaticCell::new();

// Static display buffer for command.
display_cmd_buffer_new!(DISPLAY_CMD_BUFFER);

// Images
const APPLE_VIMG: &[u8] = include_bytes!("../files/images/appl.vimg");
const VFONT_VIMG: &[u8] = include_bytes!("../files/fonts/v-font-small-2.vfont");
const CSM_VIMG  : &[u8] = include_bytes!("../files/images/csm_movie.vimg");

// Fonts
static FONT: StaticCell<Font<'static>> = StaticCell::new();

// Byte slices for unusued DRAM2 used by bootloader
const RECLAIMED_SIZE: usize = 98_768;
#[esp_hal::ram(reclaimed)]
static mut RECLAIMED_RAM: MaybeUninit<[u8; RECLAIMED_SIZE]> = MaybeUninit::uninit();

fn unlock_dram2() -> &'static mut [u8] {
    // Static boolean checks for reclaim
    static TAKEN: AtomicBool = AtomicBool::new(false);
    assert!(!TAKEN.swap(true, Ordering::AcqRel), "reclaimed RAM already taken");

    unsafe {
        let ptr = (&raw mut RECLAIMED_RAM).cast::<u8>();
        ptr.write_bytes(0, RECLAIMED_SIZE);
        core::slice::from_raw_parts_mut(ptr, RECLAIMED_SIZE)
    }
}

#[allow(
    clippy::large_stack_frames,
    reason = "it's not unusual to allocate larger buffers etc. in main"
)]
#[esp_rtos::main]
async fn main(spawner: Spawner) {
    // generator version: 1.4.0
    // generator parameters: -o esp32 -o unstable-hal -o embassy -o alloc -o wifi -o log -o neovim-classic -o vscode -o esp-backtrace -o esp
    
    // Initialise USB logger for communication with PC
    esp_println::logger::init_logger_from_env();
    
    // Set up ESP32 pins
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::max());
    let mut peripherals = esp_hal::init(config);
    
    // Allocate a heap (unused)
    // esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 98768);
    
    // Initialise timer interrupt for async task switching
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);

    info!("Embassy initialized!");
    
    // Set up Wi-Fi (unused)
    //let _wifi_controller =
    //    esp_radio::wifi::WifiController::new(peripherals.WIFI, Default::default())
    //        .expect("Failed to initialize Wi-Fi controller");
    //let _wifi_interface = esp_radio::wifi::Interface::station();
    
    /*
    Example code for setting up async tasks.
    */

    // TODO: Spawn some tasks
    let _ = spawner;
    
    // let _channel = CHANNEL.init(Channel::new());

    // let _rx = _channel.receiver();
    // let _tx = _channel.sender();
    //
    // let _tx_even = _tx.clone();
    // let _tx_odd  = _tx.clone();
    
    //spawner.spawn(tx_even_task(tx_even).unwrap());
    //spawner.spawn(tx_odd_task(tx_odd)  .unwrap());
    //spawner.spawn(rx_task(rx)          .unwrap());
    
    
    ///////////////////////////////////////////////
    // VJR SETUP                                //
    ///////////////////////////////////////////////
    
    // // SD card setup    
    // let _d0_pullup = Output::new(peripherals.GPIO22, Level::High, OutputConfig::default());
    // embassy_time::Timer::after_millis(10).await;
    // let pinout      = sdio_pinout_new!(peripherals);
    // let controller  = sdmmc::SdHostController::new(peripherals.SDHOST, sdmmc::Config::default()).unwrap(); 
    // let mut sdio    = Sdio::new(pinout, &controller).await.unwrap();
    // 
    // info!("SD card loaded properly");
    // 
    // // Load up an arena to read files into
    // // let mut arena = [0u8; 512 * 4];
    // let mut arena = unlock_dram2();
    // let mut assets = AssetArena::from(&mut arena);


    // // Read a file!
    // sdio.ls().await.unwrap();
    // // let mut file = sdio.open_file("test_file.txt").await.unwrap();
    // // file.read(&mut file_contents).await.unwrap();
    // 
    // let mut file_contents = sdio
    //     .open_file("test_file.txt").await.unwrap()
    //     .read_to_arena(&mut assets).await.unwrap();
    // 
    // info!("file contents:\n{}\n", str::from_utf8(&file_contents).unwrap());
    // 
    // // Write a file
    // let mut file = sdio.open_file("greatjaggi.gif").await.unwrap();
    // // file.write(b"WE,NEED,TO,KILL,GREAT,JAGGI,", WriteMode::Append).await.unwrap();
    // let mut file_contents = assets.alloc(512).unwrap();
    // file.read(&mut file_contents).await.unwrap();
    // // info!("file contents:\n{}\n", str::from_utf8(&file_contents).unwrap());
    // 
    // // Create a file
    // // let _ = sdio.create_file("save_1.bin").await.unwrap();
    
    
    // Input setup
    let pinout = button_pinout_new!(peripherals);
    let (mut a_but, mut b_but) = Button::new(pinout);


    // Display setup
    let pinout      = display_pinout_new!(peripherals);
    let cmd_buffer  = display_cmd_buffer_init!(DISPLAY_CMD_BUFFER);
    let dma_channel = peripherals.DMA_SPI3;
    let mut display = Display::new(pinout, dma_channel, cmd_buffer);
    
    // Direct communication with screen
    let pusher = HomePusher::new(&mut display);
    
    let mut renderer = Renderer::new(pusher);
    
    let crimson = Display::rgb(220, 20, 60);
    
    // Setup some shapes
    let mut ngon = Ngon::new(32, Coord2D::new(160, 60), 45)
        .with_colour(
            Display::rgb(220, 20, 60),
            Display::rgb(255, 255, 255)
        );
    
    let mut triangle = Ngon::new(3, Coord2D::new(40, 30), 20)
        .with_colour(
            RGB::WHITE,
            crimson,
        );
    
    // Proper triangle struct
    let mut lt_moving_coord = Coord2D::new(75, 30);
    let mut long_triangle = Triangle::new(
        lt_moving_coord,
        Coord2D::new(100, 69),
        Coord2D::new(100, 90)
    )
        .with_colour(
            Display::rgb(100, 30, 210),
            Display::rgb(210, 30, 100)
        );
    
    // Proper quad struct
    let mut quad = Quad::new(Coord2D::new(67, 67), 10, 100)
        .with_colour(
            Display::rgb(45, 167, 1),
            Display::rgb(100, 1, 240)
        );
    
    // Proper image displayed
    let mut image = Quad::new(Coord2D::new(200, 200), 67, 67)
        // .with_texture(GOLDSHIP_VIMG);
        .with_texture(APPLE_VIMG);
    
    let mut circle_image = Ngon::new(16, Coord2D::new(200, 100), 50)
        //.with_texture(GOLDSHIP_VIMG);
        .with_texture(CSM_VIMG);
    
    // Font and text displayed
    let font: &'static Font<'static> = FONT.init(Font::new(VFONT_VIMG));
    
    let mut text = Text::new(&font, Coord2D::new(5, 50)).with_size(1.0).with_colour(RGB::BLUE);
    // text.set_str(str::from_utf8(&file_contents).unwrap());
    text.set_str("Hello world");
    // info!("file contents:\n{}\n", str::from_utf8(&file_contents).unwrap());

    // On-screen FPS tracker
    let mut fps_tracker = Text::new(&font, Coord2D::new(110, 0)).with_size(2.0).with_colour(RGB::WHITE);
    fps_tracker.set_str("FPS: 00");
    

    
    // Just to check if we have an SD card inserted...
    // let mut sdio = match sdio {
    //     Ok(device) => {
    //         info!("SD card detected");
    //         device
    //     },
    //     Err(error) => {
    //         info!("Cannot read SD card: {error:?}");
    //     }
    // };

//    let mut sector0 = [0u8; 512];
//    sdio.read(0, &mut sector0)
//        .await
//        .expect("Failed to read block 0");
//
//    // Bytes 510 and 511 must be 0x55, 0xAA on any valid MBR or FAT32 boot sector
//    info!(
//        "Block 0 signature: {:#04x} {:#04x}",
//        sector0[510], sector0[511]
//    );
//
//    // Check partition 1's starting LBA (bytes 454..458, little-endian)
//    let part1_lba = u32::from_le_bytes(sector0[454..458].try_into().unwrap());
//    let part1_type = sector0[450];
//    info!("Partition 1 type: {:#04x}, start LBA: {}", part1_type, part1_lba);

    // Construct our projection and camera
    let projection = Projection::new_2D(1.0);
    let camera     = Camera::new(0, 0, -50);
    
    // Setup a scene and add shapes
    let mut home_scene = Scene::new(RGB::BLACK, projection);
    home_scene.add(&mut ngon);
    home_scene.add(&mut triangle);
    home_scene.add(&mut long_triangle);
    home_scene.add(&mut quad);
    home_scene.add(&mut image);
    home_scene.add(&mut circle_image);
    home_scene.add(&mut text);
    home_scene.add(&mut fps_tracker);
    
    
    // Rotational data
    let angle = ANGLE_90 >> 3; // ~10 degrees
    let counter_angle = ANGLE_360 - (angle >> 2);
    let pivot = Coord2D::new(160, 120);
     
    // Game ticker for set FPS
    let fps = 30;
    let mut ticks = Ticker::every(Duration::from_hz(fps));
    
    // Used for measuring FPS
    let mut timer = Instant::now();
    let mut cur_frames = 0;

    // Main loop
    loop {
        loop { // Home menu
            // Input update
            a_but.update();
            b_but.update();
            
            if a_but.is_pressed() {
                circle_image.rotate_around(pivot, counter_angle);
                circle_image.rotate_by(angle);
            }
            
            if b_but.is_pressed() {
                triangle.set_colour(crimson, RGB::WHITE);
            }
            else {
                triangle.set_colour(RGB::WHITE, crimson);
            }

            triangle.rotate_by(angle);

            lt_moving_coord.x = (lt_moving_coord.x + 5) % 300;
            long_triangle.move_vertex_to(1, lt_moving_coord);
            
            renderer.draw_scene(&mut home_scene, &camera).await;
            
            cur_frames += 1;
            if timer.elapsed().as_millis() >= 1000 {
                text_set!(fps_tracker, "FPS: {}", cur_frames);
                cur_frames = 0;
                timer = Instant::now();
            }

            ticks.next().await;
            // embassy_futures::yield_now().await;
        }
        
//        loop { // Background BIOS
//            
//        }
    
        // Home button pressed signal received, returning to start of loop.
    }

    // for inspiration have a look at the examples at https://github.com/esp-rs/esp-hal/tree/esp-hal-v1.2.2/examples
}
