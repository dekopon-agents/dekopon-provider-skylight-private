//! Pure CLI parsing: no HTTP or piped data is read before broker authorization.
use clap::{
    Parser, Subcommand,
    builder::{PossibleValue, TypedValueParser},
    error::ErrorKind,
};
use dekopon_provider_sdk::provider::{Capability, Proposal, Usage};

use crate::{
    Account, AlbumMessageIds, AlbumMessages, Albums, Categories, CategoryCreate, CategoryDelete,
    CategoryFindOrCreate, CategoryUpdate, EventCreate, EventDelete, EventUpdate, Events, Frames,
    ItemComplete, ItemCreate, ItemDelete, ItemUpdate, Items, List, ListCreate, ListDelete,
    ListUpdate, Lists, Message, MessageComments, MessageLikes, Messages, MonthInReview,
    MonthInReviews, SkylightPrivate, TaskComplete, TaskCreate, TaskDelete, TaskUpdate, Tasks,
    household,
};

#[derive(Debug, Parser)]
#[command(
    name = "skylight",
    about = "Unsupported private Skylight household reads and calendar event, list, list item, category and chore writes over broker HTTP",
    disable_version_flag = true
)]
pub struct Args {
    #[command(subcommand)]
    command: Command,
}

/// The fixed words a flag takes, shared with the input schema. clap's own word check repeats the
/// refused value; this one names only the flag and its words.
#[derive(Clone)]
struct OneOf(&'static [&'static str]);

impl TypedValueParser for OneOf {
    type Value = String;

    fn parse_ref(
        &self,
        cmd: &clap::Command,
        arg: Option<&clap::Arg>,
        value: &std::ffi::OsStr,
    ) -> Result<String, clap::Error> {
        if let Some(word) = self.0.iter().find(|word| value == **word) {
            return Ok((*word).to_owned());
        }
        let flag = arg.and_then(clap::Arg::get_long).unwrap_or_default();
        let message = format!("--{flag} takes {}", self.0.join(" or "));
        Err(cmd.clone().error(ErrorKind::InvalidValue, message))
    }

    fn possible_values(&self) -> Option<Box<dyn Iterator<Item = PossibleValue> + '_>> {
        Some(Box::new(self.0.iter().map(PossibleValue::new)))
    }
}

#[derive(Debug, Subcommand)]
enum Command {
    Account,
    Frames,
    /// Shows the first page only, in one request.
    #[command(after_help = "Example:\n  skylight messages --frame FRAME_ID")]
    Messages {
        #[arg(long)]
        frame: String,
    },
    Message {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        message: String,
    },
    MessageLikes {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        message: String,
    },
    MessageComments {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        message: String,
    },
    Albums {
        #[arg(long)]
        frame: String,
    },
    AlbumMessages {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        album: String,
    },
    AlbumMessageIds {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        album: String,
    },
    MonthInReview {
        #[arg(long)]
        frame: String,
    },
    MonthInReviews {
        #[arg(long)]
        frame: String,
    },
    Categories {
        #[arg(long)]
        frame: String,
    },
    /// Lists calendar events in one request.
    #[command(after_help = format!("{}\n\nExample:\n  skylight events --frame FRAME_ID --from 2027-01-05 --to 2027-01-06 --tz UTC", household::EVENT_RANGE))]
    Events {
        #[arg(long)]
        frame: String,
        /// A date, like 2027-01-05.
        #[arg(long)]
        from: String,
        /// A date, like 2027-01-05.
        #[arg(long)]
        to: String,
        #[arg(long)]
        tz: String,
        /// One value, given whole with its commas.
        #[arg(long, value_parser = OneOf(&[household::EVENT_INCLUDE]))]
        include: Option<String>,
    },
    /// Lists tasks in one request.
    #[command(after_help = format!("{}\n\
Requests late tasks only with --include-late true and up-for-grabs tasks only with --include-up-for-grabs true.
The provider always requests {} with or without --filter. What the service leaves out is unknown.

Example:
  skylight tasks --frame FRAME_ID --after 2027-01-05 --before 2027-01-05", household::TASK_RANGE, household::TASK_FILTER))]
    Tasks {
        #[arg(long)]
        frame: String,
        /// A date, like 2027-01-05.
        #[arg(long)]
        after: String,
        /// A date, like 2027-01-05.
        #[arg(long)]
        before: String,
        #[arg(long)]
        include_late: Option<bool>,
        #[arg(long)]
        include_up_for_grabs: Option<bool>,
        #[arg(long, value_parser = OneOf(&[household::TASK_FILTER]))]
        filter: Option<String>,
    },
    Lists {
        #[arg(long)]
        frame: String,
    },
    ListShow {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        list: String,
    },
    ListItems {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        list: String,
    },
    /// Adds one calendar event, in one request.
    #[command(after_help = "\
Examples:
  skylight event-add --frame FRAME_ID --summary Dentist --starts-at 2027-01-05T15:00:00-05:00 --tz America/New_York
  skylight event-add --frame FRAME_ID --summary Holiday --starts-at 2027-01-05 --ends-at 2027-01-05 --all-day true")]
    EventAdd {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        summary: String,
        /// A date, or a clock time with Z or an offset: 2027-01-05T15:00:00-05:00.
        #[arg(long, value_name = "TIME")]
        starts_at: Option<String>,
        /// A date, or a clock time with Z or an offset: 2027-01-05T16:00:00-05:00.
        #[arg(long, value_name = "TIME")]
        ends_at: Option<String>,
        #[arg(long)]
        all_day: Option<bool>,
        #[arg(long)]
        tz: Option<String>,
        /// Repeat once per category identifier.
        #[arg(long)]
        category: Vec<String>,
        /// Repeat once per recurrence rule string.
        #[arg(long)]
        rrule: Vec<String>,
    },
    EventUpdate {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        event: String,
        #[arg(long)]
        summary: Option<String>,
        /// A date, or a clock time with Z or an offset: 2027-01-05T15:00:00-05:00.
        #[arg(long, value_name = "TIME")]
        starts_at: Option<String>,
        /// A date, or a clock time with Z or an offset: 2027-01-05T16:00:00-05:00.
        #[arg(long, value_name = "TIME")]
        ends_at: Option<String>,
        #[arg(long)]
        all_day: Option<bool>,
        #[arg(long)]
        tz: Option<String>,
    },
    EventDelete {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        event: String,
    },
    ListAdd {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        list: String,
        #[arg(long)]
        label: String,
        #[arg(long)]
        section: Option<String>,
    },
    ListItemUpdate {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        list: String,
        #[arg(long)]
        item: String,
        #[arg(long)]
        label: Option<String>,
        #[arg(long, value_parser = OneOf(&household::ITEM_STATUSES))]
        status: Option<String>,
        #[arg(long)]
        position: Option<u64>,
    },
    ListItemComplete {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        list: String,
        #[arg(long)]
        item: String,
        #[arg(long, value_parser = OneOf(&household::ITEM_STATUSES))]
        status: Option<String>,
    },
    ListItemDelete {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        list: String,
        #[arg(long)]
        item: String,
    },
    /// Creates one list, in one request.
    #[command(after_help = "\
Example:
  skylight list-create --frame FRAME_ID --label Errands --color '#5B8DEF' --kind to_do")]
    ListCreate {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        label: String,
        #[arg(long, value_name = "#RRGGBB")]
        color: String,
        #[arg(long, value_parser = OneOf(&household::LIST_KINDS))]
        kind: Option<String>,
    },
    ListUpdate {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        list: String,
        #[arg(long)]
        label: Option<String>,
        #[arg(long)]
        color: Option<String>,
        #[arg(long, value_parser = OneOf(&household::LIST_KINDS))]
        kind: Option<String>,
    },
    ListDelete {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        list: String,
    },
    CategoryAdd {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        label: String,
        #[arg(long)]
        color: String,
    },
    CategoryFindOrCreate {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        label: String,
        #[arg(long)]
        color: String,
    },
    CategoryUpdate {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        category: String,
        #[arg(long)]
        label: Option<String>,
        #[arg(long)]
        color: Option<String>,
    },
    CategoryDelete {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        category: String,
        #[arg(long)]
        reassign_to: Option<String>,
    },
    /// Adds one chore to one category, in one request.
    #[command(after_help = "\
Example:
  skylight chore-add --frame FRAME_ID --summary Dishes --start 2027-01-05 --status pending --recurring false --category CATEGORY_ID")]
    ChoreAdd {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        summary: String,
        /// A date, like 2027-01-05.
        #[arg(long)]
        start: Option<String>,
        #[arg(long)]
        reward_points: Option<u64>,
        /// A category identifier, from `skylight categories`.
        #[arg(long)]
        category: String,
        #[arg(long)]
        recurring: Option<bool>,
        /// Repeat once per recurrence rule string.
        #[arg(long)]
        rrule: Vec<String>,
        #[arg(long)]
        up_for_grabs: Option<bool>,
        #[arg(long)]
        emoji: Option<String>,
        #[arg(long, value_parser = OneOf(&household::TASK_STATUSES))]
        status: Option<String>,
    },
    ChoreUpdate {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        chore: String,
        #[arg(long)]
        summary: Option<String>,
        /// A date, like 2027-01-05.
        #[arg(long)]
        start: Option<String>,
        #[arg(long)]
        reward_points: Option<u64>,
        #[arg(long, value_parser = OneOf(&household::TASK_STATUSES))]
        status: Option<String>,
        #[arg(long)]
        category: Option<String>,
        #[arg(long)]
        emoji: Option<String>,
    },
    ChoreComplete {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        chore: String,
        #[arg(long, value_parser = OneOf(&household::TASK_STATUSES))]
        status: Option<String>,
        /// A date, like 2027-01-05.
        #[arg(long)]
        instance_date: Option<String>,
        #[arg(long)]
        category: Option<String>,
    },
    ChoreDelete {
        #[arg(long)]
        frame: String,
        #[arg(long)]
        chore: String,
    },
}

pub fn propose(args: Args) -> Result<Proposal<SkylightPrivate>, Usage> {
    let proposal = match args.command {
        Command::Account => Proposal::to::<Account>(crate::EmptyInput {}),
        Command::Frames => Proposal::to::<Frames>(crate::EmptyInput {}),
        Command::Messages { frame } => {
            checked::<Messages>(household::FrameInput::new(frame), |input| {
                household::Read::Messages.uri(input)
            })?
        }
        Command::Message { frame, message } => {
            checked::<Message>(household::MessageInput::new(frame, message), |input| {
                household::Read::Message.uri(input)
            })?
        }
        Command::MessageLikes { frame, message } => {
            checked::<MessageLikes>(household::MessageInput::new(frame, message), |input| {
                household::Read::MessageLikes.uri(input)
            })?
        }
        Command::MessageComments { frame, message } => {
            checked::<MessageComments>(household::MessageInput::new(frame, message), |input| {
                household::Read::MessageComments.uri(input)
            })?
        }
        Command::Albums { frame } => {
            checked::<Albums>(household::FrameInput::new(frame), |input| {
                household::Read::Albums.uri(input)
            })?
        }
        Command::AlbumMessages { frame, album } => {
            checked::<AlbumMessages>(household::AlbumInput::new(frame, album), |input| {
                household::Read::AlbumMessages.uri(input)
            })?
        }
        Command::AlbumMessageIds { frame, album } => {
            checked::<AlbumMessageIds>(household::AlbumInput::new(frame, album), |input| {
                household::Read::AlbumMessageIds.uri(input)
            })?
        }
        Command::MonthInReview { frame } => {
            checked::<MonthInReview>(household::FrameInput::new(frame), |input| {
                household::Read::MonthInReview.uri(input)
            })?
        }
        Command::MonthInReviews { frame } => {
            checked::<MonthInReviews>(household::FrameInput::new(frame), |input| {
                household::Read::MonthInReviews.uri(input)
            })?
        }
        Command::Categories { frame } => {
            checked::<Categories>(household::FrameInput::new(frame), |input| {
                household::Read::Categories.uri(input)
            })?
        }
        Command::Lists { frame } => checked::<Lists>(household::FrameInput::new(frame), |input| {
            household::Read::Lists.uri(input)
        })?,
        Command::ListShow { frame, list } => {
            checked::<List>(household::ListInput::new(frame, list), |input| {
                household::Read::List.uri(input)
            })?
        }
        Command::ListItems { frame, list } => {
            checked::<Items>(household::ListInput::new(frame, list), |input| {
                household::Read::Items.uri(input)
            })?
        }
        Command::Events {
            frame,
            from,
            to,
            tz,
            include,
        } => checked::<Events>(
            household::EventsInput::new(frame, from, to, tz, include),
            |input| household::Read::Events.uri(input),
        )?,
        Command::Tasks {
            frame,
            after,
            before,
            include_late,
            include_up_for_grabs,
            filter,
        } => checked::<Tasks>(
            household::TasksInput::new(
                frame,
                after,
                before,
                include_late,
                include_up_for_grabs,
                filter,
            ),
            |input| household::Read::Tasks.uri(input),
        )?,
        Command::EventAdd {
            frame,
            summary,
            starts_at,
            ends_at,
            all_day,
            tz,
            category,
            rrule,
        } => checked::<EventCreate>(
            household::EventCreateInput::new(
                frame, summary, starts_at, ends_at, all_day, tz, category, rrule,
            ),
            |input| household::Mutation::EventCreate.uri(input),
        )?,
        Command::EventUpdate {
            frame,
            event,
            summary,
            starts_at,
            ends_at,
            all_day,
            tz,
        } => checked::<EventUpdate>(
            household::EventUpdateInput::new(
                frame, event, summary, starts_at, ends_at, all_day, tz,
            ),
            |input| household::Mutation::EventUpdate.uri(input),
        )?,
        Command::EventDelete { frame, event } => {
            checked::<EventDelete>(household::EventDeleteInput::new(frame, event), |input| {
                household::Mutation::EventDelete.uri(input)
            })?
        }
        Command::ListAdd {
            frame,
            list,
            label,
            section,
        } => checked::<ItemCreate>(
            household::ItemCreateInput::new(frame, list, label, section),
            |input| household::Mutation::ItemCreate.uri(input),
        )?,
        Command::ListItemUpdate {
            frame,
            list,
            item,
            label,
            status,
            position,
        } => checked::<ItemUpdate>(
            household::ItemUpdateInput::new(frame, list, item, label, status, position),
            |input| household::Mutation::ItemUpdate.uri(input),
        )?,
        Command::ListItemComplete {
            frame,
            list,
            item,
            status,
        } => checked::<ItemComplete>(
            household::ItemCompleteInput::new(frame, list, item, status),
            |input| household::Mutation::ItemComplete.uri(input),
        )?,
        Command::ListItemDelete { frame, list, item } => checked::<ItemDelete>(
            household::ItemDeleteInput::new(frame, list, item),
            |input| household::Mutation::ItemDelete.uri(input),
        )?,
        Command::ListCreate {
            frame,
            label,
            color,
            kind,
        } => checked::<ListCreate>(
            household::ListCreateInput::new(frame, label, color, kind),
            |input| household::Mutation::ListCreate.uri(input),
        )?,
        Command::ListUpdate {
            frame,
            list,
            label,
            color,
            kind,
        } => checked::<ListUpdate>(
            household::ListUpdateInput::new(frame, list, label, color, kind),
            |input| household::Mutation::ListUpdate.uri(input),
        )?,
        Command::ListDelete { frame, list } => {
            checked::<ListDelete>(household::ListInput::new(frame, list), |input| {
                household::Mutation::ListDelete.uri(input)
            })?
        }
        Command::CategoryAdd {
            frame,
            label,
            color,
        } => checked::<CategoryCreate>(
            household::CategoryInput::new(frame, label, color),
            |input| household::Mutation::CategoryCreate.uri(input),
        )?,
        Command::CategoryFindOrCreate {
            frame,
            label,
            color,
        } => checked::<CategoryFindOrCreate>(
            household::CategoryInput::new(frame, label, color),
            |input| household::Mutation::CategoryFindOrCreate.uri(input),
        )?,
        Command::CategoryUpdate {
            frame,
            category,
            label,
            color,
        } => checked::<CategoryUpdate>(
            household::CategoryUpdateInput::new(frame, category, label, color),
            |input| household::Mutation::CategoryUpdate.uri(input),
        )?,
        Command::CategoryDelete {
            frame,
            category,
            reassign_to,
        } => checked::<CategoryDelete>(
            household::CategoryDeleteInput::new(frame, category, reassign_to),
            |input| household::Mutation::CategoryDelete.uri(input),
        )?,
        Command::ChoreAdd {
            frame,
            summary,
            start,
            reward_points,
            category,
            recurring,
            rrule,
            up_for_grabs,
            emoji,
            status,
        } => checked::<TaskCreate>(
            household::TaskCreateInput::new(
                frame,
                summary,
                start,
                reward_points,
                category,
                recurring,
                rrule,
                up_for_grabs,
                emoji,
                status,
            ),
            |input| household::Mutation::TaskCreate.uri(input),
        )?,
        Command::ChoreUpdate {
            frame,
            chore,
            summary,
            start,
            reward_points,
            status,
            category,
            emoji,
        } => checked::<TaskUpdate>(
            household::TaskUpdateInput::new(
                frame,
                chore,
                summary,
                start,
                reward_points,
                status,
                category,
                emoji,
            ),
            |input| household::Mutation::TaskUpdate.uri(input),
        )?,
        Command::ChoreComplete {
            frame,
            chore,
            status,
            instance_date,
            category,
        } => checked::<TaskComplete>(
            household::TaskCompleteInput::new(frame, chore, status, instance_date, category),
            |input| household::Mutation::TaskComplete.uri(input),
        )?,
        Command::ChoreDelete { frame, chore } => {
            checked::<TaskDelete>(household::TaskDeleteInput::new(frame, chore), |input| {
                household::Mutation::TaskDelete.uri(input)
            })?
        }
    };
    Ok(proposal)
}

/// Refuses argv the capability itself would refuse, so a proposal never carries an invalid input.
/// `validate` is the capability's own full-input check (a write's route check validates its body).
fn checked<C: Capability<Provider = SkylightPrivate>>(
    input: C::Input,
    validate: impl FnOnce(&serde_json::Value) -> Result<String, crate::ProviderError>,
) -> Result<Proposal<SkylightPrivate>, Usage> {
    let value =
        serde_json::to_value(&input).map_err(|_| Usage::new("invalid Skylight argument"))?;
    validate(&value).map_err(|error| Usage::new(error.to_string()))?;
    Ok(Proposal::to::<C>(input))
}
