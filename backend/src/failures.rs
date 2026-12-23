//! Logs failed sign-ins, without letting an attacker flood the log: the first failure of a user
//! from an address is logged at once, and the ones after it as a single line with their number.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::client::ClientIp;

/// How long failures are collected into one line.
pub const WINDOW: Duration = Duration::from_secs(300);

#[derive(Clone, PartialEq, Eq, Hash)]
struct Group {
    /// None once the address is blocked: by then the usernames may be endless made-up ones.
    username: Option<String>,
    address: ClientIp,
}

/// When each group was first seen, and how many failures came after that one.
#[derive(Default)]
pub struct Failures(Mutex<HashMap<Group, (Instant, u64)>>);

impl Failures {
    /// `username` must be a validated one, so that it cannot forge log lines.
    pub fn failed(&self, username: &str, address: ClientIp) {
        if self.is_first(Some(username), address) {
            tracing::warn!(%username, %address, "failed sign-in");
        }
    }

    pub fn blocked(&self, address: ClientIp) {
        if self.is_first(None, address) {
            tracing::warn!(%address, "address blocked after too many failed sign-ins");
        }
    }

    fn is_first(&self, username: Option<&str>, address: ClientIp) -> bool {
        let group = Group { username: username.map(str::to_owned), address };
        let mut first = false;
        self.0
            .lock()
            .unwrap()
            .entry(group)
            .and_modify(|(_, more)| *more += 1)
            .or_insert_with(|| {
                first = true;
                (Instant::now(), 0)
            });
        first
    }

    /// Logs and forgets the groups that are at least `age` old.
    pub fn report(&self, age: Duration) {
        for (Group { username, address }, more) in self.take(age) {
            match username {
                Some(username) => tracing::warn!(%username, %address, more, "more failed sign-ins"),
                None => tracing::warn!(%address, more, "more sign-ins refused from a blocked address"),
            }
        }
    }

    /// Removes the groups that are at least `age` old; returns those with something left to log.
    fn take(&self, age: Duration) -> Vec<(Group, u64)> {
        let mut groups = self.0.lock().unwrap();
        groups
            .extract_if(|_, (start, _)| start.elapsed() >= age)
            .filter(|(_, (_, more))| *more > 0)
            .map(|(group, (_, more))| (group, more))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_are_counted_per_user_and_address() {
        let ip = |ip: &str| ClientIp::new(ip.parse().unwrap());
        let failures = Failures::default();
        assert!(failures.is_first(Some("a"), ip("2001:db8::1")));
        assert!(!failures.is_first(Some("a"), ip("2001:db8::2")), "same /64");
        assert!(!failures.is_first(Some("a"), ip("2001:db8::3")), "same /64");
        assert!(failures.is_first(Some("a"), ip("192.0.2.1")));
        assert!(failures.is_first(Some("b"), ip("192.0.2.1")));
        assert!(failures.is_first(None, ip("192.0.2.1")));

        assert!(failures.take(WINDOW).is_empty(), "still collecting");
        let taken = failures.take(Duration::ZERO);
        assert_eq!(taken.len(), 1, "a single failure needs no second line");
        assert_eq!((taken[0].0.address.to_string().as_str(), taken[0].1), ("2001:db8::/64", 2));
        assert!(failures.is_first(Some("a"), ip("2001:db8::1")), "starts over");
    }
}
