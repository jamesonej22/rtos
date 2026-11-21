#![no_std]
#![no_main]

use arduino_hal::prelude::*;
use embassy_executor::Spawner;
use imu::{
    sensor::{self, SensorInitError},
    telemetry,
};
use panic_halt as _;

const SERIAL_BAUD_RATE: u32 = 115_200;

fn report_bno_error<W>(serial: &mut W, error: bno055::Error<arduino_hal::i2c::Error>)
where
    W: ufmt::uWrite<Error = core::convert::Infallible>,
{
    match error {
        bno055::Error::I2c(error) => {
            ufmt::uwriteln!(serial, "BNO055 I2C error: {:?}\r", error).unwrap_infallible();
        }
        bno055::Error::InvalidChipId(id) => {
            ufmt::uwriteln!(serial, "Unexpected BNO055 chip ID: 0x{:02X}\r", id)
                .unwrap_infallible();
        }
        bno055::Error::InvalidMode => {
            ufmt::uwriteln!(serial, "BNO055 operation is invalid in the current mode\r")
                .unwrap_infallible();
        }
        bno055::Error::AccConfig(_) => {
            ufmt::uwriteln!(serial, "BNO055 accelerometer configuration error\r")
                .unwrap_infallible();
        }
    }
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let dp = arduino_hal::Peripherals::take().unwrap();
    let pins = arduino_hal::pins!(dp);
    let mut serial = arduino_hal::default_serial!(dp, pins, SERIAL_BAUD_RATE);
    let i2c = arduino_hal::I2c::new(
        dp.TWI,
        pins.a4.into_pull_up_input(),
        pins.a5.into_pull_up_input(),
        100_000,
    );
    let mut delay = arduino_hal::Delay::new();

    ufmt::uwriteln!(&mut serial, "Initializing BNO055...\r").unwrap_infallible();
    let sensor = match sensor::initialize(i2c, &mut delay) {
        Ok(sensor) => sensor,
        Err(error) => {
            match error {
                SensorInitError::Probe { address, error } => {
                    ufmt::uwriteln!(
                        &mut serial,
                        "I2C probe error at 0x{:02X}: {:?}\r",
                        address,
                        error
                    )
                    .unwrap_infallible();
                }
                SensorInitError::NoDevice => {
                    ufmt::uwriteln!(&mut serial, "No device ACKed at 0x29 or 0x28\r")
                        .unwrap_infallible();
                }
                SensorInitError::Bno055(error) => report_bno_error(&mut serial, error),
            }
            panic!("BNO055 initialization failed");
        }
    };

    ufmt::uwriteln!(
        &mut serial,
        "BNO055 ready at 0x{:02X}; starting Embassy tasks\r",
        sensor.address
    )
    .unwrap_infallible();

    imu::time::start(dp.TC1);
    spawner.spawn(sensor::sensor_task(sensor.driver).unwrap());
    spawner.spawn(telemetry::serial_task(serial).unwrap());
}
