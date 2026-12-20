//! Synthetic peer using the driver's own frame library. No physical endpoints.
use super::*;
use crate::Strip;
use rustuya_core::{crypto::TuyaCipher, frame, message::decode_message, rx::RxBuffer};
use serde_json::json;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::timeout,
};

const KEY: [u8; 16] = [b'Q'; 16];
const ID: &str = "syntheticstrip000001";

async fn peer(listener: TcpListener, id: &'static str) -> Vec<bool> {
    let (mut socket, _) = listener.accept().await.unwrap();
    let mut buffer = RxBuffer::new();
    let mut writes = Vec::new();
    let mut on = false;
    let cipher = TuyaCipher::new(&KEY).unwrap();
    loop {
        let mut bytes = [0; 1024];
        let count = socket.read(&mut bytes).await.unwrap();
        if count == 0 {
            return writes;
        }
        buffer.push(&bytes[..count]);
        while let Some(frame) = buffer.next_frame().unwrap() {
            let request = decode_message(Version::V3_3, &frame, &KEY, false).unwrap();
            if request.cmd == CommandType::Control as u32 {
                let body: Value = serde_json::from_slice(&request.payload).unwrap();
                on = body["dps"]["20"].as_bool().unwrap();
                assert_eq!(body["dps"], json!({"20":on}));
                writes.push(on);
                continue;
            }
            assert_eq!(request.cmd, CommandType::DpQuery as u32);
            let payload = json!({"devId":id,"dps":{"20":on,"21":"colour","24":"00f003e80100"}});
            let mut reply = 0u32.to_be_bytes().to_vec();
            reply.extend(cipher.ecb_encrypt(payload.to_string().as_bytes()).unwrap());
            socket
                .write_all(&frame::pack_55aa(
                    request.seqno,
                    request.cmd,
                    &reply,
                    frame::Integrity::Crc32,
                ))
                .await
                .unwrap();
        }
    }
}

async fn exercise(id: &'static str) -> (Result<(), Fault>, Vec<bool>) {
    let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = socket.local_addr().unwrap().port();
    let server = tokio::spawn(peer(socket, id));
    let device = Device::builder(ID, KEY)
        .address("127.0.0.1")
        .port(port)
        .version(Version::V3_3)
        .auto_reconnect(false)
        .connect()
        .unwrap();
    device.wait_connected(IO).await.unwrap();
    let mut strip = Strip::new(Lan {
        device,
        verified: false,
        query_pending: false,
    });
    let result = strip.flash(std::future::pending()).await;
    strip.transport.device.close().await;
    (result, server.await.unwrap())
}

#[tokio::test]
async fn real_driver_round_trip_only_touches_power() {
    let (verdict, writes) = timeout(IO * 4, exercise(ID)).await.unwrap();
    assert_eq!(verdict, Ok(()));
    assert_eq!(writes, [true, false]);
}

#[tokio::test]
async fn different_device_at_same_address_is_read_only() {
    let (verdict, writes) = timeout(IO * 4, exercise("other")).await.unwrap();
    assert_eq!(verdict, Err(Fault::Identity));
    assert!(writes.is_empty());
}

#[tokio::test]
async fn abandoned_query_cannot_confirm_the_next_operation() {
    timeout(IO * 3, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let device = Device::builder(ID, KEY)
            .address("127.0.0.1")
            .port(listener.local_addr().unwrap().port())
            .version(Version::V3_3)
            .auto_reconnect(false)
            .connect()
            .unwrap();
        let (mut socket, _) = listener.accept().await.unwrap();
        device.wait_connected(IO).await.unwrap();
        let mut lan = Lan {
            device,
            verified: false,
            query_pending: false,
        };
        let mut buf = [0; 1024];
        let mut rx = RxBuffer::new();
        let frame = tokio::select! {
            _ = lan.read() => panic!("a withheld response cannot complete"),
            frame = async {
                loop {
                    let n=socket.read(&mut buf).await.unwrap();
                    assert!(n>0);
                    rx.push(&buf[..n]);
                    if let Some(frame)=rx.next_frame().unwrap(){ break frame; }
                }
            } => frame,
        };
        let request = decode_message(Version::V3_3, &frame, &KEY, false).unwrap();
        let stale = json!({"devId":ID,"dps":{"20":true,"21":"colour","24":"00f003e80100"}});
        let mut reply = 0u32.to_be_bytes().to_vec();
        reply.extend(
            TuyaCipher::new(&KEY)
                .unwrap()
                .ecb_encrypt(stale.to_string().as_bytes())
                .unwrap(),
        );
        let mut witness = lan.device.listener();
        socket
            .write_all(&frame::pack_55aa(
                request.seqno,
                request.cmd,
                &reply,
                frame::Integrity::Crc32,
            ))
            .await
            .unwrap();
        assert!(matches!(witness.recv().await, Some(Event::Frame(_))));
        assert!(matches!(lan.read().await, Err(Fault::Unconfirmed)));
        assert_eq!(lan.power(false).await, Err(Fault::Identity));
        lan.device.close().await;
        assert_eq!(socket.read(&mut buf).await.unwrap(), 0);
    })
    .await
    .unwrap();
}
