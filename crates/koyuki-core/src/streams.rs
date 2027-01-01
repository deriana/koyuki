//! Hands incoming `ByteStream`s to whichever consumer currently accepts their channel.

use crate::node::PeerByteStream;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tracing::debug;

/// How long a released channel keeps its streams for a consumer that accepts again.
const REACCEPT_GRACE: Duration = Duration::from_secs(5);

/// Streams one channel may hold while its consumer is busy; more than this are refused.
const MAX_WAITING_STREAMS: usize = 256;

/// Registered channels and the streams waiting on them.
#[derive(Clone)]
pub(crate) struct StreamRegistry {
    state: Arc<Mutex<RegistryState>>,
    /// Lets a `StreamChannel` be dropped outside the runtime, as `koyuki-ffi` does.
    runtime: Handle,
}

#[derive(Default)]
struct RegistryState {
    next_registration_id: u64,
    channels: HashMap<String, ChannelSlot>,
}

/// The queue belongs to the channel rather than to one registration, so a newer registration
/// takes over whatever the previous one left behind.
struct ChannelSlot {
    registration_id: u64,
    released: bool,
    waiting: VecDeque<PeerByteStream>,
    wake: Arc<Notify>,
}

impl StreamRegistry {
    /// Must be called within a Tokio runtime.
    pub(crate) fn new() -> Self {
        Self {
            state: Arc::default(),
            runtime: Handle::current(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, RegistryState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn register(&self, channel: &str) -> StreamChannel {
        let wake = Arc::new(Notify::new());
        let mut state = self.lock();
        let registration_id = state.next_registration_id;
        state.next_registration_id += 1;

        let waiting = match state.channels.remove(channel) {
            Some(previous) => {
                previous.wake.notify_one();
                previous.waiting
            }
            None => VecDeque::new(),
        };
        state.channels.insert(
            channel.to_string(),
            ChannelSlot {
                registration_id,
                released: false,
                waiting,
                wake: wake.clone(),
            },
        );
        drop(state);

        StreamChannel {
            channel: channel.to_string(),
            registration_id,
            wake,
            registry: self.clone(),
        }
    }

    /// Queue `stream` for its channel, or give it back if nobody accepts that channel.
    #[must_use = "a refused stream must be ended"]
    pub(crate) fn deliver(&self, stream: PeerByteStream) -> Option<PeerByteStream> {
        let mut state = self.lock();
        match state.channels.get_mut(&stream.channel) {
            Some(slot) if slot.waiting.len() < MAX_WAITING_STREAMS => {
                slot.waiting.push_back(stream);
                slot.wake.notify_one();
                None
            }
            _ => Some(stream),
        }
    }

    /// Drop every channel, which ends all pending `StreamChannel::recv` calls.
    pub(crate) fn close(&self) {
        let channels = std::mem::take(&mut self.lock().channels);
        for slot in channels.values() {
            slot.wake.notify_one();
        }
    }

    /// Mark a registration as released. Returns `false` if it is no longer the current one.
    fn release(&self, channel: &str, registration_id: u64) -> bool {
        match self.lock().channels.get_mut(channel) {
            Some(slot) if slot.registration_id == registration_id => {
                slot.released = true;
                true
            }
            _ => false,
        }
    }

    /// Remove a released channel that nobody accepted again, ending the streams left on it.
    fn expire(&self, channel: &str, registration_id: u64) {
        let mut state = self.lock();
        let expired = state
            .channels
            .get(channel)
            .is_some_and(|s| s.released && s.registration_id == registration_id);
        if !expired {
            return;
        }
        let slot = state.channels.remove(channel);
        drop(state);

        for mut stream in slot.into_iter().flat_map(|s| s.waiting) {
            debug!(channel = %channel, "no consumer accepted again, ending waiting ByteStream");
            let _ = stream.send.finish();
        }
    }
}

/// Live registration of a `StreamKind::ByteStream` channel, yielding its incoming streams.
///
/// Dropping it releases the channel, unless a newer registration has already taken over the
/// same name: a registration can only ever release itself. Streams it did not take go to the
/// next registration, or are ended if none follows within a few seconds.
pub struct StreamChannel {
    channel: String,
    registration_id: u64,
    wake: Arc<Notify>,
    registry: StreamRegistry,
}

impl StreamChannel {
    /// Wait for the next incoming stream. Returns `None` once a newer registration has
    /// replaced this one or the node has shut down. Cancel safe.
    pub async fn recv(&mut self) -> Option<PeerByteStream> {
        loop {
            {
                let mut state = self.registry.lock();
                let slot = state
                    .channels
                    .get_mut(&self.channel)
                    .filter(|s| s.registration_id == self.registration_id)?;
                if let Some(stream) = slot.waiting.pop_front() {
                    return Some(stream);
                }
            }
            self.wake.notified().await;
        }
    }
}

impl Drop for StreamChannel {
    fn drop(&mut self) {
        if !self.registry.release(&self.channel, self.registration_id) {
            return;
        }
        let registry = self.registry.clone();
        let channel = std::mem::take(&mut self.channel);
        let registration_id = self.registration_id;
        self.registry.runtime.spawn(async move {
            tokio::time::sleep(REACCEPT_GRACE).await;
            registry.expire(&channel, registration_id);
        });
    }
}
