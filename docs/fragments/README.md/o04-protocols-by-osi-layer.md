### Protocols by OSI layer

The OSI model gives us a shared vocabulary for teaching and documenting networks.
Real protocols often span layers. Here the layers serve as an index into the
parts of the stack you can work with in Rama.

| OSI layer | Protocols and capabilities | Guide · Working code |
| --- | --- | --- |
| 7 · Application | [HTTP/1.1], [HTTP/2] and [HTTP/3], [WebSocket], [SSE], [gRPC], [ttRPC], [FastCGI], [ICAP], [DNS][DNS resolution], [ACME]. Proxying with [HTTP CONNECT], [SOCKS5] and [MASQUE][MASQUE guide]. | [MASQUE guide] · [CONNECT-UDP example] |
| 6 · Presentation | [TLS handshakes and certificates] with [Rustls] or [BoringSSL]. [Content encoding and compression][compression]. | [TLS guide] · [mTLS example] |
| 5 · Session | [Connection pooling], [client TLS resumption policy] and [QUIC connection migration]. | [HTTP client guide] · [Pooled client example] |
| 4 · Transport | [TCP] streams, [UDP] datagrams, [QUIC] v1 and v2 over [UDP]. [Unix sockets] for local transport.<br><br>**Roadmap.** Userspace TCP and UDP stacks are planned for **Rama 0.6**. | [Transport guide] · [QUIC client and server example] |
| 3 · Network | [IPv4 and IPv6 packet parsing][IP API], [ICMP forwarding errors] and [IP tunneling with CONNECT-IP][CONNECT-IP].<br><br>**Roadmap.** In **Rama 0.6**, we plan to integrate platform tunnel interfaces, including Apple’s `utun`, so Rama services can send and receive IP packets through OS-managed tunnels. | [CONNECT-IP guide] · [CONNECT-IP interop test] |
