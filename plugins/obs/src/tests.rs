use super::*;
use fl_domain::{
    host::HostFault,
    ids::{ExecutionId, IntentId, ResourceKey, RunId},
};
use fl_testkit::{FakeCancellation, VirtualClock};
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio_tungstenite::{
    accept_async,
    tungstenite::{Message, protocol::CloseFrame},
};

const DEADLINE: MonoTime = MonoTime(Duration::from_secs(5));
#[tokio::test]
async fn a_vault_timeout_does_not_invalidate_the_obs_password() {
    struct Offline;
    impl SecretPort for Offline {
        fn read(&self, _: SecretRef, _: MonoTime) -> PluginFuture<Result<SecretLease, HostFault>> {
            Box::pin(async { Err(HostFault::Timeout) })
        }
    }
    let obs = Obs::new(
        Arc::new(VirtualClock::new(std::time::UNIX_EPOCH)),
        Arc::new(Offline),
    );
    assert_eq!(
        obs.inventory(context(4455), DEADLINE).await,
        Err(UNAVAILABLE)
    );
}

struct Vault;
impl SecretPort for Vault {
    fn read(&self, _: SecretRef, _: MonoTime) -> PluginFuture<Result<SecretLease, HostFault>> {
        Box::pin(async { Ok(SecretLease::new(b"fixture".to_vec().into_boxed_slice())) })
    }
}
fn plugin() -> Obs {
    Obs::new(
        Arc::new(VirtualClock::new(std::time::UNIX_EPOCH)),
        Arc::new(Vault),
    )
}
fn context(port: u16) -> ValidateContext {
    ValidateContext {
        config: json!({"port":port}).to_string().into(),
        references: BTreeMap::from([(
            "password".into(),
            SecretRef::parse("secret://obs/password").unwrap(),
        )]),
    }
}
async fn listener() -> (TcpListener, ValidateContext) {
    let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ctx = context(socket.local_addr().unwrap().port());
    (socket, ctx)
}
async fn serve(
    socket: TcpListener,
    script: Vec<(&str, Value)>,
    cancel: Option<Arc<FakeCancellation>>,
) -> Vec<Value> {
    let mut ws = accept_async(socket.accept().await.unwrap().0)
        .await
        .unwrap();
    let text = |v: Value| Message::Text(v.to_string().into());
    let read = |m: Message| serde_json::from_str::<Value>(m.to_text().unwrap()).unwrap();
    ws.send(text(json!({"op":0,"d":{"rpcVersion":1,"authentication":{"salt":"salt","challenge":"challenge"}}}))).await.unwrap();
    let identify = read(ws.next().await.unwrap().unwrap());
    assert_eq!(
        identify,
        json!({"op":1,"d":{"rpcVersion":1,"eventSubscriptions":0,"authentication":"ofM1htKmtBbnfWmwPYA/3iFsuL6Gcv1CfW5+fmOe2dA="}})
    );
    if script.is_empty() {
        ws.close(Some(CloseFrame {
            code: 4009.into(),
            reason: "untrusted reason".into(),
        }))
        .await
        .unwrap();
        return vec![];
    }
    ws.send(text(json!({"op":2,"d":{"negotiatedRpcVersion":1}})))
        .await
        .unwrap();
    let mut bodies = vec![];
    for (method, response) in script {
        let req = read(ws.next().await.unwrap().unwrap());
        assert_eq!(req["op"], 6);
        assert_eq!(req["d"]["requestType"], method);
        bodies.push(req["d"]["requestData"].clone());
        if method == "SetSceneItemEnabled"
            && let Some(cancel) = &cancel
        {
            cancel.cancel()
        }
        if response.is_null() {
            break;
        }
        let code = response.as_u64().unwrap_or(100);
        ws.send(text(json!({"op":7,"d":{"requestType":method,"requestId":req["d"]["requestId"],"requestStatus":{"result":code==100,"code":code},"responseData":response}}))).await.unwrap();
    }
    bodies
}

#[tokio::test]
async fn discovery_authenticates_and_excludes_duplicate_sources_and_private_properties() {
    let (socket, ctx) = listener().await;
    let script = vec![
        ("GetSceneList", json!({"scenes":[{"sceneName":"Drops"}]})),
        (
            "GetSceneItemList",
            json!({"sceneItems":[{"sourceName":"Text","extra":"private"},{"sourceName":"Repeat"},{"sourceName":"Repeat"}]}),
        ),
    ];
    let obs = plugin();
    let (result, bodies) = tokio::join!(obs.inventory(ctx, DEADLINE), serve(socket, script, None));
    assert_eq!(bodies, [json!({}), json!({"sceneName":"Drops"})]);
    assert_eq!(
        result.unwrap(),
        json!({"entities":[],"obsScenes":[{"name":"Drops","sources":["Text"]}],"truncated":true})
    );
}

#[tokio::test]
async fn wrong_password_closed_server_missing_reference_and_unsafe_ports_fail_closed() {
    let (socket, ctx) = listener().await;
    let obs = plugin();
    let (result, _) = tokio::join!(obs.inventory(ctx, DEADLINE), serve(socket, vec![], None));
    assert_eq!(result, Err(AUTH));
    let (socket, ctx) = listener().await;
    drop(socket);
    assert_eq!(obs.inventory(ctx, DEADLINE).await, Err(UNAVAILABLE));
    let mut ctx = context(4455);
    ctx.references.clear();
    assert_eq!(obs.inventory(ctx, DEADLINE).await, Err(AUTH));
    assert!(obs.validate(context(80)).await.is_err());
}

async fn scenario(
    action: &str,
    params: Value,
    script: Vec<(&str, Value)>,
    cancel: bool,
) -> (ExecutionCompletion, Vec<Value>) {
    let (socket, ctx) = listener().await;
    let obs = plugin();
    let target = TargetHandle {
        id: TargetId("fixture".into()),
        generation: Generation(1),
    };
    obs.targets
        .lock()
        .unwrap()
        .insert(key(&target), settings(&ctx).unwrap());
    let cancellation = Arc::new(FakeCancellation::default());
    let exec = Execution {
        id: ExecutionId(1),
        deadline: DEADLINE,
        cancellation: cancellation.clone(),
        intent: Intent {
            id: IntentId(1),
            run: RunId(1),
            seq: 1,
            session: None,
            target,
            resource: ResourceKey("obs".into()),
            action: ActionId(action.into()),
            params: params.to_string().into(),
            priority: 1,
            start_deadline: MonoTime(Duration::from_secs(1)),
            duration: effect_duration(action, &params),
        },
    };
    tokio::join!(
        obs.execute(exec),
        serve(socket, script, cancel.then_some(cancellation))
    )
}

#[tokio::test]
async fn replay_is_saved_only_when_active_and_missing_scene_is_reported() {
    let (done, bodies) = scenario(
        "save_replay",
        json!({}),
        vec![
            ("GetReplayBufferStatus", json!({"outputActive":true})),
            ("SaveReplayBuffer", json!({})),
        ],
        false,
    )
    .await;
    assert_eq!(bodies, [json!({}), json!({})]);
    assert!(matches!(
        done,
        ExecutionCompletion::Finished(ActionResult {
            outcome: ExecutionOutcome::Success,
            delivery: Delivery::Accepted,
            ..
        })
    ));
    let (done, _) = scenario(
        "save_replay",
        json!({}),
        vec![("GetReplayBufferStatus", json!({"outputActive":false}))],
        false,
    )
    .await;
    assert!(matches!(
        done,
        ExecutionCompletion::Finished(ActionResult {
            outcome: ExecutionOutcome::Failed(INACTIVE),
            delivery: Delivery::NotSent,
            ..
        })
    ));
    let (done, bodies) = scenario(
        "switch_scene",
        json!({"scene":"Lost"}),
        vec![("SetCurrentProgramScene", json!(600))],
        false,
    )
    .await;
    assert_eq!(bodies, [json!({"sceneName":"Lost"})]);
    assert!(matches!(
        done,
        ExecutionCompletion::Finished(ActionResult {
            outcome: ExecutionOutcome::Failed(MISSING),
            ..
        })
    ));
}

#[tokio::test]
async fn cancellation_restores_only_the_original_item() {
    let list = |id: u64, enabled: bool| {
        (
            "GetSceneItemList",
            json!({"sceneItems":[{"sourceName":"Text","sceneItemId":id,"sceneItemEnabled":enabled}]}),
        )
    };
    let change = || ("SetSceneItemEnabled", json!({}));
    for (id, visible) in [(7, true), (7, false), (8, true)] {
        let mut script = vec![list(7, false), change(), list(id, visible)];
        if id == 7 && visible {
            script.push(change())
        }
        let (done, bodies) = scenario(
            "source_visibility",
            json!({"scene":"Drops","source":"Text","visible":true,"holdMs":1000}),
            script,
            true,
        )
        .await;
        assert_eq!(
            bodies[1],
            json!({"sceneName":"Drops","sceneItemId":7,"sceneItemEnabled":true})
        );
        if id == 7 {
            assert!(matches!(
                done,
                ExecutionCompletion::Cancelled {
                    delivery: Delivery::Accepted,
                    ..
                }
            ));
            if visible {
                assert_eq!(
                    bodies[3],
                    json!({"sceneName":"Drops","sceneItemId":7,"sceneItemEnabled":false})
                );
            }
        } else {
            assert!(matches!(
                done,
                ExecutionCompletion::Finished(ActionResult {
                    outcome: ExecutionOutcome::Failed(RESTORE_FAILED),
                    delivery: Delivery::Unknown,
                    ..
                })
            ));
        }
    }
}

#[tokio::test]
async fn lost_visibility_ack_is_a_restore_fault_even_if_cancelled() {
    for cancel in [false, true] {
        let script = vec![
            (
                "GetSceneItemList",
                json!({"sceneItems":[{"sourceName":"Text","sceneItemId":7,"sceneItemEnabled":false}]}),
            ),
            ("SetSceneItemEnabled", Value::Null),
        ];
        let (done, bodies) = scenario(
            "source_visibility",
            json!({"scene":"Drops","source":"Text","visible":true,"holdMs":1000}),
            script,
            cancel,
        )
        .await;
        assert_eq!(bodies[1]["sceneItemEnabled"], true);
        assert!(matches!(
            done,
            ExecutionCompletion::Finished(ActionResult {
                outcome: ExecutionOutcome::Failed(RESTORE_FAILED),
                delivery: Delivery::Unknown,
                ..
            })
        ));
    }
}
