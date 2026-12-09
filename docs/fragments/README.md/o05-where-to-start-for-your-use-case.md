### Where to start for your use case

| If you're building… | Start here | Then try |
| --- | --- | --- |
| An endpoint security proxy | [Apple Network Extension example] or [Linux TPROXY example] | Decide which hosts to intercept in the [HTTP/3 inspection example]. |
| A data collection client | [Emulation guide] for browser TLS and HTTP profiles | Select an outbound profile per client in the [emulating proxy example]. |
| An edge router or API gateway | [SNI router example] for routing encrypted connections by name | Terminate TLS and authenticate both peers in the [mTLS example]. |
| A web service alongside an existing app | [Router example] for typed Rust handlers | Move routes from PHP-FPM to Rust one at a time with the [PHP-FPM examples]. |
| A traffic debugging tool | [CLI inspection guide] for the MITM proxy and its web UI | Reproduce a recorded exchange with the [HAR replay example]. |

Rama can be the networking foundation for a project of any size. You can start
with a single service, then build across the layers and roles in the map as your
needs grow. The same services and layers you use in a small tool can become part
of an endpoint agent, a gateway, or a network stack of your own design.

> [!NOTE]
>
> **Commercial partnerships**
>
> Plabayo can help your team migrate an existing system to Rama or build your
> first MVP or project for you. We also offer ongoing maintenance, code audits,
> and training for the engineers who will run and extend it.
>
> Partnerships help fund Rama’s maintenance and shape its development. Working
> with teams in production shows us which features and fixes matter, and those
> improvements benefit everyone using the framework. [Explore partnership options](https://ramaproxy.com).
