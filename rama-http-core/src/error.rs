//! Error and Result module.

use std::error::Error as StdError;
use std::{fmt, io, sync::Arc};

use crate::h2;
use rama_core::error::{ArcError, BoxError};
use rama_http_types as http;

/// Result type often returned from methods that can have this crate's `Error`s.
pub type Result<T, E = ArcError> = std::result::Result<T, Error<E>>;

/// Represents errors that can occur handling HTTP streams.
///
/// # Formatting
///
/// The `Display` implementation of this type will only print the details of
/// this level of error, even though it may have been caused by another error
/// and contain that error in its source. To print all the relevant
/// information, including the source chain, using something like
/// `std::error::Report`, or equivalent 3rd party types.
///
/// The contents of the formatted error message of this specific `Error` type
/// is unspecified. **You must not depend on it.** The wording and details may
/// change in any version, with the goal of improving error messages.
///
/// # Source
///
/// [`Error::cause_ref`] exposes the original, typed failure. The application
/// error type follows the body through an owned exchange. Senders accepting
/// arbitrary boxed bodies share those errors through [`ArcError`].
pub struct Error<E = ArcError> {
    inner: Arc<ErrorImpl<E>>,
}

struct ErrorImpl<E> {
    kind: Kind,
    cause: Option<Cause<E>>,
    preceding: Vec<Error<E>>,
}

impl<E> Clone for Error<E> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

/// Native failure associated with an HTTP operation.
#[derive(Debug)]
#[non_exhaustive]
pub enum Cause<E = ArcError> {
    /// Reading, writing, or closing the byte stream failed.
    Io(io::Error),
    /// A message head was malformed.
    Parse(Arc<ParserError>),
    /// The protocol driver rejected a frame or stream.
    Http2(h2::Error),
    /// The HTTP/3 driver or QUIC transport failed.
    #[cfg(feature = "quic")]
    Http3(crate::h3::Error),
    /// The body producer failed.
    Body(E),
    /// A service returned an error.
    Service(E),
    /// A prior HTTP operation caused this failure.
    Http(Error),
    /// A local state transition failed.
    State(StateFailure),
    /// The body violated its declared length.
    Length(LengthMismatch),
    /// No new work could be admitted by the connection's scope.
    ScopeClosed(rama_core::graceful::ScopeClosed),
    /// The transport failed to shut down after a protocol failure.
    Finalization { original: Error, cause: io::Error },
}

pub use crate::proto::h1::encode::{LengthMismatch, NotEof, PastEof};

/// Native message-head parser errors, before HTTP response classification.
#[derive(Debug)]
pub enum ParserError {
    /// HTTP wire syntax.
    Http(httparse::Error),
    /// Invalid request method.
    Method(http::method::InvalidMethod),
    /// Invalid response status.
    Status(http::status::InvalidStatusCode),
    /// Invalid request target, including the parser's offset.
    Uri(rama_net::uri::ParseError),
}

impl ParserError {
    fn source_ref(&self) -> &(dyn StdError + 'static) {
        match self {
            Self::Http(error) => error,
            Self::Method(error) => error,
            Self::Status(error) => error,
            Self::Uri(error) => error,
        }
    }
}

/// Local protocol and dispatch failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateFailure {
    /// No receiver remains.
    Closed,
    /// The dispatch permit was unavailable.
    NotReady,
    /// The peer closed before sending HTTP/2 settings.
    MissingSettings,
    /// The dispatch task ended without delivering its result.
    DispatchDropped { panicking: bool },
    /// The peer missed the HTTP/2 keepalive deadline.
    KeepAliveTimeout,
    /// An HTTP/2 send stream lost capacity.
    CapacityClosed,
    /// The body length disagreed with its headers.
    LengthMismatch,
    /// A protocol driver violated an internal invariant.
    Internal(&'static str),
}

impl fmt::Display for StateFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Closed => "connection closed",
            Self::NotReady => "connection was not ready",
            Self::MissingSettings => "connection closed before peer SETTINGS",
            Self::DispatchDropped { panicking: true } => "user code panicked",
            Self::DispatchDropped { panicking: false } => "runtime dropped the dispatch task",
            Self::KeepAliveTimeout => "keep-alive timed out",
            Self::CapacityClosed => "send stream capacity unexpectedly closed",
            Self::LengthMismatch => "body length does not match its content-length",
            Self::Internal(message) => message,
        })
    }
}

impl StdError for StateFailure {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::KeepAliveTimeout => Some(&TimedOut),
            _ => None,
        }
    }
}

impl From<io::Error> for Cause {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<h2::Error> for Cause {
    fn from(value: h2::Error) -> Self {
        Self::Http2(value)
    }
}

#[cfg(feature = "quic")]
impl From<crate::h3::Error> for Cause {
    fn from(value: crate::h3::Error) -> Self {
        Self::Http3(value)
    }
}

impl From<StateFailure> for Cause {
    fn from(value: StateFailure) -> Self {
        Self::State(value)
    }
}

impl From<Error> for Cause {
    fn from(value: Error) -> Self {
        Self::Http(value)
    }
}

#[derive(Debug, Clone)]
pub(super) enum Kind {
    Parse(Parse),
    User(User),
    /// A message reached EOF, but is not complete.
    IncompleteMessage,
    /// A connection received a message (or bytes) when not waiting for one.
    UnexpectedMessage,
    /// A pending item was dropped before ever being processed.
    Canceled,
    /// Indicates a channel (client or body sender) is closed.
    ChannelClosed,
    /// An `io::Error` that occurred while trying to read or write to a network stream.
    Io,
    /// User took too long to send headers.
    HeaderTimeout,
    /// Error while reading a body from connection.
    Body,
    /// Error while writing a body to connection.
    BodyWrite,
    /// Error calling `AsyncWrite::shutdown()`.
    Shutdown,

    /// A general error from h2.
    Http2,
    /// The h2 peer refused a request without processing it.
    Http2Refused,
}

#[derive(Debug, Clone)]
pub(super) enum Parse {
    Native(Arc<ParserError>),
    Token { method: bool },
    Method,
    Version,
    VersionH2,
    Uri,
    UriTooLong,
    Header(Header),
    TooLarge,
    TooManyInformational,
    Status,
    Internal,
}

#[derive(Debug, Clone)]
pub(super) enum Header {
    Token,
    ContentLengthInvalid,
    TransferEncodingInvalid,
    TransferEncodingUnexpected,
}

#[derive(Debug, Clone)]
pub(super) enum User {
    /// Error calling the user's `Body::poll_data()`.
    Body,
    /// The user aborted writing of the outgoing body.
    BodyWriteAborted,
    /// Error from future of user's Service.
    Service,
    /// User tried to send a certain header in an unexpected context.
    ///
    /// For example, sending both `content-length` and `transfer-encoding`.
    UnexpectedHeader,
    /// User tried to send a request target its method cannot carry, such as a CONNECT
    /// without a port.
    InvalidTarget,
    /// A streaming request cannot be framed on this connection.
    LengthRequired,
    /// User tried to respond with a 1xx (not 101) response code.
    UnsupportedStatusCode,

    /// The dispatch task is gone.
    DispatchGone,
}

// A core connection timeout, distinct from an application body timeout.
#[derive(Debug)]
pub(super) struct TimedOut;

impl<E> Error<E> {
    /// Borrow the concrete cause without walking the diagnostic source chain.
    pub fn cause_ref(&self) -> Option<&Cause<E>> {
        self.inner.cause.as_ref()
    }

    /// Earlier failures in observation order.
    pub fn preceding(&self) -> &[Self] {
        &self.inner.preceding
    }

    pub(crate) fn body_failure(error: E) -> Self {
        Self::from_parts(Kind::User(User::Body), Some(Cause::Body(error)), Vec::new())
    }

    #[cold]
    pub(super) fn new_body_write_aborted() -> Self {
        Self::from_parts(Kind::User(User::BodyWriteAborted), None, Vec::new())
    }

    fn from_parts(kind: Kind, cause: Option<Cause<E>>, preceding: Vec<Self>) -> Self {
        Self {
            inner: Arc::new(ErrorImpl {
                kind,
                cause,
                preceding,
            }),
        }
    }

    /// Returns true if this was an HTTP parse error.
    ///
    /// This can be caused by a malformed HTTP message, an invalid header,
    /// an invalid URI, an invalid HTTP version, or a message head that is
    /// too large. Use the more specific `is_parse_*` methods to determine
    /// the exact cause.
    #[must_use]
    #[inline(always)]
    pub fn is_parse(&self) -> bool {
        matches!(self.inner.kind, Kind::Parse(_))
    }

    /// Returns true if this was an HTTP parse error caused by a message that was too large.
    ///
    /// This is triggered when the message head (request line plus headers for
    /// HTTP/1, or header frame for HTTP/2) exceeds the configured
    /// `max_buf_size`. It also covers the case where the URI alone exceeds the internal
    /// maximum URI length.
    #[must_use]
    #[inline(always)]
    pub fn is_parse_too_large(&self) -> bool {
        matches!(
            self.inner.kind,
            Kind::Parse(Parse::TooLarge | Parse::UriTooLong)
        )
    }

    /// Returns true if this was an HTTP parse error caused by an invalid response status code or
    /// reason phrase.
    #[must_use]
    #[inline(always)]
    pub fn is_parse_status(&self) -> bool {
        matches!(self.inner.kind, Kind::Parse(Parse::Status))
    }

    /// Returns true if this error was caused by user code.
    ///
    /// For example, this can be returned when the user's `Service` returns
    /// an error, the user's `Body` stream yields an error, or the user
    /// sends an unexpected header combination (such as both
    /// `content-length` and `transfer-encoding`).
    #[must_use]
    #[inline(always)]
    pub fn is_user(&self) -> bool {
        matches!(self.inner.kind, Kind::User(_))
    }

    /// Returns true if this was an HTTP parse error caused by HTTP2 preface sent over an HTTP1
    /// connection.
    ///
    /// This can happen when a client sends an HTTP/2 connection preface to a
    /// server that is only expecting HTTP/1.x requests.
    pub fn is_parse_version_h2(&self) -> bool {
        matches!(self.inner.kind, Kind::Parse(Parse::VersionH2))
    }

    /// Returns true if this was about a `Request` that was canceled.
    ///
    /// This typically happens when a pending request is dropped before
    /// it can be dispatched to the connection, for example because the
    /// connection was not ready.
    #[must_use]
    #[inline(always)]
    pub fn is_canceled(&self) -> bool {
        matches!(self.inner.kind, Kind::Canceled)
    }

    /// Returns true if a sender's channel is closed.
    ///
    /// This can occur when the other side of a client or body channel
    /// has been dropped, indicating that the receiver is no longer
    /// interested in the data.
    #[must_use]
    #[inline(always)]
    pub fn is_closed(&self) -> bool {
        matches!(self.inner.kind, Kind::ChannelClosed)
    }

    /// Returns true if the HTTP/2 peer refused this request without processing it,
    /// which makes it safe to retry, even when not idempotent (RFC 9113 section 8.7).
    ///
    /// The peer either reset its stream with `REFUSED_STREAM`, or went away
    /// with a `GOAWAY` that does not cover its stream. Only a request's own
    /// error can be refused, never a connection's.
    #[must_use]
    #[inline(always)]
    pub fn is_refused(&self) -> bool {
        matches!(self.inner.kind, Kind::Http2Refused)
    }

    /// Returns true if the connection closed before a message could complete.
    ///
    /// This means that the supplied IO connection reported EOF (closed) while
    /// the HTTP state indicates more of the message (either request or
    /// response) needed to be transmitted.
    ///
    /// Some cases this could happen (not exhaustive):
    ///
    /// - A request is written on a connection, and the next `read` reports
    ///   EOF (perhaps a server just closed an "idle" connection).
    /// - A message body is only partially receive before the connection
    ///   reports EOF.
    /// - A client writes a request to your server, and then closes the write
    ///   half while waiting for your response. If you need to support this,
    ///   consider enabling [`half_close`].
    ///
    /// [`half_close`]: crate::server::conn::http1::Builder::with_half_close()
    #[inline(always)]
    #[must_use]
    pub fn is_incomplete_message(&self) -> bool {
        matches!(self.inner.kind, Kind::IncompleteMessage)
    }

    /// Returns true if the body write was aborted.
    ///
    /// This occurs when the user's code explicitly aborts writing of the
    /// outgoing body before it completes, for example by dropping the
    /// body sender.
    #[inline(always)]
    #[must_use]
    pub fn is_body_write_aborted(&self) -> bool {
        matches!(self.inner.kind, Kind::User(User::BodyWriteAborted))
    }

    /// Returns true if the error was caused while calling `AsyncWrite::shutdown()`.
    ///
    /// This can happen when the connection is being gracefully shut down
    /// and the underlying IO reports an error during the shutdown sequence.
    #[inline(always)]
    #[must_use]
    pub fn is_shutdown(&self) -> bool {
        matches!(self.inner.kind, Kind::Shutdown)
    }

    /// Returns true if the error was caused by a timeout.
    ///
    /// For HTTP/1 and HTTP/2 servers, this includes the header read timeout (see
    /// [`http1::Builder::set_header_read_timeout`](crate::server::conn::http1::Builder::set_header_read_timeout)
    /// and [`http2::Builder::set_header_read_timeout`](crate::server::conn::http2::Builder::set_header_read_timeout)).
    /// It also covers any timeout set via a user-provided timer
    #[inline(always)]
    #[must_use]
    pub fn is_timeout(&self) -> bool
    where
        E: StdError + 'static,
    {
        if matches!(self.inner.kind, Kind::HeaderTimeout) {
            return true;
        }
        self.find_source::<TimedOut>().is_some()
    }

    pub(crate) fn find_source<T: StdError + 'static>(&self) -> Option<&T>
    where
        E: StdError + 'static,
    {
        rama_core::error::error_chain(self.source()?).find_map(|error| error.downcast_ref())
    }
}

impl Error {
    #[cold]
    pub(super) fn new(kind: Kind) -> Self {
        Self::from_parts(kind, None, Vec::new())
    }

    #[cold]
    pub(super) fn with(mut self, cause: impl Into<Cause>) -> Self {
        if let Some(details) = Arc::get_mut(&mut self.inner)
            && details.cause.is_none()
        {
            details.cause = Some(cause.into());
            return self;
        }
        Self::from_parts(self.inner.kind.clone(), Some(cause.into()), vec![self])
    }

    pub(super) fn with_display(self, message: &'static str) -> Self {
        self.with(StateFailure::Internal(message))
    }

    pub(crate) fn finalized(self, cause: io::Error) -> Self {
        Self::from_parts(
            Kind::Shutdown,
            Some(Cause::Finalization {
                original: self.clone(),
                cause,
            }),
            vec![self],
        )
    }

    pub(crate) fn after(mut self, previous: Self) -> Self {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.preceding.insert(0, previous);
            return self;
        }
        Self::from_parts(
            self.inner.kind.clone(),
            Some(Cause::Http(self)),
            vec![previous],
        )
    }

    #[inline(always)]
    pub(super) fn kind(&self) -> &Kind {
        &self.inner.kind
    }

    pub(super) fn h2_reason(&self) -> h2::Reason {
        // Find an h2::Reason somewhere in the cause stack, if it exists,
        // otherwise assume an INTERNAL_ERROR.
        self.find_source::<h2::Error>()
            .and_then(h2::Error::reason)
            .unwrap_or(h2::Reason::INTERNAL_ERROR)
    }

    #[cold]
    pub(super) fn new_canceled() -> Self {
        Self::new(Kind::Canceled)
    }

    #[cold]
    pub(super) fn new_parse_internal() -> Self {
        Self::new(Kind::Parse(Parse::Internal))
    }

    #[cold]
    pub(super) fn new_incomplete() -> Self {
        Self::new(Kind::IncompleteMessage)
    }

    #[cold]
    pub(super) fn new_too_large() -> Self {
        Self::new(Kind::Parse(Parse::TooLarge))
    }

    #[cold]
    pub(super) fn new_version_h2() -> Self {
        Self::new(Kind::Parse(Parse::VersionH2))
    }

    #[cold]
    pub(super) fn new_unexpected_message() -> Self {
        Self::new(Kind::UnexpectedMessage)
    }

    #[cold]
    pub(super) fn new_io(cause: std::io::Error) -> Self {
        Self::new(Kind::Io).with(cause)
    }

    #[cold]
    pub(super) fn new_closed() -> Self {
        Self::new(Kind::ChannelClosed)
    }

    #[cold]
    pub(super) fn new_body(cause: impl Into<Cause>) -> Self {
        Self::new(Kind::Body).with(cause)
    }

    #[cold]
    pub(super) fn new_body_write(cause: impl Into<Cause>) -> Self {
        Self::new(Kind::BodyWrite).with(cause)
    }

    #[cold]
    fn new_user(user: User) -> Self {
        Self::new(Kind::User(user))
    }

    #[cold]
    pub(super) fn new_user_header() -> Self {
        Self::new_user(User::UnexpectedHeader)
    }

    #[cold]
    pub(super) fn new_length_required() -> Self {
        Self::new_user(User::LengthRequired)
    }

    #[cold]
    pub(super) fn new_user_target() -> Self {
        Self::new_user(User::InvalidTarget)
    }

    #[cold]
    pub(super) fn new_header_timeout() -> Self {
        Self::new(Kind::HeaderTimeout)
    }

    #[cold]
    pub(super) fn new_user_unsupported_status_code() -> Self {
        Self::new_user(User::UnsupportedStatusCode)
    }

    #[cold]
    pub(super) fn new_user_service<E: Into<BoxError>>(cause: E) -> Self {
        Self::new_user(User::Service).with(Cause::Service(ArcError::from_box_error(cause.into())))
    }

    #[cold]
    pub(super) fn new_user_body<E: Into<BoxError>>(cause: E) -> Self {
        Self::body_failure(ArcError::from_box_error(cause.into()))
    }

    #[cold]
    pub(super) fn new_shutdown(cause: std::io::Error) -> Self {
        Self::new(Kind::Shutdown).with(cause)
    }

    #[cold]
    pub(super) fn new_user_dispatch_gone() -> Self {
        Self::new(Kind::User(User::DispatchGone))
    }

    #[cold]
    pub(super) fn new_h2(cause: h2::Error) -> Self {
        match cause.try_into_io() {
            Ok(io_err) => Self::new_io(io_err),
            Err(cause) => Self::new(Kind::Http2).with(cause),
        }
    }

    /// Only for the error of one request: its own stream outcome, or it was never opened.
    #[cold]
    pub(super) fn new_h2_request(cause: h2::Error) -> Self {
        // a remote GOAWAY only reaches a request when it does not cover that request
        if cause.is_remote()
            && (cause.is_go_away() || cause.reason() == Some(h2::Reason::REFUSED_STREAM))
        {
            Self::new(Kind::Http2Refused).with(cause)
        } else {
            Self::new_h2(cause)
        }
    }
}

impl<E> Error<E> {
    fn description(&self) -> &str {
        match self.inner.kind {
            Kind::Parse(Parse::Method) => "invalid HTTP method parsed",
            Kind::Parse(Parse::Native(_) | Parse::Token { .. }) => "invalid HTTP message head",
            Kind::Parse(Parse::Version) => "invalid HTTP version parsed",
            Kind::Parse(Parse::VersionH2) => "invalid HTTP version parsed (found HTTP2 preface)",
            Kind::Parse(Parse::Uri) => "invalid URI",
            Kind::Parse(Parse::UriTooLong) => "URI too long",
            Kind::Parse(Parse::Header(Header::Token)) => "invalid HTTP header parsed",
            Kind::Parse(Parse::Header(Header::ContentLengthInvalid)) => {
                "invalid content-length parsed"
            }
            Kind::Parse(Parse::Header(Header::TransferEncodingInvalid)) => {
                "invalid transfer-encoding parsed"
            }
            Kind::Parse(Parse::Header(Header::TransferEncodingUnexpected)) => {
                "unexpected transfer-encoding parsed"
            }
            Kind::Parse(Parse::TooLarge) => "message head is too large",
            Kind::Parse(Parse::TooManyInformational) => "too many informational responses",
            Kind::Parse(Parse::Status) => "invalid HTTP status-code parsed",
            Kind::Parse(Parse::Internal) => {
                "internal error inside rama_http_core and/or its dependencies, please report"
            }
            Kind::IncompleteMessage => "connection closed before message completed",
            Kind::UnexpectedMessage => "received unexpected message from connection",
            Kind::ChannelClosed => "channel closed",
            Kind::Canceled => "operation was canceled",
            Kind::HeaderTimeout => "read header from client timeout",
            Kind::Body => "error reading a body from connection",
            Kind::BodyWrite => "error writing a body to connection",
            Kind::Shutdown => "error shutting down connection",
            Kind::Http2 => "http2 error",
            Kind::Http2Refused => "http2 request refused by peer",
            Kind::Io => "connection error",
            Kind::User(User::Body) => "error from user's Body stream",
            Kind::User(User::BodyWriteAborted) => "user body write aborted",
            Kind::User(User::Service) => "error from user's Service",
            Kind::User(User::UnexpectedHeader) => "user sent unexpected header",
            Kind::User(User::LengthRequired) => {
                "HTTP/1.0 streaming request requires a valid Content-Length"
            }
            Kind::User(User::InvalidTarget) => "user sent an invalid request target",
            Kind::User(User::UnsupportedStatusCode) => {
                "response has 1xx status code, not supported by server"
            }
            Kind::User(User::DispatchGone) => "dispatch task is gone",
        }
    }
}

impl<E: fmt::Debug> fmt::Debug for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut f = f.debug_tuple("rama_http_core::Error");
        f.field(&self.inner.kind);
        if let Some(cause) = &self.inner.cause {
            f.field(cause);
        }
        f.finish()
    }
}

impl<E> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.description())
    }
}

impl<E: StdError + 'static> StdError for Error<E> {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self.cause_ref() {
            Some(Cause::Io(error) | Cause::Finalization { cause: error, .. }) => Some(error),
            Some(Cause::Http2(error)) => Some(error),
            #[cfg(feature = "quic")]
            Some(Cause::Http3(error)) => Some(error),
            Some(Cause::Body(error) | Cause::Service(error)) => Some(error),
            Some(Cause::Http(error)) => Some(error),
            Some(Cause::Length(error)) => Some(error),
            Some(Cause::Parse(error)) => Some(error.source_ref()),
            Some(Cause::State(error)) => Some(error),
            Some(Cause::ScopeClosed(error)) => Some(error),
            None if matches!(self.inner.kind, Kind::HeaderTimeout) => Some(&TimedOut),
            None => None,
        }
    }
}

#[doc(hidden)]
impl From<Parse> for Error {
    fn from(err: Parse) -> Self {
        let (classification, native) = match err {
            Parse::Native(error) => (error.classification(), error),
            Parse::Token { method } => (
                if method { Parse::Method } else { Parse::Uri },
                Arc::new(ParserError::Http(httparse::Error::Token)),
            ),
            other => return Self::new(Kind::Parse(other)),
        };
        Self::new(Kind::Parse(classification)).with(Cause::Parse(native))
    }
}

impl Parse {
    pub(crate) fn content_length_invalid() -> Self {
        Self::Header(Header::ContentLengthInvalid)
    }

    pub(crate) fn transfer_encoding_invalid() -> Self {
        Self::Header(Header::TransferEncodingInvalid)
    }

    pub(crate) fn transfer_encoding_unexpected() -> Self {
        Self::Header(Header::TransferEncodingUnexpected)
    }
}

impl From<httparse::Error> for Parse {
    fn from(err: httparse::Error) -> Self {
        Self::Native(Arc::new(ParserError::Http(err)))
    }
}

impl ParserError {
    fn classification(&self) -> Parse {
        match self {
            Self::Method(_) => Parse::Method,
            Self::Status(_) | Self::Http(httparse::Error::Status) => Parse::Status,
            Self::Uri(_) => Parse::Uri,
            Self::Http(
                httparse::Error::HeaderName
                | httparse::Error::HeaderValue
                | httparse::Error::NewLine
                | httparse::Error::Token,
            ) => Parse::Header(Header::Token),
            Self::Http(httparse::Error::TooManyHeaders) => Parse::TooLarge,
            Self::Http(httparse::Error::Version) => Parse::Version,
        }
    }
}

impl From<http::method::InvalidMethod> for Parse {
    fn from(error: http::method::InvalidMethod) -> Self {
        Self::Native(Arc::new(ParserError::Method(error)))
    }
}

impl From<http::status::InvalidStatusCode> for Parse {
    fn from(error: http::status::InvalidStatusCode) -> Self {
        Self::Native(Arc::new(ParserError::Status(error)))
    }
}

impl From<rama_net::uri::ParseError> for Parse {
    fn from(error: rama_net::uri::ParseError) -> Self {
        Self::Native(Arc::new(ParserError::Uri(error)))
    }
}

impl fmt::Display for TimedOut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("operation timed out")
    }
}

impl StdError for TimedOut {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        Some(&rama_core::error::TimeoutError)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem;

    fn assert_send_sync<T: Send + Sync + 'static>() {}

    #[test]
    fn failed_shutdown_preserves_the_original_native_parser_error() -> std::result::Result<(), Error>
    {
        let original = Error::from(Parse::from(httparse::Error::HeaderValue));
        let error = original.clone().finalized(io::ErrorKind::BrokenPipe.into());
        if let Some(Cause::Finalization {
            original: prior,
            cause,
        }) = error.cause_ref()
            && cause.kind() == io::ErrorKind::BrokenPipe
            && Arc::ptr_eq(&prior.inner, &original.inner)
            && matches!(error.preceding(), [first] if Arc::ptr_eq(&first.inner, &original.inner))
            && matches!(prior.cause_ref(), Some(Cause::Parse(parser)) if matches!(parser.as_ref(), ParserError::Http(httparse::Error::HeaderValue)))
        {
            Ok(())
        } else {
            Err(error)
        }
    }

    #[test]
    fn error_satisfies_send_sync() {
        assert_send_sync::<Error>()
    }

    #[test]
    fn error_size_of() {
        assert_eq!(mem::size_of::<Error>(), mem::size_of::<usize>());
    }

    #[test]
    fn source_inspection_terminates_for_cyclic_causes() {
        #[derive(Debug)]
        struct Cycle;

        impl fmt::Display for Cycle {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("cycle")
            }
        }

        impl StdError for Cycle {
            fn source(&self) -> Option<&(dyn StdError + 'static)> {
                Some(self)
            }
        }

        let error = Error::new_user_body(Cycle);
        assert!(!error.is_timeout());
        assert_eq!(error.h2_reason(), h2::Reason::INTERNAL_ERROR);
    }

    #[test]
    fn shared_timeout_classification_includes_headers_and_io() {
        let header = Error::new_header_timeout();
        assert!(rama_core::error::is_timeout_error(&header));
        let io = Error::new_canceled().with(std::io::Error::from(std::io::ErrorKind::TimedOut));
        assert!(!io.is_timeout());
        assert!(rama_core::error::is_timeout_error(&io));
        assert!(!Error::new_canceled().is_timeout());
        let body = Error::new_user_body(rama_core::error::TimeoutError);
        assert!(!body.is_timeout());
        assert!(rama_core::error::is_timeout_error(&body));
    }

    #[test]
    fn timeout_source_inspection_respects_depth_limit() {
        let mut error = Error::new_header_timeout();
        for _ in 0..63 {
            error = Error::new_canceled().with(error);
        }
        assert!(error.is_timeout());
        assert!(!Error::new_canceled().with(error).is_timeout());
    }

    #[test]
    fn h2_reason_unknown() {
        let closed = Error::new_closed();
        assert_eq!(closed.h2_reason(), h2::Reason::INTERNAL_ERROR);
    }

    #[test]
    fn h2_reason_one_level() {
        let body_err = Error::new_user_body(h2::Error::from(h2::Reason::ENHANCE_YOUR_CALM));
        assert_eq!(body_err.h2_reason(), h2::Reason::ENHANCE_YOUR_CALM);
    }

    #[test]
    fn h2_reason_nested() {
        let recvd = Error::new_h2(h2::Error::from(h2::Reason::HTTP_1_1_REQUIRED));
        // Suppose a user were proxying the received error
        let svc_err = Error::new_user_service(recvd);
        assert_eq!(svc_err.h2_reason(), h2::Reason::HTTP_1_1_REQUIRED);
    }
}
