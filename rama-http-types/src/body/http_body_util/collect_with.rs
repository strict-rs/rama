use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use rama_core::error::BoxError;
use rama_utils::macros::generate_set_and_with;

use crate::body::http_body_util::combinators::Chain;
use crate::body::http_body_util::{CollectError, CollectErrorKind, Collected, Full};
use crate::body::{Body, Frame, StreamingBody};

/// Options for [`BodyExt::collect_with`] and [`BodyExt::drain_with`]: an optional
/// size cap and/or timeout. Draining discards data and cannot recover it; the
/// recovery semantics below apply only to collecting.
///
/// [`BodyExt::drain_with`]: crate::body::http_body_util::BodyExt::drain_with
///
/// When either bound is hit the collect stops with a [`CollectError`] that
/// still carries the bytes read so far *and* the unread remainder, so the
/// original body can be reassembled and forwarded untouched.
///
/// This is the soft, recoverable counterpart to [`Limited`], which hard-fails
/// and discards the body the moment its limit is crossed.
///
/// [`BodyExt::collect_with`]: crate::body::http_body_util::BodyExt::collect_with
/// [`Limited`]: crate::body::http_body_util::Limited
#[derive(Debug, Clone, Default)]
pub struct CollectOptions {
    pub(crate) max_size: Option<usize>,
    pub(crate) timeout: Option<Duration>,
}

impl CollectOptions {
    /// Create empty options (no cap, no timeout) — equivalent to a plain
    /// [`collect`](crate::body::http_body_util::BodyExt::collect) that also
    /// retains read bytes on a stream error.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_size: None,
            timeout: None,
        }
    }

    /// The configured data byte limit.
    #[must_use]
    pub const fn max_size(&self) -> Option<usize> {
        self.max_size
    }

    /// The configured collection deadline, relative to the start of collection.
    #[must_use]
    pub const fn timeout(&self) -> Option<Duration> {
        self.timeout
    }

    generate_set_and_with! {
        /// Cap the number of bytes buffered. When reached, collecting stops with
        /// [`CollectErrorKind::CapReached`]; the bytes up to the cap are read and
        /// the remainder stays forwardable.
        pub fn max_size(mut self, max_size: usize) -> Self {
            self.max_size = Some(max_size);
            self
        }
    }

    generate_set_and_with! {
        /// Cap the time spent collecting. When elapsed, collecting stops with
        /// [`CollectErrorKind::TimedOut`]; whatever was read is kept and the
        /// remainder stays forwardable.
        pub fn timeout(mut self, timeout: Duration) -> Self {
            self.timeout = Some(timeout);
            self
        }
    }
}

/// The condition that stopped a collection. Stream failures retain the body's error type.
#[derive(Debug)]
pub enum CollectionIssue<E> {
    /// A frame crossed the configured byte budget.
    Limit { limit: usize },
    /// The original collection deadline elapsed.
    TimedOut { after: Duration },
    /// The producer failed after yielding zero or more frames.
    Stream(E),
    /// The owner already observed a terminal outcome.
    Finished,
}

impl<E: std::fmt::Display> std::fmt::Display for CollectionIssue<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Limit { limit } => write!(f, "body exceeds {limit} bytes"),
            Self::TimedOut { after } => write!(f, "collection timed out after {after:?}"),
            Self::Stream(error) => error.fmt(f),
            Self::Finished => f.write_str("collection already finished"),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for CollectionIssue<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        if let Self::Stream(error) = self {
            Some(error)
        } else {
            None
        }
    }
}

/// An owned collection. Canceling a borrowed wait leaves the prefix, trailers,
/// original deadline, and unread stream with the owner.
#[derive(Debug)]
pub struct BodyCollection<B> {
    body: Pin<Box<B>>,
    collected: Collected<Bytes>,
    overflow: Option<Bytes>,
    received: usize,
    limit: Option<usize>,
    deadline: Option<(Duration, Pin<Box<tokio::time::Sleep>>)>,
    finished: bool,
}

/// A stopped operation and the reason the caller stopped waiting.
#[derive(Debug)]
pub struct CollectionFailure<B, E> {
    /// Native stream failure, configured bound, or caller-supplied cancellation reason.
    pub cause: E,
    /// All frames and the stream at the point of interruption.
    pub progress: BodyCollection<B>,
}

impl<B> BodyCollection<B> {
    /// Collect at most `limit` data bytes.
    pub fn new(body: B, limit: usize) -> Self {
        Self::with_options(body, CollectOptions::new().with_max_size(limit))
    }

    /// Start one collection budget, shared across every subsequent wait.
    pub fn with_options(body: B, options: CollectOptions) -> Self {
        Self {
            body: Box::pin(body),
            collected: Collected::default(),
            overflow: None,
            received: 0,
            limit: options.max_size,
            deadline: options
                .timeout
                .map(|after| (after, Box::pin(tokio::time::sleep(after)))),
            finished: false,
        }
    }

    /// Accepted bytes, including the prefix of a split frame.
    pub const fn received(&self) -> usize {
        self.received
    }

    /// Keep the caller's reason alongside the interrupted operation.
    pub fn cancel<E>(self, cause: E) -> CollectionFailure<B, E> {
        CollectionFailure {
            cause,
            progress: self,
        }
    }

    /// Recover the accepted frames, overflow, and remaining producer in wire order.
    /// After a stream failure the producer is terminal and cannot be replayed.
    pub fn into_parts(self) -> (Collected<Bytes>, Option<Frame<Bytes>>, Pin<Box<B>>) {
        (self.collected, self.overflow.map(Frame::data), self.body)
    }
}

impl<B: StreamingBody<Data = Bytes>> BodyCollection<B> {
    /// Wait for completion while retaining ownership on cancellation.
    ///
    /// # Errors
    /// Returns the configured stopping condition or the native stream error.
    pub async fn collect(&mut self) -> Result<Collected<Bytes>, CollectionIssue<B::Error>> {
        std::future::poll_fn(|cx| self.poll_collect(cx)).await
    }

    /// Consume the operation and return progress with any failure.
    ///
    /// # Errors
    /// Returns a stopped collection when the stream fails or exceeds a bound.
    pub async fn finish(
        mut self,
    ) -> Result<Collected<Bytes>, CollectionFailure<B, CollectionIssue<B::Error>>> {
        self.collect().await.map_err(|cause| self.cancel(cause))
    }

    fn poll_collect(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Result<Collected<Bytes>, CollectionIssue<B::Error>>> {
        if self.finished {
            return Poll::Ready(Err(CollectionIssue::Finished));
        }
        // A continuously ready stream, even one of empty frames, must yield to cancellation.
        for _ in 0..16 {
            if let Some((after, sleep)) = &mut self.deadline
                && sleep.as_mut().poll(cx).is_ready()
            {
                self.finished = true;
                return Poll::Ready(Err(CollectionIssue::TimedOut { after: *after }));
            }
            match std::task::ready!(self.body.as_mut().poll_frame(cx)) {
                None => {
                    self.finished = true;
                    return Poll::Ready(Ok(std::mem::take(&mut self.collected)));
                }
                Some(Err(error)) => {
                    self.finished = true;
                    return Poll::Ready(Err(CollectionIssue::Stream(error)));
                }
                // The limit counts payload bytes. Each nonempty frame also keeps its own buffer.
                Some(Ok(frame)) => match frame.into_data() {
                    Ok(mut bytes) => {
                        if let Some(limit) = self.limit
                            && bytes.len() > limit.saturating_sub(self.received)
                        {
                            let prefix = bytes.split_to(limit.saturating_sub(self.received));
                            self.collected.push_frame(Frame::data(prefix));
                            self.received = limit;
                            self.overflow = Some(bytes);
                            self.finished = true;
                            return Poll::Ready(Err(CollectionIssue::Limit { limit }));
                        }
                        self.received = self.received.saturating_add(bytes.len());
                        self.collected.push_frame(Frame::data(bytes));
                    }
                    Err(trailers) => self.collected.push_frame(trailers),
                },
            }
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}

/// Future returned by [`BodyExt::collect_with`](super::BodyExt::collect_with).
pub struct CollectWith<B>(Option<BodyCollection<B>>);

impl<B> CollectWith<B> {
    pub(crate) fn new(body: B, opts: CollectOptions) -> Self {
        Self(Some(BodyCollection::with_options(body, opts)))
    }
}

impl<B> Future for CollectWith<B>
where
    B: StreamingBody<Data = Bytes, Error: Into<BoxError>> + Send + Sync + Unpin + 'static,
{
    type Output = Result<Collected<Bytes>, CollectError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let Some(mut operation) = self.0.take() else {
            return Poll::Pending;
        };
        let issue = match operation.poll_collect(cx) {
            Poll::Pending => {
                self.0 = Some(operation);
                return Poll::Pending;
            }
            Poll::Ready(Ok(collected)) => return Poll::Ready(Ok(collected)),
            Poll::Ready(Err(issue)) => issue,
        };
        let kind = match issue {
            CollectionIssue::Stream(error) => {
                return Poll::Ready(Err(CollectError::stream(
                    operation.collected.to_bytes(),
                    error.into(),
                )));
            }
            CollectionIssue::Limit { limit } => CollectErrorKind::CapReached { limit },
            CollectionIssue::TimedOut { after } => CollectErrorKind::TimedOut { after },
            CollectionIssue::Finished => return Poll::Pending,
        };
        let body = *Pin::into_inner(operation.body);
        let remainder = match operation.overflow {
            Some(data) => Body::new(Chain::new(Full::new(data), body)),
            None => Body::new(body),
        };
        Poll::Ready(Err(CollectError::stopped(
            operation.collected,
            remainder,
            kind,
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::{BodyCollection, CollectOptions, CollectionIssue};
    use crate::body::util::{BodyExt, CollectErrorKind};
    use crate::{Body, HeaderMap, body::Frame};
    use bytes::Bytes;
    use rama_core::error::{BoxError, BoxErrorExt as _};
    use rama_core::futures::{StreamExt, stream};
    use std::assert_matches;
    use std::{future::Future as _, pin::Pin, task::Poll, time::Duration};

    #[tokio::test]
    async fn split_frame_preserves_prefix_overflow_and_unread_data()
    -> Result<(), (usize, Bytes, Option<Frame<Bytes>>, Bytes)> {
        let mut operation = BodyCollection::new(body_from_chunks(&[b"ab", b"cde", b"f"]), 3);
        let stopped = operation.collect().await;
        let count = operation.received();
        let (accepted, tail, body) = operation.into_parts();
        let accepted = accepted.to_bytes();
        let remaining = body
            .collect()
            .await
            .map_or_else(|err| err.bytes_read(), |rest| rest.to_bytes());
        if matches!(stopped, Err(CollectionIssue::Limit { limit: 3 }))
            && count == 3
            && accepted == "abc"
            && tail
                .as_ref()
                .and_then(Frame::data_ref)
                .is_some_and(|b| *b == "de")
            && remaining == "f"
        {
            Ok(())
        } else {
            Err((count, accepted, tail, remaining))
        }
    }

    #[tokio::test]
    async fn borrowed_wait_survives_interruption_and_keeps_native_error()
    -> Result<(), (usize, Bytes)> {
        use crate::body::util::StreamBody;
        let frames = stream::iter([Ok(Frame::data(Bytes::from_static(b"accepted")))]).chain(
            stream::once(async {
                tokio::task::yield_now().await;
                Err(17_u16)
            }),
        );
        let mut collection = BodyCollection::new(StreamBody::new(frames), 32);
        let interrupted = std::future::poll_fn(|cx| {
            Poll::Ready(std::pin::pin!(collection.collect()).poll(cx).is_pending())
        })
        .await;
        let count = collection.received();
        let result = collection.collect().await;
        let prefix = collection.into_parts().0.to_bytes();
        if interrupted
            && count == 8
            && matches!(result, Err(CollectionIssue::Stream(17)))
            && prefix == "accepted"
        {
            Ok(())
        } else {
            Err((count, prefix))
        }
    }

    fn body_from_chunks(chunks: &[&'static [u8]]) -> Body {
        let items: Vec<Result<Bytes, BoxError>> =
            chunks.iter().map(|c| Ok(Bytes::from_static(c))).collect();
        Body::from_stream(stream::iter(items))
    }

    async fn drain(body: Body) -> Vec<u8> {
        body.collect().await.unwrap().to_bytes().to_vec()
    }

    #[tokio::test]
    async fn timeout_preserves_already_collected_trailers() {
        let mut trailers = HeaderMap::new();
        trailers.insert("x-checksum", "hello".parse().unwrap());
        let expected = trailers.clone();
        let mut frames = [
            Frame::data(Bytes::from_static(b"hello")),
            Frame::trailers(trailers),
        ]
        .into_iter();
        let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
        let body = Body::from_frame_stream(stream::poll_fn(move |cx| {
            if let Some(frame) = frames.next() {
                return Poll::Ready(Some(Ok::<_, BoxError>(frame)));
            }
            Pin::new(&mut rx).poll(cx).map(|result| {
                result.unwrap();
                None
            })
        }));
        let error = body
            .collect_with(CollectOptions::new().with_timeout(Duration::from_millis(10)))
            .await
            .unwrap_err();
        assert!(error.is_timed_out());
        assert!(rama_core::error::is_timeout_error(&error));
        assert_eq!(error.bytes_read(), "hello");
        tx.send(()).unwrap();
        let mut recovered = error.into_full_body().unwrap().collect().await.unwrap();
        assert_eq!(recovered.take_trailers(), Some(expected));
        assert_eq!(recovered.to_bytes(), "hello");
    }

    #[tokio::test]
    async fn complete_under_cap_returns_all_bytes() {
        let body = body_from_chunks(&[b"hello", b"world"]);
        let collected = body
            .collect_with(CollectOptions::new().with_max_size(100))
            .await
            .unwrap();
        assert_eq!(&collected.to_bytes()[..], b"helloworld");
    }

    #[tokio::test]
    async fn complete_with_empty_options() {
        let body = body_from_chunks(&[b"abc", b"def"]);
        let collected = body.collect_with(CollectOptions::new()).await.unwrap();
        assert_eq!(&collected.to_bytes()[..], b"abcdef");
    }

    #[tokio::test]
    async fn cap_splits_exactly_across_chunk_boundary() {
        let body = body_from_chunks(&[b"hello", b"world"]);
        let err = body
            .collect_with(CollectOptions::new().with_max_size(7))
            .await
            .unwrap_err();
        assert!(err.is_cap_reached());
        assert_matches!(err.kind(), CollectErrorKind::CapReached { limit: 7 });
        assert_eq!(&err.bytes_read()[..], b"hellowo");
        assert_eq!(drain(err.into_full_body().unwrap()).await, b"helloworld");
    }

    #[tokio::test]
    async fn cap_splits_within_first_chunk() {
        let body = body_from_chunks(&[b"helloworld"]);
        let err = body
            .collect_with(CollectOptions::new().with_max_size(4))
            .await
            .unwrap_err();
        assert_eq!(&err.bytes_read()[..], b"hell");
        assert_eq!(drain(err.into_full_body().unwrap()).await, b"helloworld");
    }

    #[tokio::test]
    async fn cap_zero_reads_nothing_keeps_everything() {
        let body = body_from_chunks(&[b"data"]);
        let err = body
            .collect_with(CollectOptions::new().with_max_size(0))
            .await
            .unwrap_err();
        assert!(err.bytes_read().is_empty());
        assert_eq!(drain(err.into_full_body().unwrap()).await, b"data");
    }

    #[tokio::test]
    async fn into_remainder_returns_only_unread_tail() {
        let body = body_from_chunks(&[b"abcdef"]);
        let err = body
            .collect_with(CollectOptions::new().with_max_size(2))
            .await
            .unwrap_err();
        assert_eq!(&err.bytes_read()[..], b"ab");
        assert_eq!(drain(err.into_remainder().unwrap()).await, b"cdef");
    }

    #[tokio::test]
    async fn cap_error_into_parts_exposes_bytes_remainder_and_kind() {
        let body = body_from_chunks(&[b"abcdef"]);
        let err = body
            .collect_with(CollectOptions::new().with_max_size(2))
            .await
            .unwrap_err();
        let (bytes, remainder, kind) = err.into_parts();
        assert_eq!(&bytes[..], b"ab");
        assert_matches!(kind, CollectErrorKind::CapReached { limit: 2 });
        assert_eq!(drain(remainder.unwrap()).await, b"cdef");
    }

    #[tokio::test]
    async fn timeout_keeps_read_bytes_and_forwardable_remainder() {
        // First chunk is immediate; the tail is intentionally far slower than
        // the timeout, so collecting stops after reading just the first chunk.
        let s = stream::once(async { Ok::<_, BoxError>(Bytes::from_static(b"hello")) }).chain(
            stream::once(async {
                tokio::time::sleep(Duration::from_hours(1)).await;
                Ok::<_, BoxError>(Bytes::from_static(b"world"))
            }),
        );
        let body = Body::from_stream(s);
        let err = body
            .collect_with(CollectOptions::new().with_timeout(Duration::from_millis(50)))
            .await
            .unwrap_err();
        assert!(err.is_timed_out());
        assert!(rama_core::error::is_timeout_error(&err));
        assert_eq!(&err.bytes_read()[..], b"hello");
        // The unread remainder stays forwardable (full reassembly is exercised
        // by the cap tests; here we avoid draining the deliberately-slow tail).
        assert!(err.into_full_body().is_some());
    }

    #[tokio::test]
    async fn collect_with_stream_error_keeps_read_no_remainder() {
        let items: Vec<Result<Bytes, BoxError>> = vec![
            Ok(Bytes::from_static(b"hi")),
            Err(BoxError::from_static_str("boom")),
        ];
        let body = Body::from_stream(stream::iter(items));
        let err = body.collect_with(CollectOptions::new()).await.unwrap_err();
        assert!(err.is_stream_error());
        assert_eq!(&err.bytes_read()[..], b"hi");
        assert!(err.into_full_body().is_none());
    }

    #[tokio::test]
    async fn plain_collect_preserves_read_bytes_on_stream_error() {
        let items: Vec<Result<Bytes, BoxError>> = vec![
            Ok(Bytes::from_static(b"partial")),
            Err(BoxError::from_static_str("boom")),
        ];
        let body = Body::from_stream(stream::iter(items));
        let err = body.collect().await.unwrap_err();
        assert!(err.is_stream_error());
        assert_eq!(&err.bytes_read()[..], b"partial");
        assert!(err.into_full_body().is_none());
    }
}
