mod api;
mod gps;
mod imu;

use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

use gps::{GpsTelemetry, run_gpsd_client};
use imu::{ImuTelemetry, run_imu_bluetooth_client, run_imu_serial_client};

const DEFAULT_IMU_SERIAL_PORT: &str = "/dev/ttyACM0";

#[derive(Clone, Copy, PartialEq, Eq)]
enum ImuSource {
    Wifi,
    Bluetooth,
    Serial,
}

fn select_imu_source() -> Result<ImuSource, std::io::Error> {
    let mut args = std::env::args().skip(1);
    if let Some(argument) = args.next() {
        if argument != "--bluetooth" || args.next().is_some() {
            return Err(std::io::Error::other("supported argument: --bluetooth"));
        }

        return Ok(ImuSource::Bluetooth);
    }

    match std::env::var("IMU_SOURCE") {
        Ok(source) if source == "wifi" => Ok(ImuSource::Wifi),
        Ok(source) if source == "bluetooth" => Ok(ImuSource::Bluetooth),
        Ok(source) if source == "serial" => Ok(ImuSource::Serial),
        Ok(source) => Err(std::io::Error::other(format!(
            "unsupported IMU_SOURCE `{source}`; expected `wifi`, `bluetooth`, or `serial`"
        ))),
        Err(std::env::VarError::NotPresent) => Ok(ImuSource::Wifi),
        Err(error) => Err(std::io::Error::other(error)),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let imu_source = select_imu_source()?;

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

    match imu_source {
        ImuSource::Wifi => {}
        ImuSource::Bluetooth => {
            let imu_task_tx = imu_tx.clone();
            tokio::spawn(async move {
                run_imu_bluetooth_client(imu_task_tx).await;
            });
        }
        ImuSource::Serial => {
            let serial_port = std::env::var("IMU_SERIAL_PORT")
                .unwrap_or_else(|_| DEFAULT_IMU_SERIAL_PORT.to_owned());
            let imu_task_tx = imu_tx.clone();
            tokio::spawn(async move {
                run_imu_serial_client(imu_task_tx, serial_port).await;
            });
        }
    }

    api::run_api_server(gps_rx, imu_rx, imu_tx, imu_source == ImuSource::Wifi).await?;

    Ok(())
}
