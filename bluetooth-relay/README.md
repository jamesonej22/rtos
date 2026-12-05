# Bluetooth IMU Relay

The Raspberry Pi relay reads the Arduino Uno's BNO055 telemetry over USB
serial. By default, it sends samples to the Fedora host over Wi-Fi using HTTP.
Run both programs with `--bluetooth` to use BLE instead.

## Wi-Fi mode (default)

Start the dashboard on the Fedora host with `cargo run`. It logs the host IP
address selected by the system's default route. Set `IMU_HOST_URL` on the Pi to
that address and start the relay:

```sh
IMU_HOST_URL=http://192.168.1.10:8080/api/imu cargo run --release
```

Replace the example address with the dashboard host's actual IP. The Pi and
host must be able to reach each other over the local network, and the Fedora
firewall must allow incoming TCP port `8080`. The relay posts a JSON object
with `w_x1e4`, `x_x1e4`, `y_x1e4`, `z_x1e4`, and the four calibration fields.
Quaternion-to-angle conversion happens on the dashboard host.

The JSON payload shape is:

```json
{
  "w_x1e4": 10000,
  "x_x1e4": 0,
  "y_x1e4": 0,
  "z_x1e4": 0,
  "sys_cal": 3,
  "gyr_cal": 3,
  "acc_cal": 3,
  "mag_cal": 3
}
```

## Bluetooth mode

Start both programs with `--bluetooth`. On the Fedora host:

```sh
cd ../telemetry-dashboard
cargo run -- --bluetooth
```

On the Pi, from this directory:

```sh
cargo run --release -- --bluetooth
```

The dashboard scans for the relay's advertised service and reconnects
automatically. `IMU_HOST_URL` is only required in Wi-Fi mode.

## BLE protocol

The relay advertises service `12345678-1234-5678-1234-56789abcdef0` and
notifies characteristic `12345678-1234-5678-1234-56789abcdef1`. Each
notification is 12 bytes:

| Bytes | Value |
| --- | --- |
| 0–1 | Quaternion `w`, signed 16-bit little-endian, scaled by 10,000 |
| 2–3 | Quaternion `x`, signed 16-bit little-endian, scaled by 10,000 |
| 4–5 | Quaternion `y`, signed 16-bit little-endian, scaled by 10,000 |
| 6–7 | Quaternion `z`, signed 16-bit little-endian, scaled by 10,000 |
| 8 | System calibration (0–3) |
| 9 | Gyroscope calibration (0–3) |
| 10 | Accelerometer calibration (0–3) |
| 11 | Magnetometer calibration (0–3) |

This fits within the default BLE notification payload size. The dashboard
converts the quaternion to Euler angles on the host.

## Raspberry Pi setup

On Raspberry Pi OS, install the BLE and D-Bus build dependencies:

```sh
sudo apt update
sudo apt install libdbus-1-dev pkg-config
```

Start the Bluetooth service only when using BLE mode:

```sh
sudo apt install bluez
sudo systemctl enable --now bluetooth
```

Connect the Uno over USB and make sure the user running the relay can read its
serial device. The relay uses `/dev/ttyACM0` by default; override it with
`IMU_SERIAL_PORT` if needed. In Wi-Fi mode, set `IMU_HOST_URL` as described
above. In Bluetooth mode, enable the BLE server with `--bluetooth`.

Start the default Wi-Fi relay from this directory:

```sh
cargo run --release
```

The relay retries a missing or disconnected serial device and keeps running.

## Fedora host

Install the build requirements:

```sh
sudo dnf install dbus-devel pkgconf-pkg-config
```

Start Bluetooth only when using BLE mode:

```sh
sudo dnf install bluez
sudo systemctl enable --now bluetooth
```

Run `cargo run` from `../telemetry-dashboard` and open
[http://localhost:8080](http://localhost:8080). In Wi-Fi mode, set
`IMU_HOST_URL` on the Pi to the IP printed by the dashboard. No Bluetooth
adapter or USB serial device is needed on the host. For BLE, follow the
Bluetooth-mode instructions above and install BlueZ on the host.

## Checks

Run from this directory:

```sh
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
```
