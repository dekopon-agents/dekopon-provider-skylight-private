//! An explicitly unsupported proof of concept for bounded reads from Skylight's private app API.
//!
//! This broker-only guest fixes request routes, accepts only capability-specific selectors, and
//! projects untrusted JSON:API responses into small typed outputs. It never sets `authorization`:
//! the broker may inject one destination-bound credential only after validating the guest request.
//!
//! Route evidence and the `attributes.name` / `attributes.label` fallback were adapted from
//! `joshuaswarren/pyskylight` commit `69e4576b9035d71aacda9ade7a4afea05a663e94` (MIT). The
//! CycloneDX SBOM release asset discloses this and every other dependency; there is no
//! source-distribution notices file in this repository. This is a native Rust reimplementation;
//! Python is not embedded.
//!
//! The `skylight` command word proposes the same capabilities from argv; see `commands`.

use std::collections::{BTreeMap, HashSet};
use std::{fmt, io::Write, marker::PhantomData};

#[cfg(test)]
use dekopon_provider_sdk::provider;
use dekopon_provider_sdk::provider::endpoint::Base;
use dekopon_provider_sdk::provider::{
    Capability, Code, Failure, Http, Proposal, Provider, Settings, Stdout, Usage,
};
use dekopon_provider_sdk::provider::{Header, HttpError, HttpErrorCode, Request, Response, method};
use dekopon_provider_sdk::{EffectKind, RiskLevel};
use schemars::JsonSchema;
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{MapAccess, SeqAccess, Visitor, value::MapAccessDeserializer},
};
use serde_json::{Value, json};

mod commands;
mod household;
#[cfg(test)]
mod household_tests;

// The crate is `cdylib` alone so release builds get LTO, which leaves no `rlib` for integration
// tests to link. These two native-boundary suites therefore compile here, unchanged, and still name
// the crate by its public path.
#[cfg(test)]
extern crate self as dekopon_skylight_private_provider;
#[cfg(test)]
#[path = "../tests/cassette.rs"]
mod cassette;
#[cfg(test)]
#[path = "../tests/typed.rs"]
mod typed;

#[cfg(test)]
const ACCOUNT_CAPABILITY: &str = "skylight-private.account.read";
#[cfg(test)]
const FRAMES_CAPABILITY: &str = "skylight-private.frames.list";
/// The word an agent's shell types to reach this provider: not reserved by the shell, and free of
/// the `.`, `-`, and `_` separators that would let it parse as a capability identifier.
const COMMAND_WORD: &str = "skylight";
const DEFAULT_BASE: Base = Base::from_static("https://app.ourskylight.com");
const ACCOUNT_URI: &str = "/api/user";
const FRAMES_URI: &str = "/api/frames";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkylightSettings {
    #[serde(default = "default_base")]
    base_url: Base,
}

fn default_base() -> Base {
    DEFAULT_BASE
}
const ACCEPT_JSON: &str = "application/json";
// Skylight answers 422 to chores reads with `include_up_for_grabs=true` without this version:
// https://github.com/chrischall/skylight-mcp/blob/main/docs/MOBILE_API_FINDINGS.md
const SKYLIGHT_API_VERSION: &str = "2026-05-01";
/// Constant and Dekopon-specific so the guest neither impersonates upstream software nor exposes
/// input through a header side channel.
const USER_AGENT: &str =
    "dekopon-skylight-private-provider/0.1 (+https://github.com/dekopon-agents/dekopon)";

const MAX_ID_BYTES: usize = 128;
const MAX_NAME_BYTES: usize = 256;
const MAX_FRAMES: usize = 32;
const MAX_RESPONSE_BODY_BYTES: usize = 256 * 1024;
const MAX_COMPONENT_OUTPUT_BYTES: usize = 32 * 1024;
/// Leave room for the terminating newline and future bounded projection metadata, so each
/// emitted stdout line stays below the 32 KiB component-output budget.
const COMPONENT_OUTPUT_ENVELOPE_RESERVE: usize = 128;
const MAX_PROJECTED_OUTPUT_BYTES: usize =
    MAX_COMPONENT_OUTPUT_BYTES - COMPONENT_OUTPUT_ENVELOPE_RESERVE;
const NAME_TRUNCATION_MARKER: &str = "…";

// Keep the repository license bundle in named core-Wasm custom sections. `wasm-tools component
// new` preserves these bytes in the composed component. These statics are data only and do not
// add an import or runtime authority.
//
// The source-distribution notices and locked shipped-Wasm inventory custom sections that used to
// sit alongside these were dropped with `THIRD_PARTY_NOTICES.md` and `security/`; the CycloneDX
// SBOM the shared release workflow generates is the disclosure now.
#[used]
#[cfg_attr(
    target_arch = "wasm32",
    unsafe(link_section = ".custom_section.dekopon_license_mit")
)]
static EMBEDDED_LICENSE_MIT: [u8; include_bytes!("../LICENSE-MIT").len()] =
    *include_bytes!("../LICENSE-MIT");
#[used]
#[cfg_attr(
    target_arch = "wasm32",
    unsafe(link_section = ".custom_section.dekopon_license_apache")
)]
static EMBEDDED_LICENSE_APACHE: [u8; include_bytes!("../LICENSE-APACHE").len()] =
    *include_bytes!("../LICENSE-APACHE");

pub struct SkylightPrivate;

impl Provider for SkylightPrivate {
    const ID: &'static str = "skylight-private";
    const COMMAND_WORDS: &'static [&'static str] = &[COMMAND_WORD];
    const DESCRIPTION: &'static str = "Unsupported private Skylight household reads and calendar event, list, list item, category and chore writes over broker HTTP";
    type Args = commands::Args;
    type Capabilities = (
        Account,
        Frames,
        Categories,
        Events,
        Lists,
        List,
        Items,
        Tasks,
        EventCreate,
        EventUpdate,
        EventDelete,
        ItemCreate,
        ItemUpdate,
        ItemComplete,
        ItemDelete,
        ListCreate,
        ListUpdate,
        ListDelete,
        CategoryCreate,
        CategoryFindOrCreate,
        CategoryUpdate,
        CategoryDelete,
        TaskCreate,
        TaskUpdate,
        TaskComplete,
        TaskDelete,
        Messages,
        Message,
        MessageLikes,
        MessageComments,
        Albums,
        AlbumMessages,
        AlbumMessageIds,
        MonthInReview,
        MonthInReviews,
    );

    fn propose(args: Self::Args, _stdin_piped: bool) -> Result<Proposal<Self>, Usage> {
        commands::propose(args)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmptyInput {}

/// Declares one fixed-route capability. The six-argument form is a read: GET, `ReadOnly`, `Medium`
/// and no request body. The full form names the method, effect, risk and a typed body builder; a
/// body builder returning `None` sends no body.
macro_rules! read_capability {
    ($name:ident, $suffix:literal, $description:literal, $input:ty, $uri:expr, $project:expr) => {
        read_capability!(
            $name,
            $suffix,
            $description,
            $input,
            method::GET,
            EffectKind::ReadOnly,
            RiskLevel::Medium,
            $uri,
            |_: &Value| Ok(None),
            $project
        );
    };
    (
        $name:ident,
        $suffix:literal,
        $description:literal,
        $input:ty,
        $method:expr,
        $effect:expr,
        $risk:expr,
        $uri:expr,
        $body:expr,
        $project:expr
    ) => {
        pub struct $name;
        impl Capability for $name {
            type Provider = SkylightPrivate;
            const NAME: &'static str = $suffix;
            const DESCRIPTION: &'static str = $description;
            const EFFECT: EffectKind = $effect;
            const RISK: RiskLevel = $risk;
            type Input = $input;
            type Needs = (Settings<SkylightSettings>, Http);
            type Error = ProviderError;

            fn run(
                input: Self::Input,
                (settings, http): Self::Needs,
                out: &mut Stdout,
            ) -> Result<(), Self::Error> {
                let input = serde_json::to_value(input).map_err(|_| invalid_input())?;
                let path: String = ($uri)(&input)?;
                let body: Option<Vec<u8>> = ($body)(&input)?;
                let uri = settings
                    .into_inner()
                    .base_url
                    .join(&path)
                    .map_err(|_| invalid_request())?;
                let output: Value =
                    match send_once($method, &uri, body, |request| http.send(request))? {
                        Some(body) => ($project)(&body)?,
                        None => no_content_output(),
                    };
                write_output(out, &output)
            }
        }
    };
}

/// A write answered 204 has no record to project.
fn no_content_output() -> Value {
    json!({"ok": true})
}

fn write_output(out: &mut Stdout, output: &Value) -> Result<(), ProviderError> {
    serde_json::to_writer(&mut *out, output).map_err(|_| invalid_response())?;
    out.write_all(b"\n").map_err(|_| invalid_response())
}

fn account_output(body: &[u8]) -> Result<Value, ProviderError> {
    let envelope = decode_account(body)?;
    validate_id(&envelope.data.0.id)?;
    bounded_output(json!({"account": {"id": envelope.data.0.id}}))
}
fn frames_output(body: &[u8]) -> Result<Value, ProviderError> {
    project_frames(decode_frames(body)?.data)
}

read_capability!(
    Account,
    "account.read",
    "Reads only the bearer-selected account identifier",
    EmptyInput,
    |_| Ok(ACCOUNT_URI.to_owned()),
    account_output
);
read_capability!(
    Frames,
    "frames.list",
    "Lists bounded identifiers and optional names for visible frames",
    EmptyInput,
    |_| Ok(FRAMES_URI.to_owned()),
    frames_output
);
read_capability!(
    Categories,
    "categories.list",
    "Lists bounded categories and family-member linkage; not inferred person identities",
    household::FrameInput,
    |input: &Value| household::Read::Categories.uri(input),
    |body: &[u8]| household::Read::Categories.project_body(body)
);
read_capability!(
    Events,
    "calendar.events.list",
    "Lists bounded calendar summaries and source times; completeness unknown",
    household::EventsInput,
    |input: &Value| household::Read::Events.uri(input),
    |body: &[u8]| household::Read::Events.project_body(body)
);
read_capability!(
    Lists,
    "lists.list",
    "Lists bounded list identifiers and labels; not Tasks",
    household::FrameInput,
    |input: &Value| household::Read::Lists.uri(input),
    |body: &[u8]| household::Read::Lists.project_body(body)
);
read_capability!(
    List,
    "lists.read",
    "Reads a list identifier and label; not Tasks",
    household::ListInput,
    |input: &Value| household::Read::List.uri(input),
    |body: &[u8]| household::Read::List.project_body(body)
);
read_capability!(
    Items,
    "list.items.list",
    "Lists bounded list item labels and source statuses; not dated assigned Tasks",
    household::ListInput,
    |input: &Value| household::Read::Items.uri(input),
    |body: &[u8]| household::Read::Items.project_body(body)
);
read_capability!(
    Tasks,
    "tasks.list",
    "Reads bounded source chores and assignment linkage; outstanding coverage unknown",
    household::TasksInput,
    |input: &Value| household::Read::Tasks.uri(input),
    |body: &[u8]| household::Read::Tasks.project_body(body)
);
read_capability!(
    Messages,
    "messages.list",
    "Lists bounded photo message identifiers and captions; never media URLs; first page only",
    household::FrameInput,
    |input: &Value| household::Read::Messages.uri(input),
    |body: &[u8]| household::Read::Messages.project_body(body)
);
read_capability!(
    Message,
    "messages.read",
    "Reads one photo message's identifier and caption; never media URLs",
    household::MessageInput,
    |input: &Value| household::Read::Message.uri(input),
    |body: &[u8]| household::Read::Message.project_body(body)
);
read_capability!(
    MessageLikes,
    "messages.likes.list",
    "Lists bounded likes on one photo message; never media URLs",
    household::MessageInput,
    |input: &Value| household::Read::MessageLikes.uri(input),
    |body: &[u8]| household::Read::MessageLikes.project_body(body)
);
read_capability!(
    MessageComments,
    "messages.comments.list",
    "Lists bounded comments on one photo message; never media URLs",
    household::MessageInput,
    |input: &Value| household::Read::MessageComments.uri(input),
    |body: &[u8]| household::Read::MessageComments.project_body(body)
);
read_capability!(
    Albums,
    "albums.list",
    "Lists bounded album identifiers and titles; never media URLs",
    household::FrameInput,
    |input: &Value| household::Read::Albums.uri(input),
    |body: &[u8]| household::Read::Albums.project_body(body)
);
read_capability!(
    AlbumMessages,
    "albums.messages.list",
    "Lists bounded photo messages in one album; never media URLs",
    household::AlbumInput,
    |input: &Value| household::Read::AlbumMessages.uri(input),
    |body: &[u8]| household::Read::AlbumMessages.project_body(body)
);
read_capability!(
    AlbumMessageIds,
    "albums.message-ids.list",
    "Lists the photo message identifiers in one album",
    household::AlbumInput,
    |input: &Value| household::Read::AlbumMessageIds.uri(input),
    |body: &[u8]| household::Read::AlbumMessageIds.project_body(body)
);
read_capability!(
    MonthInReview,
    "month-in-review.read",
    "Reads the current month-in-review identifier; never media URLs",
    household::FrameInput,
    |input: &Value| household::Read::MonthInReview.uri(input),
    |body: &[u8]| household::Read::MonthInReview.project_body(body)
);
read_capability!(
    MonthInReviews,
    "month-in-review.list",
    "Lists bounded month-in-review identifiers; never media URLs",
    household::FrameInput,
    |input: &Value| household::Read::MonthInReviews.uri(input),
    |body: &[u8]| household::Read::MonthInReviews.project_body(body)
);
read_capability!(
    EventCreate,
    "calendar.events.create",
    "Creates one calendar event from typed bounded fields",
    household::EventCreateInput,
    method::POST,
    EffectKind::ExternalWrite,
    RiskLevel::High,
    |input: &Value| household::Mutation::EventCreate.uri(input),
    |input: &Value| household::Mutation::EventCreate.body(input),
    |body: &[u8]| household::Mutation::EventCreate.project_body(body)
);
read_capability!(
    EventUpdate,
    "calendar.events.update",
    "Updates typed bounded fields of one calendar event",
    household::EventUpdateInput,
    method::PUT,
    EffectKind::ExternalWrite,
    RiskLevel::High,
    |input: &Value| household::Mutation::EventUpdate.uri(input),
    |input: &Value| household::Mutation::EventUpdate.body(input),
    |body: &[u8]| household::Mutation::EventUpdate.project_body(body)
);
read_capability!(
    EventDelete,
    "calendar.events.delete",
    "Deletes one calendar event by identifier",
    household::EventDeleteInput,
    method::DELETE,
    EffectKind::ExternalWrite,
    RiskLevel::Critical,
    |input: &Value| household::Mutation::EventDelete.uri(input),
    |input: &Value| household::Mutation::EventDelete.body(input),
    |body: &[u8]| household::Mutation::EventDelete.project_body(body)
);
read_capability!(
    ItemCreate,
    "list.items.create",
    "Adds one list item with a bounded label and optional section",
    household::ItemCreateInput,
    method::POST,
    EffectKind::ExternalWrite,
    RiskLevel::High,
    |input: &Value| household::Mutation::ItemCreate.uri(input),
    |input: &Value| household::Mutation::ItemCreate.body(input),
    |body: &[u8]| household::Mutation::ItemCreate.project_body(body)
);
read_capability!(
    ItemUpdate,
    "list.items.update",
    "Updates one list item's label, pending/completed status or position",
    household::ItemUpdateInput,
    method::PUT,
    EffectKind::ExternalWrite,
    RiskLevel::High,
    |input: &Value| household::Mutation::ItemUpdate.uri(input),
    |input: &Value| household::Mutation::ItemUpdate.body(input),
    |body: &[u8]| household::Mutation::ItemUpdate.project_body(body)
);
read_capability!(
    ItemComplete,
    "list.items.complete",
    "Marks one list item completed, or pending again",
    household::ItemCompleteInput,
    method::PUT,
    EffectKind::ExternalWrite,
    RiskLevel::High,
    |input: &Value| household::Mutation::ItemComplete.uri(input),
    |input: &Value| household::Mutation::ItemComplete.body(input),
    |body: &[u8]| household::Mutation::ItemComplete.project_body(body)
);
read_capability!(
    ItemDelete,
    "list.items.delete",
    "Deletes one list item by identifier",
    household::ItemDeleteInput,
    method::DELETE,
    EffectKind::ExternalWrite,
    RiskLevel::Critical,
    |input: &Value| household::Mutation::ItemDelete.uri(input),
    |input: &Value| household::Mutation::ItemDelete.body(input),
    |body: &[u8]| household::Mutation::ItemDelete.project_body(body)
);
read_capability!(
    ListCreate,
    "lists.create",
    "Creates one list with a bounded label, a #RRGGBB color and an optional kind",
    household::ListCreateInput,
    method::POST,
    EffectKind::ExternalWrite,
    RiskLevel::High,
    |input: &Value| household::Mutation::ListCreate.uri(input),
    |input: &Value| household::Mutation::ListCreate.body(input),
    |body: &[u8]| household::Mutation::ListCreate.project_body(body)
);
read_capability!(
    ListUpdate,
    "lists.update",
    "Updates one list's label, color or kind",
    household::ListUpdateInput,
    method::PUT,
    EffectKind::ExternalWrite,
    RiskLevel::High,
    |input: &Value| household::Mutation::ListUpdate.uri(input),
    |input: &Value| household::Mutation::ListUpdate.body(input),
    |body: &[u8]| household::Mutation::ListUpdate.project_body(body)
);
read_capability!(
    ListDelete,
    "lists.delete",
    "Deletes one list and its items by identifier",
    household::ListInput,
    method::DELETE,
    EffectKind::ExternalWrite,
    RiskLevel::Critical,
    |input: &Value| household::Mutation::ListDelete.uri(input),
    |input: &Value| household::Mutation::ListDelete.body(input),
    |body: &[u8]| household::Mutation::ListDelete.project_body(body)
);
read_capability!(
    CategoryCreate,
    "categories.create",
    "Creates one category with a bounded label and color",
    household::CategoryInput,
    method::POST,
    EffectKind::ExternalWrite,
    RiskLevel::High,
    |input: &Value| household::Mutation::CategoryCreate.uri(input),
    |input: &Value| household::Mutation::CategoryCreate.body(input),
    |body: &[u8]| household::Mutation::CategoryCreate.project_body(body)
);
read_capability!(
    CategoryFindOrCreate,
    "categories.find-or-create",
    "Finds or creates one category by label and color; which fields Skylight matches on is unverified",
    household::CategoryInput,
    method::POST,
    EffectKind::ExternalWrite,
    RiskLevel::High,
    |input: &Value| household::Mutation::CategoryFindOrCreate.uri(input),
    |input: &Value| household::Mutation::CategoryFindOrCreate.body(input),
    |body: &[u8]| household::Mutation::CategoryFindOrCreate.project_body(body)
);
read_capability!(
    CategoryUpdate,
    "categories.update",
    "Updates one category's label or color",
    household::CategoryUpdateInput,
    method::PATCH,
    EffectKind::ExternalWrite,
    RiskLevel::High,
    |input: &Value| household::Mutation::CategoryUpdate.uri(input),
    |input: &Value| household::Mutation::CategoryUpdate.body(input),
    |body: &[u8]| household::Mutation::CategoryUpdate.project_body(body)
);
read_capability!(
    CategoryDelete,
    "categories.delete",
    "Deletes one category, which may be a family member's profile; without a reassignment, what happens to its events and chores is unverified",
    household::CategoryDeleteInput,
    method::DELETE,
    EffectKind::ExternalWrite,
    RiskLevel::Critical,
    |input: &Value| household::Mutation::CategoryDelete.uri(input),
    |input: &Value| household::Mutation::CategoryDelete.body(input),
    |body: &[u8]| household::Mutation::CategoryDelete.project_body(body)
);
read_capability!(
    TaskCreate,
    "tasks.create",
    "Creates one chore in one category, with a bounded summary, date, points and recurrence",
    household::TaskCreateInput,
    method::POST,
    EffectKind::ExternalWrite,
    RiskLevel::High,
    |input: &Value| household::Mutation::TaskCreate.uri(input),
    |input: &Value| household::Mutation::TaskCreate.body(input),
    |body: &[u8]| household::Mutation::TaskCreate.project_body(body)
);
read_capability!(
    TaskUpdate,
    "tasks.update",
    "Updates one chore's summary, date, points, status, category or icon",
    household::TaskUpdateInput,
    method::PUT,
    EffectKind::ExternalWrite,
    RiskLevel::High,
    |input: &Value| household::Mutation::TaskUpdate.uri(input),
    |input: &Value| household::Mutation::TaskUpdate.body(input),
    |body: &[u8]| household::Mutation::TaskUpdate.project_body(body)
);
read_capability!(
    TaskComplete,
    "tasks.complete",
    "Marks one chore occurrence complete, or pending again",
    household::TaskCompleteInput,
    method::PUT,
    EffectKind::ExternalWrite,
    RiskLevel::High,
    |input: &Value| household::Mutation::TaskComplete.uri(input),
    |input: &Value| household::Mutation::TaskComplete.body(input),
    |body: &[u8]| household::Mutation::TaskComplete.project_body(body)
);
read_capability!(
    TaskDelete,
    "tasks.delete",
    "Deletes one chore series by identifier; which occurrences go is unverified",
    household::TaskDeleteInput,
    method::DELETE,
    EffectKind::ExternalWrite,
    RiskLevel::Critical,
    |input: &Value| household::Mutation::TaskDelete.uri(input),
    |input: &Value| household::Mutation::TaskDelete.body(input),
    |body: &[u8]| household::Mutation::TaskDelete.project_body(body)
);

#[allow(unsafe_code)]
mod export {
    dekopon_provider_sdk::export!(super::SkylightPrivate);
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProviderError {
    Fixed(Code, &'static str),
    Unreachable(HttpErrorCode),
    ReadTimeout,
    UnconfirmedWrite(Option<u16>),
    RefusedChange(u16),
    ReadStatus(u16),
    RateLimited(Option<u64>),
}

impl ProviderError {
    pub fn code(&self) -> &'static str {
        Failure::code(self).as_str()
    }
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fixed(_, message) => f.write_str(message),
            Self::Unreachable(code) => {
                write!(f, "couldn't reach Skylight ({code}); nothing was sent")
            }
            Self::ReadTimeout => f.write_str("Skylight didn't answer in time"),
            Self::UnconfirmedWrite(status) => {
                match status {
                    Some(status) => write!(f, "Skylight answered {status}.")?,
                    None => f.write_str("Skylight didn't answer.")?,
                }
                f.write_str(" The change may have been made: read it before trying again.")
            }
            Self::RefusedChange(status) => write!(f, "Skylight refused the change ({status})"),
            Self::ReadStatus(status) => {
                write!(f, "Skylight answered {status}")?;
                if (500..600).contains(status) {
                    f.write_str("; try again later")?;
                }
                Ok(())
            }
            Self::RateLimited(wait) => {
                f.write_str("Skylight's rate limit was reached. ")?;
                match wait {
                    Some(seconds) => write!(f, "Try again after {seconds} seconds."),
                    None => f.write_str("Wait before trying again."),
                }
            }
        }
    }
}

impl Failure for ProviderError {
    fn code(&self) -> Code {
        match self {
            Self::Fixed(code, _) => *code,
            Self::Unreachable(_) => Code::new("http-failed"),
            Self::ReadTimeout => Code::new("http-failed").exiting(124),
            Self::UnconfirmedWrite(None) => Code::new("http-failed").exiting(5),
            Self::UnconfirmedWrite(Some(_)) => Code::new("unexpected-status").exiting(5),
            Self::RefusedChange(_) | Self::ReadStatus(_) => Code::new("unexpected-status"),
            Self::RateLimited(_) => Code::new("rate-limited").exiting(75),
        }
    }
}

#[cfg(test)]
fn invoke_with<F>(
    capability: &dekopon_provider_sdk::CapabilityId,
    input: Value,
    send: F,
) -> Result<Value, ProviderError>
where
    F: FnOnce(Request) -> Result<Response, HttpError>,
{
    match capability.as_str() {
        ACCOUNT_CAPABILITY => read_account(input, send),
        FRAMES_CAPABILITY => list_frames(input, send),
        _ => match household::Read::from_capability(capability.as_str()) {
            Some(read) => read.invoke(input, send),
            None => match household::Mutation::from_capability(capability.as_str()) {
                Some(write) => write.invoke(input, send),
                None => Err(unknown_capability()),
            },
        },
    }
}

#[cfg(test)]
fn read_account<F>(input: Value, send: F) -> Result<Value, ProviderError>
where
    F: FnOnce(Request) -> Result<Response, HttpError>,
{
    validate_empty_input(input)?;
    let body = send_once(
        method::GET,
        &DEFAULT_BASE
            .join(ACCOUNT_URI)
            .map_err(|_| invalid_request())?,
        None,
        send,
    )?
    .ok_or_else(invalid_response)?;
    let envelope = decode_account(&body)?;
    validate_id(&envelope.data.0.id)?;
    bounded_output(json!({"account": {"id": envelope.data.0.id}}))
}

#[cfg(test)]
fn list_frames<F>(input: Value, send: F) -> Result<Value, ProviderError>
where
    F: FnOnce(Request) -> Result<Response, HttpError>,
{
    validate_empty_input(input)?;
    let body = send_once(
        method::GET,
        &DEFAULT_BASE
            .join(FRAMES_URI)
            .map_err(|_| invalid_request())?,
        None,
        send,
    )?
    .ok_or_else(invalid_response)?;
    let envelope = decode_frames(&body)?;
    project_frames(envelope.data)
}

#[cfg(test)]
fn validate_empty_input(input: Value) -> Result<(), ProviderError> {
    if !matches!(&input, Value::Object(fields) if fields.is_empty()) {
        return Err(invalid_input());
    }
    serde_json::from_value::<EmptyInput>(input)
        .map(|_| ())
        .map_err(|_| invalid_input())
}

/// Performs exactly one broker call with the capability's fixed method and maps all host detail
/// away. A GET carries no body and no content-type and succeeds only on 200. A write always
/// carries `content-type: application/json` (DELETE too, with an empty body) and succeeds on 200
/// or 201 with the returned record (empty when oversized), or on 204, which yields `None`.
fn send_once<F>(
    method: &'static str,
    uri: &str,
    body: Option<Vec<u8>>,
    send: F,
) -> Result<Option<Vec<u8>>, ProviderError>
where
    F: FnOnce(Request) -> Result<Response, HttpError>,
{
    let write = method != method::GET;
    let mut request = Request::new(method, uri)
        .map_err(|_| invalid_request())?
        .with_header(header("accept", ACCEPT_JSON)?)
        .with_header(header("user-agent", USER_AGENT)?)
        .with_header(header("skylight-api-version", SKYLIGHT_API_VERSION)?);
    if write {
        request = request.with_header(header("content-type", ACCEPT_JSON)?);
    }
    if let Some(body) = body {
        request = request.with_body(body);
    }
    let response = send(request).map_err(|error| match error.code {
        HttpErrorCode::Dns | HttpErrorCode::Connect | HttpErrorCode::Tls => {
            ProviderError::Unreachable(error.code)
        }
        HttpErrorCode::Timeout | HttpErrorCode::Protocol if write => {
            ProviderError::UnconfirmedWrite(None)
        }
        HttpErrorCode::Timeout => ProviderError::ReadTimeout,
        _ => http_failed(),
    })?;
    match (write, response.status) {
        (_, 200) | (true, 201) => {}
        (true, 204) => return Ok(None),
        (_, status) => return Err(status_error(status, write, &response.headers)),
    }
    if response.body.len() > MAX_RESPONSE_BODY_BYTES {
        // A write's 200 or 201 means the change applied: hand back no record rather than an error,
        // so the write projection reports success without one and a caller does not retry.
        return if write {
            Ok(Some(Vec::new()))
        } else {
            Err(invalid_response())
        };
    }
    Ok(Some(response.body))
}

fn header(name: &'static str, value: &'static str) -> Result<Header, ProviderError> {
    Header::text(name, value).map_err(|_| invalid_request())
}

/// Forces JSON object syntax while still delegating field-level duplicate detection and unknown
/// field discarding to serde's derived map visitor. Derived structs also accept positional arrays;
/// wrapping every API object closes that otherwise-surprising representation.
#[derive(Debug, Default)]
struct JsonObject<T>(T);

impl<'de, T> Deserialize<'de> for JsonObject<T>
where
    T: Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct JsonObjectVisitor<T>(PhantomData<T>);

        impl<'de, T> Visitor<'de> for JsonObjectVisitor<T>
        where
            T: Deserialize<'de>,
        {
            type Value = JsonObject<T>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object")
            }

            fn visit_map<A>(self, map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                T::deserialize(MapAccessDeserializer::new(map)).map(JsonObject)
            }
        }

        deserializer.deserialize_map(JsonObjectVisitor(PhantomData))
    }
}

#[derive(Debug, Deserialize)]
struct AccountEnvelope {
    data: JsonObject<IdentityResource>,
}

#[derive(Debug, Deserialize)]
struct IdentityResource {
    id: String,
}

#[derive(Debug, Deserialize)]
struct FramesEnvelope {
    data: FrameResources,
}

#[derive(Debug, Deserialize)]
struct FrameResource {
    id: String,
    /// Missing attributes mean an unnamed frame; a present non-object is invalid.
    #[serde(default)]
    attributes: JsonObject<FrameAttributes>,
}

#[derive(Debug, Default, Deserialize)]
struct FrameAttributes {
    /// A present value must be a string. `null` is not silently treated as an absent field.
    #[serde(default, deserialize_with = "present_string")]
    name: Option<String>,
    #[serde(default, deserialize_with = "present_string")]
    label: Option<String>,
}

fn present_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    String::deserialize(deserializer).map(Some)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectedFrame {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    name_truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FramesOutput<'a> {
    frames: &'a [ProjectedFrame],
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    records_omitted: Option<usize>,
}

impl<'a> FramesOutput<'a> {
    fn new(frames: &'a [ProjectedFrame], total: usize) -> Self {
        let omitted = total - frames.len();
        Self {
            frames,
            truncated: omitted > 0,
            records_omitted: (omitted > 0).then_some(omitted),
        }
    }
}

/// Streaming frame-array projection. Every resource is fully deserialized and every ID is retained
/// in `seen` for exact duplicate detection, but only the 32 lexicographically smallest projected
/// records survive. This avoids materializing and sorting an attacker-sized response array.
#[derive(Debug)]
struct FrameResources {
    smallest: BTreeMap<String, ProjectedFrame>,
    total: usize,
}

impl<'de> Deserialize<'de> for FrameResources {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct FrameResourcesVisitor;

        impl<'de> Visitor<'de> for FrameResourcesVisitor {
            type Value = FrameResources;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an array of Skylight frame resources")
            }

            fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut seen = HashSet::new();
                let mut smallest = BTreeMap::new();
                let mut total = 0usize;

                while let Some(JsonObject(resource)) =
                    sequence.next_element::<JsonObject<FrameResource>>()?
                {
                    if resource.id.is_empty() || resource.id.len() > MAX_ID_BYTES {
                        return Err(serde::de::Error::custom("invalid frame identifier"));
                    }
                    if !seen.insert(resource.id.clone()) {
                        return Err(serde::de::Error::custom("duplicate frame identifier"));
                    }
                    total = total
                        .checked_add(1)
                        .ok_or_else(|| serde::de::Error::custom("too many frame resources"))?;

                    let should_retain = smallest.len() < MAX_FRAMES
                        || smallest
                            .last_key_value()
                            .is_some_and(|(largest, _)| resource.id < *largest);
                    if should_retain {
                        let projected = resource.into_projected();
                        smallest.insert(projected.id.clone(), projected);
                        if smallest.len() > MAX_FRAMES {
                            smallest.pop_last();
                        }
                    }
                }

                Ok(FrameResources { smallest, total })
            }
        }

        deserializer.deserialize_seq(FrameResourcesVisitor)
    }
}

impl FrameResource {
    fn into_projected(self) -> ProjectedFrame {
        let FrameAttributes { name, label } = self.attributes.0;
        let selected_name = name
            .filter(|name| !name.is_empty())
            .or_else(|| label.filter(|label| !label.is_empty()));
        let (name, name_truncated) = match selected_name {
            Some(name) => {
                let (name, truncated) = truncate_name(&name);
                (Some(name), truncated)
            }
            None => (None, false),
        };
        ProjectedFrame {
            id: self.id,
            name,
            name_truncated,
        }
    }
}

fn project_frames(resources: FrameResources) -> Result<Value, ProviderError> {
    let total = resources.total;
    let mut selected = Vec::with_capacity(resources.smallest.len());
    for frame in resources.smallest.into_values() {
        selected.push(frame);
        let encoded = serde_json::to_vec(&FramesOutput::new(&selected, total))
            .map_err(|_| invalid_response())?;
        if encoded.len() > MAX_PROJECTED_OUTPUT_BYTES {
            selected.pop();
            break;
        }
    }

    let output = serde_json::to_value(FramesOutput::new(&selected, total))
        .map_err(|_| invalid_response())?;
    bounded_output(output)
}

fn truncate_name(name: &str) -> (String, bool) {
    if name.len() <= MAX_NAME_BYTES {
        return (name.to_owned(), false);
    }
    let budget = MAX_NAME_BYTES - NAME_TRUNCATION_MARKER.len();
    let mut end = budget;
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    (format!("{}{NAME_TRUNCATION_MARKER}", &name[..end]), true)
}

fn validate_id(id: &str) -> Result<(), ProviderError> {
    if id.is_empty() || id.len() > MAX_ID_BYTES {
        return Err(invalid_response());
    }
    Ok(())
}

fn decode_account(body: &[u8]) -> Result<AccountEnvelope, ProviderError> {
    // Decode directly so serde's generated map visitors reject duplicate known members instead of
    // allowing `Value`'s last-member-wins behavior to hide malformed data.
    serde_json::from_slice::<JsonObject<AccountEnvelope>>(body)
        .map(|object| object.0)
        .map_err(|_| invalid_response())
}

fn decode_frames(body: &[u8]) -> Result<FramesEnvelope, ProviderError> {
    // `FrameResources` consumes the array incrementally; all parse and visitor detail collapses to
    // the single stable invalid-response failure at this boundary.
    serde_json::from_slice::<JsonObject<FramesEnvelope>>(body)
        .map(|object| object.0)
        .map_err(|_| invalid_response())
}

fn bounded_output(output: Value) -> Result<Value, ProviderError> {
    let length = serde_json::to_vec(&output)
        .map_err(|_| invalid_response())?
        .len();
    if length > MAX_PROJECTED_OUTPUT_BYTES {
        return Err(invalid_response());
    }
    Ok(output)
}

fn retry_after(headers: &[Header]) -> Option<u64> {
    let mut values = headers
        .iter()
        .filter(|h| h.name.eq_ignore_ascii_case("retry-after"));
    let bytes = values.next()?.value.trim_ascii();
    if values.next().is_some() || bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    bytes.iter().try_fold(0u64, |n, b| {
        n.checked_mul(10)?.checked_add(u64::from(b - b'0'))
    })
}

fn status_error(status: u16, write: bool, headers: &[Header]) -> ProviderError {
    match status {
        401 => ProviderError::Fixed(
            Code::new("reauth-required"),
            "the broker credential must be replaced or re-enrolled",
        ),
        403 => ProviderError::Fixed(
            Code::new("forbidden"),
            "Skylight refused this private API call",
        ),
        404 => ProviderError::Fixed(
            Code::new("not-found"),
            "the private API resource was not found",
        ),
        422 => ProviderError::Fixed(
            Code::new("refused-input"),
            "Skylight refused the input (422) and changed nothing; check it against the command's --help",
        ),
        429 => ProviderError::RateLimited(retry_after(headers)),
        400..=499 if write => ProviderError::RefusedChange(status),
        _ if write => ProviderError::UnconfirmedWrite(Some(status)),
        _ => ProviderError::ReadStatus(status),
    }
}

#[cfg(test)]
fn unknown_capability() -> ProviderError {
    ProviderError::Fixed(
        Code::new("unknown-capability"),
        "unsupported Skylight private capability",
    )
}

fn invalid_input() -> ProviderError {
    ProviderError::Fixed(
        Code::INVALID_INPUT,
        "the input does not match the capability's input schema",
    )
}

fn invalid_request() -> ProviderError {
    ProviderError::Fixed(
        Code::new("invalid-request"),
        "could not construct the fixed Skylight request",
    )
}

fn http_failed() -> ProviderError {
    ProviderError::Fixed(Code::new("http-failed"), "broker HTTP request failed")
}

fn invalid_response() -> ProviderError {
    ProviderError::Fixed(
        Code::new("invalid-response"),
        "the private API returned an invalid response",
    )
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use dekopon_provider_sdk::provider::{
        self, Header, HttpError, HttpErrorCode, Request, Response,
    };
    use dekopon_provider_sdk::{EffectKind, RiskLevel};
    use serde_json::{Map, Value, json};

    use super::{
        ACCEPT_JSON, ACCOUNT_CAPABILITY, FRAMES_CAPABILITY, MAX_COMPONENT_OUTPUT_BYTES, MAX_FRAMES,
        MAX_ID_BYTES, MAX_NAME_BYTES, MAX_PROJECTED_OUTPUT_BYTES, MAX_RESPONSE_BODY_BYTES,
        NAME_TRUNCATION_MARKER, SKYLIGHT_API_VERSION, SkylightPrivate, USER_AGENT, invoke_with,
    };

    fn capability(value: &str) -> dekopon_provider_sdk::CapabilityId {
        value.parse().expect("valid capability fixture")
    }

    fn json_response(status: u16, body: Value) -> Response {
        Response {
            status,
            headers: Vec::new(),
            body: serde_json::to_vec(&body).expect("mock response serializes"),
        }
    }

    fn raw_response(status: u16, body: &[u8]) -> Response {
        Response {
            status,
            headers: Vec::new(),
            body: body.to_vec(),
        }
    }

    pub(super) fn assert_fixed_request(request: &Request, expected_uri: &str) {
        assert_eq!(request.method, "GET");
        assert_eq!(request.uri, expected_uri);
        assert!(request.body.is_empty());
        assert_eq!(
            request.headers,
            vec![
                Header::text("accept", ACCEPT_JSON).expect("fixed accept header"),
                Header::text("user-agent", USER_AGENT).expect("fixed user-agent header"),
                Header::text("skylight-api-version", SKYLIGHT_API_VERSION)
                    .expect("fixed api-version header"),
            ]
        );
        for denied in ["authorization", "cookie", "content-type"] {
            assert!(
                !request
                    .headers
                    .iter()
                    .any(|header| header.name.eq_ignore_ascii_case(denied)),
                "guest set denied header {denied}"
            );
        }
    }

    fn invoke_json(capability_id: &str, body: Value) -> Result<Value, super::ProviderError> {
        invoke_with(&capability(capability_id), json!({}), |_| {
            Ok(json_response(200, body))
        })
    }

    fn assert_invalid_response(body: Value) {
        let error = match invoke_json(FRAMES_CAPABILITY, body.clone()) {
            Ok(output) => panic!("fixture was unexpectedly accepted: {body}; output: {output}"),
            Err(error) => error,
        };
        assert_eq!(error.code(), "invalid-response");
        assert_eq!(
            error.to_string(),
            "the private API returned an invalid response"
        );
    }

    #[test]
    fn manifest_keeps_every_read_read_only_and_every_write_an_external_write() {
        let manifest = provider::manifest::<SkylightPrivate>().unwrap();
        assert_eq!(manifest.id.as_str(), "skylight-private");
        assert_eq!(manifest.command_words, ["skylight"]);
        let media = super::household::MEDIA_READS.map(super::household::Read::capability);
        let reads: Vec<_> = [ACCOUNT_CAPABILITY, FRAMES_CAPABILITY]
            .into_iter()
            .chain(super::household::READS.map(super::household::Read::capability))
            .collect();
        let writes = [
            ("skylight-private.calendar.events.create", RiskLevel::High),
            ("skylight-private.calendar.events.update", RiskLevel::High),
            (
                "skylight-private.calendar.events.delete",
                RiskLevel::Critical,
            ),
            ("skylight-private.list.items.create", RiskLevel::High),
            ("skylight-private.list.items.update", RiskLevel::High),
            ("skylight-private.list.items.complete", RiskLevel::High),
            ("skylight-private.list.items.delete", RiskLevel::Critical),
            ("skylight-private.lists.create", RiskLevel::High),
            ("skylight-private.lists.update", RiskLevel::High),
            ("skylight-private.lists.delete", RiskLevel::Critical),
            ("skylight-private.categories.create", RiskLevel::High),
            (
                "skylight-private.categories.find-or-create",
                RiskLevel::High,
            ),
            ("skylight-private.categories.update", RiskLevel::High),
            ("skylight-private.categories.delete", RiskLevel::Critical),
            ("skylight-private.tasks.create", RiskLevel::High),
            ("skylight-private.tasks.update", RiskLevel::High),
            ("skylight-private.tasks.complete", RiskLevel::High),
            ("skylight-private.tasks.delete", RiskLevel::Critical),
        ];
        assert_eq!(
            manifest
                .capabilities
                .iter()
                .map(|capability| capability.id.as_str())
                .collect::<Vec<_>>(),
            reads
                .iter()
                .copied()
                .chain(writes.map(|(id, _)| id))
                .chain(media)
                .collect::<Vec<_>>()
        );
        let empty_schema = json!({
            "type": "object",
            "additionalProperties": false
        });
        for capability in &manifest.capabilities {
            let id = capability.id.as_str();
            if reads.contains(&id) || media.contains(&id) {
                assert_eq!(capability.effect, EffectKind::ReadOnly, "{id}");
                assert_eq!(capability.risk, RiskLevel::Medium, "{id}");
            } else {
                // Not ReadOnly, so the broker never adds it to `skylight-private:read-only`.
                assert_eq!(capability.effect, EffectKind::ExternalWrite, "{id}");
                let (_, risk) = writes.iter().find(|(write, _)| *write == id).unwrap();
                assert_eq!(capability.risk, *risk, "{id}");
            }
            if [ACCOUNT_CAPABILITY, FRAMES_CAPABILITY].contains(&id) {
                assert_eq!(capability.input_schema, empty_schema);
            }
            assert_eq!(
                capability.input_schema["additionalProperties"], false,
                "{id}"
            );
            assert!(!id.contains("write"));
            assert!(!id.contains("request"));
            assert!(!id.contains("api"));
        }
    }

    #[test]
    fn unknown_non_object_and_extra_field_inputs_never_send() {
        let error = invoke_with(
            &capability("skylight.private.unknown"),
            json!({"endpoint": "sentinel"}),
            |_| unreachable!("unknown capability must not call HTTP"),
        )
        .expect_err("unknown capability fails");
        assert_eq!(error.code(), "unknown-capability");

        for capability_id in [ACCOUNT_CAPABILITY, FRAMES_CAPABILITY] {
            for input in [
                Value::Null,
                json!([]),
                json!(true),
                json!(7),
                json!("not-an-object"),
            ] {
                let error = invoke_with(&capability(capability_id), input, |_| {
                    unreachable!("non-object input must not call HTTP")
                })
                .expect_err("non-object input fails");
                assert_eq!(error.code(), "invalid-input");
            }

            for field in [
                "endpoint",
                "url",
                "URL",
                "path",
                "method",
                "token",
                "accountId",
                "frameId",
                "query",
                "headers",
                "body",
            ] {
                let mut fields = Map::new();
                fields.insert(field.to_owned(), json!("caller-controlled-sentinel"));
                let error = invoke_with(&capability(capability_id), Value::Object(fields), |_| {
                    unreachable!("extra field must not call HTTP")
                })
                .expect_err("extra field fails");
                assert_eq!(error.code(), "invalid-input", "accepted {field}");
            }
        }
    }

    #[test]
    fn account_uses_one_exact_fixed_request_and_projects_only_the_id() {
        let calls = Cell::new(0);
        let output = invoke_with(&capability(ACCOUNT_CAPABILITY), json!({}), |request| {
            calls.set(calls.get() + 1);
            assert_fixed_request(&request, "https://app.ourskylight.com/api/user");
            Ok(json_response(
                200,
                json!({
                    "data": {
                        "id": "account-7",
                        "type": "users",
                        "attributes": {
                            "name": "private-name-sentinel",
                            "email": "email-sentinel@example.invalid",
                            "billing": "billing-sentinel",
                            "subscriptions": ["subscription-sentinel"],
                            "bearerToken": "bearer-token-sentinel",
                            "refreshToken": "refresh-token-sentinel"
                        },
                        "relationships": {"sessions": {"data": "session-sentinel"}},
                        "links": {"self": "absolute-link-sentinel"}
                    },
                    "included": [{"activationCode": "activation-code-sentinel"}]
                }),
            ))
        })
        .expect("valid account response succeeds");

        assert_eq!(calls.get(), 1, "the provider must not retry");
        assert_eq!(output, json!({"account": {"id": "account-7"}}));
        let encoded = output.to_string();
        for sentinel in [
            "private-name-sentinel",
            "email-sentinel",
            "billing-sentinel",
            "subscription-sentinel",
            "bearer-token-sentinel",
            "refresh-token-sentinel",
            "session-sentinel",
            "absolute-link-sentinel",
            "activation-code-sentinel",
        ] {
            assert!(!encoded.contains(sentinel), "output leaked {sentinel}");
        }
    }

    #[test]
    fn account_rejects_missing_empty_non_string_and_oversized_ids() {
        for body in [
            json!({"data": {}}),
            json!({"data": {"id": ""}}),
            json!({"data": {"id": 7}}),
            json!({"data": {"id": "x".repeat(MAX_ID_BYTES + 1)}}),
            json!({"data": []}),
            json!({"data": ["account-id"]}),
            json!([{"data": {"id": "account-id"}}]),
        ] {
            let error = invoke_json(ACCOUNT_CAPABILITY, body).expect_err("identity must fail");
            assert_eq!(error.code(), "invalid-response");
        }
    }

    #[test]
    fn frames_use_one_exact_fixed_request_and_project_sorted_names() {
        let calls = Cell::new(0);
        let output = invoke_with(&capability(FRAMES_CAPABILITY), json!({}), |request| {
            calls.set(calls.get() + 1);
            assert_fixed_request(&request, "https://app.ourskylight.com/api/frames");
            Ok(json_response(
                200,
                json!({
                    "data": [
                        {"id": "frame-c", "attributes": {}},
                        {"id": "frame-a", "attributes": {"name": "Kitchen", "label": "ignored"}},
                        {"id": "frame-b", "attributes": {"name": "", "label": "Family"}}
                    ]
                }),
            ))
        })
        .expect("valid frame list succeeds");

        assert_eq!(calls.get(), 1, "the provider must not retry");
        assert_eq!(
            output,
            json!({
                "frames": [
                    {"id": "frame-a", "name": "Kitchen", "nameTruncated": false},
                    {"id": "frame-b", "name": "Family", "nameTruncated": false},
                    {"id": "frame-c", "nameTruncated": false}
                ],
                "truncated": false
            })
        );
    }

    #[test]
    fn frames_reject_duplicate_and_malformed_identities() {
        for body in [
            json!({"data": [{"id": "same"}, {"id": "same"}]}),
            json!({"data": [{}]}),
            json!({"data": [{"id": ""}]}),
            json!({"data": [{"id": 1}]}),
            json!({"data": [{"id": "x".repeat(MAX_ID_BYTES + 1)}]}),
            json!({"data": [null]}),
            json!({"data": [["frame-id", {}]]}),
        ] {
            assert_invalid_response(body);
        }
    }

    #[test]
    fn frames_reject_invalid_envelopes_and_wrong_known_field_types() {
        for body in [
            json!({}),
            json!({"data": {}}),
            json!({"data": null}),
            json!([[{"id": "1"}]]),
            json!({"data": [{"id": "1", "attributes": null}]}),
            json!({"data": [{"id": "1", "attributes": []}]}),
            json!({"data": [{"id": "1", "attributes": {"name": null}}]}),
            json!({"data": [{"id": "1", "attributes": {"name": 7}}]}),
            json!({"data": [{"id": "1", "attributes": {"label": false}}]}),
        ] {
            assert_invalid_response(body);
        }
    }

    #[test]
    fn an_empty_frame_array_is_a_valid_complete_projection() {
        assert_eq!(
            invoke_json(FRAMES_CAPABILITY, json!({"data": []})).expect("empty list succeeds"),
            json!({"frames": [], "truncated": false})
        );
    }

    #[test]
    fn frame_count_is_capped_after_stable_id_sorting() {
        let data = (0..(MAX_FRAMES + 3))
            .rev()
            .map(|index| json!({"id": format!("frame-{index:02}")}))
            .collect::<Vec<_>>();
        let output = invoke_json(FRAMES_CAPABILITY, json!({"data": data}))
            .expect("bounded frame list succeeds");
        let frames = output["frames"].as_array().expect("frames are an array");
        assert_eq!(frames.len(), MAX_FRAMES);
        assert_eq!(output["recordsOmitted"], 3);
        assert_eq!(frames[0]["id"], "frame-00");
        assert_eq!(frames[MAX_FRAMES - 1]["id"], "frame-31");
        assert_eq!(output["truncated"], true);
    }

    #[test]
    fn frame_output_budget_omits_whole_records_and_marks_truncation() {
        let data = (0..MAX_FRAMES)
            .map(|index| {
                let mut id = format!("{index:02}");
                id.push_str(&"\0".repeat(MAX_ID_BYTES - id.len()));
                json!({
                    "id": id,
                    "attributes": {"name": "\u{0001}".repeat(MAX_NAME_BYTES)}
                })
            })
            .collect::<Vec<_>>();
        let body = serde_json::to_vec(&json!({"data": data})).expect("fixture serializes");
        assert!(
            body.len() <= MAX_RESPONSE_BODY_BYTES,
            "fixture stays response-bounded"
        );
        let output = invoke_with(&capability(FRAMES_CAPABILITY), json!({}), |_| {
            Ok(raw_response(200, &body))
        })
        .expect("output-budget truncation succeeds");
        let frames = output["frames"].as_array().expect("frames are an array");
        assert!(!frames.is_empty());
        assert!(frames.len() < MAX_FRAMES);
        assert_eq!(output["recordsOmitted"], MAX_FRAMES - frames.len());
        assert_eq!(output["truncated"], true);
        assert!(
            serde_json::to_vec(&output)
                .expect("output serializes")
                .len()
                <= MAX_PROJECTED_OUTPUT_BYTES
        );
        let component = json!({"outcome": "succeeded", "output": output});
        assert!(
            serde_json::to_vec(&component)
                .expect("component response serializes")
                .len()
                < MAX_COMPONENT_OUTPUT_BYTES
        );
    }

    #[test]
    fn frame_names_are_utf8_safe_and_include_the_truncation_marker() {
        let split_boundary = format!("{}😀tail", "a".repeat(252));
        let exact_boundary = "é".repeat(MAX_NAME_BYTES / 2);
        let output = invoke_json(
            FRAMES_CAPABILITY,
            json!({
                "data": [
                    {"id": "1", "attributes": {"name": split_boundary}},
                    {"id": "2", "attributes": {"name": exact_boundary}}
                ]
            }),
        )
        .expect("bounded names succeed");
        let truncated = output["frames"][0]["name"]
            .as_str()
            .expect("name is present");
        assert!(truncated.ends_with(NAME_TRUNCATION_MARKER));
        assert!(truncated.len() <= MAX_NAME_BYTES);
        assert!(truncated.is_char_boundary(truncated.len()));
        assert_eq!(output["frames"][0]["nameTruncated"], true);
        assert!(output.get("recordsOmitted").is_none());
        assert_eq!(output["frames"][1]["name"], exact_boundary);
        assert_eq!(output["frames"][1]["nameTruncated"], false);
    }

    #[test]
    fn private_and_secret_sentinel_fields_never_enter_frame_output() {
        let output = invoke_json(
            FRAMES_CAPABILITY,
            json!({
                "data": [{
                    "id": "frame-safe",
                    "type": "frame",
                    "attributes": {
                        "name": "Visible name",
                        "email": "email-value-sentinel",
                        "bearerToken": "bearer-value-sentinel",
                        "refreshToken": "refresh-value-sentinel",
                        "activationCode": "activation-value-sentinel",
                        "serial": "serial-value-sentinel",
                        "billing": "billing-value-sentinel",
                        "events": ["event-value-sentinel"],
                        "tasks": ["task-value-sentinel"],
                        "mediaUrl": "media-url-value-sentinel"
                    },
                    "links": {"self": "absolute-link-value-sentinel"},
                    "relationships": {"owner": {"data": "relationship-value-sentinel"}}
                }],
                "included": [{"attributes": "included-attributes-value-sentinel"}]
            }),
        )
        .expect("unknown private fields are ignored");
        assert_eq!(
            output,
            json!({
                "frames": [{
                    "id": "frame-safe",
                    "name": "Visible name",
                    "nameTruncated": false
                }],
                "truncated": false
            })
        );
        let sentinels = [
            "email-value-sentinel",
            "bearer-value-sentinel",
            "refresh-value-sentinel",
            "activation-value-sentinel",
            "serial-value-sentinel",
            "billing-value-sentinel",
            "event-value-sentinel",
            "task-value-sentinel",
            "media-url-value-sentinel",
            "absolute-link-value-sentinel",
            "relationship-value-sentinel",
            "included-attributes-value-sentinel",
        ];
        let encoded = output.to_string();
        for sentinel in sentinels {
            assert!(!encoded.contains(sentinel), "output leaked {sentinel}");
        }

        let error = invoke_json(
            FRAMES_CAPABILITY,
            json!({
                "data": [{
                    "id": "",
                    "attributes": {"email": sentinels[0], "bearerToken": sentinels[1]},
                    "relationships": {"owner": sentinels[10]}
                }]
            }),
        )
        .expect_err("malformed identity fails without reflecting its resource");
        let rendered = format!("{} {error}", error.code());
        for sentinel in sentinels {
            assert!(!rendered.contains(sentinel), "error leaked {sentinel}");
        }
    }

    #[test]
    fn statuses_and_invalid_bodies_map_to_stable_failures_without_retry() {
        for (status, expected) in [
            (401, "reauth-required"),
            (403, "forbidden"),
            (404, "not-found"),
            (429, "rate-limited"),
            (418, "unexpected-status"),
            (500, "unexpected-status"),
        ] {
            let calls = Cell::new(0);
            let error = invoke_with(&capability(ACCOUNT_CAPABILITY), json!({}), |_| {
                calls.set(calls.get() + 1);
                Ok(raw_response(status, b"response-body-secret-sentinel"))
            })
            .expect_err("non-200 must fail");
            assert_eq!(calls.get(), 1, "status {status} was retried");
            assert_eq!(error.code(), expected, "status {status}");
            if status == 418 {
                assert_eq!(error.to_string(), "Skylight answered 418");
            }
            assert!(!error.to_string().contains("response-body-secret-sentinel"));
        }

        for body in [b"not json".as_slice(), br#"{"data":null}"#.as_slice()] {
            let error = invoke_with(&capability(ACCOUNT_CAPABILITY), json!({}), |_| {
                Ok(raw_response(200, body))
            })
            .expect_err("invalid response must fail");
            assert_eq!(error.code(), "invalid-response");
        }

        let oversized = vec![b'x'; MAX_RESPONSE_BODY_BYTES + 1];
        let error = invoke_with(&capability(ACCOUNT_CAPABILITY), json!({}), |_| {
            Ok(raw_response(200, &oversized))
        })
        .expect_err("oversized response must fail before decoding");
        assert_eq!(error.code(), "invalid-response");
    }

    #[test]
    fn read_transport_failures_name_timeouts_and_connection_failures_without_raw_detail() {
        let detail = concat!(
            "raw-host-sentinel raw-path-sentinel raw-header-sentinel ",
            "raw-body-sentinel credential-value-sentinel raw-error-sentinel"
        );
        for code in [
            HttpErrorCode::InvalidMethod,
            HttpErrorCode::InvalidUri,
            HttpErrorCode::InvalidHeader,
            HttpErrorCode::RequestTooLarge,
            HttpErrorCode::Denied,
            HttpErrorCode::HostCallLimit,
            HttpErrorCode::Dns,
            HttpErrorCode::Connect,
            HttpErrorCode::Tls,
            HttpErrorCode::Timeout,
            HttpErrorCode::Protocol,
            HttpErrorCode::ResponseTooLarge,
            HttpErrorCode::Internal,
        ] {
            let calls = Cell::new(0);
            let error = invoke_with(&capability(FRAMES_CAPABILITY), json!({}), |_| {
                calls.set(calls.get() + 1);
                Err(HttpError {
                    code,
                    message: detail.repeat(64),
                })
            })
            .expect_err("transport failure must fail");
            assert_eq!(calls.get(), 1, "transport failure was retried");
            assert_eq!(error.code(), "http-failed");
            let (exit, expected) = match code {
                HttpErrorCode::Dns => (1, "couldn't reach Skylight (dns); nothing was sent"),
                HttpErrorCode::Connect => {
                    (1, "couldn't reach Skylight (connect); nothing was sent")
                }
                HttpErrorCode::Tls => (1, "couldn't reach Skylight (tls); nothing was sent"),
                HttpErrorCode::Timeout => (124, "Skylight didn't answer in time"),
                _ => (1, "broker HTTP request failed"),
            };
            assert_eq!(error.to_string(), expected);
            assert_eq!(provider::Failure::code(&error).status().get(), exit);
        }
    }

    #[test]
    fn typed_manifest_has_exact_provider_and_authority() {
        let manifest = provider::manifest::<SkylightPrivate>().unwrap();
        assert_eq!(manifest.id.as_str(), "skylight-private");
        assert_eq!(manifest.command_words, ["skylight"]);
        assert_eq!(manifest.capabilities.len(), 35);
        for capability in &manifest.capabilities {
            assert!(capability.id.as_str().starts_with("skylight-private."));
        }
    }

    #[test]
    fn every_failure_code_and_message_is_pinned() {
        let failures = [
            super::unknown_capability(),
            super::invalid_input(),
            super::household::invalid_event_time(),
            super::household::invalid_list_color(),
            super::invalid_request(),
            super::http_failed(),
            super::invalid_response(),
            super::status_error(401, false, &[]),
            super::status_error(403, false, &[]),
            super::status_error(404, false, &[]),
            super::status_error(422, false, &[]),
            super::status_error(429, false, &[]),
            super::status_error(500, false, &[]),
        ];
        let expected = [
            (
                "unknown-capability",
                "unsupported Skylight private capability",
            ),
            (
                "invalid-input",
                "the input does not match the capability's input schema",
            ),
            (
                "invalid-input",
                "an event time is a date like 2027-01-05, or a clock time with Z or an offset like 2027-01-05T15:00:00-05:00; the timezone (--tz) does not set the offset",
            ),
            (
                "invalid-input",
                "a new list's color is #RRGGBB, quoted in a shell: --color '#5B8DEF'",
            ),
            (
                "invalid-request",
                "could not construct the fixed Skylight request",
            ),
            ("http-failed", "broker HTTP request failed"),
            (
                "invalid-response",
                "the private API returned an invalid response",
            ),
            (
                "reauth-required",
                "the broker credential must be replaced or re-enrolled",
            ),
            ("forbidden", "Skylight refused this private API call"),
            ("not-found", "the private API resource was not found"),
            (
                "refused-input",
                "Skylight refused the input (422) and changed nothing; check it against the command's --help",
            ),
            (
                "rate-limited",
                "Skylight's rate limit was reached. Wait before trying again.",
            ),
            (
                "unexpected-status",
                "Skylight answered 500; try again later",
            ),
        ];
        for (failure, (code, message)) in failures.iter().zip(expected) {
            assert_eq!(failure.code(), code);
            assert_eq!(failure.to_string(), message);
        }
    }

    #[test]
    fn selector_transport_and_credential_aliases_are_all_omitted() {
        let aliases = [
            "selector",
            "selectors",
            "account",
            "accountId",
            "frame",
            "frameId",
            "pagination",
            "page",
            "cursor",
            "limit",
            "include",
            "deleted",
            "includeDeleted",
            "endpoint",
            "url",
            "URL",
            "host",
            "hostname",
            "authority",
            "path",
            "method",
            "query",
            "header",
            "headers",
            "body",
            "authorization",
            "credential",
            "credentials",
            "token",
            "bearer",
            "bearerToken",
            "cookie",
        ];
        for capability_id in [ACCOUNT_CAPABILITY, FRAMES_CAPABILITY] {
            for alias in aliases {
                let error = invoke_with(
                    &capability(capability_id),
                    json!({(alias): "caller-controlled-sentinel"}),
                    |_| unreachable!("an alias must fail before HTTP"),
                )
                .expect_err("all aliases are rejected");
                assert_eq!(error.code(), "invalid-input", "accepted {alias}");
            }
        }
        let error = invoke_with(&capability("skylight.private.unknown"), Value::Null, |_| {
            unreachable!("an unknown capability must fail before input decoding")
        })
        .expect_err("unknown capability takes precedence");
        assert_eq!(error.code(), "unknown-capability");
    }

    #[test]
    fn multibyte_ids_use_exact_128_byte_boundaries() {
        let exact_two_byte = "é".repeat(MAX_ID_BYTES / 2);
        let oversized_two_byte = format!("{exact_two_byte}é");
        let exact_four_byte = "😀".repeat(MAX_ID_BYTES / 4);
        let oversized_four_byte = format!("{exact_four_byte}😀");

        for id in [&exact_two_byte, &exact_four_byte] {
            assert_eq!(id.len(), MAX_ID_BYTES);
            assert_eq!(
                invoke_json(ACCOUNT_CAPABILITY, json!({"data": {"id": id}}))
                    .expect("an exact-boundary account ID succeeds"),
                json!({"account": {"id": id}})
            );
            assert_eq!(
                invoke_json(FRAMES_CAPABILITY, json!({"data": [{"id": id}]}))
                    .expect("an exact-boundary frame ID succeeds"),
                json!({
                    "frames": [{"id": id, "nameTruncated": false}],
                    "truncated": false
                })
            );
        }

        for id in [oversized_two_byte, oversized_four_byte] {
            assert!(id.len() > MAX_ID_BYTES);
            let account = invoke_json(ACCOUNT_CAPABILITY, json!({"data": {"id": id}}))
                .expect_err("an oversized account ID fails");
            assert_eq!(account.code(), "invalid-response");
            let frames = invoke_json(FRAMES_CAPABILITY, json!({"data": [{"id": id}]}))
                .expect_err("an oversized frame ID fails");
            assert_eq!(frames.code(), "invalid-response");
        }
    }

    #[test]
    fn actual_sdk_success_envelope_stays_below_the_committed_ceiling() {
        let data = (0..MAX_FRAMES)
            .map(|index| {
                let mut id = format!("{index:02}");
                id.push_str(&"\0".repeat(MAX_ID_BYTES - id.len()));
                json!({
                    "id": id,
                    "attributes": {"name": "\u{0001}".repeat(MAX_NAME_BYTES)}
                })
            })
            .collect::<Vec<_>>();
        let output = invoke_json(FRAMES_CAPABILITY, json!({"data": data}))
            .expect("the worst-case bounded projection succeeds");
        let encoded = serde_json::to_vec(&output).expect("stdout JSON serializes");
        assert!(encoded.len() + 1 < MAX_COMPONENT_OUTPUT_BYTES);
        let decoded: Value = serde_json::from_slice(&encoded).expect("stdout JSON round-trips");
        assert_eq!(decoded, output);
    }

    #[test]
    fn duplicate_known_response_members_fail_closed() {
        let fixtures: [(&str, &[u8]); 8] = [
            (
                ACCOUNT_CAPABILITY,
                br#"{"data":{"id":"first","id":"accepted"}}"#,
            ),
            (
                ACCOUNT_CAPABILITY,
                br#"{"data":{"id":null,"id":"accepted"}}"#,
            ),
            (
                ACCOUNT_CAPABILITY,
                br#"{"data":{"id":"first"},"data":{"id":"accepted"}}"#,
            ),
            (
                FRAMES_CAPABILITY,
                br#"{"data":[],"data":[{"id":"accepted"}]}"#,
            ),
            (
                FRAMES_CAPABILITY,
                br#"{"data":[{"id":"first","id":"accepted"}]}"#,
            ),
            (
                FRAMES_CAPABILITY,
                br#"{"data":[{"id":"frame","attributes":{},"attributes":{"name":"accepted"}}]}"#,
            ),
            (
                FRAMES_CAPABILITY,
                br#"{"data":[{"id":"frame","attributes":{"name":null,"name":"accepted"}}]}"#,
            ),
            (
                FRAMES_CAPABILITY,
                br#"{"data":[{"id":"frame","attributes":{"label":"accepted","label":null}}]}"#,
            ),
        ];

        for (capability_id, body) in fixtures {
            let calls = Cell::new(0);
            let error = invoke_with(&capability(capability_id), json!({}), |_| {
                calls.set(calls.get() + 1);
                Ok(raw_response(200, body))
            })
            .expect_err("a duplicate known response member must fail closed");
            assert_eq!(calls.get(), 1);
            assert_eq!(error.code(), "invalid-response");
            assert_eq!(
                error.to_string(),
                "the private API returned an invalid response"
            );
        }
    }
}
