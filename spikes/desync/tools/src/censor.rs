//! The toy censor's judgement, apart from how packets reach it: per flow, the server name of
//! the client's ClientHello against an allowlist, under switchable policies modelled on what is
//! known of Iran's DPI (research §4).

use std::{collections::HashMap, net::Ipv4Addr};

use crate::{
    hello::{self, Hello},
    packet::{FLAG_ACK, FLAG_SYN, Segment},
};

/// What the censor does to a flow it blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Reset,
    Drop,
}

/// The switches of one censor run.
#[derive(Debug, Clone)]
pub struct Policy {
    pub port: u16,
    pub allow: Vec<String>,
    pub action: Action,
    /// Count only segments the server would accept: right sequence and ack, good checksum, no
    /// MD5 option, no timestamp older than the last.
    pub track_sequence: bool,
    /// Join the client's counted bytes in order, so a hello split across segments is read whole.
    pub reassemble: bool,
    /// Count only segments with the TTL the flow's SYN arrived with.
    pub compare_ttl: bool,
    /// Keep reading every ClientHello in the flow, not only the first.
    pub every_hello: bool,
    /// Pass a flow whose first hello shows no name (or whose name the first segment cuts off,
    /// without reassembly) instead of blocking it.
    pub pass_without_name: bool,
}

/// The censor's answer for one packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Pass,
    Block(Action),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Verdict {
    #[default]
    Pending,
    Allowed,
    Blocked,
}

#[derive(Debug, Default)]
struct Flow {
    syn_ttl: Option<u8>,
    client_next: Option<u32>,
    server_next: Option<u32>,
    last_timestamp: Option<u32>,
    stream: Vec<u8>,
    verdict: Verdict,
}

/// A client address, client port and server address: the flow as the client opened it.
type FlowKey = (Ipv4Addr, u16, Ipv4Addr);

/// Every flow on the policy's port, and what was decided for each.
#[derive(Debug)]
pub struct Censor {
    policy: Policy,
    flows: HashMap<FlowKey, Flow>,
}

impl Censor {
    pub fn new(policy: Policy) -> Self {
        Self {
            policy,
            flows: HashMap::new(),
        }
    }

    /// Judges one packet; `note` gets a line for the log when the packet changed something.
    pub fn judge(&mut self, segment: &Segment<'_>, note: &mut Option<String>) -> Decision {
        if segment.destination_port == self.policy.port {
            self.client_segment(segment, note)
        } else if segment.source_port == self.policy.port {
            self.server_segment(segment)
        } else {
            Decision::Pass
        }
    }

    fn blocked(&self) -> Decision {
        Decision::Block(self.policy.action)
    }

    fn server_segment(&mut self, segment: &Segment<'_>) -> Decision {
        let key = (
            segment.destination,
            segment.destination_port,
            segment.source,
        );
        let Some(flow) = self.flows.get_mut(&key) else {
            return Decision::Pass;
        };
        if flow.verdict == Verdict::Blocked {
            return self.blocked();
        }
        let end = segment.seq.wrapping_add(segment.seq_len());
        if segment.has(FLAG_SYN) || flow.server_next.is_none_or(|next| after(end, next)) {
            flow.server_next = Some(end);
        }
        Decision::Pass
    }

    fn client_segment(&mut self, segment: &Segment<'_>, note: &mut Option<String>) -> Decision {
        let key = (segment.source, segment.source_port, segment.destination);
        if segment.has(FLAG_SYN) && !segment.has(FLAG_ACK) {
            self.flows.insert(
                key,
                Flow {
                    syn_ttl: Some(segment.ttl),
                    client_next: Some(segment.seq.wrapping_add(1)),
                    ..Flow::default()
                },
            );
            return Decision::Pass;
        }
        let policy = self.policy.clone();
        let flow = self.flows.entry(key).or_default();
        match flow.verdict {
            Verdict::Blocked => return self.blocked(),
            Verdict::Allowed if !policy.every_hello => return Decision::Pass,
            _ => {}
        }
        if segment.payload.is_empty() {
            return Decision::Pass;
        }
        if let Some(reason) = ignored(&policy, flow, segment) {
            *note = Some(format!(
                "ignored a segment ({reason}) at seq {}",
                segment.seq
            ));
            return Decision::Pass;
        }
        flow.client_next = Some(segment.seq.wrapping_add(segment.seq_len()));
        if segment.timestamp().is_some() {
            flow.last_timestamp = segment.timestamp();
        }
        let verdict = inspect(&policy, flow, segment.payload, note);
        flow.verdict = verdict;
        if verdict == Verdict::Blocked {
            self.blocked()
        } else {
            Decision::Pass
        }
    }
}

/// Why the censor does not read this segment, under the policy, or `None` to read it.
fn ignored(policy: &Policy, flow: &Flow, segment: &Segment<'_>) -> Option<&'static str> {
    if policy.compare_ttl && flow.syn_ttl.is_some_and(|ttl| ttl != segment.ttl) {
        return Some("ttl");
    }
    if !policy.track_sequence {
        return None;
    }
    if !segment.checksum_ok {
        return Some("checksum");
    }
    if segment.has_md5() {
        return Some("md5 option");
    }
    if let (Some(last), Some(timestamp)) = (flow.last_timestamp, segment.timestamp())
        && after(last, timestamp)
    {
        return Some("old timestamp");
    }
    if flow.client_next.is_some_and(|next| next != segment.seq) {
        return Some("sequence");
    }
    if segment.has(FLAG_ACK)
        && flow
            .server_next
            .is_some_and(|next| after(segment.ack, next))
    {
        return Some("ack");
    }
    None
}

/// Reads the counted bytes and returns the flow's verdict after them.
fn inspect(policy: &Policy, flow: &mut Flow, payload: &[u8], note: &mut Option<String>) -> Verdict {
    let mut verdict = flow.verdict;
    if !policy.reassemble {
        return judge_hello(policy, verdict, hello::read(payload), false, note);
    }
    flow.stream.extend_from_slice(payload);
    loop {
        let read = hello::read(&flow.stream);
        if read == Hello::Truncated {
            return verdict;
        }
        verdict = judge_hello(policy, verdict, read, true, note);
        let whole = hello::record_len(&flow.stream).filter(|len| *len <= flow.stream.len());
        match whole {
            Some(len) if verdict == Verdict::Allowed && policy.every_hello => {
                flow.stream.drain(..len);
            }
            _ => {
                if verdict != Verdict::Pending {
                    flow.stream.clear();
                }
                return verdict;
            }
        }
    }
}

fn judge_hello(
    policy: &Policy,
    verdict: Verdict,
    read: Hello,
    reassembled: bool,
    note: &mut Option<String>,
) -> Verdict {
    let next = match &read {
        Hello::Name(name) if policy.allow.iter().any(|allowed| allowed == name) => Verdict::Allowed,
        Hello::Name(_) => Verdict::Blocked,
        Hello::NoName | Hello::Truncated if policy.pass_without_name => Verdict::Allowed,
        Hello::NoName | Hello::Truncated => Verdict::Blocked,
        Hello::Other if verdict == Verdict::Allowed => Verdict::Allowed,
        Hello::Other => Verdict::Blocked,
    };
    if next != verdict || !matches!(read, Hello::Other) {
        let how = if reassembled {
            "reassembled"
        } else {
            "one segment"
        };
        *note = Some(format!("{read:?} ({how}) -> {next:?}"));
    }
    next
}

/// Whether sequence number `a` lies after `b`, modulo 2^32.
fn after(a: u32, b: u32) -> bool {
    a.wrapping_sub(b) as i32 > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENT: Ipv4Addr = Ipv4Addr::new(10, 211, 55, 2);
    const SERVER: Ipv4Addr = Ipv4Addr::new(10, 99, 3, 2);

    fn policy() -> Policy {
        Policy {
            port: 443,
            allow: vec!["allowed.test".to_owned()],
            action: Action::Reset,
            track_sequence: false,
            reassemble: false,
            compare_ttl: false,
            every_hello: false,
            pass_without_name: false,
        }
    }

    fn hello_record(name: &str) -> Vec<u8> {
        let mut entry = vec![0];
        entry.extend_from_slice(&(name.len() as u16).to_be_bytes());
        entry.extend_from_slice(name.as_bytes());
        let mut list = (entry.len() as u16).to_be_bytes().to_vec();
        list.extend(entry);
        let mut sni = vec![0, 0];
        sni.extend_from_slice(&(list.len() as u16).to_be_bytes());
        sni.extend(list);
        let mut padding = vec![0, 0x15];
        padding.extend_from_slice(&200u16.to_be_bytes());
        padding.extend_from_slice(&[0; 200]);
        let extensions = [padding, sni].concat();
        let mut body = vec![3, 3];
        body.extend_from_slice(&[1; 32]);
        body.push(0);
        body.extend_from_slice(&[0, 2, 0x13, 0x01, 1, 0]);
        body.extend_from_slice(&(extensions.len() as u16).to_be_bytes());
        body.extend(extensions);
        let mut handshake = vec![1];
        handshake.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
        handshake.extend(body);
        let mut record = vec![0x16, 3, 1];
        record.extend_from_slice(&(handshake.len() as u16).to_be_bytes());
        record.extend(handshake);
        record
    }

    fn segment(from_client: bool, seq: u32, flags: u8, payload: &[u8]) -> Segment<'_> {
        let (source, destination, source_port, destination_port) = if from_client {
            (CLIENT, SERVER, 50000, 443)
        } else {
            (SERVER, CLIENT, 443, 50000)
        };
        Segment {
            source,
            destination,
            ttl: 64,
            source_port,
            destination_port,
            seq,
            ack: 0,
            flags,
            options: &[],
            payload,
            checksum_ok: true,
        }
    }

    fn open(censor: &mut Censor) {
        let mut note = None;
        censor.judge(&segment(true, 99, FLAG_SYN, &[]), &mut note);
        censor.judge(&segment(false, 999, FLAG_SYN | FLAG_ACK, &[]), &mut note);
    }

    #[test]
    fn test_judge_allowed_name_passes_and_others_are_reset() {
        let allowed = hello_record("allowed.test");
        let other = hello_record("www.lab-target.test");
        let mut censor = Censor::new(policy());
        open(&mut censor);
        let mut note = None;
        assert_eq!(
            censor.judge(&segment(true, 100, 0, &allowed), &mut note),
            Decision::Pass
        );

        let mut censor = Censor::new(policy());
        open(&mut censor);
        let first = censor.judge(&segment(true, 100, 0, &other), &mut note);
        assert_eq!(first, Decision::Block(Action::Reset));
        let later = censor.judge(&segment(false, 1000, FLAG_ACK, &[1]), &mut note);
        assert_eq!(later, Decision::Block(Action::Reset));
    }

    #[test]
    fn test_judge_name_in_second_segment_needs_reassembly() {
        let other = hello_record("allowed.test");
        let (head, tail) = other.split_at(120);
        let mut censor = Censor::new(policy());
        open(&mut censor);
        let mut note = None;
        let without = censor.judge(&segment(true, 100, 0, head), &mut note);
        assert_eq!(without, Decision::Block(Action::Reset));

        let mut censor = Censor::new(Policy {
            reassemble: true,
            ..policy()
        });
        open(&mut censor);
        assert_eq!(
            censor.judge(&segment(true, 100, 0, head), &mut note),
            Decision::Pass
        );
        let next = 100 + head.len() as u32;
        assert_eq!(
            censor.judge(&segment(true, next, 0, tail), &mut note),
            Decision::Pass
        );
    }

    #[test]
    fn test_judge_sequence_tracking_ignores_out_of_window_bytes() {
        let blocked = hello_record("www.lab-target.test");
        let mut censor = Censor::new(Policy {
            track_sequence: true,
            ..policy()
        });
        open(&mut censor);
        let mut note = None;
        let stray = censor.judge(&segment(true, 5000, 0, &blocked), &mut note);
        assert_eq!(stray, Decision::Pass);
        assert!(
            note.as_deref()
                .is_some_and(|text| text.contains("sequence"))
        );
        let real = censor.judge(&segment(true, 100, 0, &blocked), &mut note);
        assert_eq!(real, Decision::Block(Action::Reset));
    }

    #[test]
    fn test_judge_every_hello_reads_the_second_one() {
        let both = [
            hello_record("allowed.test"),
            hello_record("www.lab-target.test"),
        ]
        .concat();
        let mut censor = Censor::new(Policy {
            reassemble: true,
            ..policy()
        });
        open(&mut censor);
        let mut note = None;
        assert_eq!(
            censor.judge(&segment(true, 100, 0, &both), &mut note),
            Decision::Pass
        );

        let mut censor = Censor::new(Policy {
            reassemble: true,
            every_hello: true,
            ..policy()
        });
        open(&mut censor);
        let read = censor.judge(&segment(true, 100, 0, &both), &mut note);
        assert_eq!(read, Decision::Block(Action::Reset));
    }
}
