//! An independent consumer of the public transport APIs with default features disabled.

use rama_core::{
    Service, ServiceInput,
    bytes::Bytes,
    futures::{StreamExt as _, stream},
    service::service_fn,
};
use rama_dns::client::{HostLookupError, HostLookupFailure, TokioDnsResolver};
use rama_http::service::web::{MatchedRequest, PathMatchPolicy, RouteTable, router::RouterError};
use rama_http_core::client::conn::http1::{
    Builder, ExchangeFailure, ExchangeOutcome, SessionTermination,
};
use rama_http_types::{
    Method, Request,
    body::{CollectOptions, CollectionIssue, util::Empty},
};
use rama_net::client::{ConnectionRace, ConnectionRaceFailure, RaceAttemptFailure, RaceConnected};
use std::{io, net::SocketAddr, num::NonZeroUsize};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

type ClientResult = rama_http_core::Result<(ExchangeOutcome<Empty<Bytes>>, SessionTermination)>;

#[tokio::test]
async fn interrupted_response_preserves_status_and_frame_boundary()
-> Result<(), (io::Result<()>, ClientResult)> {
    let (io, mut peer) = tokio::io::duplex(1024);
    let serve = async {
        let mut request = [0; 1024];
        if peer.read(&mut request).await? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        peer.write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 5\r\n\r\nabcde")
            .await
    };
    let client = async {
        let mut session = Builder::new()
            .handshake_session(ServiceInput::new(io))
            .await?;
        let result = session
            .exchange(Request::new(Empty::<Bytes>::new()))
            .with_options(CollectOptions::new().with_max_size(3))
            .execute()
            .await;
        session.shutdown().await?;
        Ok((result, session.abort()))
    };
    let outcome = tokio::join!(serve, client);
    if let (Ok(()), Ok((exchange, SessionTermination::Completed(Ok(()))))) = &outcome
        && let Err(ExchangeFailure::Response {
            response,
            cause: CollectionIssue::Limit { limit: 3 },
        }) = &exchange.result
        && response.status().as_u16() == 201
        && response.body().received() == 3
    {
        Ok(())
    } else {
        Err(outcome)
    }
}

#[tokio::test]
async fn route_dispatch_keeps_body_and_raw_capture()
-> Result<(), Result<(Bytes, Option<String>), RouterError>> {
    let handler = service_fn(|matched: MatchedRequest<Bytes>| async move {
        Ok::<_, RouterError>((
            matched.request.into_body(),
            matched.params.get("key").map(str::to_owned),
        ))
    });
    let routes =
        RouteTable::new(PathMatchPolicy::STRICT).with_route("/items/{key}", Method::POST, handler);
    let mut request = Request::new(Bytes::from_static(b"payload"));
    *request.method_mut() = Method::POST;
    *request.uri_mut() = rama_net::uri::Uri::from_static("/items/a%2Fb");
    let result = routes.serve(request).await;
    if matches!(&result, Ok((body, Some(key))) if *body == "payload" && key == "a%2Fb") {
        Ok(())
    } else {
        Err(result)
    }
}

#[tokio::test]
async fn later_connection_keeps_resolver_failure() -> Result<
    (),
    Result<
        RaceConnected<SocketAddr, HostLookupError, io::Error>,
        ConnectionRaceFailure<HostLookupError, io::Error>,
    >,
> {
    let target = SocketAddr::from(([127, 0, 0, 1], 443));
    let candidates = TokioDnsResolver::new()
        .lookup_addresses(rama_net::address::Domain::from_static(".localhost"))
        .map(|address| address.map(|ip| SocketAddr::new(ip, 443)))
        .chain(stream::iter([Ok(target)]));
    let result = ConnectionRace::new(candidates, NonZeroUsize::MIN, NonZeroUsize::MAX, |addr| {
        std::future::ready(Ok(addr))
    })
    .await;
    if let Ok(winner) = &result
        && winner.connection == target
        && matches!(
            winner.receipt.failures.as_slice(),
            [RaceAttemptFailure::Resolution(HostLookupError {
                cause: HostLookupFailure::LeadingDot,
                ..
            })]
        )
    {
        Ok(())
    } else {
        Err(result)
    }
}

#[test]
fn native_trust_and_hybrid_key_exchange_are_available()
-> Result<(), Vec<rama_tls_rustls::dep::rustls::NamedGroup>> {
    use rama_tls_rustls::dep::rustls::{NamedGroup, crypto::aws_lc_rs};
    let provider = aws_lc_rs::default_provider();
    let groups = provider
        .kx_groups
        .iter()
        .map(|group| group.name())
        .collect::<Vec<_>>();
    if !rama_crypto::native_certs::bundled_root_certs().is_empty()
        && groups.contains(&NamedGroup::X25519MLKEM768)
    {
        Ok(())
    } else {
        Err(groups)
    }
}
