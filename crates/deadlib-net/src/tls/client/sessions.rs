//! One FIFO per connector. A lookup never reserves a slot. Only authenticated
//! state can evict an older host. No lock spans a handshake or transport I/O.
use super::*;
use std::sync::Weak;

const LIMIT: usize = 32;

#[derive(Default)]
pub(super) struct Hosts(Mutex<VecDeque<Entry>>);

struct Entry {
    host: Arc<Host>,
    cache: Box<Cache>,
}

// Streams can outlive their entry or the connector. Keep the identity,
// without pinning evicted secrets or the connector's other sessions.
pub(super) struct Host {
    name: Box<str>,
    owner: Weak<Hosts>,
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
        || (a.contains(':')
            && b.contains(':')
            && a.parse::<std::net::Ipv6Addr>()
                .is_ok_and(|ip| b.parse() == Ok(ip)))
}

impl Hosts {
    pub(super) fn lookup(&self, name: &str, edit: impl FnOnce(&mut Cache)) {
        let mut entries = self.0.lock().unwrap();
        if let Some(entry) = entries.iter_mut().find(|e| same(&e.host.name, name)) {
            edit(&mut entry.cache);
        }
    }

    pub(super) fn save(self: &Arc<Self>, name: &str, edit: impl FnOnce(&mut Cache)) -> Arc<Host> {
        let mut entries = self.0.lock().unwrap();
        let entry = match entries.iter_mut().find(|e| same(&e.host.name, name)) {
            Some(entry) => entry,
            None => append(
                &mut entries,
                Arc::new(Host {
                    name: name.into(),
                    owner: Arc::downgrade(self),
                }),
            ),
        };
        edit(&mut entry.cache);
        entry.host.clone()
    }
}

fn append(entries: &mut VecDeque<Entry>, host: Arc<Host>) -> &mut Entry {
    if entries.capacity() == 0 {
        entries.reserve_exact(LIMIT);
    }
    let cache = if entries.len() == LIMIT {
        let mut old = entries.pop_front().unwrap().cache;
        *old = Cache::default();
        old
    } else {
        Box::default()
    };
    entries.push_back(Entry { host, cache });
    entries.back_mut().unwrap()
}

impl Host {
    pub(super) fn ticket(self: &Arc<Self>, edit: impl FnOnce(&mut Cache)) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let mut entries = owner.0.lock().unwrap();
        // An older stream may deliver tickets after eviction. Merge into
        // any replacement entry, otherwise start with an empty cache.
        let entry = match entries
            .iter_mut()
            .find(|e| Arc::ptr_eq(&e.host, self) || same(&e.host.name, &self.name))
        {
            Some(entry) => entry,
            None => append(&mut entries, self.clone()),
        };
        edit(&mut entry.cache);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_saved_hosts_count_and_updates_keep_fifo_order() {
        let hosts = Arc::new(Hosts::default());
        let first = hosts.save("one.test", |c| c.hint = Some(hello::X25519));
        for n in 1..LIMIT {
            hosts.save(&format!("host{n}.test"), |_| {});
        }
        for n in 0..LIMIT {
            hosts.lookup(&format!("absent{n}.test"), |_| panic!("unexpected hit"));
        }
        let same = hosts.save("ONE.test", |c| assert_eq!(c.hint, Some(hello::X25519)));
        assert!(Arc::ptr_eq(&first, &same));
        hosts.save("new.test", |c| assert!(c.hint.is_none()));
        hosts.lookup("one.test", |_| panic!("refreshed FIFO position"));
        assert_eq!(hosts.0.lock().unwrap().len(), LIMIT);
    }

    #[test]
    fn equivalent_ipv6_spellings_share_only_their_own_entry() {
        let hosts = Arc::new(Hosts::default());
        let first = hosts.save("2001:db8::1", |_| {});
        let other = hosts.save("2001:0DB8:0:0:0:0:0:1", |_| {});
        assert!(Arc::ptr_eq(&first, &other));
        hosts.lookup("2001:db8::2", |_| panic!("distinct IPv6 address"));
        hosts.lookup("0.0.0.1", |_| panic!("distinct IPv4 address"));
    }

    #[test]
    fn stale_stream_does_not_keep_connector_alive() {
        let stream = Arc::new(Hosts::default()).save("one.test", |_| {});
        stream.ticket(|_| panic!("connector retained by a stream"));
    }
}
