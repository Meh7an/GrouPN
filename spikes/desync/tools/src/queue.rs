//! The censor's packet loop: NFQUEUE hands it every packet of the hub's flows, and it answers
//! each one. A reset is a mark that the dpi namespace's FORWARD rule turns into a TCP reset.

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use nfq::{Queue, Verdict};

use crate::{
    censor::{Action, Censor, Decision, Policy},
    packet,
};

const MARK_RESET: u32 = 1;

pub fn run(queue_num: u16, policy: Policy) -> Result<()> {
    eprintln!("dpi: queue {queue_num}, {policy:?}");
    let mut queue = Queue::open().context("open NFQUEUE")?;
    queue
        .bind(queue_num)
        .with_context(|| format!("bind queue {queue_num}"))?;
    let mut censor = Censor::new(policy);
    loop {
        let mut message = queue.recv().context("receive from NFQUEUE")?;
        let checksum_ready = message.is_checksum_ready();
        let payload = message.get_payload();
        let decision = match packet::parse(payload) {
            Some(mut segment) => {
                // The kernel fills in checksums it has left for offload; they are not wrong.
                segment.checksum_ok |= !checksum_ready;
                let mut note = None;
                let decision = censor.judge(&segment, &mut note);
                if let Some(note) = note {
                    eprintln!(
                        "{} {}:{} -> {}:{} ttl {} len {}: {note}",
                        now(),
                        segment.source,
                        segment.source_port,
                        segment.destination,
                        segment.destination_port,
                        segment.ttl,
                        segment.payload.len()
                    );
                }
                decision
            }
            None => Decision::Pass,
        };
        match decision {
            Decision::Pass => message.set_verdict(Verdict::Accept),
            Decision::Block(Action::Drop) => message.set_verdict(Verdict::Drop),
            Decision::Block(Action::Reset) => {
                message.set_nfmark(MARK_RESET);
                message.set_verdict(Verdict::Accept);
            }
        }
        queue.verdict(message).context("send a verdict")?;
    }
}

fn now() -> String {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}.{:03}", since.as_secs(), since.subsec_millis())
}
