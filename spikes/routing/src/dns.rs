//! The agent's resolver: FakeIP answers for the names the router must see, everything else
//! forwarded upstream unchanged.

use std::{net::Ipv4Addr, sync::Mutex};

use shared::RuleListKind;
use simple_dns::{
    CLASS, OPCODE, Packet, PacketFlag, QTYPE, ResourceRecord, TYPE,
    rdata::{A, RData},
};

use crate::{fakeip::FakePool, rules::Matcher};

/// How long a FakeIP answer may be cached.
pub const FAKE_TTL: u32 = 60;

#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    /// The reply to send back.
    Reply(Vec<u8>),
    /// Send the query to the upstream resolver as it is.
    Forward,
}

#[derive(Debug)]
pub struct Resolver<'a> {
    pub matcher: &'a Matcher,
    pub pool: &'a Mutex<FakePool>,
    /// Every name not on the *never* list gets a FakeIP (`internet` and `full`), not only the
    /// *always* names.
    pub fake_all: bool,
}

impl Resolver<'_> {
    pub fn answer(&self, query: &[u8]) -> Answer {
        let Ok(packet) = Packet::parse(query) else {
            return Answer::Forward;
        };
        if packet.opcode() != OPCODE::StandardQuery || packet.questions.len() != 1 {
            return Answer::Forward;
        }
        let question = &packet.questions[0];
        let name = question.qname.to_string();
        let fake = match self.matcher.domain(&name) {
            Some(RuleListKind::Never) => false,
            Some(RuleListKind::Always) => true,
            None => self.fake_all,
        };
        if !fake {
            return Answer::Forward;
        }
        let mut reply = Packet::new_reply(packet.id());
        let mut flags = PacketFlag::RESPONSE | PacketFlag::RECURSION_AVAILABLE;
        if packet.has_flags(PacketFlag::RECURSION_DESIRED) {
            flags |= PacketFlag::RECURSION_DESIRED;
        }
        reply.set_flags(flags);
        reply.questions.push(question.clone());
        // Only A gets an answer: the method is IPv4-only, so AAAA, HTTPS and the rest get an
        // empty one and the client falls back to the FakeIP.
        if question.qtype == QTYPE::TYPE(TYPE::A) {
            let address = self.pool_assign(&name);
            reply.answers.push(ResourceRecord::new(
                question.qname.clone(),
                CLASS::IN,
                FAKE_TTL,
                RData::A(A::from(address)),
            ));
        }
        match reply.build_bytes_vec_compressed() {
            Ok(bytes) => Answer::Reply(bytes),
            Err(_) => Answer::Forward,
        }
    }

    fn pool_assign(&self, name: &str) -> Ipv4Addr {
        let name = crate::rules::normalize(name);
        self.pool
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .assign(&name)
    }
}

#[cfg(test)]
mod tests {
    use shared::{DomainMatch, RoutingRule, RuleLists};

    use super::*;

    fn matcher() -> Matcher {
        let mut lists = RuleLists::new();
        lists
            .add(
                RuleListKind::Always,
                RoutingRule::parse("ifconfig.me", DomainMatch::WithSubdomains).unwrap(),
            )
            .unwrap();
        lists
            .add(
                RuleListKind::Never,
                RoutingRule::parse("ipinfo.io", DomainMatch::WithSubdomains).unwrap(),
            )
            .unwrap();
        Matcher::new(&lists)
    }

    fn query(name: &str, qtype: TYPE) -> Vec<u8> {
        let mut packet = Packet::new_query(0x1234);
        packet.set_flags(PacketFlag::RECURSION_DESIRED);
        packet.questions.push(simple_dns::Question::new(
            simple_dns::Name::new_unchecked(name),
            QTYPE::TYPE(qtype),
            simple_dns::QCLASS::CLASS(CLASS::IN),
            false,
        ));
        packet.build_bytes_vec().unwrap()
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
        packet
            .answers
            .iter()
            .map(|record| match &record.rdata {
                RData::A(a) => Ipv4Addr::from(a.address),
                other => panic!("unexpected record {other:?}"),
            })
            .collect()
    }

    #[test]
    fn test_answer_always_name_gets_fake_address() {
        let matcher = matcher();
        let pool = pool();
        let resolver = Resolver {
            matcher: &matcher,
            pool: &pool,
            fake_all: false,
        };

        let answer = resolver.answer(&query("www.ifconfig.me", TYPE::A));

        assert_eq!(reply_addresses(&answer), vec![Ipv4Addr::new(198, 18, 0, 1)]);
        assert_eq!(
            pool.lock().unwrap().lookup(Ipv4Addr::new(198, 18, 0, 1)),
            Some("www.ifconfig.me")
        );
    }

    #[test]
    fn test_answer_always_name_aaaa_is_empty() {
        let matcher = matcher();
        let pool = pool();
        let resolver = Resolver {
            matcher: &matcher,
            pool: &pool,
            fake_all: false,
        };

        let answer = resolver.answer(&query("ifconfig.me", TYPE::AAAA));

        assert!(reply_addresses(&answer).is_empty());
    }

    #[test]
    fn test_answer_other_names_follow_fake_all() {
        let matcher = matcher();
        let pool = pool();
        let off = Resolver {
            matcher: &matcher,
            pool: &pool,
            fake_all: false,
        };
        let connected = Resolver {
            matcher: &matcher,
            pool: &pool,
            fake_all: true,
        };

        assert_eq!(off.answer(&query("example.com", TYPE::A)), Answer::Forward);
        assert_eq!(
            reply_addresses(&connected.answer(&query("example.com", TYPE::A))).len(),
            1
        );
        assert_eq!(
            connected.answer(&query("ipinfo.io", TYPE::A)),
            Answer::Forward
        );
    }

    #[test]
    fn test_answer_garbage_is_forwarded() {
        let matcher = matcher();
        let pool = pool();
        let resolver = Resolver {
            matcher: &matcher,
            pool: &pool,
            fake_all: true,
        };

        assert_eq!(resolver.answer(&[0, 1, 2]), Answer::Forward);
    }
}
