mod api;
mod gps;
mod imu;

use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

use gps::{GpsTelemetry, run_gpsd_client};
use imu::{ImuTelemetry, run_imu_bluetooth_client, run_imu_serial_client};

const DEFAULT_IMU_SERIAL_PORT: &str = "/dev/ttyACM0";

fn bluetooth_mode(mut args: impl Iterator<Item = String>) -> Result<bool, std::io::Error> {
    match (args.next(), args.next()) {
        (None, None) => Ok(false),
        (Some(argument), None) if argument == "--bluetooth" => Ok(true),
        _ => Err(std::io::Error::other("supported argument: --bluetooth")),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let bluetooth = bluetooth_mode(std::env::args().skip(1))?;

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let (gps_tx, gps_rx) = watch::channel(GpsTelemetry::default());
    let (imu_tx, imu_rx) = watch::channel(ImuTelemetry::default());

    tokio::spawn(async move {
        run_gpsd_client(gps_tx).await;
    });

    if bluetooth {
        let imu_task_tx = imu_tx.clone();
        tokio::spawn(async move {
            run_imu_bluetooth_client(imu_task_tx).await;
        });
    } else {
        let serial_port =
            std::env::var("IMU_SERIAL_PORT").unwrap_or_else(|_| DEFAULT_IMU_SERIAL_PORT.to_owned());
        let imu_task_tx = imu_tx.clone();
        tokio::spawn(async move {
            run_imu_serial_client(imu_task_tx, serial_port).await;
        });
    }

    api::run_api_server(gps_rx, imu_rx).await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_serial_mode() {
        assert!(!bluetooth_mode(std::iter::empty::<String>()).unwrap());
    }

    #[test]
    fn bluetooth_flag_selects_ble_mode() {
        assert!(bluetooth_mode(["--bluetooth".to_owned()].into_iter()).unwrap());
    }

    #[test]
    fn rejects_unsupported_arguments() {
        assert!(bluetooth_mode(["--other".to_owned()].into_iter()).is_err());
    }
}
