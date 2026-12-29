# Request tracing

The web server can send traces of its own work to an
[OpenTelemetry](https://opentelemetry.io) collector that you run, so you can see
where a slow request spends its time.

**This is not usage telemetry.** Tracing is off until you set an endpoint, sends
data only to that endpoint, and never to the Wealthfolio project. The desktop
and mobile apps can't send traces.

## Turn it on

Set the endpoint of any backend that accepts OTLP over HTTP. For example, to try
it with Jaeger:

```bash
docker run --rm -p 16686:16686 -p 4318:4318 jaegertracing/jaeger:latest
OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4318 wealthfolio-server
```

Use the app, then open <http://localhost:16686> and choose the
`wealthfolio-server` service. The server logs whether trace export is on when it
starts.

| Variable                                                | Effect                                                                     |
| ------------------------------------------------------- | -------------------------------------------------------------------------- |
| `OTEL_EXPORTER_OTLP_ENDPOINT`                           | Turns tracing on. Traces go to `<endpoint>/v1/traces`                      |
| `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT`                    | The same, with the full URL                                                |
| `OTEL_EXPORTER_OTLP_HEADERS`                            | Headers for the collector, such as `authorization=...`                     |
| `OTEL_EXPORTER_OTLP_TIMEOUT`                            | Longest wait for the collector to answer, in ms (default 10000)            |
| `OTEL_SERVICE_NAME`, `OTEL_RESOURCE_ATTRIBUTES`         | Describe this server. The default name is `wealthfolio-server`             |
| `OTEL_TRACES_SAMPLER`, `OTEL_TRACES_SAMPLER_ARG`        | Keep only some traces, for example `parentbased_traceidratio` and `0.1`    |
| `OTEL_BSP_MAX_QUEUE_SIZE`, `OTEL_BSP_SCHEDULE_DELAY`    | Spans waiting to be sent (default 2048), and the delay between sends in ms |
| `OTEL_SDK_DISABLED=true` or `OTEL_TRACES_EXPORTER=none` | Turn tracing off without removing the endpoint                             |

Only the `http/protobuf` protocol is supported, usually on port 4318. With
another protocol or an invalid endpoint the server logs a warning and runs
without tracing. Redirects are not followed, so set the collector's final
address.

## What a trace contains

- One span per API request: method, route template such as
  `/api/v1/accounts/{id}`, and status. Health checks are left out. A request
  with a W3C `traceparent` header joins the caller's trace.
- The main steps behind holdings and allocations, and portfolio update jobs.
- `db.pool.wait` when no database connection was free, `db.write` for a write
  including its time in the queue, and one span per SQL statement. A statement's
  span includes reading its rows.

Traces never contain amounts, account names or numbers, identifiers, SQL values,
request paths, query strings, bodies, headers, cookies, tokens or log lines. SQL
statements are sent with every value replaced by `?`. Traces do show which
features are used and when, so protect the collector as you would the server's
logs.

## Effect on the server

Spans are queued in memory and sent from a separate thread. A collector that is
slow or down doesn't delay requests: spans that don't fit in the queue are
dropped. A request that runs thousands of statements can fill the default queue;
raise `OTEL_BSP_MAX_QUEUE_SIZE` if traces have gaps.

With tracing on, each span costs a few microseconds, also for traces the sampler
leaves out. Sampling reduces what is sent and stored, not this cost.

With tracing on, the server handles `SIGTERM` and `Ctrl+C` itself so that it can
send the remaining spans, for at most three seconds, before it exits.

To build a server without this code, turn off the default `otel` feature:
`cargo build -p wealthfolio-server --no-default-features --features connect-sync,device-sync`.
