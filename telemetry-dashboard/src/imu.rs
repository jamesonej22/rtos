use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::{
    io::{AsyncBufReadExt, BufReader},
    sync::watch,
    time::sleep,
};
use tokio_serial::SerialPortBuilderExt;

const SERIAL_BAUD_RATE: u32 = 115_200;
const SERIAL_RETRY_DELAY: Duration = Duration::from_secs(2);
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

fn parse_serial_line(line: &str) -> Option<ImuTelemetry> {
    let mut fields = line.trim().split(',');
    let w = fields.next()?.parse::<i32>().ok()? as f64 / QUATERNION_SCALE;
    let x = fields.next()?.parse::<i32>().ok()? as f64 / QUATERNION_SCALE;
    let y = fields.next()?.parse::<i32>().ok()? as f64 / QUATERNION_SCALE;
    let z = fields.next()?.parse::<i32>().ok()? as f64 / QUATERNION_SCALE;

    let calibration = [
        fields.next()?.parse::<u8>().ok()?,
        fields.next()?.parse::<u8>().ok()?,
        fields.next()?.parse::<u8>().ok()?,
        fields.next()?.parse::<u8>().ok()?,
    ];

    if fields.next().is_some() {
        return None;
    }

    ImuTelemetry::from_quaternion(w, x, y, z, calibration)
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
}
