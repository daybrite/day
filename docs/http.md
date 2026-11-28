---
title: "HTTP"
description: "HTTP through each platform's network stack via day-part-http: streaming, uploads, redirects, authentication, trust, cookies, caching and WebSockets."
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# HTTP through the platform stack

HTTP carries requests and responses between an app and a remote service. It supports tasks such as
retrieving a feed, uploading a file, or exchanging account data.

`day-part-http` sends requests, uploads files, and opens WebSocket connections through the
platform’s networking stack. It provides request functions and a reusable client for policies such
as authentication, caching, redirects, and timeouts.

## Add to your app

Add [`day-part-http`](https://github.com/daybrite/day/tree/main/crates/day-part-http) to your app:

```sh
cargo add 'day-part-http@0.*'
```

The implementation is selected by the compilation target; no toolkit feature flags
or dependency entry in `Day.toml` are needed.

The optional `reqwest` feature selects the alternative Rust transport; it is not required
for the native platform transports. The optional `connectivity` feature adds the check behind
the [network policy](#network-policy) allowances.

[`Request::new`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.new)
also accepts `Method::Options`, `Propfind`, `Proppatch`, `Mkcol`, `Copy`,
`Move`, `Lock`, `Unlock` and `Report`. HTTP sends these tokens and bodies through the same
transport and interception paths. Callers interpret DAV XML and per-resource 207 statuses;
the HTTP part does not implement synchronization or replay failed mutations. Check server and
platform method support, and configure redirects deliberately when building a DAV client.

| Platforms / toolkits | Availability |
| --- | --- |
| [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit"), [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit"), [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material"), [Windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui"), [Linux](https://daybrite.dev/docs/reference/platforms "toolkit:linux-gtk,linux-qt") ([GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") / [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt")), [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | Platform HTTP transports; [Linux](https://daybrite.dev/docs/reference/platforms "toolkit:linux-gtk,linux-qt") requires a system libcurl. |
| [Web](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") | Async calls through browser fetch; CORS and browser API restrictions apply. |

The OS manages configuration that the platform HTTP client can use: system proxies and PAC scripts,
per-network VPN routing, Low Data Mode, and enterprise and user-installed certificate stores.
Requests sent through the platform stack inherit all of it, and the app ships no TLS library of
its own.

The crate has two entry points. The functions at the crate root send one request with no state
kept between requests. A [`Client`](#the-client) carries policy across requests and adds the
rest of a modern HTTP API: streamed bodies, uploads, redirect and challenge callbacks, trust
decisions, cookies, caching, metrics and WebSockets.

The UI snippets use generated `res::str` accessors from an app's Fluent catalog; see the
[example messages](/docs/reference/localization#reference-example-messages) and [catalog setup](/docs/how-to/localization).

## Sending a request

```rust
use day_part_http::{Request, fetch};

// Blocking: call it off the UI thread.
let resp = fetch(&Request::get("https://api.example.com/data.json"))?;
if (200..300).contains(&resp.status) {
    let body: MyData = serde_json::from_slice(&resp.body)?;
}
```

`Request` is a builder: [`get`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.get), [`post`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.post), [`put`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.put), [`delete`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.delete), [`patch`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.patch) and [`head`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.head) start one, then
[`.header(name, value)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.header) (duplicates allowed), [`.bearer(token)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.bearer), [`.basic_auth(user, password)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.basic_auth),
[`.body(bytes)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.body), [`.timeout(d)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.timeout), [`.timeout_total(d)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.timeout_total), [`.allow_expensive(bool)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.allow_expensive),
[`.allow_constrained(bool)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.allow_constrained), [`.cache(policy)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.cache) and [`.priority(p)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.priority). The upload builders are under
[Uploads](#uploads). `Response { status, headers, body }` adds [`text()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Response.html#method.text) (lossy UTF-8) and a
case-insensitive [`header(name)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Response.html#method.header).

### Network policy

Both network allowances default to true. Set them to false on large or deferrable transfers.
URLSession applies the flags when selecting a route on macOS and iOS. The other built-in providers
check the available [cost and data-saving signals](network.md#cost-and-data-saving) before opening
each HTTP exchange or WebSocket. A later route change can affect an exchange already in progress.
An unknown signal permits the attempt. Explicit loopback addresses bypass the default-route check.
Allowing a request still leaves the operating system in control of connectivity.

The check outside macOS and iOS reads the signals through
[`day-part-connectivity`](network.md), which is the crate's `connectivity` feature:

```toml
day-part-http = { version = "0.*", features = ["connectivity"] }
```

The feature is off by default because that part declares a permission on two platforms:
`android.permission.ACCESS_NETWORK_STATE` on Android and `ohos.permission.GET_NETWORK_INFO` on
HarmonyOS. Without the feature the signals are unknown, so a request that sets an allowance to
false is sent like any other, and fails with `HttpError::Connect` when the network cannot carry
it. An app that leaves both allowances at true has no use for the feature.

A refusal returns `HttpError::NetworkRestricted` with a
[`NetworkRestriction`](https://docs.rs/day-part-http/latest/day_part_http/enum.NetworkRestriction.html).
A plain offline or unreachable connection remains `HttpError::Connect` when the platform supplies
no policy reason. Apple can also report that cellular access is disabled.
See Apple's [URL request cost policy](https://developer.apple.com/documentation/foundation/urlrequest/allowsexpensivenetworkaccess).

### Responses and timeouts

- **4xx and 5xx are responses.** An HTTP error status arrives as `resp.status == 404`. An
  `HttpError` is a transport failure: `BadUrl`, `Timeout`, `Dns`, `Connect`, `Tls`, `Io`,
  `NetworkRestricted`, `Cancelled`, `TooManyRedirects`, `Status` or `Unsupported` (the enum is `#[non_exhaustive]`).
- **[`timeout`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.timeout) bounds progress.** It covers connecting, waiting for the response head, and idle
  gaps in the body, so a long download that keeps moving runs to the end. The default is 30 s.
  [`timeout_total`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.timeout_total) bounds the whole request, redirects and challenges included.

The root functions are:

| Function | Shape |
|---|---|
| [`fetch(&req)`](https://docs.rs/day-part-http/latest/day_part_http/fn.fetch.html) | blocks; returns `Response` |
| [`fetch_async(req, on_done)`](https://docs.rs/day-part-http/latest/day_part_http/fn.fetch_async.html) | `on_done` runs on a background thread |
| [`fetch_future(req)`](https://docs.rs/day-part-http/latest/day_part_http/fn.fetch_future.html) | a future; dropping it cancels the request |
| [`fetch_to_file(&req, &dest)`](https://docs.rs/day-part-http/latest/day_part_http/fn.fetch_to_file.html), [`fetch_to_file_async`](https://docs.rs/day-part-http/latest/day_part_http/fn.fetch_to_file_async.html) | writes the body to `dest` as it arrives |
| [`fetch_streamed(&req, &mut sink)`](https://docs.rs/day-part-http/latest/day_part_http/fn.fetch_streamed.html) | hands the head and each chunk to a `StreamSink`, which can stop the transfer |

They share one client that keeps no cookies and no cache, so every call starts fresh.

### Async and the Setter idiom

```rust
// Await-style (docs/async.md): under day::task the continuation runs on the UI thread, so the
// readout is a plain signal write.
day::task(async move {
    match day_part_http::fetch_future(req).await {
        Ok(resp) => status.set(
            res::str::http_summary(res::str::HttpSummary {
                status: i64::from(resp.status),
                bytes: resp.body.len() as i64,
            })
            .format(),
        ),
        Err(e) => status.set(res::str::operation_failed(e.to_string()).format()),
    }
});

// Callback-style: the completion runs on the transport's thread, so hand results to the UI
// through a Setter, which hops threads itself and ignores late deliveries.
let done = status.setter();
day_part_http::fetch_async(Request::get(url), move |result| {
    if let Ok(resp) = result {
        done.set(resp.text().into_owned());
    }
});
```

The crate never calls [`day_reactive::on_main`](https://docs.rs/day-reactive/latest/day_reactive/fn.on_main.html) itself, which keeps it usable from plain `main`
programs and `cargo test`. Aborting a [`day::task`](https://docs.rs/day-app/latest/day/fn.task.html) drops its future, which cancels the request.

## The client

```rust
use day_part_http::{Client, Redirects, Request};
use std::time::Duration;

let client = Client::builder()
    .timeout_idle(Duration::from_secs(20))
    .timeout_total(Duration::from_secs(120))
    .redirects(Redirects::Follow(5))
    .user_agent("Skies/1.0")
    .on_challenge(|challenge, reply| {
        if challenge.host == "api.example.com" {
            reply.credential("day", "sunrise");
        }
    })
    .build();

day::task(async move {
    match client
        .fetch_future(Request::get("https://api.example.com/forecast"))
        .await
    {
        Ok(resp) => status.set(
            res::str::http_summary(res::str::HttpSummary {
                status: i64::from(resp.status),
                bytes: resp.body.len() as i64,
            })
            .format(),
        ),
        Err(e) => status.set(res::str::operation_failed(e.to_string()).format()),
    }
});
```

A `Client` is cheap to clone, and clones share its policy, cookie store and platform session.
Everything asynchronous has a callback form (`*_async`) and a future form (`*_future`). Callbacks
run on the thread the platform reports on, and dropping a future, a `Body` or a [`WebSocket`](https://websockets.spec.whatwg.org/)
cancels what it stands for.

| Builder option | Default |
|---|---|
| [`timeout_idle(d)`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.timeout_idle) | 30 s, for requests that set no [`timeout`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.timeout) |
| [`timeout_total(d)`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.timeout_total) | none |
| [`redirects(Redirects::Follow(n) \| Redirects::Never)`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.redirects) | `Follow(10)` |
| [`on_redirect`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.on_redirect), [`on_challenge`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.on_challenge), [`on_server_trust`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.on_server_trust) | none |
| [`trust(Trust)`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.trust), [`identity(Identity)`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.identity) | the platform's evaluation, no identity |
| [`cookies(Cookies)`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.cookies) | the platform store on Apple and the web, an in-memory jar elsewhere |
| [`cache(Cache)`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.cache) | the platform cache at 8 MiB in memory and 64 MiB on disk |
| [`header(name, value)`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.header), [`user_agent(agent)`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.user_agent) | none |
| [`max_per_host(n)`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.max_per_host) | the platform's |
| [`wait_for_connectivity(bool)`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.wait_for_connectivity) | `false` |
| [`question_timeout(d)`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.question_timeout) | two minutes |
| [`transport(t)`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.transport) | the platform's transport |

A handler receives a reply object (`RedirectReply`, `ChallengeReply`, `TrustReply`). It may answer
at once, or keep the reply and answer later from any thread while the exchange waits, up to the
question timeout. Dropping a reply unanswered takes its default.

[`client.capabilities()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Client.html#method.capabilities) (or the root [`capabilities()`](https://docs.rs/day-part-http/latest/day_part_http/fn.capabilities.html)) reports what the platform's transport
offers, and the [capability table](#capabilities) lists them per platform. An option the
platform cannot honor fails the request with `Unsupported`, so a pin or a redirect handler never
silently does nothing.

## Streaming responses

```rust
day::task(async move {
    let streaming = match client.send_future(Request::get(url)).await {
        Ok(streaming) => streaming,
        Err(e) => return status.set(res::str::operation_failed(e.to_string()).format()),
    };
    let total = streaming.expected_length();
    let mut body = streaming.into_body();
    let mut received = 0;
    while let Some(chunk) = body.next().await {
        match chunk {
            Ok(bytes) => {
                received += bytes.len() as u64;
                progress.set((received, total));
            }
            Err(e) => return status.set(res::str::operation_failed(e.to_string()).format()),
        }
    }
});
```

[`send_future`](https://docs.rs/day-part-http/latest/day_part_http/struct.Client.html#method.send_future) resolves with the head: [`status()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Streaming.html#method.status), [`headers()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Streaming.html#method.headers), [`header(name)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Streaming.html#method.header), the final [`url()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Streaming.html#method.url)
and [`expected_length()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Streaming.html#method.expected_length). The body is then pulled chunk by chunk as the platform delivers it:

- **Backpressure.** A body holds at most four chunks, queued or granted, before it stops asking
  the transport for more, so a slow reader slows the socket. [`pause()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Body.html#method.pause) and [`resume()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Body.html#method.resume) stop and
  restart the flow explicitly.
- **Other ways to read.** [`next_blocking()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Body.html#method.next_blocking) waits on the calling thread, [`read_async(callback)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Body.html#method.read_async)
  delivers each chunk to a callback that returns whether it wants the next, and
  [`streaming.collect_future()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Streaming.html#method.collect_future) gathers the whole body into a `Response`.
- **Cancellation.** Dropping the `Body` cancels the transfer. [`body.in_flight()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Body.html#method.in_flight) returns an
  `InFlight` handle that cancels it from anywhere, which is what [day-part-downloads](downloads.md)
  keeps for each download.
- **Progress.** [`received()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Body.html#method.received) counts bytes so far, and [`metrics()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Body.html#method.metrics) reports the finished transfer.

## Uploads

| Builder | Body |
|---|---|
| [`.body(bytes)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.body) | bytes in memory |
| [`.body_file(path)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.body_file) | a file, read as it is sent |
| [`.body_stream(reader, len)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.body_stream) | any `Read + Send`, with its length when known |
| [`.form(Form)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.form) | `multipart/form-data`, with text fields, in-memory files and files on disk |

```rust
use day_part_http::{Form, Request};

let form = Form::new()
    .text("title", "Sunrise")
    .file("photo", &photo_path, "image/jpeg");
let progress = sent.setter();
let request = Request::post(url, Vec::new())
    .form(form)
    .upload_progress(move |bytes, total| progress.set((bytes, total)));
```

[`upload_progress`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.upload_progress) reports bytes sent and the total where the length is known. A stream of
unknown length goes out with chunked transfer encoding. Where the platform cannot send a body
from a reader (`upload_streaming` is false: [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") and the web), file and stream bodies are
read into memory first.

## Redirects

The client follows redirects itself on every platform that hands redirect responses back
(`manual_redirects`), so the rules are the same everywhere:

- A `303` turns any method but `HEAD` into `GET`, and a `301` or `302` turns a `POST` into a `GET`,
  dropping the body.
- `Authorization`, `Proxy-Authorization` and `Cookie` headers set on the request are dropped when a
  redirect leaves the origin. Cookies from the client's store are chosen again for the new URL.
- `Redirects::Follow(n)` fails with `TooManyRedirects` after `n` hops; `Redirects::Never`
  delivers the redirect response itself.

```rust
let client = Client::builder()
    .on_redirect(|hop, reply| {
        if hop.to.starts_with("https://") {
            reply.follow();
        } else {
            reply.stop();
        }
    })
    .build();
```

`Hop` carries the `status`, `from` and `to` URLs, the `method` the next request uses, and how many
redirects were `followed` before it. [`stop()`](https://docs.rs/day-part-http/latest/day_part_http/struct.RedirectReply.html#method.stop) makes the redirect response the response, and
[`cancel()`](https://docs.rs/day-part-http/latest/day_part_http/struct.RedirectReply.html#method.cancel) fails the request with `Cancelled`. [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") and the web follow redirects inside the
platform, so there [`on_redirect`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.on_redirect) fails requests with `Unsupported`, while `Redirects::Follow` and
`Redirects::Never` still apply to what the platform returns.

## Authentication

A `401` or `407` without a handler is delivered as the response. With [`on_challenge`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.on_challenge), the client
parses the `WWW-Authenticate` (or `Proxy-Authenticate`) header, asks the handler, and retries:

- [`reply.credential(user, password)`](https://docs.rs/day-part-http/latest/day_part_http/struct.ChallengeReply.html#method.credential) answers Basic or Digest (MD5 or SHA-256, `qop=auth`), and
  the client writes whichever the server offered, preferring Digest.
- [`reply.bearer(token)`](https://docs.rs/day-part-http/latest/day_part_http/struct.ChallengeReply.html#method.bearer) sends `Authorization: Bearer`.
- [`reply.default_handling()`](https://docs.rs/day-part-http/latest/day_part_http/struct.ChallengeReply.html#method.default_handling) delivers the challenge response; [`reply.cancel()`](https://docs.rs/day-part-http/latest/day_part_http/struct.ChallengeReply.html#method.cancel) fails the request.

`Challenge` names the `url`, `host`, `port`, `realm`, `scheme`, whether a `proxy` asked, and the
`previous_failures` for this request. After three refused answers the `401` is delivered.
Credentials that succeed are reused for later requests to the same origin and realm without
asking again.

URLSession raises Basic, Digest, NTLM and Negotiate challenges itself (`auth_questions`,
`native_auth_schemes`), and the client routes them to the same handler, so NTLM and Negotiate
work on Apple. [`Request::basic_auth`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.basic_auth) and [`Request::bearer`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.bearer) set the header up front with no
challenge round trip.

## Server trust and client certificates

```rust
use day_part_http::{Client, Identity, Trust};

let client = Client::builder()
    .trust(Trust::system().pin("api.example.com", "sha256/Y9mvm0exBk1JoQ57f9Vm28jKo5lFm/woKcVxrYxu80o="))
    .identity(Identity::pkcs12(p12_bytes, "password"))
    .on_server_trust(|trust, reply| {
        if trust.system_trusted {
            reply.default_handling();
        } else {
            reply.reject();
        }
    })
    .build();
```

- **Pins.** A pin is the SHA-256 of a certificate's public key, written `sha256/<base64>`. A host
  (or `*.example.com`) with pins must present a chain holding one of them, on top of the
  platform's own evaluation; several pins for one host accept any, which is how a key rotation
  ships. [`ServerTrust::pins()`](https://docs.rs/day-part-http/latest/day_part_http/struct.ServerTrust.html#method.pins) prints the pins of a chain the platform reported. Pins need the
  platform to report the chain (`server_trust`). Where it cannot, a pinned request fails with
  `Unsupported` rather than connecting unpinned, and so does a WebSocket to a pinned host.
- **Trust decisions.** [`on_server_trust`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.on_server_trust) sees the host, the DER chain, the platform's verdict
  and its error. [`accept()`](https://docs.rs/day-part-http/latest/day_part_http/struct.TrustReply.html#method.accept) trusts a server the platform refused (a self-signed development
  server), [`reject()`](https://docs.rs/day-part-http/latest/day_part_http/struct.TrustReply.html#method.reject) fails with `Tls`, and [`default_handling()`](https://docs.rs/day-part-http/latest/day_part_http/struct.TrustReply.html#method.default_handling) keeps the verdict.
- **Client certificates.** [`Identity::pkcs12(der, password)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Identity.html#method.pkcs12) is presented when a server asks for
  one, where `client_identity` is true.

## Cookies

`Cookies` chooses where a client keeps them:

| Variant | Store |
|---|---|
| `Cookies::Platform` | `HTTPCookieStorage` on Apple and the browser's jar on the web; an in-memory jar where the platform offers none to share |
| [`Cookies::jar()`](https://docs.rs/day-part-http/latest/day_part_http/enum.Cookies.html#method.jar) | an in-memory jar the client reads and writes |
| [`Cookies::jar_at(file)`](https://docs.rs/day-part-http/latest/day_part_http/enum.Cookies.html#method.jar_at) | the same jar, saved to `file`, so cookies with an expiry survive a relaunch |
| `Cookies::Off` | none sent, none kept |

The jar follows RFC 6265: domain and path matching, `Secure`, `HttpOnly`, `Max-Age` and
`Expires`, and the public suffix list, which keeps a site from setting a cookie for
a whole registry such as `co.uk`. Cookies set on a redirect response apply to the next hop.
[`client.cookies()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Client.html#method.cookies) lists the store and [`client.clear_cookies()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Client.html#method.clear_cookies) empties it. A `CookieJar` also
works on its own, through [`store(url, set_cookie_values)`](https://docs.rs/day-part-http/latest/day_part_http/struct.CookieJar.html#method.store) and [`header(url)`](https://docs.rs/day-part-http/latest/day_part_http/struct.CookieJar.html#method.header).

## Caching

[`Cache::platform()`](https://docs.rs/day-part-http/latest/day_part_http/enum.Cache.html#method.platform) (the default) or `Cache::Platform { memory, disk }` uses the platform's HTTP
cache where it has one (`platform_cache`), and `Cache::Off` disables it. A request chooses how to
use it with [`Request::cache`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.cache):

| `CachePolicy` | Behavior |
|---|---|
| `Default` | the response's own cache headers decide |
| `Reload` | always from the network |
| `PreferCache` | cached data when present, however old |

`Metrics::from_cache` says whether a response came from the cache, and [`client.clear_cache()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Client.html#method.clear_cache)
empties it. The root functions use no cache.

## Metrics

[`body.metrics()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Body.html#method.metrics) reports the finished transfer where the platform measures it (`metrics`): DNS,
connect, TLS, time to first byte and total durations, the protocol (`http/1.1`, `h2`, `h3`),
whether the connection was reused, the remote address, the TLS version, whether the response came
from the cache, bytes sent and received, and the redirects followed. A field the platform does not
report is `None`.

## WebSockets

```rust
use day_part_http::{Message, Request};

day::task(async move {
    let request = Request::get("wss://chat.example.com/socket").protocols(["chat"]);
    let mut socket = match client.websocket_future(request).await {
        Ok(socket) => socket,
        Err(e) => return state.set(res::str::operation_failed(e.to_string()).format()),
    };
    socket
        .sender()
        .send_async(Message::Text("hello".into()), |_| {});
    while let Some(message) = socket.next().await {
        match message {
            Ok(Message::Text(text)) => last.set(text),
            Ok(Message::Binary(_)) => {}
            Ok(Message::Close { code, reason }) => state.set(
                res::str::connection_closed(res::str::ConnectionClosed {
                    code: i64::from(code),
                    reason,
                })
                .format(),
            ),
            Err(e) => return state.set(res::str::operation_failed(e.to_string()).format()),
        }
    }
});
```

[`websocket_future`](https://docs.rs/day-part-http/latest/day_part_http/struct.Client.html#method.websocket_future) resolves once the handshake completes, and [`socket.protocol()`](https://docs.rs/day-part-http/latest/day_part_http/struct.WebSocket.html#method.protocol) names the
subprotocol the server chose. [`socket.sender()`](https://docs.rs/day-part-http/latest/day_part_http/struct.WebSocket.html#method.sender) returns a `WsSender` that any thread may keep, with
[`send_async`](https://docs.rs/day-part-http/latest/day_part_http/struct.WsSender.html#method.send_async)/[`send_future`](https://docs.rs/day-part-http/latest/day_part_http/struct.WsSender.html#method.send_future), `ping_async`/`ping_future` where `websocket_ping` is true, and
[`close(code, reason)`](https://docs.rs/day-part-http/latest/day_part_http/struct.WsSender.html#method.close). Messages arrive in order through [`next()`](https://docs.rs/day-part-http/latest/day_part_http/struct.WebSocket.html#method.next) or [`read_async`](https://docs.rs/day-part-http/latest/day_part_http/struct.WebSocket.html#method.read_async), with the same
four-message backpressure window as a body. The last message is `Close`. The handshake carries the
client's headers and cookies where `websocket_headers` is true. Dropping the [`WebSocket`](https://websockets.spec.whatwg.org/) closes it.

## Capabilities

| Capability | [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit"), [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | [Linux](https://daybrite.dev/docs/reference/platforms "toolkit:linux-gtk,linux-qt") | [Windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | [Web](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") |
|---|---|---|---|---|---|---|
| `streaming` | yes | yes | yes | yes | yes | yes |
| `upload_streaming` | yes | yes | yes | yes | no | no |
| `upload_progress` | yes | yes | yes | yes | yes | no |
| `manual_redirects` | yes | yes | yes | yes | no | no |
| `auth_questions` | yes | no | no | no | no | no |
| `native_auth_schemes` | yes | no | no | no | no | no |
| `server_trust` | yes | yes | no | no | no | no |
| `client_identity` | yes | yes | [libcurl](https://curl.se/libcurl/) 7.71.0 and later | yes | no | no |
| `platform_cookies` | yes | no | no | no | no | yes |
| `platform_cache` | yes | yes | no | no | yes | yes |
| `metrics` | yes | yes | yes | yes | no | no |
| `websockets` | yes | yes | [libcurl](https://curl.se/libcurl/) 8.11.0 and later, built with `ws` | yes | yes | yes |
| `websocket_ping` | yes | no | no | no | no | no |
| `websocket_headers` | yes | yes | with `websockets` | yes | yes | no |
| `wait_for_connectivity` | yes | no | no | no | no | no |

The client supplies what a transport lacks where it can: redirects, challenge answers, the cookie
jar and total-time limits run in Rust on every platform. Server trust questions and client
certificates need the stack's own TLS handshake, so they follow the table. On [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") the
Network Kit delivers a body as fast as it arrives, with no way to hold it back, so unread chunks
queue in the client.

## Transports

Each platform implements the crate's `Transport` trait, which performs one exchange at a time and
reports it as events: the head, body chunks, upload progress, trust or authentication questions,
metrics, then the end or a failure. The client asks for body chunks with `demand`, answers
questions with `answer`, and stops an exchange with [`cancel`](https://docs.rs/day-part-http/latest/day_part_http/transport/trait.Transfer.html#tymethod.cancel).

| Platform | Transport |
|---|---|
| [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit"), [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | one [`URLSession`](https://developer.apple.com/documentation/foundation/urlsession) per client with a delegate (`src/apple.rs`): the delegate declines redirects so the client decides, raises challenges and server trust as questions, suspends a task while its body has no demand, and sends file and stream uploads from the file or a bound stream pair |
| [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | OkHttp through a Java bridge arm (`src/bridge.rs`), with redirects and cookies left to the client; a reader pool reads each body only as far as demand allows, and an [`X509ExtendedTrustManager`](https://developer.android.com/reference/javax/net/ssl/X509ExtendedTrustManager) raises server trust questions |
| [Linux](https://daybrite.dev/docs/reference/platforms "toolkit:linux-gtk,linux-qt") | the system's [libcurl](https://curl.se/libcurl/), opened with `dlopen` at run time (`libcurl.so.4`, then `libcurl-gnutls.so.4`) (`src/linux.rs`): one driver thread runs a multi handle, pauses a transfer's writes when demand runs out, and opens WebSockets in [libcurl](https://curl.se/libcurl/)'s connect-only mode |
| [Windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | [WinHTTP](https://learn.microsoft.com/en-us/windows/win32/winhttp/about-winhttp) in asynchronous mode (`src/windows.rs`): automatic proxy detection, redirects and cookies turned off in [WinHTTP](https://learn.microsoft.com/en-us/windows/win32/winhttp/about-winhttp) so the client handles them, reads issued only against demand, uploads written as the body is read, and WebSockets through [`WinHttpWebSocket*`](https://learn.microsoft.com/en-us/windows/win32/api/winhttp/nf-winhttp-winhttpwebsocketcompleteupgrade) |
| [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | the Network Kit ([`@ohos.net.http`](https://github.com/openharmony/docs/blob/master/en/application-dev/reference/apis-network-kit/js-apis-http.md) `requestInStream`, [`@ohos.net.webSocket`](https://github.com/openharmony/docs/blob/master/en/application-dev/reference/apis-network-kit/js-apis-webSocket.md)) through an ArkTS bridge arm |
| [Web](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") | `fetch` with a `ReadableStream` reader that pulls under demand, an `AbortController` for cancellation and the idle bound, and the browser's [`WebSocket`](https://websockets.spec.whatwg.org/), through a JavaScript bridge arm |

[Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material"), [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") and the web share one Rust transport, `src/bridged.rs`, over the bridge's
stream tier ([docs/bridge](bridge.md) "Streams"). Each exchange is one `Emit<Vec<u8>>` stream
of frames, and every frame starts with a tag byte and the stream's token, big-endian:

| Tag | Frame | Fields |
|---|---|---|
| 1 | head | status, final URL, header block, expected length (−1 when unknown) |
| 2 | chunk | body bytes |
| 3 | sent | bytes sent, total |
| 4 | question | question id, kind, host, platform verdict, error, DER chain |
| 5 | metrics | durations in microseconds, protocol, reuse, remote address, TLS version, cache flag, byte counts |
| 6 | end | |
| 7 | failed | sentinel, message |
| 8 | need body | bytes wanted for a streamed upload |
| 16–20 | WebSocket open, text, binary, closed, failed | protocol; message; bytes; code and reason; sentinel and message |

Strings are a 32-bit length and UTF-8, and a header block is `name\nvalue\n` repeated. The
sentinels are −1 timeout, −2 DNS, −3 TLS, −4 connect, −5 I/O, −6 bad URL and −7 cancelled. Plain
calls go the other way: `demand_native`, `answer_native`, `body_native` (an empty chunk ends an
upload), `exchange_cancel_native`, `ws_send_native` and `ws_close_native`.

[`ClientBuilder::transport`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.transport) swaps in any other `Transport`: a scripted double in a unit test, or an
app's own stack.

[`tier()`](https://docs.rs/day-part-http/latest/day_part_http/fn.tier.html) reports `NativeStack` wherever a transport is present. It reports `Unavailable` on [Linux](https://daybrite.dev/docs/reference/platforms "toolkit:linux-gtk,linux-qt")
when no [libcurl](https://curl.se/libcurl/) loads, on a [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") build made with bare cargo instead of `day build` (which
stages the ArkTS arm), and on any other target; there every call fails with `Unsupported`.

## Threads and blocking calls

[`fetch`](https://docs.rs/day-part-http/latest/day_part_http/fn.fetch.html), [`fetch_to_file`](https://docs.rs/day-part-http/latest/day_part_http/fn.fetch_to_file.html), [`fetch_streamed`](https://docs.rs/day-part-http/latest/day_part_http/fn.fetch_streamed.html) and [`Body::next_blocking`](https://docs.rs/day-part-http/latest/day_part_http/struct.Body.html#method.next_blocking) wait on the calling thread,
so keep them off the UI thread. Callbacks and wakeups come from the transport's own thread:
URLSession's delegate queue, OkHttp's reader pool, the [libcurl](https://curl.se/libcurl/) driver thread, [WinHTTP](https://learn.microsoft.com/en-us/windows/win32/winhttp/about-winhttp)'s callback
threads, the [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") JS thread, or the browser's only thread. The one thread the crate starts
for a request is the writer that feeds a streamed upload into URLSession's bound stream pair.

Two platforms restrict the blocking calls:

- **The [web](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom")** has one thread, and waiting there would starve the event loop the answer needs
  ([docs/web](web.md)), so the blocking calls return `Unsupported` and the `*_async` and
  `*_future` forms work in full. CORS governs cross-origin requests and which response headers
  are visible, and the browser controls headers such as `Host`, `Cookie` and `Origin`.
- **[HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui")** runs the arm on the JS thread, which is Day's UI thread there. The blocking calls
  return `Unsupported` when called on that thread and work from any other.

## Error mapping

| `HttpError` | Apple (`NSURLErrorDomain`) | [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") (OkHttp) | [Linux](https://daybrite.dev/docs/reference/platforms "toolkit:linux-gtk,linux-qt") (`CURLE_*`) | [Windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") (`ERROR_WINHTTP_*`) | [Web](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") |
|---|---|---|---|---|---|
| `Timeout` | −1001 | `SocketTimeoutException` | `OPERATION_TIMEDOUT` | 12002 | the idle timer's abort |
| `Dns` | −1003, −1006 | `UnknownHostException` | `COULDNT_RESOLVE_HOST`, `COULDNT_RESOLVE_PROXY` | 12007 | |
| `Connect` | −1004, −1009 | `ConnectException` | `COULDNT_CONNECT` | 12029, 12030 | |
| `Tls(msg)` | −1200 to −1206 | `SSLException` | the certificate and handshake codes | 12157, 12175 and the other secure failures | |
| `BadUrl` | −1000, −1002 | a URL OkHttp rejects | `URL_MALFORMAT` | 12005, 12006 | `new URL` rejects it |
| `Cancelled` | −999 | a cancelled call | an aborted transfer | 12017 | an `AbortError` from cancellation |
| `Io(msg)` | anything else | anything else | anything else | anything else | anything else |

Browsers report DNS, connection, TLS and CORS failures as one `TypeError` without detail, so on
the web every network failure is `Io` with the browser's message.

## App Transport Security and [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") cleartext

Both mobile platforms restrict plain `http://`, and the platform stack enforces the app's policy:

- **App Transport Security** (Apple) refuses non-HTTPS URLs unless the app's `Info.plist` carries
  an exception. Requests to IP addresses such as `http://127.0.0.1:…` are exempt, so the
  showcase's local test server needs no plist change. For a real cleartext host, add a scoped
  `NSExceptionDomains` entry rather than `NSAllowsArbitraryLoads`.
- **[Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") cleartext** is blocked app-wide since targetSdk 28, loopback included. The scaffold
  ships a `network_security_config.xml` that permits cleartext to `127.0.0.1` only, and a real
  exception belongs in the same file.

## Testing

`day_part_http::testing::Server` is a local HTTP/1.1 and WebSocket server for tests and
demonstrations, on every target but the web. It binds a loopback port and answers each
connection on its own thread:

```rust
use day_part_http::{Request, fetch, testing::Server};

#[test]
fn follows_a_redirect_chain() {
    let server = Server::start().expect("test server");
    let resp = fetch(&Request::get(server.url("/redirect/3"))).expect("fetch");
    assert_eq!(resp.text(), "redirected");
}
```

Its routes cover the whole client: redirect chains, Basic, Digest and Bearer challenges, cookies
set and deleted across redirects, `max-age` responses that count real hits, drip-fed chunked
bodies, deterministic bytes with `Range`, `If-Range` and a rate limit, SHA-256 digests of those
bytes, an upload digest, and a WebSocket echo. The module's documentation lists each route. The
showcase's Network & HTTP page runs one inside the app on the platforms that allow a listening
socket.

## [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") networking

The [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") transport uses OkHttp and follows the system proxy, VPN routing, network security
configuration, and platform trust manager. Its dependencies and `INTERNET` permission are
contributed by the crate; the app does not need to add Gradle dependencies manually.

## Platform limits

- Redirect approval, server trust questions and client certificates on HarmonyOS and the web,
  whose platform APIs follow redirects and evaluate trust without asking.
- Server trust questions on [Linux](https://daybrite.dev/docs/reference/platforms "toolkit:linux-gtk,linux-qt") and [Windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui").
- Uploads the OS runs while the app is away. Downloads have that tier in
  [day-part-downloads](downloads.md).

## Extension integration

This is a headless part: `cfg(target_os)` backends behind one `mod imp`, per-target dependencies,
and bridge arms in Java, ArkTS and JavaScript declared beside the Rust that reads their frames.
Its [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") arm contributes `android.permission.INTERNET` and the OkHttp coordinate through
`[package.metadata.day.android]`. [day-part-downloads](downloads.md) builds on its client without platform code of its own for the
in-app tier.

## Conditional requests for application-owned data

`CacheValidators { etag, last_modified }` stores opaque origin validators beside an
application's representation (for example, parsed RSS articles in SQLite).
[`Request::get`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.get)`(url)`[`.conditional`](https://docs.rs/day-part-http/latest/day_part_http/struct.Request.html#method.conditional)`(&validators)` sets `If-None-Match` and
`If-Modified-Since`, replacing existing copies case-insensitively. The origin gives ETags
precedence. The helper also supports HEAD; it leaves mutating requests alone, rejects control
characters and oversized values, and preserves weak ETags and quotes.

After successfully parsing and storing a new 2xx representation, persist
[`validators.updated(&response)`](https://docs.rs/day-part-http/latest/day_part_http/struct.CacheValidators.html#method.updated) in the same transaction. Missing validators on a new 2xx clear
old ones. A 304 has no replacement body: keep the stored representation and merge any updated
validators. Error responses leave validators unchanged. The helper does not synthesize a 200
or cache bodies; use it with `Cache::Off` when the application owns the cache. An explicit
refresh revalidates immediately rather than being satisfied from a fresh platform cache.

[`Client::fetch_limited_future(request, max_bytes)`](https://docs.rs/day-part-http/latest/day_part_http/struct.Client.html#method.fetch_limited_future) and its stateless root counterpart collect
at most the specified number of delivered body bytes. They reject an oversized advertised
length before collecting, and check each chunk even when the length is absent or incorrect.
HEAD, 204 and 304 can advertise a representation length without carrying it; those lengths do
not trigger rejection. Exceeding the bound returns `HttpError::BodyTooLarge { limit }` and
drops/cancels the exchange. Dropping the future also cancels. This limits the Rust collector,
not every buffer inside an OS transport or an already delivered chunk.

Both helpers live above the transport and work identically with URLSession, OkHttp, [WinHTTP](https://learn.microsoft.com/en-us/windows/win32/winhttp/about-winhttp),
[libcurl](https://curl.se/libcurl/), [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") Network Kit and browser fetch. Web requests remain subject to CORS:
publishers must allow conditional request headers and expose ETag/Last-Modified as needed.
Reuse a `Client` for connection pooling; the root helpers already share one stateless client.


[`Client::fetch_limited_with_progress_future`](https://docs.rs/day-part-http/latest/day_part_http/struct.Client.html#method.fetch_limited_with_progress_future) (also available at the crate root) adds a
`FnMut(received_bytes, Option<total_bytes>)` observer to the bounded collector. It runs on the
future's polling thread, so a UI-polled future can safely update UI-owned signals. Calls occur
at connection start `(0, None)`, after headers, and after each consumed body chunk. A missing,
zero, bodyless, or content-encoded representation length reports `None`; compressed wire
length must not be compared with decoded delivered bytes. A body exceeding its advertised
length also reverts to unknown. Consumers should throttle rendering; the HTTP collector does
not delay delivery. Cancellation, errors and byte limits retain the same behavior on every
backend. `bounded_progress_distinguishes_known_unknown_and_encoded_bodies` covers accounting.

## Runtime sessions, interception and statistics

Choose a transport provider, simulate responses, and inspect payload statistics within an
isolated HTTP session. The API excerpts below are not complete apps; their URLs, response data,
and console output are synthetic fixtures. Follow the [HTTP setup](#add-to-your-app) instructions
before using the examples.

### Sessions and runtime providers

[`Session`](https://docs.rs/day-part-http/latest/day_part_http/struct.Session.html) owns provider selection, optional interception, and payload statistics. Clones share
that scope. Attach the session through the client builder’s [`session`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.session) method. A new
session starts with the native provider and no interception; it is isolated from global settings.
Clients without an explicit session, including the crate-root `fetch_*` functions, follow
[`Session::global()`](https://docs.rs/day-part-http/latest/day_part_http/struct.Session.html#method.global). Changes apply to subsequent logical requests and WebSocket connections,
even on clients created before the change. Active operations retain their selected provider.

```rust
use day_part_http::{Client, Provider, Session};
let session = Session::new();
let _client = Client::builder().session(session.clone()).build();
session.set_provider(Provider::Native);
// A custom factory receives each client's TransportConfig and returns Arc<dyn Transport>:
// session.set_provider(Provider::custom(|config| Arc::new(MyTransport::new(config))));
// Session::global().set_provider(...) changes the default for ordinary app clients.
```

An explicit [`ClientBuilder::transport`](https://docs.rs/day-part-http/latest/day_part_http/struct.ClientBuilder.html#method.transport) remains a fixed transport and bypasses provider
selection/interception. Its traffic still contributes to global statistics.

#### Optional reqwest provider

Enable `day-part-http`'s **`reqwest` feature** (off by default), then select
[`Session::set_provider`](https://docs.rs/day-part-http/latest/day_part_http/struct.Session.html#method.set_provider) with [`Provider::Reqwest`](https://docs.rs/day-part-http/latest/day_part_http/enum.Provider.html). It uses reqwest for HTTP, tokio-tungstenite for
WebSockets, a shared two-worker Tokio runtime, and rustls with WebPKI roots. The native stack
remains the default even when the feature is compiled. The provider is available on native
[macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit"), [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit"), [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material"), [Windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui"), desktop [Linux](https://daybrite.dev/docs/reference/platforms "toolkit:linux-gtk,linux-qt"), and [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui"); its dependencies and enum variant
are excluded on wasm, which retains the native provider and the portable simulator.

It supports streaming, upload progress, cancellation, redirects, portable cookie jars, and
HTTP authentication handled by [`Client`](https://docs.rs/day-part-http/latest/day_part_http/struct.Client.html). It does **not** claim native PAC/VPN policy parity,
platform caches/cookie stores, native authentication schemes, client identities or custom
server-trust callbacks. Pins and client identities fail with `Unsupported` rather than being
silently ignored. Inspect [`Client::capabilities`](https://docs.rs/day-part-http/latest/day_part_http/struct.Client.html#method.capabilities) after changing providers. Cached connections
are retained per client/provider generation; existing transfers finish on the previous provider.

### Programmatic interception

Handlers receive the real prepared request, after headers and portable cookies have been
applied. Responses then pass through the ordinary redirect/authentication, streaming, size-limit,
parsing, and application logic. The simulator returns prepared responses directly to the client
on native targets and in browsers.

```rust
use day_part_http::{
    Client, Session,
    simulation::{Reply, Simulation},
};
let simulation = Simulation::new();
simulation.route("GET", "https://api.example/items", |request| {
    assert_eq!(request.method, "GET");
    Ok(Reply::new(200, br#"{"items":[]}"#.to_vec()).header("Content-Type", "application/json"))
});
let session = Session::new();
session.set_simulation(Some(simulation.clone()));
let _client = Client::builder().session(session.clone()).build();
// session.set_simulation(None); // subsequent requests use the selected real provider
```

[`Simulation::handle`](https://docs.rs/day-part-http/latest/day_part_http/simulation/struct.Simulation.html#method.handle) supports arbitrary method/URL predicates, including parsed origin,
path and query matching. The first matching registration wins. Handlers may retain synchronized
state to implement pagination, ETags/304, authentication, or response sequences. They run
synchronously outside internal locks: keep them short and express waiting through [`Reply::delay`](https://docs.rs/day-part-http/latest/day_part_http/simulation/struct.Reply.html#structfield.delay)
or conditions. Request bodies remain available through [`transport::PreparedBody`](https://docs.rs/day-part-http/latest/day_part_http/transport/enum.PreparedBody.html); one-shot
stream bodies can be taken once. [`Reply::chunks`](https://docs.rs/day-part-http/latest/day_part_http/simulation/struct.Reply.html#structfield.chunks) defines streaming boundaries and
[`fail_after_chunks`](https://docs.rs/day-part-http/latest/day_part_http/simulation/struct.Reply.html#structfield.fail_after_chunks) injects a mid-response failure.

**Unmatched requests fail by default.** [`Simulation::set_strict(false)`](https://docs.rs/day-part-http/latest/day_part_http/simulation/struct.Simulation.html#method.set_strict) explicitly permits unmatched initial
requests to use the real provider. Once a request selects simulation, its redirects remain in
that simulator; an unmatched redirect fails rather than unexpectedly escaping to the internet.
[`Simulation::requests()`](https://docs.rs/day-part-http/latest/day_part_http/simulation/struct.Simulation.html#method.requests) retains the latest 256 method/URL/ordinal/fault decisions, and [`Simulation::request_count()`](https://docs.rs/day-part-http/latest/day_part_http/simulation/struct.Simulation.html#method.request_count)
counts requests per method/URL. Bodies and authorization headers are not retained automatically.

For WebSockets, [`Simulation::websocket_echo(url)`](https://docs.rs/day-part-http/latest/day_part_http/simulation/struct.Simulation.html#method.websocket_echo) installs an echo handler; [`Simulation::websocket(predicate, handler)`](https://docs.rs/day-part-http/latest/day_part_http/simulation/struct.Simulation.html#method.websocket)
can transform or reject messages. Delivery respects reader demand, pause/offline settings and
bandwidth limits. The pending message queue is bounded. Real provider sockets and simulated
sockets use the same client WebSocket connection methods, [`WebSocket`](https://docs.rs/day-part-http/latest/day_part_http/struct.WebSocket.html), and [`WsSender`](https://docs.rs/day-part-http/latest/day_part_http/struct.WsSender.html) APIs.

#### Deterministic adverse conditions

```rust
use day_part_http::simulation::{Conditions, Simulation};
use std::time::Duration;
let simulation = Simulation::new();
simulation.set_conditions(Conditions {
    latency: Duration::from_millis(200),
    bytes_per_second: Some(64 * 1024),
    failure_rate: 0.15,
    seed: 42,
    paused: false,
    offline: false,
});
```

Conditions apply to **simulated traffic**. HTTP upload size contributes to the initial delay;
response chunks are paced per transfer. Pausing suspends delivery, not timeout clocks. Offline
mode and injected failures produce transport errors. A response can separately prescribe delay
or fail after a specific chunk for an exact scenario. These are application-visible effects,
not TCP packet loss, shared radio bandwidth, or OS background-process suspension.

Failure decisions use the seed plus method, URL and occurrence number, so unrelated URLs do not
consume each other's random sequence. Concurrent identical requests still need explicit distinct
identities or a prescribed response sequence when their ordering matters. Replaying a seed does
not make thread scheduling deterministic.

[`Simulation::with_clock`](https://docs.rs/day-part-http/latest/day_part_http/simulation/struct.Simulation.html#method.with_clock) accepts an advanceable scheduler such as [`ManualClock`](https://docs.rs/day-part-http/latest/day_part_http/simulation/struct.ManualClock.html).
[`ManualClock::advance`](https://docs.rs/day-part-http/latest/day_part_http/simulation/struct.ManualClock.html#method.advance) runs due network events without sleeping; simulated idle and total
HTTP timeouts use that clock. Real providers and application timers retain their own clocks.
Use isolated sessions for parallel tests; install a global simulation before app startup only
when intentionally controlling an entire test process. Dayscripts can drive app controls or
select an app-owned startup scenario, as Showcase and News demonstrate.

### Statistics

```rust
use day_part_http::{Session, Statistics};
let session = Session::new();
let total = session.statistics();
println!(
    "{} bytes, {:.1} B/s down, {:.1} B/s up",
    total.total_bytes(),
    total.download_bytes_per_second(),
    total.upload_bytes_per_second()
);
for transfer in session.transfers() {
    println!(
        "{} {}: {:?}",
        transfer.id, transfer.url, transfer.statistics
    );
}
let _app_total = Statistics::global(); // includes all sessions and explicit transports
```

> **Scope:** only operations passing through `day-part-http` are counted. These are not
> system-wide network counters: WebViews, media players, maps, reqwest clients created outside
> this provider, and other frameworks' networking are excluded.

Counters include started/active/completed/failed exchanges, upload/download payload bytes and
separate simulated byte totals. Session/global averages divide bytes by elapsed scope time,
including idle time; transfer averages use that exchange's lifetime. For a live chart, subtract
successive snapshots and divide by their elapsed-time difference. Showcase displays four animated
series (real/simulated × upload/download) with a bounded 30-second history.

An HTTP transfer is one exchange (redirect hops and authentication retries are separate); a
WebSocket transfer is one socket lifetime. These are **not physical TCP connection counts**:
pooling and HTTP multiplexing belong to the provider. Existing [`Metrics`](https://docs.rs/day-part-http/latest/day_part_http/struct.Metrics.html) exposes provider facts
such as connection reuse when available. Payload counters exclude protocol overhead; upload
observations use provider payload-progress events and are not proof of remote receipt. Providers
without upload progress (browser fetch) count a known request body when response headers arrive;
partial uploads that fail before a response cannot be measured on those providers. Records retain at most 256 transfers per scope; lifetime aggregate counters survive history eviction.
Statistics never retain response bodies. Avoid credentials in URLs, which appear in history.

## Platform guidance

- [Android: network operations](https://developer.android.com/develop/connectivity/network-ops)
- [Apple: URL loading system](https://developer.apple.com/documentation/foundation/url-loading-system)
