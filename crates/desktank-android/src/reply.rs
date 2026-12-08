//! Reply plumbing for tank replacements, kept free of JNI so it is tested on the desktop.

/// A one-shot integer reply. If it is dropped unsent (an early return, or a
/// command the render thread never ran), it reports 0 so the caller never
/// waits forever.
pub(crate) struct IntReply {
    send: Option<Box<dyn FnOnce(i32) + Send>>,
}

impl IntReply {
    pub(crate) fn new(send: impl FnOnce(i32) + Send + 'static) -> Self {
        Self {
            send: Some(Box::new(send)),
        }
    }

    pub(crate) fn send(mut self, value: i32) {
        if let Some(send) = self.send.take() {
            send(value);
        }
    }
}

impl Drop for IntReply {
    fn drop(&mut self) {
        if let Some(send) = self.send.take() {
            send(0);
        }
    }
}

/// One request parked for a host with no usable surface yet. It belongs to
/// that host and never moves to another.
pub(crate) struct Parked<T> {
    slot: Option<(i64, T)>,
}

impl<T> Default for Parked<T> {
    fn default() -> Self {
        Self { slot: None }
    }
}

impl<T> Parked<T> {
    /// Parks `value` for `owner`, returning the request it displaces.
    pub(crate) fn park(&mut self, owner: i64, value: T) -> Option<T> {
        self.slot.replace((owner, value)).map(|(_, old)| old)
    }

    /// Removes and returns the parked request, whoever owns it.
    pub(crate) fn clear(&mut self) -> Option<T> {
        self.slot.take().map(|(_, value)| value)
    }

    /// The parked request, if it belongs to `owner`.
    pub(crate) fn take_for(&mut self, owner: i64) -> Option<T> {
        if self.slot.as_ref().is_some_and(|(o, _)| *o == owner) {
            self.slot.take().map(|(_, value)| value)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn recorder() -> (Arc<Mutex<Vec<i32>>>, IntReply) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        (seen, IntReply::new(move |v| sink.lock().unwrap().push(v)))
    }

    #[test]
    fn dropped_reply_reports_zero() {
        let (seen, reply) = recorder();
        drop(reply);
        assert_eq!(*seen.lock().unwrap(), [0]);
    }

    #[test]
    fn sent_reply_reports_once() {
        let (seen, reply) = recorder();
        reply.send(1);
        assert_eq!(*seen.lock().unwrap(), [1]);
    }

    #[test]
    fn parked_request_only_goes_to_its_owner() {
        let mut parked = Parked::default();
        assert!(parked.park(1, "a").is_none());
        assert_eq!(parked.take_for(2), None);
        assert_eq!(parked.take_for(1), Some("a"));
        assert_eq!(parked.take_for(1), None);
    }

    #[test]
    fn parking_displaces_the_previous_request() {
        let mut parked = Parked::default();
        parked.park(1, "a");
        assert_eq!(parked.park(2, "b"), Some("a"));
    }

    #[test]
    fn clearing_returns_the_request_of_any_owner() {
        let mut parked = Parked::default();
        parked.park(3, "a");
        assert_eq!(parked.clear(), Some("a"));
        assert_eq!(parked.clear(), None);
    }
}
