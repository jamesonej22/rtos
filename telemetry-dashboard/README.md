# Telemetry Dashboard

A Rust application that reads IMU telemetry and serves a web dashboard. In the
default Wi-Fi setup, run it on the Raspberry Pi connected to the Uno; open the
Pi's dashboard from a browser on the host. For Bluetooth, run the dashboard on
the host with `--bluetooth` and run the BLE relay on the Pi.

| Mode | Raspberry Pi | Host computer |
| --- | --- | --- |
| Wi-Fi (default) | Dashboard reads Uno over USB serial | Open `http://<pi-ip>:8080` |
| Bluetooth | Relay reads Uno and sends BLE | Run dashboard with `--bluetooth`; open `http://localhost:8080` |

In Bluetooth mode, the Rust dashboard process is the BLE client: it reads the
relay's notifications and updates the same IMU state used in Wi-Fi mode. The
browser continues to receive telemetry through the dashboard's existing
`/api/imu/stream` SSE endpoint; `src/static/app.js` does not connect to BLE
directly.

## Requirements

- Stable Rust (1.85 or newer)
- D-Bus development files and `pkg-config` to build the application
- BlueZ and a Bluetooth adapter on the Pi and host for BLE mode
- Internet access for the Leaflet map library and CARTO map tiles; the IMU
  display continues to work without them

The map uses CARTO's Positron basemap, including labels. The CARTO basemap API
key is configured as `CARTO_API_KEY` in `src/static/app.js`. Since the key is
used by browser JavaScript, it is visible to visitors; restrict it using
CARTO's available settings. OpenStreetMap and CARTO attribution is shown on the
map.

The package selects the stable Rust toolchain independently of the embedded
projects in the workspace.

## Wi-Fi mode (default)

Connect the Uno to the Pi over USB. On Raspberry Pi OS, install the build
dependencies:

```sh
sudo apt update
sudo apt install libdbus-1-dev pkg-config
```

Run the dashboard on the Pi from this directory:

```sh
cargo run --release
```

The dashboard reads the Uno's serial port directly (`/dev/ttyACM0` by
default) and logs the Pi's network address. Connect the host to the same
network and open `http://<pi-ip>:8080` in its browser. No relay process is
needed for this Wi-Fi setup. If the Pi has a firewall enabled, allow incoming
TCP port `8080`. The user running the dashboard needs permission to read the
serial device.

## Bluetooth mode

For BLE, the Pi runs the relay and the host runs the dashboard/client.

On the Pi, install BlueZ and D-Bus build dependencies, enable Bluetooth, then
run the [relay](../bluetooth-relay/README.md):

```sh
sudo apt install bluez libdbus-1-dev pkg-config
sudo systemctl enable --now bluetooth
cd ../bluetooth-relay
cargo run --release
```

On the Fedora host, install dependencies and enable Bluetooth. The first time
only, pair with the relay over BLE (not classic Bluetooth/BR/EDR). If the Pi
was already paired through desktop settings, remove that pairing first because
Fedora may prefer the classic bearer:

```sh
sudo dnf install bluez dbus-devel pkgconf-pkg-config
sudo systemctl enable --now bluetooth
bluetoothctl
```

In `bluetoothctl`, scan specifically for LE and pair with the address shown for
`Quadcopter_IMU`:

```text
remove 88:A2:9E:53:F0:FE
scan le
# Wait for Quadcopter_IMU to appear, then:
agent DisplayYesNo
default-agent
pair 88:A2:9E:53:F0:FE
info 88:A2:9E:53:F0:FE
quit
```

Confirm the pairing prompt if one appears. In `info`, verify `LE.Bonded: yes`;
`BREDR.Bonded: yes` alone means the classic transport was paired instead.
Replace the example address if the Pi advertises a different one. Pairing is
normally a one-time step. After that, the host dashboard scans for the relay
and reconnects automatically:

```sh
cargo run -- --bluetooth
```

Open
[http://localhost:8080](http://localhost:8080) in the host's browser.

For testing with the Uno connected directly to the host, run the dashboard
without `--bluetooth`; set `IMU_SERIAL_PORT` if the device is not
`/dev/ttyACM0`. The serial user needs permission to access the device, and
Ravedude's serial console must be closed.

GPS telemetry remains at its default no-fix state if GPSD is unavailable.

The server provides current IMU and GPS state as JSON at `/api/imu` and
`/api/gps`, and as live Server-Sent Events streams at `/api/imu/stream` and
`/api/gps/stream`.

On desktop, IMU orientation and GPS position share one column, while GPS
telemetry and the reserved video area share the other. The map is taller than
the IMU panel; on narrow screens, all panels stack vertically. The IMU panel
includes the BNO055 calibration scores.

The server listens on port `8080` on all network interfaces. When GPSD is
running, it connects at `127.0.0.1:2947`.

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
