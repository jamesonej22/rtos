use std::time::Duration;

use bluer::{
    Uuid,
    adv::Advertisement,
    gatt::{
        CharacteristicWriter,
        local::{
            Application, Characteristic, CharacteristicControlEvent, CharacteristicNotify,
            CharacteristicNotifyMethod, Service, characteristic_control, service_control,
        },
    },
};
use futures::{StreamExt, pin_mut};
use serde::Serialize;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    sync::watch,
    time::sleep,
};
use tokio_serial::SerialPortBuilderExt;

const DEFAULT_SERIAL_PORT: &str = "/dev/ttyACM0";
const BAUD_RATE: u32 = 115_200;
const SERIAL_RETRY_DELAY: Duration = Duration::from_secs(2);
const SERVICE_UUID: Uuid = Uuid::from_u128(0x1234567812345678123456789abcdef0);
const CHARACTERISTIC_UUID: Uuid = Uuid::from_u128(0x1234567812345678123456789abcdef1);
const TELEMETRY_PACKET_LEN: usize = 12;

#[derive(Debug, Clone, Copy, Serialize)]
struct ImuSample {
    w_x1e4: i16,
    x_x1e4: i16,
    y_x1e4: i16,
    z_x1e4: i16,
    sys_cal: u8,
    gyr_cal: u8,
    acc_cal: u8,
    mag_cal: u8,
}

fn parse_serial_line(line: &str) -> Option<ImuSample> {
    let mut fields = line.trim().split(',');
    let sample = ImuSample {
        w_x1e4: fields.next()?.parse().ok()?,
        x_x1e4: fields.next()?.parse().ok()?,
        y_x1e4: fields.next()?.parse().ok()?,
        z_x1e4: fields.next()?.parse().ok()?,
        sys_cal: fields.next()?.parse().ok()?,
        gyr_cal: fields.next()?.parse().ok()?,
        acc_cal: fields.next()?.parse().ok()?,
        mag_cal: fields.next()?.parse().ok()?,
    };

    if fields.next().is_some() {
        return None;
    }

    Some(sample)
}

fn encode_ble_packet(sample: ImuSample) -> [u8; TELEMETRY_PACKET_LEN] {
    let mut packet = [0; TELEMETRY_PACKET_LEN];
    for (index, value) in [sample.w_x1e4, sample.x_x1e4, sample.y_x1e4, sample.z_x1e4]
        .into_iter()
        .enumerate()
    {
        packet[index * 2..index * 2 + 2].copy_from_slice(&value.to_le_bytes());
    }
    packet[8..].copy_from_slice(&[
        sample.sys_cal,
        sample.gyr_cal,
        sample.acc_cal,
        sample.mag_cal,
    ]);

    packet
}

async fn run_serial_reader(
    telemetry_tx: watch::Sender<Option<ImuSample>>,
    serial_port: String,
) -> ! {
    loop {
        match tokio_serial::new(&serial_port, BAUD_RATE).open_native_async() {
            Ok(serial) => {
                println!("Connected to Arduino on {serial_port}");
                let mut reader = BufReader::new(serial);
                let mut line = String::new();

                loop {
                    line.clear();
                    match reader.read_line(&mut line).await {
                        Ok(0) => {
                            eprintln!("Arduino serial disconnected; reconnecting.");
                            break;
                        }
                        Ok(_) => {
                            if let Some(sample) = parse_serial_line(&line) {
                                telemetry_tx.send_replace(Some(sample));
                            }
                        }
                        Err(error) => {
                            eprintln!("Arduino serial read failed: {error}; reconnecting.");
                            break;
                        }
                    }
                }
            }
            Err(error) => {
                eprintln!("Unable to open {serial_port}: {error}");
            }
        }

        telemetry_tx.send_replace(None);
        sleep(SERIAL_RETRY_DELAY).await;
    }
}

async fn run_wifi_relay(
    mut telemetry_rx: watch::Receiver<Option<ImuSample>>,
    host_url: String,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()?;
    println!("Sending IMU telemetry to {host_url}");

    loop {
        if telemetry_rx.changed().await.is_err() {
            break;
        }
        let Some(sample) = *telemetry_rx.borrow_and_update() else {
            continue;
        };

        match client.post(&host_url).json(&sample).send().await {
            Ok(response) if response.status().is_success() => {}
            Ok(response) => {
                eprintln!("Dashboard rejected IMU sample: HTTP {}", response.status());
            }
            Err(error) => {
                eprintln!("Unable to send IMU sample to dashboard: {error}");
            }
        }
    }

    Ok(())
}

async fn send_ble_packet(
    writer: &mut Option<CharacteristicWriter>,
    packet: [u8; TELEMETRY_PACKET_LEN],
) {
    if let Some(notifier) = writer.as_mut() {
        match notifier.send(&packet).await {
            Ok(()) => {}
            Err(error) => {
                eprintln!("BLE notification failed: {error}");
                *writer = None;
            }
        }
    }
}

async fn run_bluetooth_relay(
    mut telemetry_rx: watch::Receiver<Option<ImuSample>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let session = bluer::Session::new().await?;
    let adapter = session.default_adapter().await?;
    adapter.set_powered(true).await?;

    println!("Bluetooth adapter: {}", adapter.name());
    let advertisement = Advertisement {
        service_uuids: vec![SERVICE_UUID].into_iter().collect(),
        discoverable: Some(true),
        local_name: Some("Quadcopter_IMU".to_string()),
        ..Default::default()
    };
    let _advertisement_handle = adapter.advertise(advertisement).await?;

    let (service_control, service_handle) = service_control();
    let (characteristic_events, characteristic_handle) = characteristic_control();
    let application = Application {
        services: vec![Service {
            uuid: SERVICE_UUID,
            primary: true,
            characteristics: vec![Characteristic {
                uuid: CHARACTERISTIC_UUID,
                notify: Some(CharacteristicNotify {
                    notify: true,
                    method: CharacteristicNotifyMethod::Io,
                    ..Default::default()
                }),
                control_handle: characteristic_handle,
                ..Default::default()
            }],
            control_handle: service_handle,
            ..Default::default()
        }],
        ..Default::default()
    };
    let _application_handle = adapter.serve_gatt_application(application).await?;

    println!("BLE GATT service registered.");
    println!("GATT service handle: 0x{:x}", service_control.handle()?);
    println!("Waiting for a BLE client to subscribe...");

    let mut writer: Option<CharacteristicWriter> = None;
    pin_mut!(characteristic_events);

    loop {
        tokio::select! {
            changed = telemetry_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                if let Some(sample) = *telemetry_rx.borrow_and_update() {
                    send_ble_packet(&mut writer, encode_ble_packet(sample)).await;
                }
            }
            event = characteristic_events.next() => {
                match event {
                    Some(CharacteristicControlEvent::Notify(notifier)) => {
                        println!("BLE client subscribed to IMU telemetry.");
                        writer = Some(notifier);
                    }
                    Some(CharacteristicControlEvent::Write(_)) => {}
                    None => break,
                }
            }
        }
    }

    Ok(())
}

fn bluetooth_mode() -> Result<bool, std::io::Error> {
    let mut args = std::env::args().skip(1);
    let Some(argument) = args.next() else {
        return Ok(false);
    };

    if argument != "--bluetooth" || args.next().is_some() {
        return Err(std::io::Error::other("supported argument: --bluetooth"));
    }

    Ok(true)
}

fn configured_host_url() -> Result<String, Box<dyn std::error::Error>> {
    let host_url = std::env::var("IMU_HOST_URL").map_err(|_| {
        std::io::Error::other(
            "set IMU_HOST_URL to the dashboard's http://<host>:8080/api/imu address",
        )
    })?;
    let parsed_url = reqwest::Url::parse(&host_url)?;
    if parsed_url.scheme() != "http" {
        return Err(std::io::Error::other("IMU_HOST_URL must use http://").into());
    }

    Ok(host_url)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bluetooth = bluetooth_mode()?;
    let host_url = if bluetooth {
        None
    } else {
        Some(configured_host_url()?)
    };
    let serial_port =
        std::env::var("IMU_SERIAL_PORT").unwrap_or_else(|_| DEFAULT_SERIAL_PORT.to_owned());
    let (telemetry_tx, telemetry_rx) = watch::channel(None);

    tokio::spawn(run_serial_reader(telemetry_tx, serial_port));

    if let Some(host_url) = host_url {
        run_wifi_relay(telemetry_rx, host_url).await
    } else {
        run_bluetooth_relay(telemetry_rx).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_serial_sample_for_wifi_and_bluetooth_transports() {
        let sample = parse_serial_line("10000,0,-1,32767,3,2,1,0").unwrap();

        assert_eq!(
            encode_ble_packet(sample),
            [0x10, 0x27, 0, 0, 0xff, 0xff, 0xff, 0x7f, 3, 2, 1, 0]
        );
        assert_eq!(sample.w_x1e4, 10000);
        assert_eq!(sample.mag_cal, 0);
    }

    #[test]
    fn ignores_headers_and_malformed_serial_rows() {
        assert!(
            parse_serial_line("w_x1e4,x_x1e4,y_x1e4,z_x1e4,sys_cal,gyr_cal,acc_cal,mag_cal")
                .is_none()
        );
        assert!(parse_serial_line("10000,0,0,0,3,3,3").is_none());
        assert!(parse_serial_line("32768,0,0,0,3,3,3,3").is_none());
    }
}
