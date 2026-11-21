mod api;
mod gps;
mod imu;

use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

use gps::{GpsTelemetry, run_gpsd_client};
use imu::{ImuTelemetry, run_imu_serial_client};

const DEFAULT_IMU_SERIAL_PORT: &str = "/dev/ttyACM0";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let (gps_tx, gps_rx) = watch::channel(GpsTelemetry::default());
    let (imu_tx, imu_rx) = watch::channel(ImuTelemetry::default());
    let imu_serial_port =
        std::env::var("IMU_SERIAL_PORT").unwrap_or_else(|_| DEFAULT_IMU_SERIAL_PORT.to_owned());

    tokio::spawn(async move {
        run_gpsd_client(gps_tx).await;
    });

    tokio::spawn(async move {
        run_imu_serial_client(imu_tx, imu_serial_port).await;
    });

    api::run_api_server(gps_rx, imu_rx).await?;

    Ok(())
}
