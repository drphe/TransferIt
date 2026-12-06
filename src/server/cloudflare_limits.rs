use axum::{
    body::{Body, Bytes},
    response::Response,
};
use http_body::{Body as HttpBody, Frame, SizeHint};
use std::{
    collections::HashMap,
    net::IpAddr,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::{Duration, Instant},
};

const MAX_REQUESTS_PER_IP: usize = 12;
const MAX_IN_FLIGHT: usize = 256;
const MAX_TRACKED_IPS: usize = 2048;
const IP_IDLE: Duration = Duration::from_secs(30);
const PRUNE_INTERVAL: Duration = Duration::from_secs(5);

pub(super) struct Limits(Mutex<State>);

struct State {
    devices: usize,
    active_devices: usize,
    in_flight: usize,
    clients: HashMap<IpAddr, Client>,
    global_rate: Bucket,
    pruned_at: Instant,
}

struct Client {
    in_flight: usize,
    rate: Bucket,
}

struct Bucket {
    tokens: f64,
    burst: f64,
    refill_per_sec: f64,
    updated_at: Instant,
}

impl Bucket {
    fn new(burst: f64, refill_per_sec: f64, now: Instant) -> Self {
        Self {
            tokens: burst,
            burst,
            refill_per_sec,
            updated_at: now,
        }
    }

    fn take(&mut self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.updated_at).as_secs_f64();
        self.updated_at = now;
        self.tokens = (self.tokens + elapsed * self.refill_per_sec).min(self.burst);
        if self.tokens < 1.0 {
            return false;
        }
        self.tokens -= 1.0;
        true
    }
}

impl Limits {
    pub(super) fn new(devices: u16) -> Arc<Self> {
        let now = Instant::now();
        Arc::new(Self(Mutex::new(State {
            devices: usize::from(devices),
            active_devices: 0,
            in_flight: 0,
            clients: HashMap::new(),
            global_rate: Bucket::new(180.0, 90.0, now),
            pruned_at: now,
        })))
    }

    pub(super) fn set_devices(&self, devices: u16) {
        self.0.lock().unwrap().devices = usize::from(devices);
    }

    pub(super) fn admit(self: &Arc<Self>, ip: IpAddr, now: Instant) -> Option<Permit> {
        let ip = ip.to_canonical();
        let state = &mut *self.0.lock().unwrap();
        if now.saturating_duration_since(state.pruned_at) >= PRUNE_INTERVAL {
            state.clients.retain(|_, client| {
                client.in_flight > 0
                    || now.saturating_duration_since(client.rate.updated_at) < IP_IDLE
            });
            state.pruned_at = now;
        }
        if state.clients.len() >= MAX_TRACKED_IPS && !state.clients.contains_key(&ip) {
            return None;
        }
        let client = state.clients.entry(ip).or_insert_with(|| Client {
            in_flight: 0,
            rate: Bucket::new(48.0, 16.0, now),
        });

        let starting_device = client.in_flight == 0;
        if !client.rate.take(now)
            || client.in_flight >= MAX_REQUESTS_PER_IP
            || state.in_flight >= MAX_IN_FLIGHT
            || (starting_device && state.active_devices >= state.devices)
            || !state.global_rate.take(now)
        {
            return None;
        }
        client.in_flight += 1;
        state.in_flight += 1;
        state.active_devices += usize::from(starting_device);
        Some(Permit {
            ip,
            limits: self.clone(),
        })
    }
}

pub(super) struct Permit {
    ip: IpAddr,
    limits: Arc<Limits>,
}

impl Permit {
    pub(super) fn hold_while_sending(self, response: Response) -> Response {
        response.map(|body| {
            Body::new(TrackedBody {
                body,
                permit: Some(self),
            })
        })
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut state = self.limits.0.lock().unwrap();
        let client = state.clients.get_mut(&self.ip).unwrap();
        client.in_flight -= 1;
        state.active_devices -= usize::from(client.in_flight == 0);
        state.in_flight -= 1;
    }
}

struct TrackedBody {
    body: Body,
    permit: Option<Permit>,
}

impl HttpBody for TrackedBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let result = Pin::new(&mut self.body).poll_frame(cx);
        if matches!(result, Poll::Ready(None | Some(Err(_)))) {
            self.permit.take();
        }
        result
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }
    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_parallel_requests_and_refills_one_ips_budget() {
        let limits = Limits::new(10);
        let ip = IpAddr::from([192, 0, 2, 4]);
        let other = IpAddr::from([192, 0, 2, 5]);
        let now = Instant::now();

        let active: Vec<_> = (0..MAX_REQUESTS_PER_IP)
            .map(|_| limits.admit(ip, now).unwrap())
            .collect();
        assert!(limits.admit(ip, now).is_none());
        drop(active);
        for _ in (MAX_REQUESTS_PER_IP + 1)..48 {
            assert!(limits.admit(ip, now).is_some());
        }
        assert!(limits.admit(ip, now).is_none());
        assert!(limits.admit(other, now).is_some());
        assert!(limits.admit(ip, now + Duration::from_secs(1)).is_some());
    }

    #[test]
    fn limits_aggregate_request_rate_across_ips() {
        let limits = Limits::new(10);
        let now = Instant::now();
        for last in 1..=180 {
            assert!(limits.admit(IpAddr::from([192, 0, 2, last]), now).is_some());
        }
        let next = IpAddr::from([192, 0, 2, 181]);
        assert!(limits.admit(next, now).is_none());
        assert!(limits.admit(next, now + Duration::from_secs(1)).is_some());
    }
}
