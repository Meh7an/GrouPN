//! The router's answers to DNS queries: FakeIP for the names the rules list, and what each other
//! query needs.

use std::{net::Ipv4Addr, sync::Mutex};

use shared::{
    RuleListKind,
    peer_names::{NameAnswer, PEER_TTL},
};
use simple_dns::{
    CLASS, OPCODE, Packet, PacketFlag, QCLASS, QTYPE, Question, RCODE, ResourceRecord, TYPE,
    rdata::{A, RData},
};

use crate::{fakeip::FakePool, lock, net::is_host_name};

/// How long a FakeIP answer may be cached.
pub const FAKE_TTL: u32 = 60;

/// The most a query may ask to get over UDP, and what one gets that asks for nothing (RFC 6891).
const MAX_UDP_REPLY: usize = 4096;
const MIN_UDP_REPLY: usize = 512;

const HEADER_LEN: usize = 12;
/// In a message's third byte: it is a reply, and it was cut.
const RESPONSE_BIT: u8 = 0x80;
const TRUNCATED_BIT: u8 = 0x02;

/// A query as the router reads it.
#[derive(Debug)]
pub struct Query<'a> {
    bytes: &'a [u8],
    packet: Packet<'a>,
    name: String,
}

/// What a query gets.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    /// The reply to send back.
    Reply(Vec<u8>),
    /// The answer of the upstream resolver the name's list leads to.
    Upstream,
}

impl<'a> Query<'a> {
    /// Reads a query with one question; `None` for anything else.
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let packet = Packet::parse(bytes).ok()?;
        if packet.has_flags(PacketFlag::RESPONSE)
            || packet.opcode() != OPCODE::StandardQuery
            || packet.questions.len() != 1
        {
            return None;
        }
        let name = packet.questions[0].qname.to_string();
        let name = name.trim_end_matches('.').to_ascii_lowercase();
        Some(Self {
            bytes,
            packet,
            name,
        })
    }

    /// The name asked for, as rules are matched.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Answers a query whose name is on `list`. Names on a list get a FakeIP, so their flows reach
    /// the router; records that would lead past it are empty, and the rest come from upstream.
    /// `ipv4_only` leaves every name without IPv6 addresses.
    pub fn answer(
        &self,
        list: Option<RuleListKind>,
        pool: &Mutex<FakePool>,
        ipv4_only: bool,
    ) -> Answer {
        let qtype = self.packet.questions[0].qtype;
        let asks = |kind| qtype == QTYPE::TYPE(kind);
        if list.is_none() {
            return if ipv4_only && asks(TYPE::AAAA) {
                self.reply(RCODE::NoError, None)
            } else {
                Answer::Upstream
            };
        }
        if asks(TYPE::A) || qtype == QTYPE::ANY {
            if !is_host_name(&self.name) {
                return self.reply(RCODE::ServerFailure, None);
            }
            let address = lock(pool).assign(&self.name);
            return self.reply(RCODE::NoError, Some(address));
        }
        // HTTPS and SVCB records carry addresses too.
        if asks(TYPE::AAAA) || matches!(qtype, QTYPE::TYPE(kind) if is_service_binding(kind)) {
            return self.reply(RCODE::NoError, None);
        }
        Answer::Upstream
    }

    /// The reply to a query for a peer's name, which `answer` is the lookup of. The overlay has
    /// IPv4 addresses only, so a name that exists has no other record.
    pub fn peer_reply(&self, answer: NameAnswer) -> Option<Vec<u8>> {
        let qtype = self.packet.questions[0].qtype;
        let asks_address = qtype == QTYPE::TYPE(TYPE::A) || qtype == QTYPE::ANY;
        let (rcode, address) = match answer {
            NameAnswer::Address(address) => (RCODE::NoError, asks_address.then_some(address)),
            NameAnswer::Empty => (RCODE::NoError, None),
            NameAnswer::NoSuchName => (RCODE::NameError, None),
        };
        match self.reply_for(rcode, address, PEER_TTL) {
            Answer::Reply(reply) => Some(reply),
            Answer::Upstream => None,
        }
    }

    /// The reply when no resolver could be asked.
    pub fn server_failure(&self) -> Option<Vec<u8>> {
        match self.reply(RCODE::ServerFailure, None) {
            Answer::Reply(reply) => Some(reply),
            Answer::Upstream => None,
        }
    }

    fn reply(&self, rcode: RCODE, address: Option<Ipv4Addr>) -> Answer {
        self.reply_for(rcode, address, FAKE_TTL)
    }

    fn reply_for(&self, rcode: RCODE, address: Option<Ipv4Addr>, ttl: u32) -> Answer {
        let question = &self.packet.questions[0];
        let mut reply = self.empty_reply(PacketFlag::empty());
        *reply.rcode_mut() = rcode;
        if let Some(address) = address {
            reply.answers.push(ResourceRecord::new(
                question.qname.clone(),
                CLASS::IN,
                ttl,
                RData::A(A::from(address)),
            ));
        }
        match reply.build_bytes_vec_compressed() {
            Ok(bytes) => Answer::Reply(bytes),
            Err(_) => Answer::Upstream,
        }
    }

    fn empty_reply(&self, extra: PacketFlag) -> Packet<'_> {
        let mut reply = Packet::new_reply(self.packet.id());
        let mut flags = PacketFlag::RESPONSE | PacketFlag::RECURSION_AVAILABLE | extra;
        if self.packet.has_flags(PacketFlag::RECURSION_DESIRED) {
            flags |= PacketFlag::RECURSION_DESIRED;
        }
        reply.set_flags(flags);
        reply.questions.push(self.packet.questions[0].clone());
        reply
    }

    /// Cuts `reply` to a truncated, empty one when the client's UDP buffer cannot hold it, so it
    /// asks again over TCP.
    pub fn fit_udp(&self, reply: Vec<u8>) -> Vec<u8> {
        let room = self.packet.opt().map_or(MIN_UDP_REPLY, |opt| {
            usize::from(opt.udp_packet_size).clamp(MIN_UDP_REPLY, MAX_UDP_REPLY)
        });
        if reply.len() <= room {
            return reply;
        }
        self.empty_reply(PacketFlag::TRUNCATION)
            .build_bytes_vec_compressed()
            .unwrap_or(reply)
    }

    /// Whether `reply` answers this query. Read from the bytes, since a reply may hold records
    /// this crate's parser does not know.
    pub fn is_answered_by(&self, reply: &[u8]) -> bool {
        let Some(question) = question(self.bytes) else {
            return false;
        };
        let Some(header) = reply.get(..HEADER_LEN) else {
            return false;
        };
        // Some servers leave the question out of an error.
        let same_question = header[4..6] == [0, 0]
            || reply[HEADER_LEN..]
                .get(..question.len())
                .is_some_and(|asked| asked.eq_ignore_ascii_case(question));
        header[..2] == self.bytes[..2] && header[2] & RESPONSE_BIT != 0 && same_question
    }
}

/// The first question's bytes: its name, type and class.
fn question(message: &[u8]) -> Option<&[u8]> {
    let mut end = HEADER_LEN;
    loop {
        match *message.get(end)? {
            0 => break,
            len if len < 64 => end += usize::from(len) + 1,
            _ => return None,
        }
    }
    message.get(HEADER_LEN..end + 5)
}

fn is_service_binding(kind: TYPE) -> bool {
    matches!(kind, TYPE::HTTPS | TYPE::SVCB)
}

/// A query for `name`'s IPv4 addresses.
pub fn address_query(id: u16, name: &str) -> Option<Vec<u8>> {
    let mut query = Packet::new_query(id);
    query.set_flags(PacketFlag::RECURSION_DESIRED);
    query.questions.push(Question::new(
        simple_dns::Name::new(name).ok()?,
        QTYPE::TYPE(TYPE::A),
        QCLASS::CLASS(CLASS::IN),
        false,
    ));
    query.build_bytes_vec().ok()
}

/// The IPv4 addresses a reply holds.
pub fn addresses(reply: &[u8]) -> Vec<Ipv4Addr> {
    let Ok(reply) = Packet::parse(reply) else {
        return Vec::new();
    };
    reply
        .answers
        .iter()
        .filter_map(|record| match &record.rdata {
            RData::A(a) => Some(Ipv4Addr::from(a.address)),
            _ => None,
        })
        .collect()
}

/// A message as TCP carries it, after its length.
///
/// # Errors
///
/// `InvalidInput` for a message longer than the length can say.
pub fn frame(message: &[u8]) -> std::io::Result<Vec<u8>> {
    let len = u16::try_from(message.len())
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    Ok([&len.to_be_bytes(), message].concat())
}

/// Whether a reply was cut to fit UDP.
pub fn is_truncated(reply: &[u8]) -> bool {
    reply.get(2).is_some_and(|flags| flags & TRUNCATED_BIT != 0)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const ALWAYS: Option<RuleListKind> = Some(RuleListKind::Always);
    const NEVER: Option<RuleListKind> = Some(RuleListKind::Never);

    /// A query as a client's resolver sends it.
    pub fn query(name: &str, qtype: TYPE) -> Vec<u8> {
        let mut packet = Packet::new_query(0x1234);
        packet.set_flags(PacketFlag::RECURSION_DESIRED);
        packet.questions.push(Question::new(
            simple_dns::Name::new_unchecked(name),
            QTYPE::TYPE(qtype),
            QCLASS::CLASS(CLASS::IN),
            false,
        ));
        packet.build_bytes_vec().unwrap()
    }

    /// The reply an upstream resolver gives `query`: one address.
    pub fn upstream_reply(query: &[u8], address: Ipv4Addr) -> Vec<u8> {
        let query = Query::parse(query).unwrap();
        match query.reply(RCODE::NoError, Some(address)) {
            Answer::Reply(reply) => reply,
            Answer::Upstream => unreachable!("a reply is always built"),
        }
    }

    /// A reply's response code.
    pub fn rcode(reply: &[u8]) -> RCODE {
        Packet::parse(reply).unwrap().rcode()
    }

    fn pool() -> Mutex<FakePool> {
        Mutex::new(FakePool::new(Ipv4Addr::new(198, 18, 0, 0), 16))
    }

    fn reply_addresses(answer: &Answer) -> Vec<Ipv4Addr> {
        let Answer::Reply(bytes) = answer else {
            panic!("expected a reply, got {answer:?}");
        };
        let packet = Packet::parse(bytes).unwrap();
        assert!(packet.has_flags(PacketFlag::RESPONSE | PacketFlag::RECURSION_DESIRED));
        assert_eq!(packet.id(), 0x1234);
        assert_eq!(packet.questions.len(), 1);
        addresses(bytes)
    }

    #[test]
    fn test_answer_listed_names_get_fake_addresses() {
        let pool = pool();
        for (index, list) in [ALWAYS, NEVER].into_iter().enumerate() {
            let name = format!("www{index}.ifconfig.me");
            let bytes = query(&name, TYPE::A);

            let answer = Query::parse(&bytes).unwrap().answer(list, &pool, false);

            let address = Ipv4Addr::new(198, 18, 0, 1 + index as u8);
            assert_eq!(reply_addresses(&answer), [address]);
            assert_eq!(pool.lock().unwrap().lookup(address), Some(name.as_str()));
        }
    }

    #[test]
    fn test_answer_name_case_and_dot_share_one_address() {
        let pool = pool();
        for name in ["IfConfig.me", "ifconfig.me"] {
            let bytes = query(name, TYPE::A);
            let answer = Query::parse(&bytes).unwrap().answer(ALWAYS, &pool, false);
            assert_eq!(reply_addresses(&answer), [Ipv4Addr::new(198, 18, 0, 1)]);
        }
    }

    #[test]
    fn test_answer_listed_names_have_no_other_addresses() {
        for kind in [TYPE::AAAA, TYPE::HTTPS, TYPE::SVCB] {
            let bytes = query("ifconfig.me", kind);

            let answer = Query::parse(&bytes).unwrap().answer(ALWAYS, &pool(), false);

            assert!(reply_addresses(&answer).is_empty(), "{kind:?}");
        }
        let bytes = query("ifconfig.me", TYPE::MX);
        let answer = Query::parse(&bytes).unwrap().answer(ALWAYS, &pool(), false);
        assert_eq!(answer, Answer::Upstream);
    }

    #[test]
    fn test_answer_unlisted_names_go_upstream_without_ipv6_when_captured() {
        let a = query("example.com", TYPE::A);
        let aaaa = query("example.com", TYPE::AAAA);
        let answer = |bytes: &[u8], ipv4_only| {
            Query::parse(bytes)
                .unwrap()
                .answer(None, &pool(), ipv4_only)
        };

        assert_eq!(answer(&a, false), Answer::Upstream);
        assert_eq!(answer(&a, true), Answer::Upstream);
        assert_eq!(answer(&aaaa, false), Answer::Upstream);
        assert!(reply_addresses(&answer(&aaaa, true)).is_empty());
    }

    #[test]
    fn test_peer_reply_gives_the_address_and_no_other_record() {
        let peer = Ipv4Addr::new(10, 201, 0, 20);
        let ask = |kind, answer| {
            let bytes = query("royalmac", kind);
            Query::parse(&bytes).unwrap().peer_reply(answer).unwrap()
        };

        let found = ask(TYPE::A, NameAnswer::Address(peer));
        assert_eq!(addresses(&found), [peer]);
        assert_eq!(Packet::parse(&found).unwrap().answers[0].ttl, PEER_TTL);
        for kind in [TYPE::AAAA, TYPE::HTTPS, TYPE::MX, TYPE::TXT] {
            let reply = ask(kind, NameAnswer::Address(peer));
            assert_eq!(rcode(&reply), RCODE::NoError, "{kind:?}");
            assert!(Packet::parse(&reply).unwrap().answers.is_empty());
        }
        let missing = ask(TYPE::A, NameAnswer::NoSuchName);
        assert_eq!(rcode(&missing), RCODE::NameError);
        let empty = ask(TYPE::A, NameAnswer::Empty);
        assert_eq!(rcode(&empty), RCODE::NoError);
        assert!(addresses(&empty).is_empty());
    }

    #[test]
    fn test_answer_name_no_request_can_carry_fails() {
        let bytes = query("a b.ifconfig.me", TYPE::A);

        let answer = Query::parse(&bytes).unwrap().answer(ALWAYS, &pool(), false);

        let Answer::Reply(reply) = answer else {
            panic!("expected a reply, got {answer:?}");
        };
        assert_eq!(rcode(&reply), RCODE::ServerFailure);
    }

    #[test]
    fn test_parse_refuses_garbage_and_replies() {
        assert!(Query::parse(&[0, 1, 2]).is_none());
        let bytes = query("example.com", TYPE::A);
        let reply = upstream_reply(&bytes, Ipv4Addr::LOCALHOST);
        assert!(Query::parse(&reply).is_none());
    }

    #[test]
    fn test_is_answered_by_checks_id_and_question() {
        let bytes = query("example.com", TYPE::A);
        let parsed = Query::parse(&bytes).unwrap();
        let reply = upstream_reply(&bytes, Ipv4Addr::LOCALHOST);
        let mut other_id = reply.clone();
        other_id[0] ^= 1;
        let other_name = upstream_reply(&query("example.org", TYPE::A), Ipv4Addr::LOCALHOST);

        assert!(parsed.is_answered_by(&reply));
        assert!(!parsed.is_answered_by(&other_id));
        assert!(!parsed.is_answered_by(&other_name));
        assert!(!parsed.is_answered_by(&bytes));
        assert_eq!(addresses(&reply), [Ipv4Addr::LOCALHOST]);
    }

    #[test]
    fn test_fit_udp_truncates_what_the_client_cannot_take() {
        let bytes = query("example.com", TYPE::A);
        let parsed = Query::parse(&bytes).unwrap();
        let small = upstream_reply(&bytes, Ipv4Addr::LOCALHOST);
        let mut large = small.clone();
        large.resize(MIN_UDP_REPLY + 1, 0);

        assert_eq!(parsed.fit_udp(small.clone()), small);
        let cut = parsed.fit_udp(large);
        assert!(is_truncated(&cut));
        assert!(parsed.is_answered_by(&cut));
        assert!(addresses(&cut).is_empty());
    }

    #[test]
    fn test_address_query_asks_for_ipv4() {
        let bytes = address_query(7, "example.com").unwrap();

        let parsed = Query::parse(&bytes).unwrap();

        assert_eq!(parsed.name(), "example.com");
        assert_eq!(bytes[..2], [0, 7]);
    }
}
