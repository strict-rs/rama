//! Bounded connection establishment with caller-owned progress.

use pin_project_lite::pin_project;
use rama_core::{
    futures::{Stream, stream::FuturesUnordered},
    telemetry::tracing,
};
use std::{
    fmt,
    future::Future,
    net::SocketAddr,
    num::NonZeroUsize,
    pin::Pin,
    task::{Context, Poll},
};

/// An observed failure, in completion order.
#[derive(Debug)]
pub enum RaceAttemptFailure<R, D> {
    /// The source could not produce a usable candidate.
    Resolution(R),
    /// The connector failed at this physical address.
    Dial { address: SocketAddr, cause: D },
}

/// How far the candidate producer was observed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RaceCandidates {
    /// More records might be available.
    Unfinished,
    /// The producer returned end of stream.
    Exhausted,
    /// The budget was consumed, including any resolution errors.
    LimitReached { limit: NonZeroUsize },
}

/// Evidence retained on every exit, including a successful connection.
#[derive(Debug)]
pub struct ConnectionRaceReceipt<R, D> {
    /// Failed resolutions and dials, in observation order.
    pub failures: Vec<RaceAttemptFailure<R, D>>,
    /// Dials dropped before their terminal state could be observed.
    pub abandoned_dials: Vec<SocketAddr>,
    /// Last observation of the candidate stream.
    pub candidates: RaceCandidates,
}

/// The chosen socket and the attempts that preceded or overlapped it.
#[derive(Debug)]
pub struct RaceConnected<C, R, D> {
    /// Physical address selected by the race.
    pub address: SocketAddr,
    /// The winning transport, transferred exactly once.
    pub connection: C,
    /// All other attempts.
    pub receipt: ConnectionRaceReceipt<R, D>,
}

/// A race that finished without selecting a connection.
#[derive(Debug)]
pub struct ConnectionRaceFailure<R, D> {
    /// Includes source exhaustion or the limit that ended admission.
    pub receipt: ConnectionRaceReceipt<R, D>,
}

impl<R, D> fmt::Display for ConnectionRaceFailure<R, D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "no connection after {} failed attempts",
            self.receipt.failures.len()
        )
    }
}

impl<R: std::error::Error + 'static, D: std::error::Error + 'static> std::error::Error
    for ConnectionRaceFailure<R, D>
{
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self.receipt.failures.last()? {
            RaceAttemptFailure::Resolution(error) => Some(error),
            RaceAttemptFailure::Dial { cause, .. } => Some(cause),
        }
    }
}

/// An explicit cancellation, preserving the caller's own reason.
#[derive(Debug)]
pub enum RaceCancellation<R, D, Reason> {
    /// Outstanding local futures were released.
    Cancelled {
        reason: Reason,
        receipt: ConnectionRaceReceipt<R, D>,
    },
    /// A previous poll already transferred the complete receipt.
    AlreadyCompleted { reason: Reason },
}

pin_project! {
    struct Dial<F> {
        address: SocketAddr,
        #[pin]
        future: F,
    }
}

impl<F: Future> Future for Dial<F> {
    type Output = (SocketAddr, F::Output);
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        this.future.poll(cx).map(|result| (*this.address, result))
    }
}

/// A lazy race. Await by mutable reference to retain the operation on timeout.
/// Dropping the race releases its streams and outstanding dial futures.
#[must_use = "connection attempts start when the race is polled"]
pub struct ConnectionRace<S, F, Fut, R, D> {
    source: Option<Pin<Box<S>>>,
    dial: F,
    pending: FuturesUnordered<Dial<Fut>>,
    concurrency: NonZeroUsize,
    budget: NonZeroUsize,
    admitted: usize,
    candidates: RaceCandidates,
    failures: Vec<RaceAttemptFailure<R, D>>,
    completed: bool,
}

// Only the source and the pending futures are structurally pinned, by their owning containers.
impl<S, F, Fut, R, D> Unpin for ConnectionRace<S, F, Fut, R, D> {}

impl<S, F, Fut, R, D> fmt::Debug for ConnectionRace<S, F, Fut, R, D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectionRace")
            .field("admitted", &self.admitted)
            .field("pending", &self.pending.len())
            .field("candidates", &self.candidates)
            .finish_non_exhaustive()
    }
}

impl<S, F, Fut, R, D> ConnectionRace<S, F, Fut, R, D> {
    /// Set independent limits on simultaneous dials and total source records.
    pub fn new<C>(source: S, concurrency: NonZeroUsize, budget: NonZeroUsize, dial: F) -> Self
    where
        S: Stream<Item = Result<SocketAddr, R>>,
        F: Fn(SocketAddr) -> Fut,
        Fut: Future<Output = Result<C, D>>,
    {
        Self {
            source: Some(Box::pin(source)),
            dial,
            pending: FuturesUnordered::new(),
            concurrency,
            budget,
            admitted: 0,
            candidates: RaceCandidates::Unfinished,
            failures: Vec::new(),
            completed: false,
        }
    }

    fn finish(&mut self) -> ConnectionRaceReceipt<R, D> {
        self.completed = true;
        self.source = None;
        let abandoned_dials = Pin::new(&self.pending)
            .iter_pin_ref()
            .map(|dial| dial.address)
            .collect();
        self.pending.clear();
        ConnectionRaceReceipt {
            failures: std::mem::take(&mut self.failures),
            abandoned_dials,
            candidates: self.candidates,
        }
    }

    /// Cancel this race and account for every outstanding dial.
    pub fn cancel<Reason>(mut self, reason: Reason) -> RaceCancellation<R, D, Reason> {
        if self.completed {
            RaceCancellation::AlreadyCompleted { reason }
        } else {
            RaceCancellation::Cancelled {
                reason,
                receipt: self.finish(),
            }
        }
    }
}

impl<S, F, Fut, C, R, D> Future for ConnectionRace<S, F, Fut, R, D>
where
    S: Stream<Item = Result<SocketAddr, R>>,
    F: Fn(SocketAddr) -> Fut,
    Fut: Future<Output = Result<C, D>>,
{
    type Output = Result<RaceConnected<C, R, D>, ConnectionRaceFailure<R, D>>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if this.completed {
            return Poll::Pending;
        }
        // Always give completed dials priority over pulling more ready records.
        for _ in 0..64 {
            if let Poll::Ready(Some((address, result))) = Pin::new(&mut this.pending).poll_next(cx)
            {
                match result {
                    Ok(connection) => {
                        tracing::trace!(%address, "race connect: connected");
                        return Poll::Ready(Ok(RaceConnected {
                            address,
                            connection,
                            receipt: this.finish(),
                        }));
                    }
                    Err(cause) => {
                        tracing::debug!(%address, "race connect: dial failed");
                        this.failures
                            .push(RaceAttemptFailure::Dial { address, cause });
                        continue;
                    }
                }
            }
            let Some(source) = &mut this.source else {
                if this.pending.is_empty() {
                    return Poll::Ready(Err(ConnectionRaceFailure {
                        receipt: this.finish(),
                    }));
                }
                return Poll::Pending;
            };
            if this.pending.len() >= this.concurrency.get() {
                return Poll::Pending;
            }
            let Some(candidate) = std::task::ready!(source.as_mut().poll_next(cx)) else {
                this.source = None;
                this.candidates = RaceCandidates::Exhausted;
                continue;
            };
            this.admitted = this.admitted.saturating_add(1);
            if this.admitted == this.budget.get() {
                this.source = None;
                this.candidates = RaceCandidates::LimitReached { limit: this.budget };
            }
            match candidate {
                Ok(address) => {
                    tracing::trace!(%address, "race connect: dial candidate");
                    this.pending.push(Dial {
                        address,
                        future: (this.dial)(address),
                    });
                }
                Err(error) => this.failures.push(RaceAttemptFailure::Resolution(error)),
            }
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rama_core::futures::{FutureExt as _, stream};

    #[tokio::test]
    async fn winner_retains_both_failure_types()
    -> Result<(), Result<RaceConnected<u16, u8, u16>, ConnectionRaceFailure<u8, u16>>> {
        let first = SocketAddr::from(([127, 0, 0, 1], 1));
        let last = SocketAddr::from(([127, 0, 0, 1], 2));
        let outcome = ConnectionRace::new(
            stream::iter([Err(4), Ok(first), Ok(last)]),
            NonZeroUsize::MIN,
            NonZeroUsize::MAX,
            |addr| {
                std::future::ready(if addr == first {
                    Err(7)
                } else {
                    Ok(addr.port())
                })
            },
        )
        .await;
        if let Ok(winner) = &outcome
            && winner.address == last
            && winner.connection == 2
            && matches!(winner.receipt.failures.as_slice(), [RaceAttemptFailure::Resolution(4), RaceAttemptFailure::Dial {address, cause: 7}] if *address == first)
        {
            Ok(())
        } else {
            Err(outcome)
        }
    }

    #[test]
    fn cancellation_retains_outstanding_address_and_limit()
    -> Result<(), RaceCancellation<u8, u16, u8>> {
        let addr = SocketAddr::from(([127, 0, 0, 1], 1));
        let mut race = ConnectionRace::new(
            stream::iter([Ok::<_, u8>(addr), Err(4)]),
            NonZeroUsize::MAX,
            NonZeroUsize::MIN,
            |_| std::future::pending::<Result<(), u16>>(),
        );
        let pending = (&mut race).now_or_never().is_none();
        let canceled = race.cancel(7);
        if pending
            && let RaceCancellation::Cancelled { reason: 7, receipt } = &canceled
            && receipt.abandoned_dials == [addr]
            && receipt.failures.is_empty()
            && receipt.candidates
                == (RaceCandidates::LimitReached {
                    limit: NonZeroUsize::MIN,
                })
        {
            Ok(())
        } else {
            Err(canceled)
        }
    }
}
