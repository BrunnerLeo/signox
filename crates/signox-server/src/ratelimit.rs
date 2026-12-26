use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Mutex, PoisonError},
    time::Instant,
};

use crate::error::{ApiError, ApiResult};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Limit {
    /// Login, first-run setup and password changes.
    Password,
    /// Requests for a new pairing code.
    PairStart,
    /// Polling for the result of a pairing.
    PairPoll,
}

impl Limit {
    /// Burst size and seconds until one more attempt is allowed.
    fn parameters(self) -> (f64, f64) {
        match self {
            Limit::Password => (5.0, 12.0),
            Limit::PairStart => (10.0, 10.0),
            // Ten players behind the same NAT poll every three seconds.
            Limit::PairPoll => (60.0, 0.2),
        }
    }
}

const MAX_ENTRIES: usize = 10_000;

/// Token buckets per client address, kept in memory.
#[derive(Default)]
pub struct RateLimiter(Mutex<HashMap<(Limit, IpAddr), (f64, Instant)>>);

impl RateLimiter {
    pub fn check(&self, limit: Limit, ip: IpAddr) -> ApiResult<()> {
        self.check_at(limit, ip, Instant::now())
    }

    fn check_at(&self, limit: Limit, ip: IpAddr, now: Instant) -> ApiResult<()> {
        let (burst, refill) = limit.parameters();
        let mut buckets = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if buckets.len() >= MAX_ENTRIES {
            // Full buckets carry no information.
            buckets.retain(|(limit, _), (tokens, at)| {
                let (burst, refill) = limit.parameters();
                *tokens + now.duration_since(*at).as_secs_f64() / refill < burst
            });
            if buckets.len() >= MAX_ENTRIES {
                return Err(ApiError::too_many(60));
            }
        }
        let (tokens, at) = buckets.entry((limit, network(ip))).or_insert((burst, now));
        *tokens = (*tokens + now.duration_since(*at).as_secs_f64() / refill).min(burst);
        *at = now;
        if *tokens < 1.0 {
            return Err(ApiError::too_many(((1.0 - *tokens) * refill).ceil() as u64));
        }
        *tokens -= 1.0;
        Ok(())
    }
}

/// One IPv6 client usually controls a whole /64, so count that as one.
fn network(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6((u128::from(v6) >> 64 << 64).into()),
        v4 => v4,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn limits_per_address_and_refills() {
        let limiter = RateLimiter::default();
        let now = Instant::now();
        let (a, b) = ("10.0.0.1".parse().unwrap(), "10.0.0.2".parse().unwrap());
        for _ in 0..5 {
            assert!(limiter.check_at(Limit::Password, a, now).is_ok());
        }
        let error = limiter.check_at(Limit::Password, a, now).unwrap_err();
        assert_eq!(error.retry_after, Some(12));
        assert!(limiter.check_at(Limit::Password, b, now).is_ok());
        assert!(limiter.check_at(Limit::PairPoll, a, now).is_ok());
        let later = now + Duration::from_secs(13);
        assert!(limiter.check_at(Limit::Password, a, later).is_ok());
        assert!(limiter.check_at(Limit::Password, a, later).is_err());
    }

    #[test]
    fn ten_players_can_poll_through_one_router_without_starving_each_other() {
        let limiter = RateLimiter::default();
        let now = Instant::now();
        let ip = "10.1.1.1".parse().unwrap();
        for seconds in (0..600).step_by(3) {
            for _ in 0..10 {
                limiter
                    .check_at(Limit::PairPoll, ip, now + Duration::from_secs(seconds))
                    .unwrap();
            }
        }
        let end = now + Duration::from_secs(600);
        assert!((0..100).any(|_| limiter.check_at(Limit::PairPoll, ip, end).is_err()));
    }

    #[test]
    fn groups_ipv6_by_network() {
        assert_eq!(
            network("2001:db8::1".parse().unwrap()),
            network("2001:db8::ffff:1".parse().unwrap())
        );
        assert_eq!(
            network("::ffff:10.0.0.1".parse().unwrap()),
            "10.0.0.1".parse::<IpAddr>().unwrap()
        );
    }
}
