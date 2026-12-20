use super::*;
use bytes::BytesMut;
use fl_domain::{
    action::Intent,
    ids::{EventId, ExecutionId, IntentId, ResourceKey, RunId, SecretRef},
};
use fl_testkit::FakeCancellation;
use rumqttc::mqttbytes::{
    Error as PacketError,
    v4::{ConnAck, Connect, ConnectReturnCode, Packet, PubAck, Publish},
};
use std::{
    sync::atomic::{AtomicU64, AtomicUsize},
    time::SystemTime,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};

const TEST_LIMIT: Duration = Duration::from_secs(8);
const PACKET_LIMIT: usize = 70 * 1024;

struct TestClock {
    origin: Instant,
    offset: AtomicU64,
}

impl TestClock {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            origin: Instant::now(),
            offset: AtomicU64::new(0),
        })
    }

    fn elapsed(&self) -> Duration {
        self.origin.elapsed() + Duration::from_secs(self.offset.load(Ordering::Relaxed))
    }

    fn jump(&self, seconds: u64) {
        self.offset.fetch_add(seconds, Ordering::Relaxed);
    }

    fn deadline(&self) -> MonoTime {
        self.now().after(Duration::from_secs(3))
    }
}

impl Clock for TestClock {
    fn now(&self) -> MonoTime {
        MonoTime(self.elapsed())
    }

    fn utc_now(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH + self.elapsed()
    }
}

struct BrokerSocket {
    stream: TcpStream,
    buffer: BytesMut,
}

impl BrokerSocket {
    async fn accept(listener: &TcpListener) -> Self {
        let (stream, _) = timeout(TEST_LIMIT, listener.accept())
            .await
            .unwrap()
            .unwrap();
        Self {
            stream,
            buffer: BytesMut::new(),
        }
    }

    async fn read(&mut self) -> Packet {
        timeout(TEST_LIMIT, async {
            loop {
                match Packet::read(&mut self.buffer, PACKET_LIMIT) {
                    Ok(packet) => return packet,
                    Err(PacketError::InsufficientBytes(_)) => {}
                    Err(_) => panic!("controlled broker received an invalid packet"),
                }
                let bytes = self.stream.read_buf(&mut self.buffer).await.unwrap();
                assert_ne!(bytes, 0, "client closed before expected packet");
            }
        })
        .await
        .unwrap()
    }

    async fn write(&mut self, packet: Packet) {
        let mut bytes = BytesMut::new();
        packet.write(&mut bytes, PACKET_LIMIT).unwrap();
        self.stream.write_all(&bytes).await.unwrap();
    }

    async fn connect(&mut self, session_present: bool) -> Connect {
        let Packet::Connect(connect) = self.read().await else {
            panic!("expected CONNECT")
        };
        self.write(Packet::ConnAck(ConnAck::new(
            ConnectReturnCode::Success,
            session_present,
        )))
        .await;
        connect
    }

    async fn publication(&mut self) -> Publish {
        let Packet::Publish(publish) = self.read().await else {
            panic!("expected PUBLISH")
        };
        publish
    }
}

async fn listener() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").await.unwrap()
}

fn settings(listener: &TcpListener) -> BrokerSettings {
    BrokerSettings {
        host: "127.0.0.1".into(),
        port: listener.local_addr().unwrap().port(),
        tls: false,
        ca_path: None,
        client_id: "fixtureClient".into(),
        username: None,
        keepalive: Duration::from_secs(30),
    }
}

async fn open(
    connector: &RumqttcConnector,
    clock: &TestClock,
    listener: &TcpListener,
    session_present: bool,
) -> (Box<dyn MqttTransport>, BrokerSocket, Connect) {
    let (client, (broker, connect)) = tokio::join!(
        connector.connect(settings(listener), None, clock.deadline()),
        async {
            let mut socket = BrokerSocket::accept(listener).await;
            let connect = socket.connect(session_present).await;
            (socket, connect)
        }
    );
    (client.unwrap(), broker, connect)
}

fn publication(id: u64, qos: DeliveryQos, deadline: MonoTime) -> PublishRequest {
    PublishRequest {
        event_id: EventId(id),
        deadline,
        topic: "filterlight/fixture/command".into(),
        payload: format!("event-{id}").into_bytes(),
        qos,
        retain: false,
    }
}

#[tokio::test]
async fn qos_zero_reports_transport_acceptance() {
    let listener = listener().await;
    let clock = TestClock::new();
    let connector = RumqttcConnector::new(clock.clone());
    let (mut client, mut broker, connect) = open(&connector, &clock, &listener, false).await;
    assert_eq!(connect.keep_alive, 30);
    assert!(!connect.clean_session);
    let mut request = publication(10, DeliveryQos::AtMostOnce, clock.deadline());
    request.retain = true;
    let (result, wire) = tokio::join!(client.publish(request), broker.publication());

    assert_eq!(
        result,
        PublishReceipt {
            event_id: EventId(10),
            delivery: Delivery::Accepted,
            result: Ok(())
        }
    );
    assert_eq!(wire.qos, rumqttc::QoS::AtMostOnce);
    assert_eq!(wire.pkid, 0);
    assert!(wire.retain);
    assert_eq!(wire.payload.as_ref(), b"event-10");
    client.disconnect().await;
}

#[tokio::test]
async fn qos_one_requires_puback() {
    let listener = listener().await;
    let clock = TestClock::new();
    let connector = RumqttcConnector::new(clock.clone());
    let (mut client, mut broker, _) = open(&connector, &clock, &listener, false).await;
    let deadline = clock.deadline();
    let mut job = tokio::spawn(async move {
        client
            .publish(publication(11, DeliveryQos::AtLeastOnce, deadline))
            .await
    });
    let wire = tokio::select! {
        wire = broker.publication() => wire,
        _ = &mut job => panic!("QoS 1 finished before PUBACK"),
    };
    assert!(!job.is_finished());
    assert_eq!(wire.qos, rumqttc::QoS::AtLeastOnce);
    assert_ne!(wire.pkid, 0);
    assert!(!wire.retain);
    broker.write(Packet::PubAck(PubAck::new(wire.pkid))).await;

    let result = timeout(TEST_LIMIT, job).await.unwrap().unwrap();
    assert_eq!(
        result,
        PublishReceipt {
            event_id: EventId(11),
            delivery: Delivery::Confirmed,
            result: Ok(())
        }
    );
}

#[tokio::test]
async fn wrong_puback_does_not_confirm_a_publication() {
    let listener = listener().await;
    let clock = TestClock::new();
    let connector = RumqttcConnector::new(clock.clone());
    let (mut client, mut broker, _) = open(&connector, &clock, &listener, false).await;
    let (result, ()) = tokio::join!(
        client.publish(publication(12, DeliveryQos::AtLeastOnce, clock.deadline())),
        async {
            let wire = broker.publication().await;
            broker
                .write(Packet::PubAck(PubAck::new(wire.pkid + 1)))
                .await;
        }
    );

    assert_eq!(result.event_id, EventId(12));
    assert_eq!(result.delivery, Delivery::Unknown);
    assert_eq!(result.result, Err(MqttFault::Protocol));
}

#[tokio::test]
async fn lost_puback_preserves_event_identity() {
    let listener = listener().await;
    let clock = TestClock::new();
    let connector = RumqttcConnector::new(clock.clone());
    let (mut client, mut broker, connect) = open(&connector, &clock, &listener, false).await;
    let (result, (first, duplicate, _resumed)) = tokio::join!(
        client.publish(publication(14, DeliveryQos::AtLeastOnce, clock.deadline())),
        async {
            let first = broker.publication().await;
            drop(broker);
            let mut resumed = BrokerSocket::accept(&listener).await;
            let next_connect = resumed.connect(true).await;
            assert_eq!(next_connect.client_id, connect.client_id);
            assert!(!next_connect.clean_session);
            let duplicate = resumed.publication().await;
            resumed
                .write(Packet::PubAck(PubAck::new(duplicate.pkid)))
                .await;
            // Keep the resumed socket open until the client observes PUBACK.
            (first, duplicate, resumed)
        }
    );

    assert_eq!(result.event_id, EventId(14));
    assert_eq!(result.delivery, Delivery::Confirmed);
    assert_eq!(result.result, Ok(()));
    assert_eq!(first.pkid, duplicate.pkid);
    assert_eq!(first.topic, duplicate.topic);
    assert_eq!(first.payload, duplicate.payload);
    assert!(!first.dup);
    assert!(duplicate.dup);
}

#[tokio::test]
async fn disconnect_discards_expired_publications() {
    let listener = listener().await;
    let clock = TestClock::new();
    let connector = RumqttcConnector::new(clock.clone());
    let (mut old, mut broker, _) = open(&connector, &clock, &listener, false).await;
    let (result, ()) = tokio::join!(
        old.publish(publication(1, DeliveryQos::AtLeastOnce, clock.deadline())),
        async {
            let wire = broker.publication().await;
            assert_eq!(wire.payload.as_ref(), b"event-1");
            clock.jump(60);
            drop(broker);
        }
    );
    assert_eq!(result.event_id, EventId(1));
    assert_eq!(result.delivery, Delivery::Unknown);
    assert!(result.result.is_err());
    old.disconnect().await;

    let (mut fresh, mut broker, _) = open(&connector, &clock, &listener, true).await;
    let (accepted, wire) = tokio::join!(
        fresh.publish(publication(2, DeliveryQos::AtMostOnce, clock.deadline())),
        broker.publication(),
    );
    assert_eq!(accepted.event_id, EventId(2));
    assert_eq!(wire.payload.as_ref(), b"event-2");
    assert!(!wire.dup);
}

#[tokio::test]
async fn session_loss_does_not_republish_as_a_new_message() {
    let listener = listener().await;
    let clock = TestClock::new();
    let connector = RumqttcConnector::new(clock.clone());
    let (mut client, mut broker, _) = open(&connector, &clock, &listener, false).await;
    let (result, ()) = tokio::join!(
        client.publish(publication(20, DeliveryQos::AtLeastOnce, clock.deadline())),
        async {
            broker.publication().await;
            drop(broker);
            let mut replacement = BrokerSocket::accept(&listener).await;
            replacement.connect(false).await;
            let mut byte = [0];
            assert_eq!(
                timeout(TEST_LIMIT, replacement.stream.read(&mut byte))
                    .await
                    .unwrap()
                    .unwrap(),
                0
            );
        }
    );

    assert_eq!(result.delivery, Delivery::Unknown);
    assert_eq!(result.result, Err(MqttFault::Disconnected));
}

#[tokio::test]
async fn reconnect_is_attempted_at_most_once() {
    let listener = listener().await;
    let clock = TestClock::new();
    let connector = RumqttcConnector::new(clock.clone());
    let (mut client, mut broker, _) = open(&connector, &clock, &listener, false).await;
    let (result, ()) = tokio::join!(
        client.publish(publication(21, DeliveryQos::AtLeastOnce, clock.deadline())),
        async {
            broker.publication().await;
            drop(broker);
            let mut resumed = BrokerSocket::accept(&listener).await;
            resumed.connect(true).await;
            assert!(resumed.publication().await.dup);
            drop(resumed);
        }
    );
    assert_eq!(result.delivery, Delivery::Unknown);
    assert_eq!(result.result, Err(MqttFault::Disconnected));
}

#[tokio::test]
async fn health_does_not_publish_messages() {
    let listener = listener().await;
    let clock = TestClock::new();
    let connector = RumqttcConnector::new(clock.clone());
    let (mut client, mut broker, _) = open(&connector, &clock, &listener, false).await;
    assert_eq!(client.evidence(), Ok(ConnectionEvidence::ConnAck));

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(30)).await;
    tokio::time::resume();
    assert!(matches!(broker.read().await, Packet::PingReq));
    broker.write(Packet::PingResp).await;

    timeout(TEST_LIMIT, async {
        while client.evidence() == Ok(ConnectionEvidence::ConnAck) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(client.evidence(), Ok(ConnectionEvidence::PingResponse));
    client.disconnect().await;
}

#[tokio::test]
async fn expired_before_admission_is_not_sent() {
    let listener = listener().await;
    let clock = TestClock::new();
    let connector = RumqttcConnector::new(clock.clone());
    let (mut client, mut broker, _) = open(&connector, &clock, &listener, false).await;
    let reply = client
        .publish(publication(9, DeliveryQos::AtLeastOnce, clock.now()))
        .await;
    assert_eq!(
        reply,
        PublishReceipt {
            event_id: EventId(9),
            delivery: Delivery::NotSent,
            result: Err(MqttFault::Timeout)
        }
    );
    client.disconnect().await;
    let mut byte = [0];
    assert_eq!(
        timeout(TEST_LIMIT, broker.stream.read(&mut byte))
            .await
            .unwrap()
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn authentication_refusal_is_typed_and_diagnostics_are_redacted() {
    let listener = listener().await;
    let clock = TestClock::new();
    let connector = RumqttcConnector::new(clock.clone());
    let mut settings = settings(&listener);
    settings.username = Some("fixture-user".into());
    let password = SecretLease::new(Box::from(b"synthetic-token".as_slice()));
    let (reply, ()) = tokio::join!(
        connector.connect(settings, Some(password), clock.deadline()),
        async {
            let mut broker = BrokerSocket::accept(&listener).await;
            let Packet::Connect(connect) = broker.read().await else {
                panic!("expected CONNECT")
            };
            assert!(
                connect
                    .login
                    .is_some_and(|login| login.validate("fixture-user", "synthetic-token"))
            );
            broker
                .write(Packet::ConnAck(ConnAck::new(
                    ConnectReturnCode::NotAuthorized,
                    false,
                )))
                .await;
        }
    );
    assert!(matches!(reply, Err(MqttFault::Authentication)));
    assert_eq!(
        PluginFault::from(MqttFault::Authentication).code,
        MQTT_AUTH_FAILED.0
    );
    assert_eq!(
        MqttFault::Authentication.to_string(),
        "MQTT authentication failed"
    );
}

#[cfg(windows)]
#[tokio::test]
async fn invalid_server_certificate_is_rejected() {
    use native_tls::{Identity, TlsAcceptor};
    use std::{path::Path, process::Command};

    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/create-test-identity.ps1");
    let mut output = Command::new("pwsh")
        .args(["-NoLogo", "-NoProfile", "-File"])
        .arg(script)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "could not generate loopback certificate"
    );
    let identity = Identity::from_pkcs12(&output.stdout, "fixture").unwrap();
    output.stdout.fill(0);
    let acceptor = tokio_native_tls::TlsAcceptor::from(TlsAcceptor::new(identity).unwrap());
    let listener = listener().await;
    let clock = TestClock::new();
    let connector = RumqttcConnector::new(clock.clone());
    let mut settings = settings(&listener);
    settings.tls = true;
    let (result, accepted) =
        tokio::join!(connector.connect(settings, None, clock.deadline()), async {
            let (socket, _) = timeout(TEST_LIMIT, listener.accept())
                .await
                .unwrap()
                .unwrap();
            timeout(TEST_LIMIT, acceptor.accept(socket)).await.unwrap()
        });

    assert!(matches!(result, Err(MqttFault::Tls)));
    if let Ok(mut stream) = accepted {
        let mut byte = [0];
        let read = timeout(TEST_LIMIT, stream.read(&mut byte)).await.unwrap();
        assert!(
            matches!(read, Err(_) | Ok(0)),
            "TLS rejection leaked MQTT CONNECT"
        );
    }
}

#[derive(Default)]
struct FixtureSecrets(AtomicUsize);

impl SecretPort for FixtureSecrets {
    fn read(
        &self,
        _reference: SecretRef,
        _deadline: MonoTime,
    ) -> PluginFuture<Result<SecretLease, HostFault>> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Box::pin(async { Ok(SecretLease::new(Box::from(b"synthetic-token".as_slice()))) })
    }
}

#[tokio::test]
async fn registered_plugin_routes_actions_and_probes_to_the_same_connection() {
    let listener = listener().await;
    let clock = TestClock::new();
    let secrets = Arc::new(FixtureSecrets::default());
    let (manifest, plugin) = registration(clock.clone(), secrets.clone());
    assert_eq!(manifest.actions[0].id.0, "publish");
    assert_eq!(manifest.actions[0].execution, ExecutionKind::Instant);
    assert!(!manifest.actions[0].supports_cancel);
    assert_eq!(manifest.actions[1].id.0, "miboxer_blink");
    assert_eq!(manifest.actions[1].execution, ExecutionKind::Instant);
    assert!(!manifest.actions[1].supports_cancel);
    assert!(!manifest.actions[1].supports_restore);
    let target = TargetHandle {
        id: TargetId("fixture".into()),
        generation: Generation(5),
    };
    let config = serde_json::json!({
        "broker": "127.0.0.1", "port": listener.local_addr().unwrap().port(), "username": "fixture-user"
    }).to_string();
    let reference = SecretRef::parse("secret://mqtt/fixture").unwrap();
    let (setup, (mut broker, connect)) = tokio::join!(
        plugin.setup(SetupContext {
            target: target.clone(),
            settings: ValidateContext {
                config: config.into(),
                references: [("password".into(), reference)].into(),
            },
            secrets: BTreeMap::new(),
            deadline: clock.deadline(),
        }),
        async {
            let mut broker = BrokerSocket::accept(&listener).await;
            let connect = broker.connect(false).await;
            (broker, connect)
        }
    );
    assert_eq!(setup.unwrap(), target);
    assert!(
        connect
            .login
            .is_some_and(|login| login.validate("fixture-user", "synthetic-token"))
    );
    assert_eq!(secrets.0.load(Ordering::Relaxed), 1);

    plugin
        .probe(Probe {
            target: target.clone(),
            deadline: clock.deadline(),
        })
        .await
        .unwrap();
    let request = |id, action: &str, params| Execution {
        id: ExecutionId(id),
        intent: Intent {
            id: IntentId(8),
            run: RunId(9),
            seq: 10,
            session: None,
            target: target.clone(),
            resource: ResourceKey("fixture-broker".into()),
            action: ActionId(action.into()),
            params,
            priority: 10,
            start_deadline: clock.deadline(),
            duration: Duration::ZERO,
        },
        deadline: clock.deadline(),
        cancellation: Arc::new(FakeCancellation::default()),
    };
    let publish =
        encode_invocation(EventId(22), r#"{"topic":"fixture/command","payload":"ON"}"#).unwrap();
    let blink = encode_invocation(EventId(23), r#"{"device":"desk_strip"}"#).unwrap();
    let (result, wire) = tokio::join!(
        plugin.execute(request(7, "publish", publish.clone())),
        broker.publication()
    );
    assert!(matches!(
        result,
        ExecutionCompletion::Finished(ActionResult {
            execution_id: ExecutionId(7),
            generation: Generation(5),
            delivery: Delivery::Accepted,
            outcome: ExecutionOutcome::Success,
            ..
        })
    ));
    assert_eq!(wire.payload.as_ref(), b"ON");
    assert_eq!(wire.topic, "fixture/command");

    for (action, params) in [
        ("miboxer_blink", publish),
        ("publish", blink.clone()),
        ("unknown", blink.clone()),
    ] {
        assert!(matches!(
            plugin.execute(request(8, action, params)).await,
            ExecutionCompletion::Finished(ActionResult {
                delivery: Delivery::NotSent,
                outcome: ExecutionOutcome::Failed(PluginFault {
                    code: ProblemCode("mqtt.invalid_config"),
                    kind: FaultKind::Rejected,
                }),
                ..
            })
        ));
    }
    let (result, wire) = tokio::join!(
        plugin.execute(request(9, "miboxer_blink", blink)),
        broker.publication()
    );
    assert!(matches!(
        result,
        ExecutionCompletion::Finished(ActionResult {
            execution_id: ExecutionId(9),
            generation: Generation(5),
            delivery: Delivery::Accepted,
            outcome: ExecutionOutcome::Success,
            ..
        })
    ));
    assert_eq!(wire.topic, "zigbee2mqtt/desk_strip/set");
    assert_eq!(wire.payload.as_ref(), br#"{"effect":"blink"}"#);
    assert_eq!(wire.qos, rumqttc::QoS::AtMostOnce);
    assert!(!wire.retain);

    assert_eq!(secrets.0.load(Ordering::Relaxed), 1);
    plugin.teardown(target.clone()).await.unwrap();
    assert!(
        plugin
            .probe(Probe {
                target,
                deadline: clock.deadline()
            })
            .await
            .is_err()
    );
}

#[test]
fn embedded_manifest_schemas_and_runtime_reject_invalid_settings() {
    let config = serde_json::from_str(CONFIG_SCHEMA).unwrap();
    let validator = jsonschema::validator_for(&config).unwrap();
    let valid = include_str!("../fixtures/settings-valid.json");
    let invalid = include_str!("../fixtures/settings-plaintext-invalid.json");
    for (fixture, expected) in [(valid, true), (invalid, false)] {
        assert_eq!(
            validator.is_valid(&serde_json::from_str(fixture).unwrap()),
            expected
        );
        let context = ValidateContext {
            config: Arc::from(fixture),
            references: BTreeMap::new(),
        };
        assert_eq!(
            TargetSettings::parse(&context, "fixture".into()).is_ok(),
            expected
        );
    }
    let params = serde_json::from_str(PARAMS_SCHEMA).unwrap();
    let validator = jsonschema::validator_for(&params).unwrap();
    for (value, expected) in [
        (
            r#"{"topic":"fixture/command","payload":{"state":"ok"}}"#,
            true,
        ),
        (r#"{"topic":"fixture/+","payload":"ON"}"#, false),
        (r#"{"topic":"fixture","payload":"ON","qos":2}"#, false),
    ] {
        assert_eq!(
            validator.is_valid(&serde_json::from_str(value).unwrap()),
            expected
        );
        assert_eq!(encode_invocation(EventId(1), value).is_ok(), expected);
    }
    let contextual = ValidateContext {
        config: Arc::from(r#"{"broker":"example.invalid"}"#),
        references: [(
            "password".into(),
            SecretRef::parse("secret://fixture/password").unwrap(),
        )]
        .into(),
    };
    assert!(TargetSettings::parse(&contextual, "fixture".into()).is_err());
    let defaults = TargetSettings::parse(
        &ValidateContext {
            config: Arc::from(r#"{"broker":"[::1]"}"#),
            references: BTreeMap::new(),
        },
        "fixture".into(),
    )
    .unwrap();
    assert_eq!(defaults.broker.host, "::1");
    assert_eq!(defaults.broker.port, 1883);
    assert_eq!(defaults.broker.keepalive, Duration::from_secs(30));
    let params = encode_invocation(
        EventId(1),
        r#"{"topic":"fixture","payload":{"state":"ok"}}"#,
    )
    .unwrap();
    let request = decode_invocation("publish", &params, MonoTime::default()).unwrap();
    assert_eq!(request.payload, br#"{"state":"ok"}"#);
    assert_eq!(request.qos, DeliveryQos::AtMostOnce);
    assert!(!request.retain);
}

#[test]
fn miboxer_blink_schema_and_runtime_require_a_single_device_name() {
    let schema = serde_json::from_str(MIBOXER_BLINK_SCHEMA).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let max_device = "a".repeat(64);
    let too_long = "a".repeat(65);
    for (name, expected) in [
        ("0", true),
        ("desk_strip-2", true),
        ("all-strips", true),
        (max_device.as_str(), true),
        (too_long.as_str(), false),
        ("", false),
        ("_desk", false),
        ("-desk", false),
        ("desk/strip", false),
        ("desk+", false),
        ("#", false),
        ("desk.strip", false),
        ("desk strip", false),
        ("desk\n", false),
        ("déploiement", false),
        ("bridge", false),
        ("BRIDGE", false),
        ("all", false),
        ("All", false),
    ] {
        let value = serde_json::json!({"device": name});
        let raw_invocation = serde_json::json!({"eventId": 1, "params": value});
        assert_eq!(validator.is_valid(&value), expected, "{name:?}");
        assert_eq!(
            encode_invocation(EventId(1), &value.to_string()).is_ok(),
            expected,
            "{name:?}"
        );
        assert_eq!(
            decode_invocation(
                "miboxer_blink",
                &raw_invocation.to_string(),
                MonoTime::default()
            )
            .is_ok(),
            expected,
            "{name:?}"
        );
    }
    for value in [
        serde_json::json!({}),
        serde_json::json!({"device": null}),
        serde_json::json!({"device": 55}),
        serde_json::json!({"device": "desk_strip", "topic": "another/route"}),
        serde_json::json!({"device": "desk_strip", "payload": "ON"}),
        serde_json::json!({"device": "desk_strip", "qos": 1, "retain": true}),
        serde_json::json!({"device": "desk_strip", "topic": "arbitrary", "payload": "ON"}),
    ] {
        assert!(!validator.is_valid(&value), "{value}");
        assert!(
            encode_invocation(EventId(1), &value.to_string()).is_err(),
            "{value}"
        );
    }
}
