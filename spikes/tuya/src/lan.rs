//! A single explicit endpoint. No discovery, account calls or reconnects.
use crate::{Fault, IO, State, Transport};
use rustuya::tokio::{CommandType, Device, Event, Version};
use serde_json::Value;
use std::net::Ipv4Addr;
use zeroize::Zeroizing;

pub struct Lan {
    device: Device,
    verified: bool,
    query_pending: bool,
}

fn endpoint(ip: Ipv4Addr, id: &str, protocol: &str) -> Result<Version, Fault> {
    if !ip.is_private()
        || matches!(ip.octets()[3], 0 | 255)
        || !(8..=64).contains(&id.len())
        || !id.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err(Fault::Identity);
    }
    match protocol {
        "3.3" => Ok(Version::V3_3),
        "3.4" => Ok(Version::V3_4),
        "3.5" => Ok(Version::V3_5),
        _ => Err(Fault::Unsupported),
    }
}

impl Lan {
    pub async fn connect(
        ip: Ipv4Addr,
        id: &str,
        protocol: &str,
        key: Zeroizing<Vec<u8>>,
    ) -> Result<Self, Fault> {
        let version = endpoint(ip, id, protocol)?;
        if key.len() != 16 || !key.iter().all(u8::is_ascii_graphic) {
            return Err(Fault::Identity);
        }
        let device = Device::builder(id, key.to_vec())
            .address(ip.to_string())
            .version(version)
            .auto_reconnect(false)
            .command_capacity(2)
            .listener_capacity(8)
            .connect_timeout(IO)
            .handshake_timeout(Some(IO))
            .send_timeout(IO)
            .connect()
            .map_err(|_| Fault::Unavailable)?;
        device
            .wait_connected(IO)
            .await
            .map_err(|_| Fault::Unavailable)?;
        Ok(Self {
            device,
            verified: false,
            query_pending: false,
        })
    }
}

fn decode(payload: &[u8], id: &str) -> Result<State, Fault> {
    let root: Value = serde_json::from_slice(payload).map_err(|_| Fault::Unsupported)?;
    let body = root.get("data").unwrap_or(&root);
    let mut matched = false;
    for object in [&root, body] {
        if object.get("cid").is_some() {
            return Err(Fault::Identity);
        }
        for field in ["devId", "gwId"] {
            if let Some(value) = object.get(field) {
                if value.as_str() != Some(id) {
                    return Err(Fault::Identity);
                }
                matched = true;
            }
        }
    }
    if !matched {
        return Err(Fault::Identity);
    }
    let dps = &body["dps"];
    let number = |name: &str| {
        dps.get(name)
            .map(|v| {
                v.as_u64()
                    .and_then(|n| u16::try_from(n).ok())
                    .ok_or(Fault::Unsupported)
            })
            .transpose()
    };
    Ok(State {
        on: dps["20"].as_bool().ok_or(Fault::Unsupported)?,
        mode: dps["21"].as_str().ok_or(Fault::Unsupported)?.to_owned(),
        brightness: number("22")?,
        temperature: number("23")?,
        colour: dps["24"].as_str().ok_or(Fault::Unsupported)?.to_owned(),
    })
}

impl Transport for Lan {
    async fn read(&mut self) -> Result<State, Fault> {
        self.verified = false;
        // The driver does not return the sequence number when queueing a
        // query. Dropping this future must permanently invalidate this link.
        if self.query_pending {
            return Err(Fault::Unconfirmed);
        }
        if !self.device.is_connected() {
            return Err(Fault::Unavailable);
        }
        let mut frames = self.device.listener();
        self.query_pending = true;
        self.device.query().await.map_err(|_| Fault::Unavailable)?;
        for _ in 0..8 {
            let Some(Event::Frame(frame)) = frames.recv().await else {
                return Err(Fault::Unconfirmed);
            };
            if frame.retcode.is_some_and(|code| code != 0) {
                return Err(Fault::Unconfirmed);
            }
            // A control acknowledgement or spontaneous status push is not a query reply.
            if ![CommandType::DpQuery as u32, CommandType::DpQueryNew as u32].contains(&frame.cmd) {
                continue;
            }
            let state = decode(&frame.payload, self.device.id())?;
            if !state.supported() {
                return Err(Fault::Unsupported);
            }
            self.verified = true;
            self.query_pending = false;
            return Ok(state);
        }
        Err(Fault::Unconfirmed)
    }

    async fn power(&mut self, on: bool) -> Result<(), Fault> {
        if !std::mem::take(&mut self.verified) || !self.device.is_connected() {
            return Err(Fault::Identity);
        }
        self.device
            .set_value(20, on)
            .await
            .map_err(|_| Fault::Unconfirmed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_public_hosts_or_protocol_guessing() {
        for ip in [
            [127, 0, 0, 1],
            [224, 0, 0, 1],
            [192, 0, 2, 1],
            [10, 0, 0, 255],
        ] {
            assert!(endpoint(ip.into(), "testdevice", "3.5").is_err());
        }
        let private = Ipv4Addr::new(192, 168, 1, 30);
        assert!(endpoint(private, "testdevice", "auto").is_err());
        assert!(endpoint(private, "testdevice", "3.3").is_ok());
    }

    #[test]
    fn identity_and_type_b_fields_must_be_explicit() {
        let valid = serde_json::json!({"devId":"fixture", "data":{"dps":{
            "20":true, "21":"colour", "24":"016803e803e8"
        }}});
        assert!(decode(valid.to_string().as_bytes(), "fixture").is_ok_and(|s| s.supported()));
        assert!(matches!(
            decode(valid.to_string().as_bytes(), "different"),
            Err(Fault::Identity)
        ));
        for bad in [
            serde_json::json!({}),
            serde_json::json!({"devId":"fixture","gwId":"different"}),
            serde_json::json!({"devId":"fixture","data":{"cid":"child"}}),
        ] {
            assert!(matches!(
                decode(bad.to_string().as_bytes(), "fixture"),
                Err(Fault::Identity)
            ));
        }
        for bad in ["1", "20", "22", "23", "24"] {
            let mut input = valid.clone();
            input["data"]["dps"][bad] = Value::Null;
            if bad == "1" {
                input["data"]["dps"] = serde_json::json!({"1":true});
            }
            assert!(decode(input.to_string().as_bytes(), "fixture").is_err());
        }
    }
}

#[cfg(test)]
#[path = "loopback.rs"]
mod loopback;
