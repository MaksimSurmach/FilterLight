use crate::MqttFault;
use fl_domain::{
    action::{Delivery, PluginFuture},
    ids::{EventId, SecretLease},
    time::MonoTime,
};
use std::{future::Future, path::PathBuf, pin::Pin, time::Duration};

#[derive(Clone)]
pub struct BrokerSettings {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub ca_path: Option<PathBuf>,
    pub client_id: String,
    pub username: Option<String>,
    pub keepalive: Duration,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeliveryQos {
    AtMostOnce,
    AtLeastOnce,
}

pub struct PublishRequest {
    pub event_id: EventId,
    pub deadline: MonoTime,
    pub topic: String,
    pub payload: Vec<u8>,
    pub qos: DeliveryQos,
    pub retain: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConnectionEvidence {
    ConnAck,
    PingResponse,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublishReceipt {
    pub event_id: EventId,
    pub delivery: Delivery,
    pub result: Result<(), MqttFault>,
}

pub type TransportFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// One connection and its driver. Keep it worker-owned until disconnect joins
/// the driver. Transports must never retain old publications across instances.
pub trait MqttTransport: Send {
    fn publish(&mut self, request: PublishRequest) -> TransportFuture<'_, PublishReceipt>;
    fn evidence(&self) -> Result<ConnectionEvidence, MqttFault>;
    fn disconnect(&mut self) -> TransportFuture<'_, ()>;
}

pub trait MqttConnector: Send + Sync {
    fn connect(
        &self,
        broker: BrokerSettings,
        password: Option<SecretLease>,
        deadline: MonoTime,
    ) -> PluginFuture<Result<Box<dyn MqttTransport>, MqttFault>>;
}
