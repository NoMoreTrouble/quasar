//! Minimal polling driver for the Goodix GT911 capacitive touch controller.
//!
//! On the VIEWE board the GT911 sits on I²C (SDA 19, SCL 20) with neither its
//! reset nor its interrupt line under firmware control, so its address
//! (0x5D or 0x14) depends on the power-up state: both are probed. Without INT
//! the status register is polled.

use std::time::Duration;

use anyhow::{Result, anyhow};
use esp_idf_svc::hal::delay::TickType;
use esp_idf_svc::hal::i2c::I2cDriver;

const ADDRESSES: [u8; 2] = [0x5D, 0x14];
const REG_PRODUCT_ID: u16 = 0x8140;
const REG_STATUS: u16 = 0x814E;
const REG_POINT1: u16 = 0x8150;
/// Bit 7 of the status register: a new sample is ready.
const STATUS_READY: u8 = 0x80;

pub struct Gt911<'d> {
    i2c: I2cDriver<'d>,
    addr: u8,
    timeout: u32,
}

impl<'d> Gt911<'d> {
    /// Probes both addresses and checks the product id ("911").
    pub fn probe(i2c: I2cDriver<'d>) -> Result<Self> {
        let timeout = TickType::from(Duration::from_millis(20)).ticks();
        let mut dev = Self {
            i2c,
            addr: 0,
            timeout,
        };
        for addr in ADDRESSES {
            dev.addr = addr;
            let mut id = [0u8; 4];
            if dev.read(REG_PRODUCT_ID, &mut id).is_ok() && id.starts_with(b"911") {
                log::info!("GT911 found at 0x{addr:02X}");
                return Ok(dev);
            }
        }
        Err(anyhow!("no GT911 answered at 0x5D or 0x14"))
    }

    /// Reads the latest sample: `None` when the controller has nothing new,
    /// `Some(None)` when the panel was released, `Some(Some((x, y)))` for the
    /// first touch point.
    pub fn poll(&mut self) -> Result<Option<Option<(u16, u16)>>> {
        let mut status = [0u8; 1];
        self.read(REG_STATUS, &mut status)?;
        let [status] = status;
        if status & STATUS_READY == 0 {
            return Ok(None);
        }
        let points = status & 0x0F;
        let point = if points > 0 {
            let mut p = [0u8; 4];
            self.read(REG_POINT1, &mut p)?;
            let [xl, xh, yl, yh] = p;
            Some((u16::from_le_bytes([xl, xh]), u16::from_le_bytes([yl, yh])))
        } else {
            None
        };
        // Acknowledge the sample so the controller produces the next one.
        let [rh, rl] = REG_STATUS.to_be_bytes();
        self.i2c.write(self.addr, &[rh, rl, 0], self.timeout)?;
        Ok(Some(point))
    }

    fn read(&mut self, reg: u16, buf: &mut [u8]) -> Result<()> {
        self.i2c
            .write_read(self.addr, &reg.to_be_bytes(), buf, self.timeout)
            .map_err(|e| anyhow!("GT911 i2c: {e}"))
    }
}
