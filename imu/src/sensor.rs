use arduino_hal::i2c::Direction;
use bno055::{BNO055OperationMode, Bno055};
use embassy_time::{Duration, Ticker};

use crate::telemetry::{CHANNEL, SensorMessage, Telemetry};

pub type Bno055Driver = Bno055<arduino_hal::I2c>;

pub struct InitializedSensor {
    pub address: u8,
    pub driver: Bno055Driver,
}

pub enum SensorInitError {
    Probe {
        address: u8,
        error: arduino_hal::i2c::Error,
    },
    NoDevice,
    Bno055(bno055::Error<arduino_hal::i2c::Error>),
}

pub fn initialize(
    mut i2c: arduino_hal::I2c,
    delay: &mut arduino_hal::Delay,
) -> Result<InitializedSensor, SensorInitError> {
    let found_29 =
        i2c.ping_device(0x29, Direction::Write)
            .map_err(|error| SensorInitError::Probe {
                address: 0x29,
                error,
            })?;
    let found_28 =
        i2c.ping_device(0x28, Direction::Write)
            .map_err(|error| SensorInitError::Probe {
                address: 0x28,
                error,
            })?;

    let address = match (found_29, found_28) {
        (true, _) => 0x29,
        (false, true) => 0x28,
        (false, false) => return Err(SensorInitError::NoDevice),
    };
    let mut driver = if address == 0x28 {
        Bno055::new(i2c).with_alternative_address()
    } else {
        Bno055::new(i2c)
    };

    driver.init(delay).map_err(SensorInitError::Bno055)?;
    driver
        .set_mode(BNO055OperationMode::NDOF, delay)
        .map_err(SensorInitError::Bno055)?;

    Ok(InitializedSensor { address, driver })
}

#[embassy_executor::task]
pub async fn sensor_task(mut driver: Bno055Driver) -> ! {
    let mut ticker = Ticker::every(Duration::from_millis(250));

    loop {
        let message = match driver.quaternion() {
            Ok(quaternion) => match driver.get_calibration_status() {
                Ok(calibration) => SensorMessage::Sample(Telemetry {
                    w_x1e4: (quaternion.s * 10_000.0) as i16,
                    x_x1e4: (quaternion.v.x * 10_000.0) as i16,
                    y_x1e4: (quaternion.v.y * 10_000.0) as i16,
                    z_x1e4: (quaternion.v.z * 10_000.0) as i16,
                    sys_cal: calibration.sys,
                    gyr_cal: calibration.gyr,
                    acc_cal: calibration.acc,
                    mag_cal: calibration.mag,
                }),
                Err(_) => SensorMessage::ReadError,
            },
            Err(_) => SensorMessage::ReadError,
        };

        CHANNEL.send(message).await;
        ticker.next().await;
    }
}
