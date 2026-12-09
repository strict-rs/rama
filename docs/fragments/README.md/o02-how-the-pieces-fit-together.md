## How the pieces fit together

Start with a service that does one job. Wrap it in a layer to add behavior, or
connect it to another service. The same model works across network layers and
protocols, so you can start with built-in pieces and add your own Rust code
where you need it.

The map and tables below give you an overview. To get a feel for building with
Rama, browse the [examples](./examples/README.md), run one close to what you
want to build, and make it your own. Try swapping a connector or writing a layer
in Rust.
The [Rama Book](https://ramaproxy.org/book/intro.html) explains how the pieces
compose, and the [edge API docs](https://ramaproxy.org/docs/rama/) cover the code
you’re working with on `main`.

The [`rama` CLI](https://ramaproxy.org/book/deploy/rama-cli.html) lets you run ready-made stacks from the terminal.
Try `rama serve proxy --mitm` to start a proxy with a traffic inspection UI.
Alongside the examples, the [CLI source](./rama-cli/src/cmd/) shows how a full
application composes Rama services into clients, servers, proxies and diagnostic tools.

A client can connect straight to a server. Add a proxy, a gateway, or both when
traffic needs an intermediate hop. The server can answer on its own or delegate
some or all requests to an application backend.

An optional platform SDK gives your service another entry point. The OS can
redirect a flow into your stack before it reaches its original destination.

![Clients connect directly or through an optional proxy or gateway. Servers can delegate to a backend. A separate OS or SDK path can deliver redirected flows to a Rama service in any role.](./docs/img/rama-network-stack.svg)
