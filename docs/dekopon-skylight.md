# Set up Skylight

[The offline try](../README.md#try-it-without-an-account) fills in these same files and runs them. Read
the first three as an agent that may only read, and the next three as what to add so that it can create
events. Fill in `${root}`, an absolute directory, `${uid}`, the user id your gateway runs as, and
`${revision}`, a short name such as `reader`. For `${authority}` see [your own login](#your-own-login).

## An agent that reads the calendar

The three files sit side by side with the downloaded plugin, renamed `skylight.wasm`. Check it first:
`gh attestation verify skylight.wasm --owner dekopon-agents`. If your broker's configuration
is a directory, keep the secret map outside it and point `secretMapPath` there.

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

Dekopon already lets an agent use its default login, so a permit of your own adds nothing. The last
rule below is what keeps this login to one person, gateway, agent and plugin. Any program running as
`${uid}` can still claim to be that person.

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

## Let it create events

Add each block to the end of its file, with its indentation, and change `mapRevision`. Changing an event
(PUT) and deleting one (DELETE) each need the same three things, with the event's own path.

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

## Your own login

1. In `broker.yaml`, delete `providerSettings` and `allowPlaintextLoopback`, and use the identities,
   people and agent you already have. Put the same names in every rule of `policies.cedar`, the `forbid`
   included, or your own people are refused. In both YAML files put
   `app.ourskylight.com` for `${authority}`. In the map, use `https://app.ourskylight.com/oauth/token`, the login's public client id, and your frame's id
   in every path that has `frame-test`.
2. Put `seedPath` and `recordPath` in directories only the broker's user can open (mode `0700`).
   `recordPath`'s has to survive a restart. Start without a record.
3. Get a fresh **refresh** token from a new sign-in to Skylight and put it, alone, in the file at
   `seedPath`, with mode `0600`. Then abandon that session **without logging out**, and delete any other
   copy of the token.
4. As the broker's user, run `dekopon-brokerd check --materialized broker.yaml`. It doesn't try the
   token. Start the broker, which does, and ask the agent to run `skylight account`. If you collect
   traces, a `broker.credential.refresh` span with `outcome = refreshed` shows the renewal.

The broker renews the login by itself from then on, and writes each new token to the record. Keep the
record across restarts, never print it and never edit it by hand.

Without a refresh token, use `source: {kind: secureFile, path: /absolute/path/skylight.access}` in the map,
change `mapRevision`, give the file to the broker's user with mode `0600`, and
replace the access token in that file each time it expires.

## When the login stops working

- **`broker.credential.sealed`, or `reauth-required` that doesn't go away.** Put a **different, fresh**
  refresh token in the seed file and restart the broker. Leave the record where it is. The same seed
  again does nothing, and an older one that was already used can seal the login again. If something else
  writes the seed file, such as a Kubernetes Secret, change it there and restart the pod after it syncs.
- **`broker_credential_scheduled_failed`.** A renewal failed; the line says why.
- **`broker_credential_record_invalid`.** Check the record's owner and mode first. If the file itself is
  broken, stop every broker that uses it, delete only the file at `recordPath`, put a fresh token in the
  seed file and start again. In an image without a shell, scale to zero and delete it from a
  maintenance pod that mounts the directory as the broker's user.
