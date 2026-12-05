use std::{
    convert::Infallible,
    net::{IpAddr, UdpSocket},
};

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    response::{
        Json,
        sse::{Event, KeepAlive, Sse},
    },
    routing::get,
};
use tokio::sync::watch;
use tower_http::services::ServeDir;

use crate::{
    gps::GpsTelemetry,
    imu::{ImuSample, ImuTelemetry},
};

fn default_route_ip() -> std::io::Result<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    // Connecting a UDP socket selects the system's default route without sending data.
    socket.connect("192.0.2.1:80")?;

    let ip = socket.local_addr()?.ip();
    if ip.is_unspecified() {
        return Err(std::io::Error::other(
            "default route did not select a local IP address",
        ));
    }

    Ok(ip)
}

#[derive(Clone)]
struct AppState {
    gps_telemetry: watch::Receiver<GpsTelemetry>,
    imu_telemetry: watch::Receiver<ImuTelemetry>,
    imu_telemetry_tx: watch::Sender<ImuTelemetry>,
    accept_wifi_imu: bool,
}

async fn get_gps(State(state): State<AppState>) -> Json<GpsTelemetry> {
    Json(state.gps_telemetry.borrow().clone())
}

async fn get_imu(State(state): State<AppState>) -> Json<ImuTelemetry> {
    Json(state.imu_telemetry.borrow().clone())
}

async fn post_imu(State(state): State<AppState>, Json(sample): Json<ImuSample>) -> StatusCode {
    if !state.accept_wifi_imu {
        return StatusCode::CONFLICT;
    }

    match sample.into_telemetry() {
        Some(telemetry) => {
            state.imu_telemetry_tx.send_replace(telemetry);
            StatusCode::NO_CONTENT
        }
        None => {
            tracing::warn!("Ignoring IMU sample with an invalid quaternion");
            StatusCode::BAD_REQUEST
        }
    }
}

async fn gps_stream(
    State(state): State<AppState>,
) -> Sse<impl futures_core::Stream<Item = Result<Event, Infallible>>> {
    let mut receiver = state.gps_telemetry;

    let stream = async_stream::stream! {
        // Send the current state and mark it as seen.
        let initial = receiver.borrow_and_update().clone();

        if let Ok(json) = serde_json::to_string(&initial) {
            yield Ok(Event::default().data(json));
        }

        // Send subsequent changes.
        loop {
            if receiver.changed().await.is_err() {
                break;
            }

            let telemetry = receiver.borrow_and_update().clone();

            if let Ok(json) = serde_json::to_string(&telemetry) {
                yield Ok(Event::default().data(json));
            }
        }
    };

    Sse::new(stream).keep_alive(
        KeepAlive::default()
            .interval(std::time::Duration::from_secs(15))
            .text("keep-alive"),
    )
}

async fn imu_stream(
    State(state): State<AppState>,
) -> Sse<impl futures_core::Stream<Item = Result<Event, Infallible>>> {
    let mut receiver = state.imu_telemetry;

    let stream = async_stream::stream! {
        let initial = receiver.borrow_and_update().clone();

        if let Ok(json) = serde_json::to_string(&initial) {
            yield Ok(Event::default().data(json));
        }

        loop {
            if receiver.changed().await.is_err() {
                break;
            }

            let telemetry = receiver.borrow_and_update().clone();

            if let Ok(json) = serde_json::to_string(&telemetry) {
                yield Ok(Event::default().data(json));
            }
        }
    };

    Sse::new(stream).keep_alive(
        KeepAlive::default()
            .interval(std::time::Duration::from_secs(15))
            .text("keep-alive"),
    )
}

pub async fn run_api_server(
    gps_telemetry: watch::Receiver<GpsTelemetry>,
    imu_telemetry: watch::Receiver<ImuTelemetry>,
    imu_telemetry_tx: watch::Sender<ImuTelemetry>,
    accept_wifi_imu: bool,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let state = AppState {
        gps_telemetry,
        imu_telemetry,
        imu_telemetry_tx,
        accept_wifi_imu,
    };

    let static_dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/static");

    let app = Router::new()
        .route("/api/gps", get(get_gps))
        .route("/api/gps/stream", get(gps_stream))
        .route("/api/imu", get(get_imu).post(post_imu))
        .route("/api/imu/stream", get(imu_stream))
        .fallback_service(ServeDir::new(static_dir))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind("0.0.0.0:8080").await?;

    match default_route_ip() {
        Ok(ip) => tracing::info!("Telemetry dashboard available at http://{ip}:8080"),
        Err(error) => {
            tracing::warn!("Could not determine the network IP address: {error}");
            tracing::info!("Telemetry dashboard listening on all interfaces at 0.0.0.0:8080");
        }
    }

    axum::serve(listener, app).await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use axum::Json;

    use super::*;

    #[tokio::test]
    async fn wifi_imu_post_updates_the_shared_telemetry() {
        let (imu_tx, imu_rx) = watch::channel(ImuTelemetry::default());
        let (gps_tx, gps_rx) = watch::channel(GpsTelemetry::default());
        drop(gps_tx);
        let state = AppState {
            gps_telemetry: gps_rx,
            imu_telemetry: imu_rx.clone(),
            imu_telemetry_tx: imu_tx,
            accept_wifi_imu: true,
        };
        let sample = ImuSample {
            w_x1e4: 7071,
            x_x1e4: 0,
            y_x1e4: 0,
            z_x1e4: 7071,
            sys_cal: 3,
            gyr_cal: 2,
            acc_cal: 1,
            mag_cal: 0,
        };

        let response = post_imu(State(state), Json(sample)).await;
        let telemetry = imu_rx.borrow().clone();

        assert_eq!(response, StatusCode::NO_CONTENT);
        assert!((telemetry.yaw_deg.unwrap() - 90.0).abs() < 0.01);
        assert_eq!(telemetry.sys_cal, Some(3));
    }

    #[tokio::test]
    async fn wifi_imu_post_rejects_zero_quaternion() {
        let (imu_tx, imu_rx) = watch::channel(ImuTelemetry::default());
        let (gps_tx, gps_rx) = watch::channel(GpsTelemetry::default());
        drop(gps_tx);
        let state = AppState {
            gps_telemetry: gps_rx,
            imu_telemetry: imu_rx,
            imu_telemetry_tx: imu_tx,
            accept_wifi_imu: true,
        };
        let sample = ImuSample {
            w_x1e4: 0,
            x_x1e4: 0,
            y_x1e4: 0,
            z_x1e4: 0,
            sys_cal: 0,
            gyr_cal: 0,
            acc_cal: 0,
            mag_cal: 0,
        };

        let response = post_imu(State(state), Json(sample)).await;

        assert_eq!(response, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn wifi_imu_post_is_disabled_outside_wifi_mode() {
        let (imu_tx, imu_rx) = watch::channel(ImuTelemetry::default());
        let (gps_tx, gps_rx) = watch::channel(GpsTelemetry::default());
        drop(gps_tx);
        let state = AppState {
            gps_telemetry: gps_rx,
            imu_telemetry: imu_rx.clone(),
            imu_telemetry_tx: imu_tx,
            accept_wifi_imu: false,
        };
        let sample = ImuSample {
            w_x1e4: 10_000,
            x_x1e4: 0,
            y_x1e4: 0,
            z_x1e4: 0,
            sys_cal: 3,
            gyr_cal: 2,
            acc_cal: 1,
            mag_cal: 0,
        };

        let response = post_imu(State(state), Json(sample)).await;

        assert_eq!(response, StatusCode::CONFLICT);
        assert_eq!(imu_rx.borrow().roll_deg, None);
    }
}
