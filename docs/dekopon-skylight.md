# Skylight through a broker-managed login

## First offline exercise

From the checkout root on Unix, run `python3 docs/offline.py target/skylight.wasm` with
Python 3.9+, `dekopon-brokerd` on PATH and the [provider component](../README.md#build-and-verification)
at the given path. Tested with broker **0.183.0** and provider **0.10.0**.

Starting from source? Use the repository's Rust toolchain, wasm-tools 1.264.0 and Rust 1.100.1
for the broker. The build may download dependencies. The exercise itself runs offline.

```sh
cargo +1.100.1 install --locked --version 0.183.0 --debug --root "$PWD/target" \
  --target-dir "$PWD/target/broker-build" dekopon-brokerd
export PATH="$PWD/target/bin:$PATH"
RUSTFLAGS="$(cat rustflags)" cargo build --locked --release --target wasm32-unknown-unknown
wasm-tools component new target/wasm32-unknown-unknown/release/dekopon_skylight_private_provider.wasm \
  -o target/skylight.wasm
python3 docs/offline.py target/skylight.wasm
```

[The exercise](offline.py) fills in the templates below in a fresh private directory, starts
a loopback stand-in for both endpoints and runs `dekopon-brokerd check --materialized broker.yaml`
there for each configuration. It sends a synthetic gateway attestation over the Unix socket
and checks both the broker decision and the requests received. No Skylight account or gateway
is needed. Use this UID mapping only in the disposable broker. Every process with that UID
can attest the demo subject.

Expect one scheduled exchange before the first read, none on restart with the creation
overlay, then one after replacing the seed and returning to the reader. These token exchanges
are separate from the API requests below. The temporary directory is removed on exit.

| Action after `skylight-private.` | Reader | With creation |
|---|---|---|
| `account.read` | GET | GET |
| `calendar.events.list` | GET with dates and timezone | same GET |
| `calendar.events.create` | denied before HTTP | POST |
| `calendar.events.update`, `calendar.events.delete` | denied before HTTP | denied before HTTP |

The exercise uses frame `frame-test` and the same agent and principal throughout. The corresponding
[provider commands](../README.md#command-word-and-strict-inputs) include `skylight account`,
`skylight events --frame frame-test --from 2027-01-05 --to 2027-01-06 --tz UTC` and
`skylight event-add --frame frame-test --summary Example --starts-at 2027-01-05T15:00:00Z`.
The last command would create a real event against a live service.

## GET-only reader

The exercise substitutes the socket peer's UID, a literal loopback authority with a free port,
a private absolute directory and the map revision `reader`. Pass `broker.yaml` as a file.
Keep the private map **outside** any broker configuration fragment directory and point
`secretMapPath` at it. Here the map, policy and component are siblings of `broker.yaml`.

```yaml
# broker.yaml
apiVersion: dekopon.dev/brokerd/v1alpha1
socketPath: broker.sock
providers: [skylight.wasm]
policiesPath: policies.cedar
secretMapPath: secret-map.yaml
identities:
  - uid: ${uid}
    principal: demo-gateway
    attestor:
      namespaces: ["drn:fauxlack:user:demo:*"]
principals:
  demo-caller:
    subjects: [drn:fauxlack:user:demo:ucaller]
agents:
  calendar-demo:
    credentials:
      skylight-private:
        default: [drn:secret:example/skylight]
providerSettings:
  skylight-private:
    baseUrl: http://${authority}
capabilities:
  skylight-private:
    constraints:
      timeoutMs: 10000
      http:
        allowedHosts: [${authority}]
        allowPlaintextLoopback: true
        allowedMethods: [GET]
        maxRequests: 1
        maxRequestBytes: 4096
        maxResponseBytes: 262144
    capabilities:
      skylight-private.account.read: {}
      skylight-private.calendar.events.list: {}
```

The provider proposes no secret. The broker selects the agent's default for a matching
capability and destination. Each binding limits injection to one request. Only the list needs
a query for `date_min`, `date_max`, `timezone` and optional `include`.

```yaml
# secret-map.yaml
apiVersion: dekopon.dev/secret-map/v1alpha1
mapRevision: ${revision}
secrets:
  - drn: drn:secret:example/skylight
    destinations: [${authority}]
    source:
      kind: oauth2Refresh
      refresh: scheduled
      seedPath: ${root}/skylight.seed
      recordPath: ${root}/skylight.json
      tokenEndpoint: http://${authority}/oauth/token
      clientId: demo-client
      timeoutMs: 10000
    projection: {format: utf8}
    bindings:
      - id: account-read
        capabilities: [skylight-private.account.read]
        sink: httpBearer
        allowedHosts: [${authority}]
        allowedMethods: [GET]
        allowedPaths: [{match: exact, path: /api/user}]
        maxInjections: 1
      - id: events-list
        capabilities: [skylight-private.calendar.events.list]
        sink: httpBearer
        allowedHosts: [${authority}]
        allowedMethods: [GET]
        allowedPaths: [{match: exact, path: /api/frames/frame-test/calendar_events}]
        allowQuery: true
        maxInjections: 1
```

Cedar decides the capability and `secret.use` separately. Broker 0.183.0 already permits
`secret.use` for `context.selection == "default"`. A narrower permit alone would leave that
permit in effect. The rule below forbids use of this DRN outside the intended combination.

```cedar
// policies.cedar
@id("demo-session")
permit(principal == Dekopon::Principal::"demo-caller",
       action == Dekopon::Action::"agent.prompt",
       resource == Dekopon::Agent::"calendar-demo")
when { context.via == "demo-gateway" };

@id("skylight-reads")
permit(principal == Dekopon::Principal::"demo-caller",
       action in [Dekopon::Action::"skylight-private.account.read",
                  Dekopon::Action::"skylight-private.calendar.events.list"],
       resource == Dekopon::Provider::"skylight-private")
when { context.via == "demo-gateway" && context.agent == "calendar-demo" };

@id("skylight-login")
forbid(principal, action == Dekopon::Action::"secret.use",
       resource == Dekopon::Secret::"drn:secret:example/skylight")
unless { principal == Dekopon::Principal::"demo-caller"
         && context.via == "demo-gateway" && context.agent == "calendar-demo"
         && context.provider == "skylight-private"
         && context.sink == "httpBearer" && context.selection == "default" };
```

## Optional event creation

Append each block to the named file, preserving indentation, and change `mapRevision` from
`reader` to `create`. The two reads keep their GET constraint. The POST binding accepts only
the exact collection path without a query.

```yaml
# broker.yaml
      skylight-private.calendar.events.create:
        constraints:
          http:
            allowedMethods: [POST]
```

```yaml
# secret-map.yaml
      - id: events-create
        capabilities: [skylight-private.calendar.events.create]
        sink: httpBearer
        allowedHosts: [${authority}]
        allowedMethods: [POST]
        allowedPaths: [{match: exact, path: /api/frames/frame-test/calendar_events}]
        maxInjections: 1
```

```cedar
// policies.cedar
@id("skylight-create")
permit(principal == Dekopon::Principal::"demo-caller",
       action == Dekopon::Action::"skylight-private.calendar.events.create",
       resource == Dekopon::Provider::"skylight-private")
when { context.via == "demo-gateway" && context.agent == "calendar-demo" };
```

Editing (`event-update`, PUT) and deletion (`event-delete`, DELETE) each need an independent
capability, binding on the event path and Cedar permit. Neither is included. These controls
limit requests through this broker. Sharing one upstream login still shares its identity,
rotation and revocation. The login may reach other frames or accounts, and Skylight cannot
distinguish callers using that bearer. Use separate upstream logins for independent authority.

## First seed and reconnect

For an owner-approved deployment, use the existing authenticated identity mapping and update the
policy and agent together. Remove the `baseUrl` override and `allowPlaintextLoopback`. Use the
[default HTTPS origin](../README.md#owner-base-url), `app.ourskylight.com` for every host
and destination, `https://app.ourskylight.com/oauth/token` and the login's public client ID.
Use the intended frame ID in both exact paths. Keep the deadline, byte ceilings and single
request. The broker checks the request and injects the bearer inside native HTTP. Never give
credentials to the agent or component, or put them in configuration text, logs or command lines.

1. Choose absolute broker-owned paths in private directories (mode `0700`), with a persistent,
   writable directory for `recordPath`. Start with no record. The owner obtains a fresh **refresh**
   token out of band and installs it alone in `seedPath` (mode `0600`). Abandon the source session
   without logging out. Remove temporary copies.
2. Run the materialized check as the broker UID, then start or roll the broker. Checking validates
   local material without exchanging it. On startup the scheduled source checks the seed, exchanges
   a new one under the record lock and saves the rotation before use. Look for
   `broker.credential.refresh` with `trigger = scheduled` and `outcome = refreshed`, then confirm
   with `skylight account` in the authorized agent shell. Scheduled renewal continues while idle.
   Keep the record across restarts. An unchanged seed cannot overwrite a rotation or unseal it.
3. Reconnect on `broker.credential.sealed` (reported again on startup while sealed) or persistent
   `reauth-required` after checking the login. An API 401 alone does not seal a record.
   A refused refresh such as `invalid_grant` or a reflected bootstrap value can seal it.
   A failed save can leave a spent predecessor after restart. Check
   `broker_credential_scheduled_failed` for refresh failures.
4. To reconnect, replace the seed with a **different fresh** refresh token and repeat step 2,
   leaving the live or sealed record in place. If a controller supplies the seed, update its
   backing source and roll the pod after synchronization so any startup copy changes. Reverting
   to an older, spent seed can seal the login again.

### Reset a malformed record

For `broker_credential_record_invalid`, check ownership and permissions first. The broker
refuses this DRN while other logins can still work. If the record is malformed, stop all
brokers using it, remove only the configured `recordPath` and install a fresh seed before
checking and restarting. For a distroless deployment, scale to zero and mount the persistent
record directory in a maintenance pod as the broker UID. Remove the affected file at that
mount, then unmount it before restarting. Never print the record or hand-edit a rotation.

### Manually replaced access token

For a static login, replace only the map's `source` with
`{kind: secureFile, path: /example/private/skylight.access}` using an absolute broker-private
path, and bump `mapRevision`. Keep the same agent default, bindings, projection and policies.
The owner installs the access token privately and replaces it on expiry. There is no scheduled
refresh or seed for this source.
