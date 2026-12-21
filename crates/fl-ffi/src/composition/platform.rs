use super::{Bootstrap, Duration, Fault, MonoTime, Value, controller::Services, json, notify};
use fl_contracts::generated::UiMethod;
use fl_domain::ids::OperationId;
use fl_rpc::{
    ApplicationReply as Reply, Caller, RpcFault,
    bootstrap::{bytes, game_discovery, number, text},
};

pub(super) struct Upload {
    pub end: MonoTime,
    id: String,
    metadata: Value,
    data: Vec<u8>,
    length: usize,
}

impl Services {
    pub fn complete(&mut self, p: &Value, document: &Value) -> Result<Value, Fault> {
        let id = OperationId(number(p, "operationId")?);
        if self.pending.remove(&id).is_none() {
            return Ok(json!({"ignored":true}));
        }
        let is_game_discovery = self
            .game_discovery
            .take_if(|operation| *operation == id)
            .is_some();
        let result = match (p.get("result"), p.get("error")) {
            (Some(value), None) if is_game_discovery => game_discovery::project(value, document),
            (Some(value), None) => Ok(value.clone()),
            (None, Some(err)) if err["code"] == "rpc.invalid_params" => {
                Err(RpcFault::invalid("/params"))
            }
            (None, Some(err)) if err["code"] == "rpc.busy" => Err(RpcFault::Busy),
            (None, Some(err)) if err["code"] == "rpc.timeout" => Err(RpcFault::Timeout),
            (None, Some(err)) if err["code"] == "sound.invalid_audio" => {
                Err(RpcFault::InvalidAudio)
            }
            _ => Err(RpcFault::Internal),
        };
        self.ready.push((id, result));
        Ok(json!({}))
    }
}

impl<C: Send + 'static> Bootstrap<C> {
    pub(crate) fn dashboard_port(&self) -> Option<u16> {
        u16::try_from(self.document["app"]["uiPort"].as_u64()?).ok()
    }

    fn settings(&mut self) -> Result<u64, RpcFault> {
        let doc = &self.document;
        let mut settings = json!({});
        for key in [
            "revision", "games", "sources", "filters", "sounds", "health",
        ] {
            settings[key] = doc.get(key).cloned().unwrap_or_else(|| json!({}));
        }
        let bytes = serde_json::to_vec(&settings).map_err(|_| RpcFault::Internal)?;
        self.transfers
            .store(bytes.into(), self.clock.now().0)
            .map_err(|_| RpcFault::Busy)
    }
    pub(super) fn refresh_settings(&mut self) {
        if !self.ui.settings_dirty {
            return;
        }
        if let Ok(config) = self.settings()
            && notify(
                &self.out,
                "platform.request",
                json!({
                    "operationId":0,"method":"settings.changed","params":{"config":config}
                }),
            )
            .is_ok()
        {
            self.ui.settings_dirty = false;
        }
    }
    pub(super) fn dispatch(
        &mut self,
        id: OperationId,
        name: &str,
        mut params: Value,
        settings: bool,
    ) -> Result<Reply, RpcFault> {
        if !self.ui.platform {
            return Err(RpcFault::MethodNotFound);
        }
        if self.pending.is_some() || self.ui.settings_dirty || self.ui.pending.len() >= 16 {
            return Err(RpcFault::Busy);
        }
        if settings {
            params["config"] = json!(self.settings()?);
        }
        notify(
            &self.out,
            "platform.request",
            json!({"operationId":id.0,"method":name,"params":params}),
        )
        .map_err(|_| RpcFault::Busy)?;
        self.ui.pending.insert(
            id,
            self.clock
                .now()
                .after(Duration::from_secs(if name == "ha.login" {
                    135
                } else {
                    60
                })),
        );
        Ok(Reply::Pending)
    }

    pub(super) fn upload(
        &mut self,
        caller: Caller,
        method: UiMethod,
        p: Value,
        op: Option<OperationId>,
    ) -> Result<Reply, RpcFault> {
        let now = self.clock.now();
        self.ui.poll(now);
        let end = now.after(Duration::from_secs(60));
        let uploads = &mut self.ui.uploads;
        let invalid = || RpcFault::invalid("/uploadId");
        if matches!(method, UiMethod::SoundsUploadBegin) {
            if uploads.len() >= 4 || uploads.contains_key(&caller) {
                return Err(RpcFault::Busy);
            }
            let length = number(&p, "length").map_err(|_| RpcFault::invalid("/length"))? as usize;
            self.ui.serial = self.ui.serial.checked_add(1).ok_or(RpcFault::Busy)?;
            let id = format!("upload-{}", self.ui.serial);
            uploads.insert(
                caller,
                Upload {
                    end,
                    id: id.clone(),
                    metadata: p,
                    data: Vec::new(),
                    length,
                },
            );
            return Ok(Reply::Immediate(json!({"uploadId":id,"offset":0})));
        }
        let id = text(&p, "uploadId").map_err(|_| invalid())?;
        let upload = uploads
            .get_mut(&caller)
            .filter(|u| u.id == id)
            .ok_or_else(invalid)?;
        match method {
            UiMethod::SoundsUploadChunk => {
                let data = bytes(&p).map_err(|_| RpcFault::invalid("/data"))?;
                if number(&p, "offset").ok() != Some(upload.data.len() as u64)
                    || upload.data.len() + data.len() > upload.length
                {
                    return Err(RpcFault::invalid("/offset"));
                }
                upload.data.extend(data);
                upload.end = end;
                Ok(Reply::Immediate(json!({"offset":upload.data.len()})))
            }
            UiMethod::SoundsUploadFinish => {
                if upload.length != upload.data.len() {
                    return Err(RpcFault::invalid("/length"));
                }
                let checksum = fl_engine::filters::digest(&upload.data)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>();
                if !upload.metadata["checksum"]
                    .as_str()
                    .is_some_and(|expected| expected.eq_ignore_ascii_case(&checksum))
                {
                    return Err(RpcFault::invalid("/checksum"));
                }
                let data = self
                    .transfers
                    .store(upload.data.clone().into(), now.0)
                    .map_err(|_| RpcFault::Busy)?;
                let mut params = upload.metadata.clone();
                params["data"] = json!(data);
                let reply = self.dispatch(
                    op.ok_or(RpcFault::Internal)?,
                    "sounds.upload.finish",
                    params,
                    true,
                )?;
                self.ui.uploads.remove(&caller);
                Ok(reply)
            }
            UiMethod::SoundsUploadCancel => {
                uploads.remove(&caller);
                Ok(Reply::Immediate(Value::Null))
            }
            _ => Err(RpcFault::MethodNotFound),
        }
    }
}
