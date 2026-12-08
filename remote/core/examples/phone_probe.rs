//! Phone-side probe for the Tailcat transport: the same dial/exchange path the Android
//! app uses, without the UI. Used to test a laptop (including `serve --dry-run`) end to end.
//!
//!   phone_probe LIB STATE_DIR pair   'rtcsleeper://pair/...' SESSION_FILE
//!   phone_probe LIB STATE_DIR call   SESSION_FILE OP
use anyhow::{bail, Context, Result};
use rtc_remote_core::{exchange, tailcat::TailNode, PairTicket, Session};
use serde_json::{json, Value};
use std::{path::Path, time::Duration};

fn main() -> Result<()> {
    let a = std::env::args().skip(1).collect::<Vec<_>>();
    if a.len() < 5 {
        bail!("usage: phone_probe LIB STATE_DIR pair URI SESSION_FILE | call SESSION_FILE OP");
    }
    let (lib, state) = (Path::new(&a[0]), Path::new(&a[1]));
    match a[2].as_str() {
        "pair" => {
            let ticket = PairTicket::parse(&a[3], false)?;
            let node = TailNode::client(lib, state, &ticket.address)?;
            let mut stream = node.dial(ticket.port, Duration::from_secs(30))?;
            let request = json!({"op": "pair", "code": a[3], "device": "Probe phone"});
            let session = exchange(&mut stream, &request)?;
            std::fs::write(&a[4], serde_json::to_vec(&session)?)?;
            println!("paired: {}", session["device"]);
        }
        "call" => {
            let session: Session =
                serde_json::from_slice(&std::fs::read(&a[3])?).context("session file")?;
            let node = TailNode::client(lib, state, &session.address)?;
            let mut stream = node.dial(session.port, Duration::from_secs(30))?;
            let out: Value = exchange(&mut stream, &session.request(&a[4], json!({})))?;
            println!("{}", serde_json::to_string_pretty(&out)?);
        }
        other => bail!("unknown step {other}"),
    }
    Ok(())
}
