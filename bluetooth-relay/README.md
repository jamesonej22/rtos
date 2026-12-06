# Bluetooth IMU Relay

Use this Raspberry Pi program only for Bluetooth mode. It reads the Uno's
BNO055 telemetry over USB serial and advertises it to the host dashboard over
BLE. In the default Wi-Fi setup, run the dashboard directly on the Pi instead;
no relay is needed.

## Raspberry Pi

Connect the Uno to the Pi over USB. Install the build and Bluetooth
dependencies, then enable Bluetooth:

```sh
sudo apt update
sudo apt install bluez libdbus-1-dev pkg-config
sudo systemctl enable --now bluetooth
```

From this directory, start the relay:

```sh
BLE_ALLOWED_CENTRAL=48:45:E6:02:F2:52 cargo run --release
```

Replace the example address with the Fedora adapter address logged by the
dashboard as `BLE client adapter ready`. This enables headless pairing only
with that host. Without `BLE_ALLOWED_CENTRAL`, the relay still runs for
previously paired hosts, but it does not register an automatic pairing agent.

The relay reads `/dev/ttyACM0` by default; override it with
`IMU_SERIAL_PORT` if needed. It retries when the serial device disconnects.
Timestamped tracing logs show serial connection/retry, adapter startup,
advertising, GATT registration, pairing authorization, and client
subscriptions. For more detail, run:

```sh
BLE_ALLOWED_CENTRAL=48:45:E6:02:F2:52 RUST_LOG=debug cargo run --release
```

Wait for `BLE GATT service registered; waiting for a client subscription`.
When the host subscribes, the relay logs `BLE client subscribed to IMU
telemetry`.

## Fedora host

Install BlueZ and the D-Bus build dependencies, then enable Bluetooth:

```sh
sudo dnf install bluez dbus-devel pkgconf-pkg-config
sudo systemctl enable --now bluetooth
```

From `../telemetry-dashboard`, run:

```sh
cargo run -- --bluetooth
```

On first use, the dashboard requests BLE pairing through BlueZ if no bond
exists and automatically authorizes only the discovered relay. Ensure the Pi
relay is running with `BLE_ALLOWED_CENTRAL` set to the Fedora adapter address.
Once paired, the dashboard scans for the relay and reconnects automatically.
The dashboard serves the page at
[http://localhost:8080](http://localhost:8080). The host does not need the Uno
connected by USB.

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
converts the quaternion to Euler angles on the host. The relay uses standard
GATT notifications (`StartNotify`) for compatibility with the dashboard's
BlueZ client.

## Checks

Run from this directory:

```sh
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
```
