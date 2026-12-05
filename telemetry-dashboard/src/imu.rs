use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bluer::{Adapter, AdapterEvent, Device, Uuid, gatt::remote::Characteristic};
use futures_util::StreamExt;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    sync::watch,
    time::sleep,
};
use tokio_serial::SerialPortBuilderExt;

const SERVICE_UUID: Uuid = Uuid::from_u128(0x1234567812345678123456789abcdef0);
const CHARACTERISTIC_UUID: Uuid = Uuid::from_u128(0x1234567812345678123456789abcdef1);
const BLE_RELAY_NAME: &str = "Quadcopter_IMU";
const BLE_PACKET_LEN: usize = 12;
const SERIAL_BAUD_RATE: u32 = 115_200;
const SERIAL_RETRY_DELAY: Duration = Duration::from_secs(2);
const BLE_CONNECT_DELAY: Duration = Duration::from_secs(2);
const QUATERNION_SCALE: f64 = 10_000.0;

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ImuTelemetry {
    pub connected: bool,
    pub roll_deg: Option<f64>,
    pub pitch_deg: Option<f64>,
    pub yaw_deg: Option<f64>,
    pub sys_cal: Option<u8>,
    pub gyr_cal: Option<u8>,
    pub acc_cal: Option<u8>,
    pub mag_cal: Option<u8>,
    pub received_at_ms: Option<u128>,
}

impl ImuTelemetry {
    fn from_quaternion(w: f64, x: f64, y: f64, z: f64, calibration: [u8; 4]) -> Option<Self> {
        let norm = (w * w + x * x + y * y + z * z).sqrt();
        if !norm.is_finite() || norm == 0.0 {
            return None;
        }

        let (w, x, y, z) = (w / norm, x / norm, y / norm, z / norm);
        let roll = (2.0 * (w * x + y * z)).atan2(1.0 - 2.0 * (x * x + y * y));
        let pitch_sine = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0);
        let pitch = pitch_sine.asin();
        let yaw = (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (y * y + z * z));

        Some(Self {
            connected: true,
            roll_deg: Some(roll.to_degrees()),
            pitch_deg: Some(pitch.to_degrees()),
            yaw_deg: Some(yaw.to_degrees()),
            sys_cal: Some(calibration[0]),
            gyr_cal: Some(calibration[1]),
            acc_cal: Some(calibration[2]),
            mag_cal: Some(calibration[3]),
            received_at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|duration| duration.as_millis()),
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ImuSample {
    pub w_x1e4: i16,
    pub x_x1e4: i16,
    pub y_x1e4: i16,
    pub z_x1e4: i16,
    pub sys_cal: u8,
    pub gyr_cal: u8,
    pub acc_cal: u8,
    pub mag_cal: u8,
}

impl ImuSample {
    pub(crate) fn into_telemetry(self) -> Option<ImuTelemetry> {
        ImuTelemetry::from_quaternion(
            self.w_x1e4 as f64 / QUATERNION_SCALE,
            self.x_x1e4 as f64 / QUATERNION_SCALE,
            self.y_x1e4 as f64 / QUATERNION_SCALE,
            self.z_x1e4 as f64 / QUATERNION_SCALE,
            [self.sys_cal, self.gyr_cal, self.acc_cal, self.mag_cal],
        )
    }
}

fn parse_serial_line(line: &str) -> Option<ImuTelemetry> {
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

    sample.into_telemetry()
}

fn parse_ble_packet(packet: &[u8]) -> Option<ImuTelemetry> {
    if packet.len() != BLE_PACKET_LEN {
        return None;
    }

    let quaternion: [i16; 4] = std::array::from_fn(|index| {
        let offset = index * 2;
        i16::from_le_bytes([packet[offset], packet[offset + 1]])
    });
    ImuSample {
        w_x1e4: quaternion[0],
        x_x1e4: quaternion[1],
        y_x1e4: quaternion[2],
        z_x1e4: quaternion[3],
        sys_cal: packet[8],
        gyr_cal: packet[9],
        acc_cal: packet[10],
        mag_cal: packet[11],
    }
    .into_telemetry()
}

pub async fn run_imu_serial_client(telemetry_tx: watch::Sender<ImuTelemetry>, serial_port: String) {
    loop {
        tracing::info!("Connecting to IMU serial port {serial_port} at {SERIAL_BAUD_RATE} baud");

        match connect_and_read(&serial_port, &telemetry_tx).await {
            Ok(()) => tracing::warn!("IMU serial connection closed"),
            Err(error) => tracing::warn!("IMU serial client error: {error}"),
        }

        telemetry_tx.send_replace(ImuTelemetry::default());
        tracing::info!("Retrying IMU serial connection in 2 seconds");
        sleep(SERIAL_RETRY_DELAY).await;
    }
}

pub async fn run_imu_bluetooth_client(telemetry_tx: watch::Sender<ImuTelemetry>) {
    loop {
        tracing::info!("Discovering BLE IMU service {SERVICE_UUID}");

        match connect_and_read_bluetooth(&telemetry_tx).await {
            Ok(()) => tracing::warn!("BLE IMU notification stream closed"),
            Err(error) => tracing::warn!("BLE IMU client error: {error}"),
        }

        telemetry_tx.send_replace(ImuTelemetry::default());
        tracing::info!("Retrying BLE IMU connection in 2 seconds");
        sleep(SERIAL_RETRY_DELAY).await;
    }
}

async fn find_imu_characteristic(
    adapter: &Adapter,
) -> Result<(Device, Characteristic), Box<dyn std::error::Error + Send + Sync>> {
    let mut discovery = Box::pin(adapter.discover_devices().await?);

    while let Some(event) = discovery.next().await {
        let AdapterEvent::DeviceAdded(address) = event else {
            continue;
        };
        let device = adapter.device(address)?;
        let uuids = device.uuids().await?.unwrap_or_default();
        let name = device.name().await?;
        if !uuids.contains(&SERVICE_UUID) && name.as_deref() != Some(BLE_RELAY_NAME) {
            continue;
        }

        tracing::info!(
            "Found BLE IMU at {} (advertised name: {})",
            device.address(),
            name.as_deref().unwrap_or("unknown")
        );

        sleep(BLE_CONNECT_DELAY).await;
        if !device.is_services_resolved().await? {
            tracing::info!("Connecting to BLE IMU and resolving GATT services");
            device.connect().await?;
        }

        tracing::info!("Connected to BLE IMU; resolving GATT services");
        let services = match device.services().await {
            Ok(services) => services,
            Err(error) => {
                match device.is_connected().await {
                    Ok(true) => {
                        if let Err(disconnect_error) = device.disconnect().await {
                            tracing::warn!(
                                "Could not disconnect from BLE IMU after service discovery \
                                 failed: {disconnect_error}"
                            );
                        }
                    }
                    Ok(false) => {}
                    Err(state_error) => {
                        tracing::warn!(
                            "Could not check BLE IMU connection after service discovery failed: \
                             {state_error}"
                        );
                    }
                }
                return Err(error.into());
            }
        };

        for service in services {
            if service.uuid().await? != SERVICE_UUID {
                continue;
            }

            for characteristic in service.characteristics().await? {
                if characteristic.uuid().await? == CHARACTERISTIC_UUID {
                    return Ok((device, characteristic));
                }
            }
        }

        return Err(std::io::Error::other(
            "BLE IMU service does not provide the telemetry characteristic",
        )
        .into());
    }

    Err(std::io::Error::other("BLE device discovery ended").into())
}

async fn connect_and_read_bluetooth(
    telemetry_tx: &watch::Sender<ImuTelemetry>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let session = bluer::Session::new().await?;
    let adapter = session.default_adapter().await?;
    adapter.set_powered(true).await?;

    let (_device, characteristic) = find_imu_characteristic(&adapter).await?;
    let notifications = characteristic.notify_io().await?;
    tracing::info!("Subscribed to BLE IMU notifications");

    loop {
        let packet = notifications.recv().await?;
        if packet.is_empty() {
            break;
        }

        if let Some(telemetry) = parse_ble_packet(&packet) {
            telemetry_tx.send_replace(telemetry);
        } else {
            tracing::debug!("Ignoring malformed BLE IMU packet: {packet:02x?}");
        }
    }

    Ok(())
}

async fn connect_and_read(
    serial_port: &str,
    telemetry_tx: &watch::Sender<ImuTelemetry>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let serial = tokio_serial::new(serial_port, SERIAL_BAUD_RATE).open_native_async()?;
    let mut reader = BufReader::new(serial);
    let mut line = String::new();

    tracing::info!("Connected to IMU on {serial_port}");

    loop {
        line.clear();
        let bytes_read = reader.read_line(&mut line).await?;
        if bytes_read == 0 {
            break;
        }

        if let Some(telemetry) = parse_serial_line(&line) {
            telemetry_tx.send_replace(telemetry);
        } else {
            tracing::debug!("Ignoring non-telemetry IMU serial line: {}", line.trim());
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_state_has_no_imu_reading() {
        let telemetry = ImuTelemetry::default();

        assert!(!telemetry.connected);
        assert_eq!(telemetry.roll_deg, None);
        assert_eq!(telemetry.pitch_deg, None);
        assert_eq!(telemetry.yaw_deg, None);
        assert_eq!(telemetry.sys_cal, None);
        assert_eq!(telemetry.gyr_cal, None);
        assert_eq!(telemetry.acc_cal, None);
        assert_eq!(telemetry.mag_cal, None);
        assert_eq!(telemetry.received_at_ms, None);
    }

    #[test]
    fn identity_quaternion_produces_zero_angles() {
        let telemetry = parse_serial_line("10000,0,0,0,3,2,1,0").unwrap();

        assert!(telemetry.connected);
        assert_eq!(telemetry.roll_deg, Some(0.0));
        assert_eq!(telemetry.pitch_deg, Some(0.0));
        assert_eq!(telemetry.yaw_deg, Some(0.0));
        assert_eq!(telemetry.sys_cal, Some(3));
        assert_eq!(telemetry.gyr_cal, Some(2));
        assert_eq!(telemetry.acc_cal, Some(1));
        assert_eq!(telemetry.mag_cal, Some(0));
        assert!(telemetry.received_at_ms.is_some());
    }

    #[test]
    fn quarter_turn_about_yaw_is_converted_to_degrees() {
        let telemetry = parse_serial_line("7071,0,0,7071,3,3,3,3").unwrap();

        assert!((telemetry.yaw_deg.unwrap() - 90.0).abs() < 0.01);
        assert!(telemetry.roll_deg.unwrap().abs() < 0.01);
        assert!(telemetry.pitch_deg.unwrap().abs() < 0.01);
    }

    #[test]
    fn non_telemetry_serial_lines_are_ignored() {
        assert!(parse_serial_line("w_x1e4,x_x1e4,y_x1e4,z_x1e4").is_none());
        assert!(parse_serial_line("0,0,0,0,3,3,3,3").is_none());
        assert!(parse_serial_line("10000,0,0,0,3,3,3").is_none());
    }

    #[test]
    fn ble_packet_decodes_little_endian_quaternion_and_calibration() {
        let telemetry = parse_ble_packet(&[0x10, 0x27, 0, 0, 0, 0, 0, 0, 3, 2, 1, 0]).unwrap();

        assert_eq!(telemetry.roll_deg, Some(0.0));
        assert_eq!(telemetry.pitch_deg, Some(0.0));
        assert_eq!(telemetry.yaw_deg, Some(0.0));
        assert_eq!(telemetry.sys_cal, Some(3));
        assert_eq!(telemetry.gyr_cal, Some(2));
        assert_eq!(telemetry.acc_cal, Some(1));
        assert_eq!(telemetry.mag_cal, Some(0));
    }

    #[test]
    fn ble_packet_converts_quarter_turn_about_yaw() {
        let telemetry =
            parse_ble_packet(&[0x9f, 0x1b, 0, 0, 0, 0, 0x9f, 0x1b, 3, 3, 3, 3]).unwrap();

        assert!((telemetry.yaw_deg.unwrap() - 90.0).abs() < 0.02);
        assert!(telemetry.roll_deg.unwrap().abs() < 0.02);
        assert!(telemetry.pitch_deg.unwrap().abs() < 0.02);
    }

    #[test]
    fn malformed_ble_packets_are_ignored() {
        assert!(parse_ble_packet(&[0; BLE_PACKET_LEN - 1]).is_none());
        assert!(parse_ble_packet(&[0; BLE_PACKET_LEN + 1]).is_none());
        assert!(parse_ble_packet(&[0; BLE_PACKET_LEN]).is_none());
    }
}
