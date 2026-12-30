use std::collections::HashSet;

/// Mirrors the native Quick Look registry so cancellation races can be tested on Linux.
#[derive(Debug, Default)]
pub struct NativeThumbGate {
    generation: u64,
    inflight: HashSet<u64>,
    cancelled_ids: HashSet<u64>,
}

impl NativeThumbGate {
    pub fn new(generation: u64) -> Self {
        Self {
            generation,
            inflight: HashSet::new(),
            cancelled_ids: HashSet::new(),
        }
    }

    pub fn set_generation(&mut self, generation: u64) {
        self.generation = generation;
        self.inflight.clear();
    }

    pub fn cancel_request(&mut self, request_id: u64) {
        self.cancelled_ids.insert(request_id);
        self.inflight.remove(&request_id);
    }

    /// Returns false when the request is stale or was cancelled before registration.
    pub fn try_register(&mut self, request_id: u64, generation: u64) -> bool {
        if generation != self.generation || self.cancelled_ids.contains(&request_id) {
            return false;
        }
        self.inflight.insert(request_id);
        generation == self.generation && !self.cancelled_ids.contains(&request_id)
    }

    pub fn is_inflight(&self, request_id: u64) -> bool {
        self.inflight.contains(&request_id)
    }
}

/// Token bookkeeping for path-level cancel races.
#[derive(Debug, Default)]
pub struct PathCancelGate {
    latest_token: std::collections::HashMap<String, u64>,
    cancelled_token: std::collections::HashMap<String, u64>,
}

impl PathCancelGate {
    pub fn request(&mut self, path: &str, token: u64) -> bool {
        self.latest_token.insert(path.to_string(), token);
        self.cancelled_token
            .get(path)
            .is_none_or(|cancelled| token > *cancelled)
    }

    pub fn cancel(&mut self, path: &str, token: u64) {
        let entry = self.cancelled_token.entry(path.to_string()).or_insert(0);
        if token > *entry {
            *entry = token;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_request_cancelled_before_native_registration() {
        let mut gate = NativeThumbGate::new(1);
        gate.set_generation(2);
        assert!(!gate.try_register(10, 1));
        assert!(!gate.is_inflight(10));
    }

    #[test]
    fn cancel_before_register_blocks_native_registration() {
        let mut gate = NativeThumbGate::new(1);
        gate.cancel_request(42);
        assert!(!gate.try_register(42, 1));
        assert!(!gate.is_inflight(42));
    }

    #[test]
    fn accepts_request_for_current_generation() {
        let mut gate = NativeThumbGate::new(3);
        assert!(gate.try_register(11, 3));
        assert!(gate.is_inflight(11));
    }

    #[test]
    fn generation_bump_drops_inflight_requests() {
        let mut gate = NativeThumbGate::new(1);
        assert!(gate.try_register(1, 1));
        gate.set_generation(2);
        assert!(!gate.is_inflight(1));
        assert!(!gate.try_register(2, 1));
        assert!(gate.try_register(3, 2));
    }

    #[test]
    fn cancel_arriving_before_request_start_is_honored() {
        let mut gate = PathCancelGate::default();
        gate.cancel("/a.jpg", 4);
        assert!(!gate.request("/a.jpg", 4));
        assert!(gate.request("/a.jpg", 5));
    }
}
