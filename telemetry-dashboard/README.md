# Telemetry Dashboard

A Rust application that serves a local IMU and GPS telemetry dashboard. It
receives quaternion telemetry from the Raspberry Pi over Wi-Fi by default,
converts it to roll, pitch, and yaw, and can also read GPS telemetry from GPSD.
Use `--bluetooth` to receive the same samples over BLE instead.

## Requirements

- Stable Rust (1.85 or newer)
- BlueZ and a working Bluetooth adapter on the Fedora host for BLE mode
- D-Bus development files and `pkg-config` to build the application (including
  its BLE client dependency, even when running in Wi-Fi mode)
- Internet access for the Leaflet map library and CARTO map tiles; the IMU
  display continues to work without them

The map uses CARTO's Positron basemap, including labels. The CARTO basemap API
key is configured as `CARTO_API_KEY` in `src/static/app.js`. Since the key is
used by browser JavaScript, it is visible to visitors; restrict it using
CARTO's available settings. OpenStreetMap and CARTO attribution is shown on the
map.

The package selects the stable Rust toolchain independently of the embedded
projects in the workspace.

## Run

Install the Fedora host dependencies:

```sh
sudo dnf install bluez dbus-devel pkgconf-pkg-config
```

Flash the firmware to the Uno once if it is not already installed, then connect
the Uno to the Raspberry Pi. Run the
[`bluetooth-relay`](../bluetooth-relay/README.md) project on the Pi. In the
default Wi-Fi mode, set `IMU_HOST_URL` on the Pi to the dashboard host's
`http://<host-ip>:8080/api/imu` address. The dashboard logs its host address
when it starts. If firewalld is enabled, allow incoming TCP port `8080` from
your trusted network:

```sh
sudo firewall-cmd --add-port=8080/tcp --permanent
sudo firewall-cmd --reload
```

On the Fedora host, run the dashboard from this directory:

```sh
cargo run
```

Open [http://localhost:8080](http://localhost:8080) in a browser to view live
roll, pitch, yaw, and calibration data. The Pi posts quaternion samples to the
dashboard over the local Wi-Fi network; the dashboard converts them and
continues publishing them to the browser over SSE. GPS telemetry remains at
its default no-fix state if GPSD is unavailable.

To select BLE instead, enable Bluetooth on Fedora and run the dashboard with
`--bluetooth`:

```sh
sudo systemctl enable --now bluetooth
cargo run -- --bluetooth
```

Run the Pi relay with the same flag:

```sh
cargo run --release -- --bluetooth
```

The host scans for the relay's GATT service and reconnects automatically. The
Pi does not need `IMU_HOST_URL` in this mode.

For direct testing with the Uno connected to the Fedora host instead of the
Pi, select the serial input:

```sh
IMU_SOURCE=serial IMU_SERIAL_PORT=/dev/ttyACM0 cargo run
```

The host-side source defaults to Wi-Fi. `--bluetooth` takes precedence over
`IMU_SOURCE`; set `IMU_SOURCE=serial` to test with a Uno connected directly to
the host. The serial testing mode defaults to `/dev/ttyACM0`; the user running
it needs permission to access that device. Do not open Ravedude's serial
console while the dashboard reads it.

The server provides current IMU and GPS state as JSON at `/api/imu` and
`/api/gps`, and as live Server-Sent Events streams at `/api/imu/stream` and
`/api/gps/stream`.

On desktop, IMU orientation and GPS position share one column, while GPS
telemetry and the reserved video area share the other. The map is taller than
the IMU panel; on narrow screens, all panels stack vertically. The IMU panel
includes the BNO055 calibration scores.

The server listens on port `8080` on all network interfaces and logs the
address selected by the system's default network route at startup. When GPSD
is running, it connects at `127.0.0.1:2947`.

Before a GPS fix is available, the map shows an assumed startup location. To
change it, edit `DEFAULT_POSITION` near the top of `src/static/app.js` and set
its `latitude` and `longitude`. The assumed marker is replaced by the GPS
position when a fix arrives.

## Checks

Run these commands from this directory:

```sh
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
```
