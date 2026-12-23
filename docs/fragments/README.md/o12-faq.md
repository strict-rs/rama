## FAQ

Available at <https://ramaproxy.org/book/faq.html>.

[![original (OG) rama logo](./docs/img/rama_logo_with_name.svg)](https://ramaproxy.org/)

> [!TIP]
>
> If you like Rama, you might also like [Netstack.FM⁠®](https://netstack.fm),
> a podcast about networking, Rust, and everything in between.

[DNS resolution]: https://ramaproxy.org/docs/rama/dns/index.html
[load balancing]: https://ramaproxy.org/docs/rama/dns/client/lb/index.html
[PAC]: https://ramaproxy.org/docs/rama/js/pac/index.html
[Proxy discovery guide]: https://ramaproxy.org/book/proxies/operate/intro.html
[PAC client example]: ./examples/src/http_pac_client.rs
[Connection pooling]: https://ramaproxy.org/docs/rama/net/client/pool/index.html
[retries]: https://ramaproxy.org/docs/rama/http/layer/retry/index.html
[redirects]: https://ramaproxy.org/docs/rama/http/layer/follow_redirect/index.html
[browser profiles]: https://ramaproxy.org/docs/rama/ua/layer/emulate/struct.ProfileEmulateLayer.html
[HTTP client guide]: https://ramaproxy.org/book/http/http_clients.html
[Pooled client example]: ./examples/src/http_pooled_client.rs
[traffic capture]: https://ramaproxy.org/docs/rama/inspect/index.html
[ICAP]: https://ramaproxy.org/docs/rama/icap/index.html
[ICAP guide]: https://ramaproxy.org/book/proxies/icap.html
[ICAP example]: ./examples/src/http_icap_proxy.rs
[ACME]: https://ramaproxy.org/docs/rama/tls/acme/index.html
[TLS fingerprinting]: https://ramaproxy.org/docs/rama/tls/fingerprint/index.html
[SNI routing guide]: https://ramaproxy.org/book/proxies/sni.html
[SNI router example]: ./examples/src/tls_sni_router.rs
[Typed handlers and routing]: https://ramaproxy.org/docs/rama/http/service/web/struct.Router.html
[static files]: https://ramaproxy.org/docs/rama/http/service/fs/index.html
[authentication]: https://ramaproxy.org/docs/rama/http/layer/auth/index.html
[limits]: https://ramaproxy.org/docs/rama/layer/limit/index.html
[Web server guide]: https://ramaproxy.org/book/web_servers.html
[Router example]: ./examples/src/http_web_router.rs
[FastCGI]: https://ramaproxy.org/docs/rama/gateway/fastcgi/index.html
[Gateway guide]: https://ramaproxy.org/book/gateway/fastcgi.html
[PHP-FPM examples]: ./examples/src/gateway/fastcgi-php/
[services]: https://ramaproxy.org/docs/rama/service/trait.Service.html
[layers]: https://ramaproxy.org/docs/rama/layer/trait.Layer.html
[blocking adapters]: https://ramaproxy.org/docs/rama/rt/blocking/index.html
[Tower interop]: https://ramaproxy.org/docs/rama/utils/tower/index.html
[Service model guide]: https://ramaproxy.org/book/intro.html
[Tower example]: ./examples/src/http_rama_tower.rs
[WebSocket]: https://ramaproxy.org/docs/rama/http/ws/index.html
[SSE]: https://ramaproxy.org/docs/rama/http/sse/index.html
[gRPC]: https://ramaproxy.org/docs/rama/http/grpc/index.html
[ttRPC]: https://ramaproxy.org/docs/rama/ttrpc/index.html
[MASQUE guide]: https://ramaproxy.org/book/proxies/masque.html
[CONNECT-UDP example]: ./examples/src/masque_connect_udp_proxy.rs
[Rustls]: https://ramaproxy.org/docs/rama/tls/rustls/index.html
[BoringSSL]: https://ramaproxy.org/docs/rama/tls/boring/index.html
[compression]: https://ramaproxy.org/docs/rama/http/layer/compression/index.html
[TLS guide]: https://ramaproxy.org/book/proxies/tls.html
[mTLS example]: ./examples/src/mtls_tunnel_and_service.rs
[TCP]: https://ramaproxy.org/docs/rama/tcp/index.html
[UDP]: https://ramaproxy.org/docs/rama/udp/index.html
[QUIC]: https://ramaproxy.org/docs/rama/quic/index.html
[Unix sockets]: https://ramaproxy.org/docs/rama/unix/index.html
[Transport guide]: https://ramaproxy.org/book/transport.html
[QUIC client and server example]: ./examples/src/quic_client_server.rs
[IP API]: https://ramaproxy.org/docs/rama/net/ip/index.html
[CONNECT-IP]: https://ramaproxy.org/docs/rama/proxy/masque/connect_ip/index.html
[CONNECT-IP guide]: https://ramaproxy.org/book/proxies/masque.html#connect-ip
[CONNECT-IP interop test]: ./rama-quic/e2e/http-interop/tests/connect_ip.rs
[Apple Network Extension example]: ./ffi/apple/examples/transparent_proxy/
[Linux TPROXY example]: ./examples/src/linux_tproxy_tcp.rs
[HTTP/3 inspection example]: ./examples/src/quic_h3_mitm_proxy.rs
[Emulation guide]: https://ramaproxy.org/book/intro/user_agent_emulation.html
[emulating proxy example]: ./examples/src/http_mitm_proxy_emulate_boring.rs
[CLI inspection guide]: https://ramaproxy.org/book/deploy/rama-cli.html#mitm-proxy-with-web-ui
[HAR replay example]: ./examples/src/http_har_replay.rs
[system proxy settings]: https://ramaproxy.org/book/proxies/operate/system.html
[environment variables]: https://ramaproxy.org/book/proxies/operate/app.html
[bypass rules]: https://ramaproxy.org/docs/rama/net/client/struct.BypassRules.html
[Alt-Svc]: https://ramaproxy.org/book/http/http_clients.html#alternative-services-and-custom-connectors
[upstream proxies]: https://ramaproxy.org/book/proxies/operate/proxies_and_vpns.html
[Forwarding]: https://ramaproxy.org/book/proxies/http.html
[transparent interception]: https://ramaproxy.org/book/proxies/operate/transparent.html
[request routing]: https://ramaproxy.org/docs/rama/http/service/web/struct.Router.html
[TLS termination]: ./examples/src/tls_rustls_termination.rs
[uploads]: https://ramaproxy.org/book/http/multipart.html
[streaming responses]: https://ramaproxy.org/book/http/sse.html
[whole application]: ./examples/src/gateway/fastcgi-php/gateway/main.rs
[selected routes]: https://ramaproxy.org/book/gateway/fastcgi.html#beyond-the-gateway-role-as-a-sub-service
[fallback]: ./examples/src/gateway/fastcgi-php/migration/main.rs
[shared state]: https://ramaproxy.org/docs/rama/extensions/index.html
[Tracing]: https://ramaproxy.org/docs/rama/telemetry/tracing/index.html
[HTTP]: https://ramaproxy.org/docs/rama/http/layer/opentelemetry/index.html
[transport]: https://ramaproxy.org/docs/rama/net/stream/layer/opentelemetry/index.html
[dial9]: https://ramaproxy.org/book/dial9.html
[Telemetry guide]: https://ramaproxy.org/book/intro/telemetry.html
[Local recording example]: ./examples/src/dial9_local.rs
[TLS handshakes and certificates]: https://ramaproxy.org/book/tls.html
[client TLS resumption policy]: https://ramaproxy.org/docs/rama/tls/client/enum.ClientHandshake.html
[QUIC connection migration]: https://ramaproxy.org/book/proxies/quic_migration.html
[ICMP forwarding errors]: https://ramaproxy.org/docs/rama/net/ip/icmp/index.html
[SOCKS5]: https://ramaproxy.org/book/proxies/socks5.html
[HTTP CONNECT]: https://ramaproxy.org/book/proxies/http.html
[HTTP/1.1]: https://ramaproxy.org/docs/rama/http/core/index.html
[HTTP/2]: https://ramaproxy.org/docs/rama/http/core/h2/index.html
[HTTP/3]: https://ramaproxy.org/book/http/http3.html
[CONNECT proxy example]: ./examples/src/http_connect_proxy.rs
[Apple platform guide]: https://ramaproxy.org/book/proxies/operate/transparent/macos.html
[WFP guide]: https://ramaproxy.org/book/proxies/operate/transparent/windows.html
