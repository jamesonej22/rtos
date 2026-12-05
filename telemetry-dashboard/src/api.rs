use std::{
    convert::Infallible,
    net::{IpAddr, UdpSocket},
};

use axum::{
    Router,
    extract::State,
    response::{
        Json,
        sse::{Event, KeepAlive, Sse},
    },
    routing::get,
};
use tokio::sync::watch;
use tower_http::services::ServeDir;

use crate::{gps::GpsTelemetry, imu::ImuTelemetry};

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
}

async fn get_gps(State(state): State<AppState>) -> Json<GpsTelemetry> {
    Json(state.gps_telemetry.borrow().clone())
}

async fn get_imu(State(state): State<AppState>) -> Json<ImuTelemetry> {
    Json(state.imu_telemetry.borrow().clone())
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
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let state = AppState {
        gps_telemetry,
        imu_telemetry,
    };

    let static_dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/static");

    let app = Router::new()
        .route("/api/gps", get(get_gps))
        .route("/api/gps/stream", get(gps_stream))
        .route("/api/imu", get(get_imu))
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
