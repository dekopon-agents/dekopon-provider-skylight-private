# Skylight for Dekopon

> **This is unofficial.** Skylight publishes no way to do this and has nothing to do with it. It can
> stop working without notice, and using it may break Skylight's terms or get your account closed.
> Don't put it in anything other people get by default: a catalog, an image, a package or a shared
> policy.

Gives a [Dekopon](https://github.com/dekopon-agents/dekopon) agent a `skylight` command for a Skylight
family calendar. It reads events, lists, chores, categories, messages and albums, and can add, change
and delete events, list items, lists, chores and categories. Each of those is a separate grant. It never
returns photos or Skylight's links to them.

## Try it without an account

You need macOS or Linux, Python 3.9 or newer and `dekopon-brokerd` on your path.

```sh
git clone --depth 1 https://github.com/dekopon-agents/dekopon-provider-skylight-private
cd dekopon-provider-skylight-private
curl -fsSLO https://github.com/dekopon-agents/dekopon-provider-skylight-private/releases/latest/download/skylight-private-provider.wasm
python3 docs/offline.py skylight-private-provider.wasm
```

It starts a broker of its own and a stand-in for Skylight, reads an account and a calendar, is refused
when it tries to add an event, then is allowed to. It removes everything when it ends.

## Use it

[Set up Skylight](docs/dekopon-skylight.md) has the files for an agent that reads the calendar, what to
add so that it can create events, and how to give the broker your login and renew it.

## What we know about Skylight

Nothing here is documented by Skylight. It was found by trying, or read in
[pyskylight](https://github.com/joshuaswarren/pyskylight).

- Skylight has accepted `event-add`, `list-create` and `chore-add`. The other changes, and every read of
  messages, albums and months in review, have never been checked against the real service. Reads of the
  calendar, chores and lists were seen working in Skylight's own site, not through this plugin.
- `tasks` isn't "what's left to do today". Skylight's own Today screen also asks for late chores and
  ones nobody has claimed, then hides those that are `complete` or `skipped` and those of people who are
  switched off. Here late and unclaimed chores come only if asked for, and nothing is hidden by status.
- A category isn't always a person, and the category that completed a chore can differ from the one it
  was assigned to.
- Nobody knows which events and chores at the edges of a range come back, or whether each repeat of one
  is listed.
- The 31-day limit on events and chores is ours, not Skylight's.

## What it leaves open

- A login may reach every frame on its account, and Skylight can't tell who is using it. Only the paths in
  your secret map keep an agent to one frame. Separate Skylight logins are safer.
- What anybody writes on the calendar can steer the agent that reads it.

## Licence

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), as you choose. The addresses and the shape of the
answers come from pyskylight, which is MIT-licensed, at commit
[`69e4576`](https://github.com/joshuaswarren/pyskylight/tree/69e4576b9035d71aacda9ade7a4afea05a663e94).
Its notice is in [`LICENSE-pyskylight`](LICENSE-pyskylight), and inside the plugin.

Report a security hole [privately, in the main repository](https://github.com/dekopon-agents/dekopon/security/advisories/new),
not in a public issue. Leave out logins, frame ids and anything about a household, and don't try it on
Skylight's servers.
