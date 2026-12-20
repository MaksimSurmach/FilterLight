use super::*;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

const REQUEST: &[u8] = br#"{"jsonrpc":"2.0","id":9,"method":"core.hello"}"#;
const OBS: &[u8] = include_bytes!(
    "../../../../tests/contracts/fixtures/domain/source-observation/valid/game-exited.json"
);

pub(super) struct Sink {
    pub(super) arrived: SyncSender<Vec<u8>>,
    pub(super) unblock: Mutex<Receiver<()>>,
}
pub(super) extern "C" fn callback(context: *mut c_void, bytes: *mut u8, len: usize) -> i32 {
    // SAFETY: the test holds the Sink through shutdown and borrows the packet before freeing it once.
    let (sink, copy) = unsafe {
        let sink = &*context.cast::<Sink>();
        let copy = std::slice::from_raw_parts(bytes, len).to_vec();
        fl_free(bytes);
        (sink, copy)
    };
    if sink.arrived.send(copy).is_err() {
        return 1;
    }
    match sink.unblock.lock() {
        Ok(rx) if rx.recv_timeout(Duration::from_secs(10)).is_ok() => 0,
        _ => 1,
    }
}
extern "C" fn release(_: *mut c_void, bytes: *mut u8, _: usize) -> i32 {
    // SAFETY: the dispatcher transfers each packet once.
    unsafe { fl_free(bytes) };
    0
}

#[test]
fn invalid_utf8_and_oversize_are_rejected() {
    // SAFETY: static callback needs no context. All slices live until return. No concurrent access at destruction.
    unsafe {
        let core = fl_core_create(
            HostVTable {
                receive: Some(release),
            },
            std::ptr::null_mut(),
        )
        .handle;
        assert!(!core.is_null());
        for bad in [&[0xffu8][..], b"{", b"{}"] {
            assert_eq!(fl_core_call(core, bad.as_ptr(), bad.len()), Status::Invalid);
        }
        let huge = vec![0; MAX_BYTES + 1];
        assert_eq!(
            fl_core_try_push(core, huge.as_ptr(), huge.len()),
            Status::TooLarge
        );
        for _ in 0..5 {
            assert_eq!(fl_core_call(core, std::ptr::null(), 0), Status::Invalid);
        }
        assert_eq!(fl_core_status(core), Status::Ok);
        assert_eq!(fl_core_call(core, std::ptr::null(), 0), Status::Invalid);
        assert_eq!(fl_core_status(core), Status::ProtocolErrors);
        assert_eq!(fl_core_shutdown(core, 5000), Status::Ok);
        assert_eq!(fl_core_destroy(core), Status::Ok);
    }
}

#[test]
fn malformed_threshold_expires_using_monotonic_time() {
    let health = Health::default();
    for _ in 0..10 {
        health.malformed(MonoTime::default(), true).unwrap();
    }
    assert!(
        health
            .malformed(MonoTime(Duration::from_secs(59)), false)
            .unwrap()
    );
    assert!(
        !health
            .malformed(MonoTime(Duration::from_secs(60)), false)
            .unwrap()
    );
}

#[test]
fn hung_host_callback_does_not_block_core() {
    let (arrived, rx) = sync_channel(3);
    let (release, unblock) = sync_channel(3);
    let sink = Box::new(Sink {
        arrived,
        unblock: Mutex::new(unblock),
    });
    // SAFETY: sink and callbacks remain valid until both workers have stopped.
    // Leak the context on test panic so a failed assertion cannot invalidate it.
    let ctx = Box::into_raw(sink);
    unsafe {
        let core = fl_core_create(
            HostVTable {
                receive: Some(callback),
            },
            ctx.cast(),
        )
        .handle;
        assert!(!core.is_null());
        let mut bytes = REQUEST.to_vec();
        assert_eq!(fl_core_call(core, bytes.as_ptr(), bytes.len()), Status::Ok);
        bytes.fill(0);
        let received = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&received).unwrap()["id"], 9);
        assert_eq!(fl_core_try_push(core, OBS.as_ptr(), OBS.len()), Status::Ok);
        let health = &(*core).health;
        let deadline = Instant::now() + Duration::from_secs(5);
        while health.processed.load(Ordering::Acquire) == 0 {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(fl_core_shutdown(core, 0), Status::TimedOut);
        assert_eq!(fl_core_destroy(core), Status::Busy);
        assert_eq!(
            fl_core_call(core, REQUEST.as_ptr(), REQUEST.len()),
            Status::Stopping
        );
        release.send(()).unwrap();
        release.send(()).unwrap();
        assert_eq!(fl_core_shutdown(core, 5000), Status::Ok);
        assert_eq!(fl_core_shutdown(core, 0), Status::Ok);
        assert_eq!(fl_core_destroy(core), Status::Ok);
        drop(Box::from_raw(ctx));
        let stop = rx.try_recv().unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&stop).unwrap()["method"],
            "sources.stop"
        );
        assert!(rx.try_recv().is_err());
    }
}

#[test]
fn panic_faults_the_instance_but_allows_shutdown() {
    let core = lifecycle::start(
        HostVTable {
            receive: Some(release),
        },
        std::ptr::null_mut(),
    )
    .unwrap();
    assert_eq!(
        guarded(Some(&core), |_| panic!("synthetic")),
        Status::Faulted
    );
    assert_eq!(core.status(), Ok(Status::Faulted));
    assert_eq!(
        lifecycle::shutdown(&core, Duration::from_secs(5)),
        Ok(Status::Ok)
    );
}
