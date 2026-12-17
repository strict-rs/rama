//! Single-owner HTTP/1 exchanges driven in the caller's task.

use super::{Builder, IncomingBody, Request, Response, StreamingBody, proto};
use crate::{
    Error,
    proto::h1::dispatch::{Dispatch, request_head},
};
use rama_core::{bytes::Bytes, extensions::ExtensionsRef};
use rama_http_types::body::{BodyCollection, CollectOptions, CollectionIssue, util::Collected};
use std::{
    convert::Infallible,
    fmt,
    future::poll_fn,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite};

/// Locally observed progress. Submission and a successful flush cannot
/// establish whether the peer processed the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExchangePhase {
    /// No exchange has begun.
    Idle,
    /// The previous exchange must first release the connection.
    AwaitingAdmission,
    /// The request can still be returned intact.
    Admitted,
    /// The dispatcher has taken the request for serialization.
    WritingRequest,
    /// The upload has flushed to the transport.
    AwaitingResponse,
    /// The response head is available.
    ReceivingResponse,
    /// The response body is being consumed.
    ReceivingBody,
    /// The response consumer finished.
    Completed,
    /// Admission is closed and the transport is shutting down.
    Finalizing,
}

/// Observed terminal result or explicit disposal before observing completion.
#[derive(Debug)]
pub enum SessionTermination {
    /// The dispatcher reached a terminal state.
    Completed(crate::Result<()>),
    /// The owner stopped driving the connection.
    Aborted,
}

/// An exchange that ended before its consumer could finish.
#[derive(Debug)]
pub enum ExchangeFailure<B: StreamingBody> {
    /// Dispatch failed before taking ownership of the message.
    Unsent { request: Request<B>, error: Error },
    /// The request body failed. The original producer error remains available.
    Upload(Error<B::Error>),
    /// The transport failed after accepting the request.
    Transport(Error),
    /// Collection stopped with the original head and partial frames.
    Response {
        response: Response<BodyCollection<IncomingBody>>,
        cause: CollectionIssue<Error>,
    },
    /// A previous wait already returned the outcome.
    Finished,
}

/// Response processing and the independently observed driver result.
pub struct ExchangeOutcome<B: StreamingBody> {
    /// Response consumer output or the operation that failed.
    pub result: Result<Response<Collected<Bytes>>, ExchangeFailure<B>>,
    /// Independent producer failure or aborted upload after an early response.
    pub upload: Option<Error<B::Error>>,
    /// The terminal driver result if it has already been observed.
    pub driver: Option<crate::Result<()>>,
    /// The last observed phase.
    pub phase: ExchangePhase,
}

impl<B: StreamingBody> fmt::Debug for ExchangeOutcome<B>
where
    ExchangeFailure<B>: fmt::Debug,
    B::Error: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExchangeOutcome")
            .field("result", &self.result)
            .field("upload", &self.upload)
            .field("driver", &self.driver)
            .field("phase", &self.phase)
            .finish()
    }
}

/// Ownership returned when the caller stops an exchange.
#[derive(Debug)]
pub struct InterruptedExchange<B: StreamingBody, Reason> {
    /// The caller's cancellation or deadline reason.
    pub reason: Reason,
    /// Stage observed before cancellation.
    pub phase: ExchangePhase,
    /// Present only when the dispatcher has yet to take the message.
    pub unsent: Option<Request<B>>,
    /// Response head and collection progress, when available.
    pub response: Option<Response<BodyCollection<IncomingBody>>>,
    /// A producer failure or an upload interrupted by cancellation.
    pub upload: Option<Error<B::Error>>,
    /// A terminal result observed before cancellation.
    pub driver: Option<crate::Result<()>>,
}

/// The direct client owns a single dispatch slot. The same protocol loop drives
/// the ordinary channel-backed client and this exclusively borrowed session.
struct Slot<B: StreamingBody> {
    request: Option<Request<B>>,
    response: Option<crate::Result<Response<IncomingBody>>>,
    upload: Option<Error<B::Error>>,
    phase: ExchangePhase,
    ready: bool,
    waiting: bool,
}

impl<B: StreamingBody + Unpin> Dispatch for Slot<B> {
    type PollItem = proto::RequestHead;
    type PollBody = B;
    type PollError = Infallible;
    type RecvItem = proto::ResponseHead;

    fn poll_msg(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<(Self::PollItem, B), Infallible>>> {
        let Some(request) = self.request.take() else {
            self.ready = true;
            return Poll::Pending;
        };
        self.waiting = true;
        self.ready = false;
        self.phase = ExchangePhase::WritingRequest;
        Poll::Ready(Some(Ok(request_head(request))))
    }

    fn recv_msg(
        &mut self,
        message: crate::Result<(Self::RecvItem, IncomingBody)>,
    ) -> crate::Result<()> {
        self.waiting = false;
        match message {
            Ok((head, body)) => {
                self.response = Some(Ok(head.into_response(body)));
                self.phase = ExchangePhase::ReceivingResponse;
                Ok(())
            }
            Err(error) => {
                if self.response.is_none() {
                    self.response = Some(Err(error.clone()));
                }
                Err(error)
            }
        }
    }

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), ()>> {
        if self.waiting {
            Poll::Ready(Ok(()))
        } else {
            Poll::Pending
        }
    }

    fn should_poll(&self) -> bool {
        !self.waiting
    }

    fn flushed(&mut self) {
        if self.phase == ExchangePhase::WritingRequest {
            self.phase = ExchangePhase::AwaitingResponse;
        }
    }

    fn body_error(&mut self, cause: B::Error) -> Error {
        self.upload = Some(Error::body_failure(cause));
        Error::new_body_write_aborted()
    }

    fn poll_close(&mut self, _: &mut Context<'_>) -> Poll<()> {
        self.ready = false;
        Poll::Ready(())
    }
}

/// An HTTP/1 connection driven by its owner, without a background task.
/// A canceled wait can be resumed. Dropping the owner disposes of the I/O.
pub struct Session<T, B: StreamingBody> {
    driver: proto::h1::Dispatcher<Slot<B>, B, T, proto::h1::ClientTransaction>,
    terminal: Option<crate::Result<()>>,
    closing: bool,
}

impl<T, B: StreamingBody> fmt::Debug for Session<T, B> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("closing", &self.closing)
            .field("terminal", &self.terminal)
            .finish_non_exhaustive()
    }
}

impl Builder {
    /// Prepare an exclusively owned HTTP/1 connection with this builder's options.
    ///
    /// # Errors
    /// Returns a protocol error if the connection cannot be prepared.
    pub async fn handshake_session<T, B>(&self, io: T) -> crate::Result<Session<T, B>>
    where
        T: AsyncRead + AsyncWrite + Unpin + ExtensionsRef,
        B: StreamingBody<Data: Send + 'static> + Send + Unpin + 'static,
    {
        let slot = Slot {
            request: None,
            response: None,
            upload: None,
            phase: ExchangePhase::Idle,
            ready: false,
            waiting: false,
        };
        Ok(Session {
            driver: proto::h1::Dispatcher::new(slot, self.clone().configure(io)),
            terminal: None,
            closing: false,
        })
    }
}

impl<T, B> Session<T, B>
where
    T: AsyncRead + AsyncWrite + Unpin + ExtensionsRef,
    B: StreamingBody<Data: Send + 'static> + Send + Unpin + 'static,
{
    fn drive(&mut self, cx: &mut Context<'_>) {
        if self.terminal.is_none()
            && let Poll::Ready(result) = Pin::new(&mut self.driver).poll(cx)
        {
            self.terminal = Some(result.map(|end| {
                if let proto::Dispatched::Upgrade(pending) = end {
                    pending.manual();
                }
            }));
        }
    }

    /// Last phase observed directly by the dispatcher or response consumer.
    pub fn phase(&self) -> ExchangePhase {
        self.driver.dispatch().phase
    }

    /// Borrow the cached completion without polling a completed driver.
    pub fn terminal(&self) -> Option<&crate::Result<()>> {
        self.terminal.as_ref()
    }

    fn closed(&self) -> Error {
        match &self.terminal {
            Some(Err(error)) => Error::new_closed().with(error.clone()),
            _ => Error::new_closed(),
        }
    }

    /// Drive the previous response and flush until another request can be admitted.
    ///
    /// # Errors
    /// Returns a closed connection error once shutdown or cancellation begins.
    pub async fn ready(&mut self) -> crate::Result<()> {
        poll_fn(|cx| {
            self.drive(cx);
            if self.closing || self.terminal.is_some() {
                Poll::Ready(Err(self.closed()))
            } else if self.driver.dispatch().ready {
                Poll::Ready(Ok(()))
            } else {
                Poll::Pending
            }
        })
        .await
    }

    /// Reserve the session for one request. Admission begins on the first wait.
    /// The default maximum buffered response is 8 MiB. Use [`Exchange::with_options`]
    /// to choose the response byte budget and deadline.
    pub fn exchange(&mut self, request: Request<B>) -> Exchange<'_, T, B> {
        let slot = self.driver.dispatch_mut();
        slot.phase = ExchangePhase::AwaitingAdmission;
        Exchange {
            session: self,
            request: Some(request),
            response: None,
            options: CollectOptions::new().with_max_size(rama_utils::octets::mib(8)),
            finished: false,
        }
    }

    fn close(&mut self) {
        if !self.closing && self.terminal.is_none() {
            self.closing = true;
            self.driver.close();
        }
    }

    fn finish_exchange(&mut self, reusable: bool) -> Option<Error<B::Error>> {
        // A final response can arrive before the request finishes. A subsequent
        // exchange must never drive this producer or inherit its failure.
        let interrupted = self.driver.cancel_upload();
        if interrupted || !reusable {
            self.close();
        }
        self.driver
            .dispatch_mut()
            .upload
            .take()
            .or_else(|| interrupted.then(Error::new_body_write_aborted))
    }

    /// Close admission and drive finalization. Another wait resumes the same shutdown.
    ///
    /// # Errors
    /// Returns the observed driver failure, including any failed transport shutdown.
    pub async fn shutdown(&mut self) -> crate::Result<()> {
        self.driver.dispatch_mut().phase = ExchangePhase::Finalizing;
        self.close();
        poll_fn(|cx| {
            self.drive(cx);
            self.terminal.clone().map_or(Poll::Pending, Poll::Ready)
        })
        .await
    }

    /// Dispose of the transport, retaining any already observed terminal result.
    pub fn abort(self) -> SessionTermination {
        self.terminal
            .map_or(SessionTermination::Aborted, SessionTermination::Completed)
    }
}

/// One request and its progress. Dropping a borrowed wait leaves the exchange
/// intact. Dropping the exchange itself closes any partially submitted request.
#[must_use]
pub struct Exchange<'a, T, B>
where
    T: AsyncRead + AsyncWrite + Unpin + ExtensionsRef,
    B: StreamingBody<Data: Send + 'static> + Send + Unpin + 'static,
{
    session: &'a mut Session<T, B>,
    request: Option<Request<B>>,
    response: Option<Response<BodyCollection<IncomingBody>>>,
    options: CollectOptions,
    finished: bool,
}

impl<T, B> Exchange<'_, T, B>
where
    T: AsyncRead + AsyncWrite + Unpin + ExtensionsRef,
    B: StreamingBody<Data: Send + 'static> + Send + Unpin + 'static,
{
    /// Set the collection budget before receiving the response.
    pub fn with_options(mut self, options: CollectOptions) -> Self {
        self.options = options;
        self
    }

    /// Observe progress after a canceled wait.
    pub fn phase(&self) -> ExchangePhase {
        self.session.phase()
    }

    /// Wait for the complete response, retaining progress on a canceled wait.
    /// A response that finishes before the upload stops the producer and closes
    /// admission. The response and the aborted upload are reported independently.
    pub async fn execute(&mut self) -> ExchangeOutcome<B> {
        let result = self.receive().await;
        let upload = self
            .session
            .finish_exchange(self.finished || result.is_ok());
        self.finished = true;
        if result.is_ok() {
            self.session.driver.dispatch_mut().phase = ExchangePhase::Completed;
        }
        ExchangeOutcome {
            result,
            upload,
            driver: self.session.terminal.clone(),
            phase: self.phase(),
        }
    }

    async fn receive(&mut self) -> Result<Response<Collected<Bytes>>, ExchangeFailure<B>> {
        if self.finished {
            return Err(ExchangeFailure::Finished);
        }
        if self.request.is_some() {
            let admission = self.session.ready().await;
            if let Some(request) = self.request.take() {
                if let Err(error) = admission {
                    return Err(ExchangeFailure::Unsent { request, error });
                }
                let slot = self.session.driver.dispatch_mut();
                slot.request = Some(request);
                slot.phase = ExchangePhase::Admitted;
            }
        }
        if self.response.is_none() {
            let response = poll_fn(|cx| {
                self.session.drive(cx);
                let slot = self.session.driver.dispatch_mut();
                if let Some(result) = slot.response.take() {
                    return Poll::Ready(result.map_err(|error| {
                        if let Some(request) = slot.request.take() {
                            ExchangeFailure::Unsent { request, error }
                        } else if let Some(upload) = slot.upload.take() {
                            ExchangeFailure::Upload(upload)
                        } else {
                            ExchangeFailure::Transport(error)
                        }
                    }));
                }
                if self.session.terminal.is_some() {
                    let error = self.session.closed();
                    return Poll::Ready(Err(
                        match self.session.driver.dispatch_mut().request.take() {
                            Some(request) => ExchangeFailure::Unsent { request, error },
                            None => ExchangeFailure::Transport(error),
                        },
                    ));
                }
                Poll::Pending
            })
            .await?;
            self.response =
                Some(response.map(|body| BodyCollection::with_options(body, self.options.clone())));
            self.session.driver.dispatch_mut().phase = ExchangePhase::ReceivingBody;
        }
        let Some(response) = &mut self.response else {
            return Err(ExchangeFailure::Finished);
        };
        let collected = {
            let mut wait = std::pin::pin!(response.body_mut().collect());
            poll_fn(|cx| {
                self.session.drive(cx);
                wait.as_mut().poll(cx)
            })
            .await
        };
        let Some(response) = self.response.take() else {
            return Err(ExchangeFailure::Finished);
        };
        match collected {
            Ok(body) => Ok(response.map(|_| body)),
            Err(cause) => Err(ExchangeFailure::Response { response, cause }),
        }
    }

    /// Stop waiting and recover the unsent request or the partially received response.
    pub fn cancel<R>(mut self, reason: R) -> InterruptedExchange<B, R> {
        let phase = self.phase();
        let slot = self.session.driver.dispatch_mut();
        let unsent = self.request.take().or_else(|| slot.request.take());
        let upload = self
            .session
            .finish_exchange(self.finished || unsent.is_some());
        self.finished = true;
        InterruptedExchange {
            reason,
            phase,
            unsent,
            response: self.response.take(),
            upload,
            driver: self.session.terminal.clone(),
        }
    }
}

impl<T, B> Drop for Exchange<'_, T, B>
where
    T: AsyncRead + AsyncWrite + Unpin + ExtensionsRef,
    B: StreamingBody<Data: Send + 'static> + Send + Unpin + 'static,
{
    fn drop(&mut self) {
        if !self.finished
            && self.request.is_none()
            && self.session.driver.dispatch_mut().request.take().is_none()
        {
            drop(self.session.finish_exchange(false));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rama_core::{
        ServiceInput,
        futures::{FutureExt as _, stream},
    };
    use rama_http_types::body::{
        Frame,
        util::{Empty, StreamBody},
    };
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, duplex};

    #[tokio::test]
    async fn interrupted_admission_returns_the_original_request() -> Result<(), Observation> {
        let (client, _peer) = duplex(256);
        let mut session = Builder::new()
            .handshake_session(ServiceInput::new(client))
            .await
            .map_err(Observation::Transport)?;
        let stopped = session
            .exchange(Request::new(Empty::<Bytes>::new()))
            .cancel(3);
        if stopped.unsent.is_none()
            || stopped.phase != ExchangePhase::AwaitingAdmission
            || stopped.reason != 3
        {
            return Err(Observation::Interrupted(Box::new(stopped)));
        }
        session.ready().await.map_err(Observation::Transport)
    }

    type UploadFrame = Result<Frame<Bytes>, u32>;
    type FailedUpload = StreamBody<stream::Iter<std::array::IntoIter<UploadFrame, 1>>>;

    fn post<S>(frames: S) -> Request<StreamBody<S>> {
        let mut request = Request::new(StreamBody::new(frames));
        *request.method_mut() = rama_http_types::Method::POST;
        request
    }

    #[tokio::test]
    async fn upload_failure_is_available_without_error_conversion() -> Result<
        (),
        (
            std::io::Result<usize>,
            crate::Result<ExchangeOutcome<FailedUpload>>,
        ),
    > {
        let (client, mut peer) = duplex(1024);
        let request = post(stream::iter([Err::<Frame<Bytes>, _>(42_u32)]));
        // Close on the first write so skipping the producer yields an observable EOF.
        let close_on_write = async move { peer.read(&mut [0; 1024]).await };
        let upload = async move {
            let mut session = Builder::new()
                .handshake_session(ServiceInput::new(client))
                .await?;
            Ok::<_, Error>(session.exchange(request).execute().await)
        };
        let outcome = tokio::join!(close_on_write, upload);
        if let (Ok(_), Ok(exchange)) = &outcome
            && let Err(ExchangeFailure::Upload(error)) = &exchange.result
            && matches!(error.cause_ref(), Some(crate::Cause::Body(42)))
        {
            Ok(())
        } else {
            Err(outcome)
        }
    }

    type EarlyResponse = (
        ExchangeOutcome<StreamBody<stream::Pending<UploadFrame>>>,
        Option<crate::Result<()>>,
        SessionTermination,
    );

    #[tokio::test]
    async fn early_response_stops_the_upload_before_reuse()
    -> Result<(), (std::io::Result<()>, crate::Result<EarlyResponse>)> {
        let (client, mut peer) = duplex(1024);
        let server = async {
            if peer.read(&mut [0; 1024]).await? == 0 {
                return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
            }
            peer.write_all(b"HTTP/1.1 413 Content Too Large\r\nContent-Length: 0\r\n\r\n")
                .await
        };
        let upload = async move {
            let mut session = Builder::new()
                .handshake_session(ServiceInput::new(client))
                .await?;
            let outcome = session
                .exchange(post(stream::pending::<UploadFrame>()))
                .execute()
                .await;
            let admission = session.ready().now_or_never();
            session.shutdown().await?;
            Ok((outcome, admission, session.abort()))
        };
        let outcome = tokio::join!(server, upload);
        if let (Ok(()), Ok((exchange, Some(Err(closed)), SessionTermination::Completed(Ok(()))))) =
            &outcome
            && closed.is_closed()
            && exchange
                .result
                .as_ref()
                .is_ok_and(|response| response.status().as_u16() == 413)
            && exchange
                .upload
                .as_ref()
                .is_some_and(Error::is_body_write_aborted)
        {
            Ok(())
        } else {
            Err(outcome)
        }
    }

    type EmptyRequest = Empty<Bytes>;

    enum Observation {
        Transport(Error),
        Peer(std::io::Error),
        UnexpectedBytes(usize),
        Exchange(Box<ExchangeOutcome<EmptyRequest>>),
        Interrupted(Box<InterruptedExchange<EmptyRequest, u8>>),
        Response(ExchangePhase, Bytes),
        Terminal(SessionTermination),
    }

    impl fmt::Debug for Observation {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                Self::Transport(error) => error.fmt(f),
                Self::Peer(error) => error.fmt(f),
                Self::UnexpectedBytes(count) => {
                    f.debug_tuple("unexpected bytes").field(count).finish()
                }
                Self::Exchange(exchange) => exchange.fmt(f),
                Self::Interrupted(stopped) => stopped.fmt(f),
                Self::Response(phase, bytes) => {
                    f.debug_tuple("response").field(phase).field(bytes).finish()
                }
                Self::Terminal(end) => end.fmt(f),
            }
        }
    }

    #[tokio::test]
    async fn reuse_after_complete_body_and_shutdown() -> Result<(), Observation> {
        let (client, mut peer) = duplex(2048);
        let server = async {
            let mut input = [0; 1024];
            for _ in 0..2 {
                if peer.read(&mut input).await? == 0 {
                    return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
                }
                peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc")
                    .await?;
            }
            peer.read(&mut input).await
        };
        let client = async {
            let mut session = Builder::new()
                .handshake_session(ServiceInput::new(client))
                .await
                .map_err(Observation::Transport)?;
            for _ in 0..2 {
                let outcome = session
                    .exchange(Request::new(Empty::<Bytes>::new()))
                    .execute()
                    .await;
                let Ok(response) = outcome.result else {
                    return Err(Observation::Exchange(Box::new(outcome)));
                };
                let data = response.into_body().to_bytes();
                if data != "abc" || outcome.phase != ExchangePhase::Completed {
                    return Err(Observation::Response(outcome.phase, data));
                }
                session.ready().await.map_err(Observation::Transport)?;
            }
            session.shutdown().await.map_err(Observation::Transport)?;
            match session.abort() {
                SessionTermination::Completed(Ok(())) => Ok(()),
                end => Err(Observation::Terminal(end)),
            }
        };
        let (client, server) = tokio::join!(client, server);
        client?;
        match server.map_err(Observation::Peer)? {
            0 => Ok(()),
            count => Err(Observation::UnexpectedBytes(count)),
        }
    }

    #[tokio::test]
    async fn cancellation_after_headers_preserves_the_accepted_prefix() -> Result<(), Observation> {
        let (client, mut peer) = duplex(2048);
        let mut session = Builder::new()
            .handshake_session(ServiceInput::new(client))
            .await
            .map_err(Observation::Transport)?;
        let mut exchange = session.exchange(Request::new(Empty::<Bytes>::new()));
        {
            let mut wait = std::pin::pin!(exchange.execute());
            let mut input = [0; 1024];
            tokio::select! {
                result = &mut wait => return Err(Observation::Exchange(Box::new(result))),
                read = peer.read(&mut input) => { read.map_err(Observation::Peer)?; }
            }
            peer.write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 10\r\n\r\nabc")
                .await
                .map_err(Observation::Peer)?;
            if let Poll::Ready(result) = poll_fn(|cx| Poll::Ready(wait.as_mut().poll(cx))).await {
                return Err(Observation::Exchange(Box::new(result)));
            }
        }
        let stopped = exchange.cancel(7_u8);
        if stopped.unsent.is_some()
            || stopped.phase != ExchangePhase::ReceivingBody
            || stopped.reason != 7
            || !stopped
                .response
                .as_ref()
                .is_some_and(|response| response.status().as_u16() == 201)
            || session.ready().await.is_ok()
        {
            return Err(Observation::Interrupted(Box::new(stopped)));
        }
        let Some(response) = stopped.response else {
            return Err(Observation::Interrupted(Box::new(stopped)));
        };
        let bytes = response.into_body().into_parts().0.to_bytes();
        if bytes != "abc" {
            return Err(Observation::Response(stopped.phase, bytes));
        }
        session.shutdown().await.map_err(Observation::Transport)
    }
}
