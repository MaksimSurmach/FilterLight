//! One operator-initiated probe. No background service or persistent settings.
#![forbid(unsafe_code)]
use fl_tuya_spike::{Fault, Strip, lan::Lan};
use std::{
    io::{self, IsTerminal, Read},
    process::ExitCode,
};
use zeroize::Zeroizing;

const USAGE: &str =
    "Use the PowerShell launcher to supply a private address, protocol, device ID and local key.";

fn message(fault: Fault) -> &'static str {
    match fault {
        Fault::Unavailable => {
            "The strip did not reply. Check the LAN address, key, version and other local clients."
        }
        Fault::Identity => {
            "The endpoint or returned device ID could not be verified. Check the strip details."
        }
        Fault::Unsupported => {
            "The strip profile is unsupported. Verify the Type B controls and select a static mode."
        }
        Fault::Cancelled => "The operation was cancelled. No pending restoration was reported.",
        Fault::Unconfirmed => {
            "The pulse could not be confirmed. Check the strip before trying again."
        }
        Fault::Restore => {
            "Restoration could not be verified. Check the strip now and restore it manually if needed."
        }
        Fault::Busy => "The strip is busy. Wait until the active operation ends.",
    }
}

async fn run(flash: bool) -> Result<(), Fault> {
    let mut input = Zeroizing::new(String::new());
    io::stdin()
        .take(513)
        .read_to_string(&mut input)
        .map_err(|_| Fault::Identity)?;
    if input.len() > 512 {
        return Err(Fault::Identity);
    }
    let mut fields = input.lines();
    let [Some(ip), Some(protocol), Some(id), Some(key), None] =
        std::array::from_fn(|_| fields.next())
    else {
        return Err(Fault::Identity);
    };
    let transport = Lan::connect(
        ip.parse().map_err(|_| Fault::Identity)?,
        id,
        protocol,
        Zeroizing::new(key.as_bytes().to_vec()),
    )
    .await?;
    drop(input);
    let mut strip = Strip::new(transport);
    if flash {
        strip
            .flash(async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await
    } else {
        strip.inspect().await
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    let flag = mode.as_deref().and_then(|v| v.to_str());
    if args.next().is_some()
        || !matches!(flag, Some("--inspect" | "--flash-type-b"))
        || io::stdin().is_terminal()
    {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let flash = flag == Some("--flash-type-b");
    match run(flash).await {
        Ok(()) => {
            println!(
                "{}",
                if flash {
                    "Power pulse and restoration verified by readback."
                } else {
                    "Device ID and static Type B profile verified. No change sent."
                }
            );
            ExitCode::SUCCESS
        }
        Err(fault) => {
            eprintln!("{}", message(fault));
            ExitCode::FAILURE
        }
    }
}

#[test]
fn operator_messages_are_stable() {
    for (fault, expected) in [
        (
            Fault::Unavailable,
            "The strip did not reply. Check the LAN address, key, version and other local clients.",
        ),
        (
            Fault::Identity,
            "The endpoint or returned device ID could not be verified. Check the strip details.",
        ),
        (
            Fault::Unsupported,
            "The strip profile is unsupported. Verify the Type B controls and select a static mode.",
        ),
        (
            Fault::Cancelled,
            "The operation was cancelled. No pending restoration was reported.",
        ),
        (
            Fault::Unconfirmed,
            "The pulse could not be confirmed. Check the strip before trying again.",
        ),
        (
            Fault::Restore,
            "Restoration could not be verified. Check the strip now and restore it manually if needed.",
        ),
        (
            Fault::Busy,
            "The strip is busy. Wait until the active operation ends.",
        ),
    ] {
        assert_eq!(message(fault), expected);
    }
}
