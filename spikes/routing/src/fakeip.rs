//! FakeIP: a stand-in address per name, so a flow to that address tells the router its domain
//! even when nothing can be sniffed from the bytes.

use std::{collections::HashMap, net::Ipv4Addr};

#[derive(Debug)]
pub struct FakePool {
    base: u32,
    size: u32,
    /// The next offset to hand out; offsets are reused in a ring once the pool is spent.
    next: u32,
    by_name: HashMap<String, u32>,
    by_offset: HashMap<u32, String>,
}

impl FakePool {
    /// A pool over `network/prefix_len`, leaving out its first and last address.
    ///
    /// # Panics
    ///
    /// For a prefix longer than /30, which leaves no usable address.
    pub fn new(network: Ipv4Addr, prefix_len: u8) -> Self {
        assert!(
            prefix_len <= 30,
            "a FakeIP pool needs at least two addresses"
        );
        Self {
            base: u32::from(network) + 1,
            size: (1u32 << (32 - prefix_len)) - 2,
            next: 0,
            by_name: HashMap::new(),
            by_offset: HashMap::new(),
        }
    }

    /// The name's address, the same one for as long as the name keeps it.
    pub fn assign(&mut self, name: &str) -> Ipv4Addr {
        if let Some(&offset) = self.by_name.get(name) {
            return Ipv4Addr::from(self.base + offset);
        }
        let offset = self.next;
        self.next = (self.next + 1) % self.size;
        if let Some(old) = self.by_offset.insert(offset, name.to_owned()) {
            self.by_name.remove(&old);
        }
        self.by_name.insert(name.to_owned(), offset);
        Ipv4Addr::from(self.base + offset)
    }

    pub fn lookup(&self, address: Ipv4Addr) -> Option<&str> {
        let offset = u32::from(address).checked_sub(self.base)?;
        self.by_offset.get(&offset).map(String::as_str)
    }

    pub fn contains(&self, address: Ipv4Addr) -> bool {
        u32::from(address)
            .checked_sub(self.base)
            .is_some_and(|offset| offset < self.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_assign_same_name_gives_same_address() {
        let mut pool = FakePool::new(Ipv4Addr::new(198, 18, 0, 0), 16);

        let first = pool.assign("ifconfig.me");
        let other = pool.assign("example.com");

        assert_eq!(first, Ipv4Addr::new(198, 18, 0, 1));
        assert_eq!(other, Ipv4Addr::new(198, 18, 0, 2));
        assert_eq!(pool.assign("ifconfig.me"), first);
        assert_eq!(pool.lookup(first), Some("ifconfig.me"));
    }

    #[test]
    fn test_assign_spent_pool_reuses_oldest_address() {
        let mut pool = FakePool::new(Ipv4Addr::new(198, 18, 0, 0), 30);

        let a = pool.assign("a.example");
        pool.assign("b.example");
        let c = pool.assign("c.example");

        assert_eq!(c, a);
        assert_eq!(pool.lookup(a), Some("c.example"));
        assert_eq!(pool.assign("a.example"), Ipv4Addr::new(198, 18, 0, 2));
    }

    #[test]
    fn test_contains_covers_pool_only() {
        let pool = FakePool::new(Ipv4Addr::new(198, 18, 0, 0), 16);

        assert!(pool.contains(Ipv4Addr::new(198, 18, 200, 7)));
        assert!(!pool.contains(Ipv4Addr::new(198, 18, 0, 0)));
        assert!(!pool.contains(Ipv4Addr::new(198, 19, 0, 1)));
        assert_eq!(pool.lookup(Ipv4Addr::new(198, 18, 0, 9)), None);
    }
}
