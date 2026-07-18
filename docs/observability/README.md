# drover ↔ OpenObserve

Enable export in `.drover/drover.yml`:

```yaml
telemetry:
  enabled: true
  endpoint: "http://localhost:5080"
  org: default
  stream: drover
```

Set credentials in your environment (never in the config file):

```bash
export DROVER_OTLP_USER="you@example.com"
export DROVER_OTLP_PASSWORD="…"
```

Import the alert and dashboard JSON in this directory via the OpenObserve UI
(Management → Alerts / Dashboards → Import) or its API. These are **starting
points** — field names assume OpenObserve flattens OTLP attributes as
`drover_kind`, `drover_throughput`, etc. (dots → underscores); adjust to match
your stream mapping.

## HTTPS endpoints

drover's default build talks to OpenObserve over **plain HTTP** — the `ureq`
client is compiled with `default-features = false` (no TLS) to keep the binary
lean, which matches the default `endpoint: http://localhost:5080`. To point at
an **https** OpenObserve instance, rebuild drover with the `ureq` `tls` feature
enabled (add `features = ["tls"]` to the `ureq` dependency in `Cargo.toml`).
Until then, an `https://` endpoint fails with a transport error and
`drover doctor` reports it UNREACHABLE.
