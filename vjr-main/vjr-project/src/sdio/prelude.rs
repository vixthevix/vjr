// use core::error::Error;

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

use embedded_io_async::{
    Read, Write, Seek,
    SeekFrom::{
        Start, End,
    }
};

use embassy_time::Delay;

use sdio::{
    DefaultBlockDevice,
    Addressable,
    MmcBus,
    MmcError,
    sd::Card,
};

use aligned::Aligned;
use block_device_driver::BlockDevice;
use block_device_adapters::BufStream;
use embedded_fatfs::{
    Error,
    FileSystem, 
    FsOptions, 
    Dir,
    NullTimeProvider,
    LossyOemCpConverter,
};

use crate::AssetArena;

/*
Container struct for SDIO pinout
*/
pub struct SdioPinout<'a> {
    pub cmd   : esp_hal::peripherals::GPIO15<'a>,
    pub clk   : esp_hal::peripherals::GPIO14<'a>,
    pub det   : esp_hal::peripherals::GPIO34<'a>,
    pub dat0  : esp_hal::peripherals::GPIO2 <'a>,
}

// Macro for initialising a SdioPinout from peripheral pins.
#[macro_export]
macro_rules! sdio_pinout_new {
    ($p:expr) => {
        SdioPinout {
            cmd   : $p.GPIO15,
            clk   : $p.GPIO14,
            det   : $p.GPIO34,
            dat0  : $p.GPIO2 ,
        }
    };
}
    
async fn read_sector0<'a>(raw_reader: &mut DefaultBlockDevice<Card, Slot<'a, 1, Async>, Delay>, buffer: &mut [u8; 512]) -> Result<(), MmcError> {
    // SDIO DMA requires 4-byte words and 4-divisible addresses, so we Align this buffer
    let mut aligned_buffer = [Aligned([0u8; 512])];
    raw_reader.read(0, &mut aligned_buffer).await?;
    // Copy this over to our output buffer. For future, copy directly into an Aligned output
    // buffer.
    buffer.copy_from_slice(&*aligned_buffer[0]);
    Ok(())
}

// Struct for defining an SD card Partition, after the MBR
// Implements BlockDevice to be transformed into a BufStream, then FileSystem
struct Partition<B> {
    block_device: B,
    offset: u32,
}

impl<B: BlockDevice<512>> BlockDevice<512> for Partition<B> {
    type Error = B::Error;
    type Align = B::Align;

    // Required methods
    async fn read(
        &mut self,
        block_address: u32,
        data: &mut [Aligned<Self::Align, [u8; 512]>],
    ) -> Result<(), Self::Error> {
        self.block_device.read(block_address + self.offset, data).await?;
        Ok(())
    }
    
    async fn write(
        &mut self,
        block_address: u32,
        data: &[Aligned<Self::Align, [u8; 512]>],
    ) -> Result<(), Self::Error> {
        self.block_device.write(block_address + self.offset, data).await?;
        Ok(())
    }
    
    async fn size(&mut self) -> Result<u64, Self::Error> {
        let size = self.block_device.size().await?;
        // We don't want the size of the MBR to be included, so we subtract it while clamping to
        // u64::MAX
        Ok(size.saturating_sub(u64::from(self.offset) * 512))
    }
}

// pub type SdioInterface = DefaultBlockDevice<T: Addressable, B: MmcBus, D: DelayNs>;
// pub type SdioInterface<T, B, D> = DefaultBlockDevice<T, B, D>;

type SdioBlockDevice<'a>  = DefaultBlockDevice<Card, Slot<'a, 1, Async>, Delay>;
type SdioStream<'a>       = BufStream<Partition<SdioBlockDevice<'a>>, 512>;
type SdioInterface<'a>    = FileSystem<SdioStream<'a>, NullTimeProvider, LossyOemCpConverter>;
type SdioFile<'file, 'hw> = embedded_fatfs::File<'file, SdioStream<'hw>, NullTimeProvider, LossyOemCpConverter>;

pub struct Sdio<'a> {
    interface: SdioInterface<'a>, 
}

impl<'a> Sdio<'a> {
    pub async fn new(pinout: SdioPinout<'a>, controller: &'a SdHostController<'_>) -> Result<Self, &'static str> {
        // Use the controller to create a Slot, a configuration for SDIO that is generic.
        let slot = controller.slot(SlotConfig::default()).unwrap()
            .with_cmd(pinout.cmd)
            .with_clk(pinout.clk)
            // .with_card_detect(pinout.det)
            .with_data0(pinout.dat0)
            .into_async();
        
        embassy_time::Timer::after_millis(250).await;
        // info!("card present: {}", slot.is_card_present());
        // For the block device, use embassy's Delay and 25 MHz Default bus speed
        let mut block_device = DefaultBlockDevice::new(slot, Delay, 25_000_000).await.expect("Could not initialise block device"); 
        
        // Validate the block device for FAT32 correctness
        // Sector 0 (also called Master Boot Record or MBR) holds the init of the filesystem.
        let mut sector0 = [0u8; 512];
        read_sector0(&mut block_device, &mut sector0).await.expect("Could not read MBR");
        
        // Signature check
        if sector0[510] != 0x55 || sector0[511] != 0xaa {
            return Err("FAT32 signature not present");
        }

        // Partition type and before-first-sector count
        let partition_type = sector0[450];

        // FAT SD cards are expected to have an MBR. We will support FAT12 -> FAT32
        let partition_diff = match partition_type {
            0x01 | 0x04 | 0x06 | 0x0b | 0x0c | 0x0e => u32::from_le_bytes(sector0[454..458].try_into().unwrap()),
            _ => 0,
        };
         
        // Build a Partition to create a FileSystem
        let partition = Partition {
            block_device,
            offset: partition_diff,
        };
        let stream: BufStream<_, 512> = BufStream::new(partition);
        let fs = FileSystem::new(stream, FsOptions::new()).await.expect("Could not mount file system on SD card");
        
        Ok(
            Self {
                interface: fs,
            }
        )
    }

    pub async fn open_file(&self, filename: &str) -> Result<File<'_, 'a>, &'static str> {
        // Open an embeddedfs file as the interface
        let interface = self.interface.root_dir().open_file(filename).await.expect("Could not open file");

        // Store the name, limiting to 64 characters
        let mut name = [0u8; 64];
        let name_len = filename.len().min(name.len()); 
        name[..name_len].copy_from_slice(&filename.as_bytes()[..name_len]);

        Ok(
            File {
                interface,
                name,
                name_len: name_len as u8,
            }
        )
    }

    pub async fn create_file(&self, filename: &str) -> Result<File<'_, 'a>, &'static str> {
        // Create a new file with this name
        let interface = self.interface.root_dir().create_file(filename).await.expect("Could not create file");
        
        // Store the name, limiting to 64 characters
        let mut name = [0u8; 64];
        let name_len = filename.len().min(name.len()); 
        name[..name_len].copy_from_slice(&filename.as_bytes()[..name_len]);

        Ok(
            File {
                interface,
                name,
                name_len: name_len as u8,
            }
        )
    }

    // Debug command for printing to terminal output
    pub async fn ls(&mut self) -> Result<(), &'static str> {
        let root = self.interface.root_dir();
        let mut iter = root.iter();
        while let Some(r) = iter.next().await {
            let e = r.expect("Could not read current ls iterator value");
            info!("{} ({} bytes)", str::from_utf8(e.short_file_name_as_bytes()).expect("Could not read file name"), e.len());
        }
        
        Ok(())
    }

}

#[derive(Copy, Clone, PartialEq)]
pub enum WriteMode {
    Overwrite,
    Append,
}

// Custom file abstraction for more direct file IO
pub struct File<'file, 'hw> {
    interface: SdioFile<'file, 'hw>,
    name: [u8; 64],
    name_len: u8,
}

impl<'file, 'hw> File<'file, 'hw> {
    pub fn name(&self) -> &[u8] {
        &self.name[..self.name_len as usize]
    }

    pub async fn read(&mut self, buffer: &mut [u8]) -> Result<usize, &'static str> {
        // Set reading to be done from start of file
        self.interface.seek(Start(0)).await.expect("Failed to seek file");
        
        // Begin reading the file into the buffer, up to the size of the buffer
        let mut total = 0;
        while total < buffer.len() {
            match self.interface.read(&mut buffer[total..]).await {
                Ok(0) => break,
                Ok(n) => total += n,
                Err(error) => return Err("Failed to read file"),
            }
        }
        
        // Return total bytes read
        Ok(total)
    }
    
    pub async fn write(&mut self, buffer: &[u8], mode: WriteMode) -> Result<usize, &'static str> {
        // Set Seek based on mode
        match mode {
            WriteMode::Overwrite => { self.interface.seek(Start(0)).await.expect("Failed to seek file"); },
            WriteMode::Append    => { self.interface.seek(End(0))  .await.expect("Failed to seek file"); },
        }
        
        let mut total = 0;
        while total < buffer.len() {
            match self.interface.write(&buffer[total..]).await {
                Ok(0) => break,
                Ok(n) => total += n,
                Err(error) => return Err("Failed to read file"),
            }
        }
        
        // If writing less data than before, remove it by truncation.
        if mode == WriteMode::Overwrite {
            self.interface.truncate().await.expect("Failed to truncate file");
        }
        
        // Flush to clear 512 byte cache
        self.interface.flush().await.expect("Failed to flush file");

        // Return total bytes read
        Ok(total)
    }

    pub async fn read_to_arena<'a>(&mut self, arena: *mut AssetArena<'a>) -> Result<&'a mut [u8], &'static str> {
        let mut arena = unsafe { &mut *arena };

        // Get the file size first
        let size = self.interface.seek(End(0)).await.expect("Could not read file size") as usize;

        // Use this to get an area out of the arena
        let mut buffer = arena.alloc(size).ok_or("Not enough space in AssetArena")?;
        
        // Read into this buffer
        self.read(buffer).await?;

        // Return the buffer
        Ok(buffer)
    }
}
