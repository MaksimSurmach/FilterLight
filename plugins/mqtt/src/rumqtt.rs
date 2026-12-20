use crate::{
    BrokerSettings, ConnectionEvidence, DeliveryQos, MAX_INPUT_BYTES, MqttConnector, MqttFault,
    MqttTransport, PublishReceipt, PublishRequest, TransportFuture, deadline_at,
};
use fl_domain::{
    action::{Delivery, PluginFuture},
    ids::{EventId, SecretLease},
    time::{Clock, MonoTime},
};
use native_tls::{Certificate, Protocol, TlsConnector};
use rumqttc::{
    AsyncClient, ConnectReturnCode, ConnectionError, Event, EventLoop, Incoming, MqttOptions,
    Outgoing, QoS, Request, StateError, Transport,
};
use std::{future, sync::Arc};
use tokio::{
    io::AsyncReadExt,
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
    time::{Instant, sleep_until, timeout_at},
};

const MAX_CERTIFICATE_BYTES: u64 = 256 * 1024;
const MAX_PACKET_BYTES: usize = MAX_INPUT_BYTES + 2 * 1024;

pub struct RumqttcConnector {
    clock: Arc<dyn Clock>,
}

impl RumqttcConnector {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self { clock }
    }
}

impl MqttConnector for RumqttcConnector {
    fn connect(
        &self,
        broker: BrokerSettings,
        password: Option<SecretLease>,
        deadline: MonoTime,
    ) -> PluginFuture<Result<Box<dyn MqttTransport>, MqttFault>> {
        let clock = self.clock.clone();
        Box::pin(async move {
            let at = deadline_at(&*clock, deadline)?;
            let session = timeout_at(at, connect(broker, password, clock))
                .await
                .map_err(|_| MqttFault::Timeout)??;
            Ok(Box::new(session) as Box<dyn MqttTransport>)
        })
    }
}

async fn connect(
    broker: BrokerSettings,
    password: Option<SecretLease>,
    clock: Arc<dyn Clock>,
) -> Result<Session, MqttFault> {
    if broker.client_id.is_empty()
        || broker.client_id.starts_with(' ')
        || broker.keepalive.as_secs() < 5
        || broker.port == 0
    {
        return Err(MqttFault::Invalid);
    }
    let mut options = MqttOptions::new(broker.client_id, broker.host, broker.port);
    options
        .set_keep_alive(broker.keepalive)
        .set_clean_session(false)
        .set_inflight(1)
        .set_max_packet_size(MAX_PACKET_BYTES, MAX_PACKET_BYTES);
    if broker.tls {
        options.set_transport(Transport::tls_with_config(
            tls_connector(broker.ca_path).await?.into(),
        ));
    }
    if let Some(username) = broker.username {
        let password = match password.as_ref() {
            Some(password) => {
                let bytes = password.expose();
                if bytes.is_empty() || bytes.len() > u16::MAX as usize {
                    return Err(MqttFault::Authentication);
                }
                std::str::from_utf8(bytes).map_err(|_| MqttFault::Authentication)?
            }
            None => "",
        };
        options.set_credentials(username, password);
    } else if password.is_some() {
        return Err(MqttFault::Authentication);
    }
    drop(password);

    let (client, mut events) = AsyncClient::new(options, 1);
    match events.poll().await.map_err(connection_fault)? {
        Event::Incoming(Incoming::ConnAck(_)) => {}
        _ => return Err(MqttFault::Protocol),
    }
    let (sender, commands) = mpsc::channel(1);
    let (link, evidence) = watch::channel(Ok(ConnectionEvidence::ConnAck));
    let task = tokio::spawn(drive(client, events, commands, link, clock.clone()));
    Ok(Session {
        sender,
        evidence,
        task: Some(task),
        clock,
    })
}

async fn tls_connector(path: Option<std::path::PathBuf>) -> Result<TlsConnector, MqttFault> {
    let mut builder = TlsConnector::builder();
    builder.min_protocol_version(Some(Protocol::Tlsv12));
    if let Some(path) = path {
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|_| MqttFault::Invalid)?;
        let mut bytes = Vec::new();
        file.take(MAX_CERTIFICATE_BYTES + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| MqttFault::Invalid)?;
        if bytes.len() as u64 > MAX_CERTIFICATE_BYTES {
            return Err(MqttFault::Invalid);
        }
        let certificate = Certificate::from_pem(&bytes)
            .or_else(|_| Certificate::from_der(&bytes))
            .map_err(|_| MqttFault::Invalid)?;
        builder.add_root_certificate(certificate);
    }
    builder.build().map_err(|_| MqttFault::Tls)
}

struct Session {
    sender: mpsc::Sender<Command>,
    evidence: watch::Receiver<Result<ConnectionEvidence, MqttFault>>,
    task: Option<JoinHandle<()>>,
    clock: Arc<dyn Clock>,
}

impl Session {
    async fn stop(&mut self) {
        if let Some(task) = self.task.as_mut() {
            task.abort();
            let _joined = task.await;
            self.task = None;
        }
    }

    async fn publish_request(&mut self, request: PublishRequest) -> PublishReceipt {
        let event_id = request.event_id;
        let not_sent = |fault| failed(event_id, fault, Delivery::NotSent);
        let deadline = match deadline_at(&*self.clock, request.deadline) {
            Ok(deadline) => deadline,
            Err(error) => return not_sent(error),
        };
        if let Err(fault) = self.evidence() {
            return not_sent(fault);
        }

        let (reply, result) = oneshot::channel();
        if let Err(error) = self.sender.try_send(Command {
            request,
            deadline,
            reply,
        }) {
            return not_sent(match error {
                mpsc::error::TrySendError::Full(_) => MqttFault::Busy,
                mpsc::error::TrySendError::Closed(_) => MqttFault::Disconnected,
            });
        }
        match timeout_at(deadline, result).await {
            Ok(Ok(receipt)) => receipt,
            Ok(Err(_)) => failed(
                event_id,
                self.evidence().err().unwrap_or(MqttFault::Disconnected),
                Delivery::Unknown,
            ),
            Err(_) => {
                self.stop().await;
                failed(event_id, MqttFault::Timeout, Delivery::Unknown)
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl MqttTransport for Session {
    fn publish(&mut self, request: PublishRequest) -> TransportFuture<'_, PublishReceipt> {
        Box::pin(self.publish_request(request))
    }

    fn evidence(&self) -> Result<ConnectionEvidence, MqttFault> {
        self.evidence.borrow().and_then(|evidence| {
            if self.task.as_ref().is_some_and(|task| !task.is_finished()) {
                Ok(evidence)
            } else {
                Err(MqttFault::Disconnected)
            }
        })
    }

    fn disconnect(&mut self) -> TransportFuture<'_, ()> {
        Box::pin(self.stop())
    }
}

struct Command {
    request: PublishRequest,
    deadline: Instant,
    reply: oneshot::Sender<PublishReceipt>,
}

struct Flight {
    event_id: EventId,
    deadline: Instant,
    expires_at: MonoTime,
    qos: DeliveryQos,
    reply: oneshot::Sender<PublishReceipt>,
    packet_id: Option<u16>,
    resumed: bool,
    waiting_connack: bool,
}

enum Next {
    Event(Result<Event, ConnectionError>),
    Deadline,
    Closed,
}

async fn drive(
    client: AsyncClient,
    mut events: EventLoop,
    mut commands: mpsc::Receiver<Command>,
    link: watch::Sender<Result<ConnectionEvidence, MqttFault>>,
    clock: Arc<dyn Clock>,
) {
    let mut flight = None;
    let fault = loop {
        if flight
            .as_ref()
            .is_some_and(|current: &Flight| clock.now() >= current.expires_at)
        {
            break MqttFault::Timeout;
        }
        match next(&client, &mut events, &mut commands, &mut flight, &*clock).await {
            Next::Closed => break MqttFault::Disconnected,
            Next::Deadline => break MqttFault::Timeout,
            Next::Event(Ok(event)) => {
                if let Err(fault) = observe(event, &link, &mut flight) {
                    break fault;
                }
            }
            Next::Event(Err(error)) => {
                let fault = connection_fault(error);
                if flight.as_mut().is_some_and(|current| {
                    fault == MqttFault::Disconnected && resume(&mut events, current, &*clock)
                }) {
                    continue;
                }
                break fault;
            }
        }
    };
    let _previous = link.send_replace(Err(fault));
    // Drop the event loop before finishing the request, including any queued
    // packets from an unroutable or expired attempt.
    drop(events);
    drop(client);
    if let Some(flight) = flight {
        let _reply = flight
            .reply
            .send(failed(flight.event_id, fault, Delivery::Unknown));
    }
}

async fn next(
    client: &AsyncClient,
    events: &mut EventLoop,
    commands: &mut mpsc::Receiver<Command>,
    flight: &mut Option<Flight>,
    clock: &dyn Clock,
) -> Next {
    // Keep an in-progress poll pinned when admitting a command. Cancelling it
    // midway through a socket write is reserved for discarding this connection.
    let network = events.poll();
    tokio::pin!(network);
    loop {
        let deadline = flight.as_ref().map(|current| current.deadline);
        tokio::select! {
            biased;
            _ = wait_deadline(deadline) => return Next::Deadline,
            command = commands.recv(), if flight.is_none() => {
                let Some(command) = command else { return Next::Closed };
                *flight = admit(client, command, clock);
            }
            event = &mut network => return Next::Event(event),
        }
    }
}

async fn wait_deadline(deadline: Option<Instant>) {
    if let Some(deadline) = deadline {
        sleep_until(deadline).await;
    } else {
        future::pending::<()>().await;
    }
}

fn admit(client: &AsyncClient, command: Command, clock: &dyn Clock) -> Option<Flight> {
    let Command {
        request,
        deadline,
        reply,
    } = command;
    if reply.is_closed() {
        return None;
    }
    let PublishRequest {
        event_id,
        topic,
        payload,
        qos,
        retain,
        deadline: expires_at,
    } = request;
    if Instant::now() >= deadline || clock.now() >= expires_at {
        let _reply = reply.send(failed(event_id, MqttFault::Timeout, Delivery::NotSent));
        return None;
    }
    let wire_qos = match qos {
        DeliveryQos::AtMostOnce => QoS::AtMostOnce,
        DeliveryQos::AtLeastOnce => QoS::AtLeastOnce,
    };
    if client
        .try_publish(topic, wire_qos, retain, payload)
        .is_err()
    {
        let _reply = reply.send(failed(event_id, MqttFault::Busy, Delivery::NotSent));
        return None;
    }
    Some(Flight {
        event_id,
        deadline,
        expires_at,
        qos,
        reply,
        packet_id: None,
        resumed: false,
        waiting_connack: false,
    })
}

fn observe(
    event: Event,
    link: &watch::Sender<Result<ConnectionEvidence, MqttFault>>,
    flight: &mut Option<Flight>,
) -> Result<(), MqttFault> {
    let delivery = match event {
        Event::Incoming(Incoming::ConnAck(ack)) => {
            if !flight
                .as_ref()
                .is_some_and(|current| current.waiting_connack && ack.session_present)
            {
                return Err(MqttFault::Disconnected);
            }
            if let Some(current) = flight.as_mut() {
                current.waiting_connack = false;
            }
            let _previous = link.send_replace(Ok(ConnectionEvidence::ConnAck));
            return Ok(());
        }
        Event::Incoming(Incoming::PingResp) => {
            let _previous = link.send_replace(Ok(ConnectionEvidence::PingResponse));
            return Ok(());
        }
        Event::Outgoing(Outgoing::Publish(0))
            if flight
                .as_ref()
                .is_some_and(|current| current.qos == DeliveryQos::AtMostOnce) =>
        {
            Delivery::Accepted
        }
        Event::Outgoing(Outgoing::Publish(id)) if id > 0 => {
            let current = flight.as_mut().ok_or(MqttFault::Protocol)?;
            if current.qos != DeliveryQos::AtLeastOnce
                || current.packet_id.is_some_and(|known| known != id)
            {
                return Err(MqttFault::Protocol);
            }
            current.packet_id = Some(id);
            return Ok(());
        }
        Event::Incoming(Incoming::PubAck(ack)) => {
            if !flight.as_ref().is_some_and(|current| {
                current.packet_id == Some(ack.pkid) && !current.waiting_connack
            }) {
                return Err(MqttFault::Protocol);
            }
            Delivery::Confirmed
        }
        _ => return Ok(()),
    };
    let current = flight.take().ok_or(MqttFault::Protocol)?;
    let _reply = current.reply.send(PublishReceipt {
        event_id: current.event_id,
        delivery,
        result: Ok(()),
    });
    Ok(())
}

fn resume(events: &mut EventLoop, flight: &mut Flight, clock: &dyn Clock) -> bool {
    if flight.qos != DeliveryQos::AtLeastOnce
        || flight.resumed
        || flight.reply.is_closed()
        || clock.now() >= flight.expires_at
        || Instant::now() >= flight.deadline
        || events.pending.len() != 1
    {
        return false;
    }
    let Some(Request::Publish(publish)) = events.pending.front_mut() else {
        return false;
    };
    if publish.qos != QoS::AtLeastOnce
        || publish.pkid == 0
        || flight.packet_id.is_some_and(|known| known != publish.pkid)
    {
        return false;
    }
    // rumqttc kept this in-flight packet and its original identifier. Resume
    // only if the broker acknowledges the same session, and mark the wire DUP.
    publish.dup = true;
    flight.packet_id = Some(publish.pkid);
    flight.resumed = true;
    flight.waiting_connack = true;
    true
}

fn connection_fault(fault: ConnectionError) -> MqttFault {
    match fault {
        ConnectionError::ConnectionRefused(
            ConnectReturnCode::BadUserNamePassword | ConnectReturnCode::NotAuthorized,
        ) => MqttFault::Authentication,
        ConnectionError::ConnectionRefused(ConnectReturnCode::BadClientId) => MqttFault::Invalid,
        ConnectionError::ConnectionRefused(ConnectReturnCode::ServiceUnavailable)
        | ConnectionError::Io(_)
        | ConnectionError::RequestsDone
        | ConnectionError::MqttState(
            StateError::Io(_) | StateError::ConnectionAborted | StateError::AwaitPingResp,
        ) => MqttFault::Disconnected,
        ConnectionError::Tls(_) => MqttFault::Tls,
        ConnectionError::NetworkTimeout | ConnectionError::FlushTimeout => MqttFault::Timeout,
        _ => MqttFault::Protocol,
    }
}

pub(crate) fn failed(event_id: EventId, fault: MqttFault, delivery: Delivery) -> PublishReceipt {
    PublishReceipt {
        event_id,
        delivery,
        result: Err(fault),
    }
}
