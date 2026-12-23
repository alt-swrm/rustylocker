use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::error::ApiError;

const WINDOW: Duration = Duration::from_secs(300);
/// Sign-in attempts per account.
pub const PER_ACCOUNT: u32 = 10;
/// Failed sign-ins per client address, over all usernames. Higher, because a household or an
/// office can share one address.
pub const PER_ADDRESS: u32 = 30;

/// Fixed-window attempt counter, kept in memory.
#[derive(Default)]
pub struct Limiter(Mutex<HashMap<String, (Instant, u32)>>);

impl Limiter {
    /// Counts an attempt before it is checked, so parallel requests cannot exceed the limit.
    pub fn attempt(&self, key: &str, max: u32) -> Result<(), ApiError> {
        let now = Instant::now();
        let mut entries = self.0.lock().unwrap();
        entries.retain(|_, (start, _)| now.duration_since(*start) < WINDOW);
        let (_, count) = entries.entry(key.to_owned()).or_insert((now, 0));
        if *count >= max {
            return Err(ApiError::RateLimited);
        }
        *count += 1;
        Ok(())
    }

    /// Takes back one attempt, without clearing the others.
    pub fn forgive(&self, key: &str) {
        if let Some((_, count)) = self.0.lock().unwrap().get_mut(key) {
            *count = count.saturating_sub(1);
        }
    }

    pub fn reset(&self, key: &str) {
        self.0.lock().unwrap().remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_after_limit_until_reset_and_per_key() {
        let limiter = Limiter::default();
        for _ in 0..PER_ACCOUNT {
            limiter.attempt("a", PER_ACCOUNT).unwrap();
        }
        assert!(limiter.attempt("a", PER_ACCOUNT).is_err());
        assert!(limiter.attempt("b", PER_ACCOUNT).is_ok());
        limiter.reset("a");
        assert!(limiter.attempt("a", PER_ACCOUNT).is_ok());
    }

    #[test]
    fn forgiving_takes_back_one_attempt() {
        let limiter = Limiter::default();
        limiter.attempt("a", 2).unwrap();
        limiter.attempt("a", 2).unwrap();
        limiter.forgive("a");
        assert!(limiter.attempt("a", 2).is_ok());
        assert!(limiter.attempt("a", 2).is_err());
    }
}
