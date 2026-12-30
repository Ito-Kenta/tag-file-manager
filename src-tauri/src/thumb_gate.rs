use std::collections::HashSet;

/// Mirrors the native Quick Look registry so cancellation races can be tested on Linux.
#[derive(Debug, Default)]
pub struct NativeThumbGate {
    generation: u64,
    inflight: HashSet<u64>,
}

impl NativeThumbGate {
    pub fn new(generation: u64) -> Self {
        Self {
            generation,
            inflight: HashSet::new(),
        }
    }

    pub fn set_generation(&mut self, generation: u64) {
        self.generation = generation;
        self.inflight.clear();
    }

    /// Returns false when the request is stale and must not be registered.
    pub fn try_register(&mut self, request_id: u64, generation: u64) -> bool {
        if generation != self.generation {
            return false;
        }
        self.inflight.insert(request_id);
        generation == self.generation
    }

    pub fn is_inflight(&self, request_id: u64) -> bool {
        self.inflight.contains(&request_id)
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
}
