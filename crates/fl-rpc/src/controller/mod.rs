//! Transport-independent, actor-owned controller for FilterLight's v1 RPC.
mod commands;
mod diagnostics;
mod fault;
mod operations;

pub use commands::Command;
pub use diagnostics::DiagnosticFacts;
pub use fault::RpcFault;
pub use operations::MAX_OPERATIONS;

use crate::authorization::{Caller, HostMethod, Method, UI_METHODS, resolve};
use crate::subscriptions::{CAPACITY, Subscriptions};
use fl_contracts::generated::{
    AppView, HelloResult, Jsonrpc, RpcRequest, RpcRequestId, RpcResponse, RpcResponseId,
    StateDelta, UiMethod,
};
use fl_contracts::{ContractValidator, SchemaSetupError, SchemaValidator, decode};
use fl_domain::{ids::OperationId, time::MonoTime};
use fl_engine::modes::ExecutionMode;
use operations::{Operations, receipt, safe_output};
use serde::Serialize;
use serde_json::{Value, json};

pub const API_VERSION: &str = "1.0.0";
pub const MAX_RPC_BYTES: usize = 64 * 1024;
const MAX_ID: i64 = 9_007_199_254_740_991;
const REQUEST_SCHEMA: &str = "https://filterlight.local/schemas/rpc/request.schema.json";
const STATUS_SCHEMA: &str = "https://filterlight.local/schemas/domain/app-view.schema.json";
const DELTA_SCHEMA: &str = "https://filterlight.local/schemas/domain/state-delta.schema.json";

pub struct ApplicationRequest {
    pub caller: Caller,
    pub method: Method,
    pub command: Command,
    /// Available for long operations. Keep it only after accepting the work.
    pub operation: Option<OperationId>,
}

pub enum ApplicationReply {
    Immediate(Value),
    Pending,
    Diagnostics(DiagnosticFacts),
}

/// The port runs on the authoritative actor. It validates domain references
/// and accepts durable work without waiting for platform or plugin I/O.
pub trait ApplicationPort {
    /// Use the same monotonic clock as Controller::advance.
    fn now(&self) -> MonoTime;
    fn supports(&self, method: &Method) -> bool;
    fn execution_mode(&self) -> ExecutionMode {
        ExecutionMode::Paused
    }
    fn call(&mut self, request: ApplicationRequest) -> Result<ApplicationReply, RpcFault>;
}

pub struct Controller {
    validator: ContractValidator,
    subscriptions: Subscriptions,
    operations: Operations,
    now: MonoTime,
}

impl Controller {
    pub fn new() -> Result<Self, SchemaSetupError> {
        Ok(Self {
            validator: ContractValidator::new()?,
            subscriptions: Subscriptions::default(),
            operations: Operations::default(),
            now: MonoTime::default(),
        })
    }

    /// Transport entry point when the request envelope has not been decoded.
    pub fn receive(
        &mut self,
        caller: Caller,
        bytes: &[u8],
        app: &mut (impl ApplicationPort + ?Sized),
    ) -> Value {
        if bytes.len() > MAX_RPC_BYTES {
            return wire_fault(None, &RpcFault::InvalidRequest);
        }
        let value: Value = match serde_json::from_slice(bytes) {
            Ok(value) => value,
            Err(_) => return wire_fault(None, &RpcFault::Parse),
        };
        let id = value.get("id").and_then(json_id);
        let request = match decode(REQUEST_SCHEMA, value, &self.validator) {
            Ok(value) => value,
            Err(_) => return wire_fault(id, &RpcFault::InvalidRequest),
        };
        self.respond(caller, request, app)
    }

    /// A transport which has already validated the shared request can use this
    /// form to include structured fault paths and avoid reparsing the packet.
    pub fn respond(
        &mut self,
        caller: Caller,
        request: RpcRequest,
        app: &mut (impl ApplicationPort + ?Sized),
    ) -> Value {
        let id = request_id(&request.id);
        match self.dispatch(caller, request, app) {
            Ok(response) => serde_json::to_value(response)
                .unwrap_or_else(|_| wire_fault(id, &RpcFault::Internal)),
            Err(fault) => wire_fault(id, &fault),
        }
    }

    pub fn dispatch(
        &mut self,
        caller: Caller,
        request: RpcRequest,
        app: &mut (impl ApplicationPort + ?Sized),
    ) -> Result<RpcResponse, RpcFault> {
        let id = request_id(&request.id).ok_or(RpcFault::InvalidRequest)?;
        if request.method.is_empty() {
            return Err(RpcFault::InvalidRequest);
        }
        // Authority is checked before decoding any method-specific data.
        let method = resolve(caller, &request.method)?;
        if !self.supports(app, &method) {
            return Err(RpcFault::MethodNotFound);
        }
        let params = commands::named(request.params)?;
        let result = match &method {
            Method::Ui(UiMethod::CoreHello) => {
                commands::empty(&params)?;
                self.hello(caller, app)?
            }
            Method::Ui(UiMethod::StatusSubscribe) => {
                commands::empty(&params)?;
                let (revision, snapshot) = self.snapshot(caller, app)?;
                check_snapshot_size(&id, &snapshot)?;
                self.subscriptions.subscribe(caller, revision)?;
                // Enrollment and its initial snapshot are atomic on the actor.
                snapshot
            }
            Method::Ui(UiMethod::StatusSnapshot) => {
                commands::empty(&params)?;
                let (revision, snapshot) = self.snapshot(caller, app)?;
                check_snapshot_size(&id, &snapshot)?;
                self.subscriptions.resynchronize(caller, revision)?;
                snapshot
            }
            Method::Ui(UiMethod::StatusUnsubscribe) => {
                commands::empty(&params)?;
                self.subscriptions.unsubscribe(caller);
                Value::Null
            }
            _ => self.application_call(caller, method, params, app)?,
        };
        let response = RpcResponse {
            error: None,
            id: Some(id),
            jsonrpc: Jsonrpc::The20,
            result: Some(result),
        };
        // Bound the complete envelope for typed callers as well as serialized transports.
        if !fits_wire(&response) {
            return Err(RpcFault::ResponseTooLarge);
        }
        Ok(response)
    }

    pub fn next_deadline(&self) -> Option<MonoTime> {
        self.operations.next_deadline()
    }

    pub fn advance(&mut self, now: MonoTime) {
        self.now = self.now.max(now);
        self.operations.expire(self.now);
    }

    pub fn complete_operation(
        &mut self,
        operation: OperationId,
        result: Result<Value, RpcFault>,
    ) -> bool {
        self.operations.complete(operation, result, &self.validator)
    }

    pub fn publish_delta(&mut self, delta: StateDelta) -> Result<(), RpcFault> {
        self.publish_delta_value(wire(delta)?)
    }

    /// The producer can keep the schema's section-specific projection as
    /// JSON. Validate its exact wire shape before copying it to subscribers.
    pub fn publish_delta_value(&mut self, params: Value) -> Result<(), RpcFault> {
        let (Some(from), Some(to)) = (
            params.get("fromRevision").and_then(Value::as_u64),
            params.get("toRevision").and_then(Value::as_u64),
        ) else {
            return Err(RpcFault::Internal);
        };
        if from >= to {
            return Err(RpcFault::Internal);
        }
        self.validator
            .validate(DELTA_SCHEMA, &params)
            .map_err(|_| RpcFault::Internal)?;
        let packet = json!({ "jsonrpc": "2.0", "method": "status.delta", "params": params });
        if !fits_wire(&packet) {
            self.subscriptions.missed_delta(from, to);
        } else {
            self.subscriptions.publish(from, to, packet);
        }
        Ok(())
    }

    /// Deliver only messages scoped to the authenticated connection. The
    /// adapter sends the RPC response before polling its notification stream.
    pub fn drain_notifications(&mut self, caller: Caller, limit: usize) -> Vec<Value> {
        (0..limit.min(CAPACITY))
            .map_while(|_| {
                self.operations
                    .next(caller)
                    .or_else(|| self.subscriptions.next(caller))
            })
            .collect()
    }

    /// Remove the caller's mailboxes. Accepted domain work still settles
    /// through the actor and appears in subsequent snapshots.
    pub fn disconnect(&mut self, caller: Caller) {
        self.subscriptions.unsubscribe(caller);
        self.operations.disconnect(caller);
    }

    fn supports(&self, app: &(impl ApplicationPort + ?Sized), method: &Method) -> bool {
        match method {
            Method::Ui(UiMethod::CoreHello) => true,
            Method::Ui(UiMethod::StatusSubscribe | UiMethod::StatusUnsubscribe) => {
                app.supports(&Method::Ui(UiMethod::StatusSnapshot))
            }
            _ => app.supports(method),
        }
    }

    fn hello(
        &self,
        caller: Caller,
        app: &(impl ApplicationPort + ?Sized),
    ) -> Result<Value, RpcFault> {
        let mut capabilities: Vec<_> = UI_METHODS
            .iter()
            .cloned()
            .map(Method::Ui)
            .filter(|method| self.supports(app, method))
            .map(|method| method.name().to_owned())
            .collect();
        if caller == Caller::Host {
            capabilities.extend(
                HostMethod::ALL
                    .iter()
                    .copied()
                    .map(Method::Host)
                    .filter(|method| self.supports(app, method))
                    .map(|method| method.name().to_owned()),
            );
        }
        wire(HelloResult {
            api_version: API_VERSION.to_owned(),
            capabilities,
        })
    }

    fn snapshot(
        &self,
        caller: Caller,
        app: &mut (impl ApplicationPort + ?Sized),
    ) -> Result<(u64, Value), RpcFault> {
        let reply = app.call(ApplicationRequest {
            caller,
            method: Method::Ui(UiMethod::StatusSnapshot),
            command: Command::StatusSnapshot,
            operation: None,
        })?;
        let ApplicationReply::Immediate(value) = reply else {
            return Err(RpcFault::Internal);
        };
        let revision = value
            .get("revision")
            .and_then(Value::as_u64)
            .ok_or(RpcFault::Internal)?;
        self.validator
            .validate(STATUS_SCHEMA, &value)
            .map_err(|_| RpcFault::Internal)?;
        if caller == Caller::Host {
            // The native bootstrap can include additional local fields. UI
            // sessions receive only the published AppView projection.
            Ok((revision, value))
        } else {
            let view: AppView = serde_json::from_value(value).map_err(|_| RpcFault::Internal)?;
            Ok((revision, wire(view)?))
        }
    }

    fn application_call(
        &mut self,
        caller: Caller,
        method: Method,
        params: serde_json::Map<String, Value>,
        app: &mut (impl ApplicationPort + ?Sized),
    ) -> Result<Value, RpcFault> {
        let command = commands::prepare(method.clone(), params, &self.validator)?;
        if matches!(&command, Command::TestAction { .. } | Command::TestEvent(_))
            && app.execution_mode() != ExecutionMode::Live
        {
            return Err(RpcFault::ModeSuppressed);
        }
        let operation = if commands::can_pend(&method) {
            self.advance(app.now());
            Some(self.operations.reserve(caller, method.clone(), self.now)?)
        } else {
            None
        };
        let answer = app.call(ApplicationRequest {
            caller,
            method: method.clone(),
            command,
            operation,
        });
        if matches!(answer, Ok(ApplicationReply::Pending)) {
            return wire(receipt(operation.ok_or(RpcFault::Internal)?));
        }
        if let Some(operation) = operation {
            self.operations.forget(operation);
        }
        match (method, answer?) {
            (Method::Ui(UiMethod::DiagnosticsExport), ApplicationReply::Diagnostics(facts)) => {
                Ok(facts.export())
            }
            (Method::Ui(UiMethod::DiagnosticsExport), _) => Err(RpcFault::Internal),
            (method, ApplicationReply::Immediate(value)) => {
                safe_output(&method, value, &self.validator)
            }
            _ => Err(RpcFault::Internal),
        }
    }
}

fn fits_wire(packet: &impl Serialize) -> bool {
    serde_json::to_vec(packet).is_ok_and(|bytes| bytes.len() <= MAX_RPC_BYTES)
}

fn check_snapshot_size(id: &RpcResponseId, snapshot: &Value) -> Result<(), RpcFault> {
    if fits_wire(&json!({ "jsonrpc": "2.0", "id": id, "result": snapshot })) {
        Ok(())
    } else {
        Err(RpcFault::ResponseTooLarge)
    }
}

fn wire(value: impl Serialize) -> Result<Value, RpcFault> {
    serde_json::to_value(value).map_err(|_| RpcFault::Internal)
}

fn wire_fault(id: Option<RpcResponseId>, fault: &RpcFault) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": fault.wire_error() })
}

fn json_id(id: &Value) -> Option<RpcResponseId> {
    if let Some(number) = id
        .as_i64()
        .filter(|number| (-MAX_ID..=MAX_ID).contains(number))
    {
        Some(RpcResponseId::Integer(number))
    } else {
        id.as_str()
            .filter(|name| !name.is_empty())
            .map(|name| RpcResponseId::PurpleString(name.to_owned()))
    }
}

fn request_id(id: &RpcRequestId) -> Option<RpcResponseId> {
    match id {
        RpcRequestId::Integer(number) if (-MAX_ID..=MAX_ID).contains(number) => {
            Some(RpcResponseId::Integer(*number))
        }
        RpcRequestId::PurpleString(name) if !name.is_empty() => {
            Some(RpcResponseId::PurpleString(name.clone()))
        }
        _ => None,
    }
}
