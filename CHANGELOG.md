# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [0.16.0] - 2026-12-30

- Lead the Skylight README with an account-free trial (#44)

## [0.15.0] - 2026-12-30

- Include pyskylight’s MIT notice in source and Wasm (#43)

## [0.14.0] - 2026-12-29

- Document scheduled Skylight refresh and a separate event creation grant (#42)

## [0.13.0] - 2026-12-29

- Explain uncertain Skylight writes, date rules and omitted records (#41)

## [0.12.0] - 2026-12-28

- Preserve household query encoding under strict panic checks (#40)

## [0.11.0] - 2026-12-26

- fix: name the words --kind, --status, --include and --filter take, in help and in the refusal (#39)
- Release from main, without a pull request (#38)

## [0.10.0] - 2026-12-25

### Changed

- `list-create` requires `--color '#RRGGBB'` and `chore-add` requires `--category`, because Skylight answers 422 without them.
- `COMMAND --help` lists one command's flags, with a working example for `event-add`, `list-create` and `chore-add`.

### Fixed

- A clock time without `Z` or an offset is refused before the request. Skylight read it as UTC, whatever `--tz` said.
- When Skylight refuses the input (422), the error says that nothing changed and where to look.

## [0.9.2] - 2026-12-15

### Changed

- Release builds are size-optimized: the component is about a third smaller, with no behavior change.

## [0.9.1] - 2026-12-08

### Fixed

- Replace yanked chacha20 0.10.1 with the compatible 0.10.2 release.
- Bump serde_json to 1.0.157 to clear RUSTSEC-2026-0649, -0650 and -0659.

## [0.9.0] - 2026-12-06

### Added

- Calendar event, list, list-item, category and chore write capabilities.
- Photo, message, album and month-in-review reads.

### Changed

- Update the SDK and test harness to Dekopon 0.106.0 with patched Wasmtime.

## [0.8.1] - 2026-10-19

### Changed

- Document the broker-refreshed oauth2Refresh DRN path for Skylight and fix the README constraint example to the capabilities schema.

### Fixed

- Chores reads with `include_up_for_grabs` no longer fail with 422; every request sends `skylight-api-version: 2026-05-01`.
- Reject a null Skylight `baseUrl` as invalid settings instead of falling back to the default.

## [0.8.0] - 2026-10-08

### Added

- Add validated owner `providerSettings.skylight-private.baseUrl` routing with unchanged default routes and synthetic cassette replay coverage.

### Changed

- Repin published Dekopon SDK, testkit, and broker test dependencies to 0.38.0.

## [0.7.0] - 2026-10-04

### Changed

- Repin published Dekopon SDK, testkit, and broker dependencies to 0.33.0; component HTTP import uses 1.1.0 with unchanged buffered private reads.

## [0.6.0] - 2026-10-03

### Changed

- Migrate to typed SDK stdio on published Dekopon core 0.31.0; retain fixed private read boundaries and broker credential isolation.
- Use `skylight-private.*` capability IDs and a 1 MiB component artifact ceiling.

## [0.5.0] - 2026-09-20

### Changed

- Move to provider SDK 0.18.0 and HTTP 1.1.0 with its asset type dependency; caller inputs, outputs, grants, and buffered-only HTTP behavior are unchanged.
