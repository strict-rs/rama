### What each part can do

| Role | Building blocks | Guide · Working code |
| --- | --- | --- |
| Discovery | [DNS resolution], [load balancing], [system proxy settings] and [environment variables], [PAC], [bypass rules] and [route fallback][PAC client example] | [Proxy discovery guide] · [PAC client example] |
| Client | [Connection pooling], [retries], [redirects], [Alt-Svc], [upstream proxies] and [browser profiles] | [HTTP client guide] · [Pooled client example] |
| Proxy | [Forwarding], [tunneling][CONNECT proxy example], [transparent interception], [traffic capture], [HAR replay][HAR replay example] and [ICAP] adaptation | [ICAP guide] · [ICAP example] |
| Gateway | [SNI routing][SNI routing guide] and [request routing], [TLS termination], [mTLS][mTLS example], [ACME] certificates and [TLS fingerprinting] | [SNI routing guide] · [SNI router example] |
| Server | [Typed handlers and routing], [static files], [uploads], [streaming responses], [authentication] and [limits] | [Web server guide] · [Router example] |
| Application backend | [FastCGI] over [TCP] or [Unix sockets] for a [whole application], [selected routes] or a [fallback] | [Gateway guide] · [PHP-FPM examples] |
| OS / SDK | Receive OS-selected flows through [Apple Network Extension][Apple platform guide] and pass them to a Rama service.<br><br>**Roadmap.** For **Rama 0.6**, we plan to add integrations for [Windows Filtering Platform][WFP guide] and Linux eBPF. | [Platform guide][transparent interception] · [Apple Network Extension example] |
| Across the stack | Async [services], [layers], [shared state], [blocking adapters] and [Tower interop] | [Service model guide] · [Tower example] |
| Telemetry | [Tracing] spans, OpenTelemetry metrics for [HTTP] and [transport], and [dial9] recordings of Tokio scheduling and protocol activity.<br><br>**Roadmap.** In **Rama 0.6**, we plan to unify tracing, OpenTelemetry and dial9 behind a shared Rama event system. | [Telemetry guide] · [Local recording example] |
