use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::error::ApiError;

const WINDOW: Duration = Duration::from_secs(300);
const MAX_ATTEMPTS: u32 = 10;

/// Fixed-window attempt counter, kept in memory. Keyed by account rather than by address,
/// because behind Docker or a proxy every client can appear to share one address.
#[derive(Default)]
pub struct Limiter(Mutex<HashMap<String, (Instant, u32)>>);

impl Limiter {
    /// Counts an attempt before it is checked, so parallel requests cannot exceed the limit.
    pub fn attempt(&self, key: &str) -> Result<(), ApiError> {
        let now = Instant::now();
        let mut entries = self.0.lock().unwrap();
        entries.retain(|_, (start, _)| now.duration_since(*start) < WINDOW);
        let (_, count) = entries.entry(key.to_owned()).or_insert((now, 0));
        if *count >= MAX_ATTEMPTS {
            return Err(ApiError::RateLimited);
        }
        *count += 1;
        Ok(())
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
        for _ in 0..MAX_ATTEMPTS {
            limiter.attempt("a").unwrap();
        }
        assert!(limiter.attempt("a").is_err());
        assert!(limiter.attempt("b").is_ok());
        limiter.reset("a");
        assert!(limiter.attempt("a").is_ok());
    }
}
