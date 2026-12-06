use std::time::Duration;

use bluer::{
    Address, Uuid,
    adv::Advertisement,
    agent::{Agent, ReqError},
    gatt::local::{
        Application, Characteristic, CharacteristicNotifier, CharacteristicNotify,
        CharacteristicNotifyMethod, Service, service_control,
    },
};
use futures::FutureExt;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    sync::{mpsc, watch},
    time::sleep,
};
use tokio_serial::SerialPortBuilderExt;
use tracing_subscriber::EnvFilter;

const DEFAULT_SERIAL_PORT: &str = "/dev/ttyACM0";
const BAUD_RATE: u32 = 115_200;
const SERIAL_RETRY_DELAY: Duration = Duration::from_secs(2);
const SERVICE_UUID: Uuid = Uuid::from_u128(0x1234567812345678123456789abcdef0);
const CHARACTERISTIC_UUID: Uuid = Uuid::from_u128(0x1234567812345678123456789abcdef1);
const TELEMETRY_PACKET_LEN: usize = 12;

fn pairing_agent(allowed_central: Address) -> Agent {
    let authorization_central = allowed_central;
    let confirmation_central = allowed_central;
    let service_central = allowed_central;

    Agent {
        request_default: true,
        request_authorization: Some(Box::new(move |request| {
            let allowed = request.device == authorization_central;
            tracing::info!(
                device = %request.device,
                allowed,
                "BLE pairing authorization request"
            );
            Box::pin(async move {
                if allowed {
                    Ok(())
                } else {
                    Err(ReqError::Rejected)
                }
            })
        })),
        request_confirmation: Some(Box::new(move |request| {
            let allowed = request.device == confirmation_central;
            tracing::info!(
                device = %request.device,
                allowed,
                "BLE pairing confirmation request"
            );
            Box::pin(async move {
                if allowed {
                    Ok(())
                } else {
                    Err(ReqError::Rejected)
                }
            })
        })),
        authorize_service: Some(Box::new(move |request| {
            let allowed = request.device == service_central && request.service == SERVICE_UUID;
            tracing::info!(
                device = %request.device,
                service = %request.service,
                allowed,
                "BLE service authorization request"
            );
            Box::pin(async move {
                if allowed {
                    Ok(())
                } else {
                    Err(ReqError::Rejected)
                }
            })
        })),
        ..Default::default()
    }
}

#[derive(Debug, Clone, Copy)]
struct ImuSample {
    w_x1e4: i16,
    x_x1e4: i16,
    y_x1e4: i16,
    z_x1e4: i16,
    sys_cal: u8,
    gyr_cal: u8,
    acc_cal: u8,
    mag_cal: u8,
}

fn parse_serial_line(line: &str) -> Option<ImuSample> {
    let mut fields = line.trim().split(',');
    let sample = ImuSample {
        w_x1e4: fields.next()?.parse().ok()?,
        x_x1e4: fields.next()?.parse().ok()?,
        y_x1e4: fields.next()?.parse().ok()?,
        z_x1e4: fields.next()?.parse().ok()?,
        sys_cal: fields.next()?.parse().ok()?,
        gyr_cal: fields.next()?.parse().ok()?,
        acc_cal: fields.next()?.parse().ok()?,
        mag_cal: fields.next()?.parse().ok()?,
    };

    if fields.next().is_some() {
        return None;
    }

    Some(sample)
}

fn encode_ble_packet(sample: ImuSample) -> [u8; TELEMETRY_PACKET_LEN] {
    let mut packet = [0; TELEMETRY_PACKET_LEN];
    for (index, value) in [sample.w_x1e4, sample.x_x1e4, sample.y_x1e4, sample.z_x1e4]
        .into_iter()
        .enumerate()
    {
        packet[index * 2..index * 2 + 2].copy_from_slice(&value.to_le_bytes());
    }
    packet[8..].copy_from_slice(&[
        sample.sys_cal,
        sample.gyr_cal,
        sample.acc_cal,
        sample.mag_cal,
    ]);

    packet
}

async fn run_serial_reader(
    telemetry_tx: watch::Sender<Option<ImuSample>>,
    serial_port: String,
) -> ! {
    loop {
        match tokio_serial::new(&serial_port, BAUD_RATE).open_native_async() {
            Ok(serial) => {
                tracing::info!(serial_port, baud_rate = BAUD_RATE, "Connected to Arduino");
                let mut reader = BufReader::new(serial);
                let mut line = String::new();
                let mut first_sample = true;

                loop {
                    line.clear();
                    match reader.read_line(&mut line).await {
                        Ok(0) => {
                            tracing::warn!("Arduino serial connection closed");
                            break;
                        }
                        Ok(_) => {
                            if let Some(sample) = parse_serial_line(&line) {
                                if first_sample {
                                    tracing::info!(
                                        sys_cal = sample.sys_cal,
                                        gyr_cal = sample.gyr_cal,
                                        acc_cal = sample.acc_cal,
                                        mag_cal = sample.mag_cal,
                                        "Received first valid IMU sample from Arduino"
                                    );
                                    first_sample = false;
                                }
                                tracing::trace!(?sample, "Read IMU serial sample");
                                telemetry_tx.send_replace(Some(sample));
                            } else {
                                tracing::debug!(
                                    "Ignoring non-telemetry Arduino serial line: {}",
                                    line.trim()
                                );
                            }
                        }
                        Err(error) => {
                            tracing::warn!(%error, "Arduino serial read failed");
                            break;
                        }
                    }
                }
            }
            Err(error) => {
                tracing::warn!(serial_port, %error, "Unable to open Arduino serial port");
            }
        }

        telemetry_tx.send_replace(None);
        tracing::info!(
            retry_seconds = SERIAL_RETRY_DELAY.as_secs(),
            "Retrying Arduino serial connection"
        );
        sleep(SERIAL_RETRY_DELAY).await;
    }
}

async fn send_ble_packet(
    notifier: &mut Option<CharacteristicNotifier>,
    packet: [u8; TELEMETRY_PACKET_LEN],
    first_notification: &mut bool,
) {
    if let Some(active_notifier) = notifier.as_mut() {
        match active_notifier.notify(packet.to_vec()).await {
            Ok(()) => {
                if *first_notification {
                    tracing::info!("Sent first IMU notification to BLE client");
                    *first_notification = false;
                }
            }
            Err(error) => {
                tracing::warn!(%error, "BLE notification failed; waiting for a client to resubscribe");
                *notifier = None;
                *first_notification = true;
            }
        }
    }
}

async fn run_bluetooth_relay(
    mut telemetry_rx: watch::Receiver<Option<ImuSample>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let session = bluer::Session::new().await?;
    let adapter = session.default_adapter().await?;
    adapter.set_powered(true).await?;

    let _pairing_agent = match std::env::var("BLE_ALLOWED_CENTRAL") {
        Ok(address) => {
            let allowed_central = address.parse::<Address>()?;
            let agent = session
                .register_agent(pairing_agent(allowed_central))
                .await?;
            tracing::info!(
                allowed_central = %allowed_central,
                "Headless BLE pairing agent registered for the allowed host"
            );
            Some(agent)
        }
        Err(std::env::VarError::NotPresent) => {
            tracing::warn!("BLE_ALLOWED_CENTRAL is unset; automatic headless pairing is disabled");
            None
        }
        Err(error) => return Err(error.into()),
    };

    tracing::info!(
        adapter = %adapter.name(),
        address = %adapter.address().await?,
        "Bluetooth adapter ready"
    );
    let advertisement = Advertisement {
        service_uuids: vec![SERVICE_UUID].into_iter().collect(),
        discoverable: Some(true),
        local_name: Some("Quadcopter_IMU".to_string()),
        ..Default::default()
    };
    let _advertisement_handle = adapter.advertise(advertisement).await?;
    tracing::info!(
        service_uuid = %SERVICE_UUID,
        local_name = "Quadcopter_IMU",
        "BLE IMU advertisement started"
    );

    let (service_control, service_handle) = service_control();
    let (notifier_tx, mut notifier_rx) = mpsc::unbounded_channel();
    let notify_fn = move |notifier| {
        let notifier_tx = notifier_tx.clone();
        async move {
            tracing::info!("BlueZ accepted a BLE notification subscription");
            if notifier_tx.send(notifier).is_err() {
                tracing::error!("BLE notification session could not be handed to the relay");
            }
        }
        .boxed()
    };
    let application = Application {
        services: vec![Service {
            uuid: SERVICE_UUID,
            primary: true,
            characteristics: vec![Characteristic {
                uuid: CHARACTERISTIC_UUID,
                notify: Some(CharacteristicNotify {
                    notify: true,
                    method: CharacteristicNotifyMethod::Fun(Box::new(notify_fn)),
                    ..Default::default()
                }),
                ..Default::default()
            }],
            control_handle: service_handle,
            ..Default::default()
        }],
        ..Default::default()
    };
    let _application_handle = adapter.serve_gatt_application(application).await?;

    tracing::info!(
        service_uuid = %SERVICE_UUID,
        characteristic_uuid = %CHARACTERISTIC_UUID,
        service_handle = format_args!("0x{:x}", service_control.handle()?),
        "BLE GATT service registered; waiting for a client subscription"
    );

    let mut notifier: Option<CharacteristicNotifier> = None;
    let mut first_notification = true;

    loop {
        tokio::select! {
            biased;
            notification_session = notifier_rx.recv() => {
                match notification_session {
                    Some(active_notifier) => {
                        tracing::info!("BLE client subscribed to IMU telemetry");
                        notifier = Some(active_notifier);
                        first_notification = true;
                        if let Some(sample) = *telemetry_rx.borrow_and_update() {
                            send_ble_packet(
                                &mut notifier,
                                encode_ble_packet(sample),
                                &mut first_notification,
                            )
                            .await;
                        } else {
                            tracing::warn!("BLE client subscribed before the first IMU sample arrived");
                        }
                    }
                    None => break,
                }
            }
            changed = telemetry_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                if let Some(sample) = *telemetry_rx.borrow_and_update() {
                    send_ble_packet(
                        &mut notifier,
                        encode_ble_packet(sample),
                        &mut first_notification,
                    )
                    .await;
                }
            }
        }
    }

    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let serial_port =
        std::env::var("IMU_SERIAL_PORT").unwrap_or_else(|_| DEFAULT_SERIAL_PORT.to_owned());
    tracing::info!(
        serial_port,
        baud_rate = BAUD_RATE,
        "Starting Bluetooth IMU relay"
    );
    let (telemetry_tx, telemetry_rx) = watch::channel(None);

    tokio::spawn(run_serial_reader(telemetry_tx, serial_port));

    let result = run_bluetooth_relay(telemetry_rx).await;
    if let Err(error) = &result {
        tracing::error!(%error, "Bluetooth IMU relay stopped with an error");
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_serial_sample_and_encodes_ble_packet() {
        let sample = parse_serial_line("10000,0,-1,32767,3,2,1,0").unwrap();

        assert_eq!(
            encode_ble_packet(sample),
            [0x10, 0x27, 0, 0, 0xff, 0xff, 0xff, 0x7f, 3, 2, 1, 0]
        );
        assert_eq!(sample.w_x1e4, 10000);
        assert_eq!(sample.mag_cal, 0);
    }

    #[test]
    fn ignores_headers_and_malformed_serial_rows() {
        assert!(
            parse_serial_line("w_x1e4,x_x1e4,y_x1e4,z_x1e4,sys_cal,gyr_cal,acc_cal,mag_cal")
                .is_none()
        );
        assert!(parse_serial_line("10000,0,0,0,3,3,3").is_none());
        assert!(parse_serial_line("32768,0,0,0,3,3,3,3").is_none());
    }
}
