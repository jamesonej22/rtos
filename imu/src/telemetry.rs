use arduino_hal::{
    pac::USART0,
    port::{D0, D1, Pin, mode},
    prelude::*,
};
use embassy_sync::{
    blocking_mutex::raw::CriticalSectionRawMutex,
    channel::{Channel, Receiver},
};

pub type Serial = arduino_hal::Usart<USART0, Pin<mode::Input, D0>, Pin<mode::Output, D1>>;

#[derive(Clone, Copy)]
pub struct Telemetry {
    pub w_x1e4: i16,
    pub x_x1e4: i16,
    pub y_x1e4: i16,
    pub z_x1e4: i16,
    pub sys_cal: u8,
    pub gyr_cal: u8,
    pub acc_cal: u8,
    pub mag_cal: u8,
}

#[derive(Clone, Copy)]
pub enum SensorMessage {
    Sample(Telemetry),
    ReadError,
}

pub(crate) static CHANNEL: Channel<CriticalSectionRawMutex, SensorMessage, 1> = Channel::new();

#[embassy_executor::task]
pub async fn serial_task(mut serial: Serial) -> ! {
    ufmt::uwriteln!(
        &mut serial,
        "w_x1e4,x_x1e4,y_x1e4,z_x1e4,sys_cal,gyr_cal,acc_cal,mag_cal\r"
    )
    .unwrap_infallible();

    let receiver: Receiver<'static, CriticalSectionRawMutex, SensorMessage, 1> = CHANNEL.receiver();
    loop {
        match receiver.receive().await {
            SensorMessage::Sample(sample) => {
                ufmt::uwriteln!(
                    &mut serial,
                    "{},{},{},{},{},{},{},{}\r",
                    sample.w_x1e4,
                    sample.x_x1e4,
                    sample.y_x1e4,
                    sample.z_x1e4,
                    sample.sys_cal,
                    sample.gyr_cal,
                    sample.acc_cal,
                    sample.mag_cal
                )
                .unwrap_infallible();
            }
            SensorMessage::ReadError => {
                ufmt::uwriteln!(&mut serial, "BNO055 telemetry read failed\r").unwrap_infallible();
            }
        }
    }
}
