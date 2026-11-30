//! Purpose: Own CLI execution boundaries below argument parsing.
//! Exports: `CliContext`, `CommandResult`, and `dispatch`.
//! Role: Route parsed commands to cohesive command-family modules.
//! Invariants: Command modules depend on explicit context and output helpers.

mod access;
pub(crate) mod args;
mod bridge;
mod compact_output;
mod context;
mod doctor;
pub(crate) mod doctor_support;
mod feed;
pub(crate) mod feed_support;
pub(crate) mod message_stream;
pub(super) mod output;
pub(crate) mod output_support;
mod pool;
pub(crate) mod pool_support;
mod result;
mod server;
mod stream;
pub(crate) mod stream_support;
pub(crate) mod support;
mod utility;
mod yaml_input;

pub(super) use context::CliContext;
pub(super) use result::CommandResult;

use args::Command;
use plasmite::api::Error;

pub(super) fn dispatch(command: Command, context: CliContext) -> Result<CommandResult, Error> {
    match command {
        Command::Version { .. } => utility::run(utility::UtilityCommand::Version, &context),
        Command::Doctor { pool, all, .. } => {
            doctor::run(doctor::DoctorArgs { pool, all }, &context)
        }
        Command::Pool { command } => pool::run(command, &context),
        Command::Feed {
            pool,
            tag,
            data,
            durability,
            create,
            input,
            ..
        } => feed::run(
            feed::FeedArgs {
                pool,
                tags: tag,
                data,
                durability,
                create,
                input,
            },
            &context,
        ),
        Command::Bridge {
            endpoint,
            into,
            commands,
            baud,
            max_frame,
            tag,
        } => bridge::run(
            bridge::Options {
                endpoint,
                into,
                commands,
                baud,
                max_frame,
                tags: tag,
            },
            &context,
        ),
        Command::Fetch {
            pool,
            seq,
            since,
            after,
            last,
            tags,
        } => {
            let read = match seq {
                Some(seq) => plasmite::api::Read::since(plasmite::api::Since::Seq(seq)),
                None => stream::read_options(since.as_deref(), after, last)?,
            };
            feed::fetch(&pool, seq, read.tags(tags), &context)
        }
        Command::Follow {
            pool,
            create,
            last,
            one,
            since,
            after,
            tags,
            timeout,
        } => stream::follow(
            stream::FollowArgs {
                pool,
                create,
                last,
                one,
                since,
                after,
                tags,
                timeout,
            },
            &context,
        ),
        Command::Duplex {
            pool,
            create,
            last,
            since,
            after,
            ..
        } => stream::duplex(
            stream::DuplexArgs {
                pool,
                create,
                last,
                since,
                after,
            },
            &context,
        ),
        Command::Serve {
            command,
            ready_file,
            run,
        } => server::run(command, *run, ready_file.as_deref(), &context),
        Command::Access { command } => access::run(command, &context),
        Command::Mcp => utility::run(utility::UtilityCommand::Mcp, &context),
        Command::Completion { shell } => {
            utility::run(utility::UtilityCommand::Completion { shell }, &context)
        }
    }
}
