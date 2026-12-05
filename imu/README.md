# BNO055 IMU Telemetry

An Arduino Uno R3 firmware project that reads orientation and calibration
status from a BNO055 over I2C, then streams telemetry over USB serial. The
firmware probes both supported I2C addresses (`0x29` and `0x28`) before
initialization, then selects the responding address. The sensor is initialized
in NDOF sensor-fusion mode.

## Runtime

The firmware uses Embassy's cooperative async executor on the Uno; it is not
FreeRTOS. The sensor task reads quaternion and calibration data every 250 ms
and sends samples through a bounded channel to the serial task, which emits the
CSV telemetry. Timer1 provides Embassy's 1 kHz timebase and is reserved for
that purpose.

| BNO055 | Uno R3 | Purpose |
| --- | --- | --- |
| VIN | 5V | Power |
| GND | GND | Ground |
| SDA | A4 | I2C data |
| SCL | A5 | I2C clock |

## Build and Upload

Connect the Uno, then run these commands from this directory:

```sh
cargo build
cargo run
```

`cargo run` uploads the firmware and releases the serial port when flashing is
complete. To open Ravedude's serial console for manual inspection, use
`cargo run -- -c`; close that console before starting the Pi relay or using the
dashboard's direct-serial test mode, since both read the same serial device.

After flashing, connect the Uno to the Raspberry Pi over USB and run the
[`bluetooth-relay`](../bluetooth-relay/README.md) project on the Pi. On the
Fedora host, run the dashboard in its default Wi-Fi mode and set
`IMU_HOST_URL` on the Pi to the dashboard's `http://<host-ip>:8080/api/imu`
address. To use Bluetooth instead, run both the relay and dashboard with
`--bluetooth`. For direct testing, connect the Uno to the host and set
`IMU_SOURCE=serial`.

The firmware prints a CSV header and a row every 250 ms:

```text
w_x1e4,x_x1e4,y_x1e4,z_x1e4,sys_cal,gyr_cal,acc_cal,mag_cal
9999,0,0,0,3,3,3,3
```

Quaternion components are multiplied by 10,000; divide them by 10,000 to get
their floating-point values. Calibration fields range from 0 (uncalibrated) to
3 (fully calibrated). The dashboard converts the quaternion to roll, pitch,
and yaw, avoiding the BNO055's less reliable Euler-angle output.
