# Telemetry Dashboard

A Rust application that serves a local IMU and GPS telemetry dashboard. It
reads the Arduino's quaternion telemetry over USB, converts it to roll, pitch,
and yaw, and can also read GPS telemetry from GPSD.

## Requirements

- Stable Rust (1.85 or newer)
- An internet connection for the Leaflet map library and CARTO map tiles
- For IMU telemetry: an Uno R3 connected over USB and permission to access its
  serial device

The map uses CARTO's Positron basemap, including labels. The CARTO basemap API
key is configured as `CARTO_API_KEY` in `src/static/app.js`. Since the key is
used by browser JavaScript, it is visible to visitors; restrict it using
CARTO's available settings. OpenStreetMap and CARTO attribution is shown on the
map.

The package selects the stable Rust toolchain independently of the embedded
projects in the workspace.

## Run

Flash the firmware to the Uno once if it is not already installed:

```sh
cd ../imu
cargo run
```

The firmware remains on the Uno and starts whenever the board is powered. Then
connect the Uno over USB and run the dashboard from this directory:

```sh
cargo run
```

Open [http://localhost:8080](http://localhost:8080) in a browser. The serial
reader uses `/dev/ttyACM0` by default; set `IMU_SERIAL_PORT` to override it.
If the Arduino is disconnected, IMU values remain in the waiting state while
the application retries the serial connection. GPS telemetry remains at its
default no-fix state if GPSD is unavailable.

On Linux, the user running the dashboard must have permission to access the
Arduino's serial device. Do not open Ravedude's serial console while the
dashboard is reading the same port.

The server provides current IMU and GPS state as JSON at `/api/imu` and
`/api/gps`, and as live Server-Sent Events streams at `/api/imu/stream` and
`/api/gps/stream`.

On desktop, IMU orientation and GPS position share one column, while GPS
telemetry and the reserved video area share the other. The map is taller than
the IMU panel; on narrow screens, all panels stack vertically. The IMU panel
includes the BNO055 calibration scores.

The server listens on port `8080` on all network interfaces and logs the
address selected by the system's default network route at startup. Open that
address from another device on the same network. When GPSD is running, it
connects at `127.0.0.1:2947`.

Before a GPS fix is available, the map shows an assumed startup location. To
change it, edit `DEFAULT_POSITION` near the top of `src/static/app.js` and set
its `latitude` and `longitude`. The assumed marker is replaced by the GPS
position when a fix arrives.

## Checks

Run these commands from this directory:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```
