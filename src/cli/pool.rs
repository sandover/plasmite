//! Purpose: Execute local pool lifecycle and local or remote inspection commands.
//! Exports: `run`.
//! Role: Own pool-command orchestration while core APIs own storage semantics.

use super::context::CliContext;
use super::output::emit_output;
use super::output_support::display_pool_dir_for_humans;
use super::output_support::{emit_table, error_json, short_display_path};
use super::pool_support::{
    PoolListRow, emit_pool_create_table, emit_pool_info_pretty, emit_pool_list_table, list_pools,
};
use super::result::CommandResult;
use super::support::{
    DEFAULT_POOL_SIZE, add_missing_pool_hint, ensure_pool_dir, parse_size, remote_client,
    resolve_pool_target, resolve_poolref,
};
use crate::pool_info_json::pool_info_json;
use crate::{PoolCommand, PoolTarget};
use plasmite::api::{
    Error, ErrorKind, LocalClient, PoolDescription, PoolOptions, PoolRef, to_exit_code,
};
use serde_json::json;
use std::collections::HashSet;
use std::io::{self, IsTerminal};

pub(super) fn run(command: PoolCommand, context: &CliContext) -> Result<CommandResult, Error> {
    let pool_dir = context.optional_pool_dir();
    let output_mode = context.output_mode();
    match command {
        PoolCommand::Create {
            names,
            size,
            index_capacity,
            text,
            about,
            example,
            ..
        } => {
            if names.iter().any(|name| name.starts_with("udp://")) {
                return Err(super::support::udp_unsupported());
            }
            if names.iter().any(|name| name.contains("://")) {
                return Err(Error::new(ErrorKind::Usage)
                    .with_message("pool create accepts local pool names or paths only")
                    .with_hint("Create a pool on the server with its local CLI."));
            }
            let client = LocalClient::new();
            let size = size
                .as_deref()
                .map(parse_size)
                .transpose()?
                .unwrap_or(DEFAULT_POOL_SIZE);
            let mut options = PoolOptions::new(size).with_description(description(about, example)?);
            if text {
                options = options.with_plaintext();
            }
            if let Some(index_capacity) = index_capacity {
                let index_size_bytes = index_capacity as u64 * 16;
                if index_size_bytes > size / 2 {
                    return Err(Error::new(ErrorKind::Usage)
                        .with_message("index capacity is too large for pool size")
                        .with_hint(
                            "Reduce --index-capacity or increase --size (index region must be <= 50% of the pool file).",
                        ));
                }
                options = options.with_index_capacity(index_capacity);
            }
            let paths = names
                .iter()
                .map(|name| resolve_poolref(name, pool_dir))
                .collect::<Result<Vec<_>, _>>()?;
            let mut seen = HashSet::new();
            for path in &paths {
                if !seen.insert(path) || path.exists() {
                    return Err(Error::new(ErrorKind::AlreadyExists)
                        .with_message("pool already exists")
                        .with_path(path)
                        .with_hint("Choose a different name or remove the existing pool file."));
                }
            }
            if let Some(directory) = pool_dir {
                ensure_pool_dir(directory)?;
            }
            let mut results = Vec::new();
            for (name, path) in names.into_iter().zip(paths) {
                let pool_ref = PoolRef::path(path);
                let info = client.create_pool(&pool_ref, options.clone())?.info()?;
                results.push(pool_info_json(&name, &info));
            }
            if output_mode.is_structured() {
                emit_output(json!({ "created": results }), output_mode)?;
            } else {
                emit_pool_create_table(&results, pool_dir)?;
            }
            Ok(CommandResult::ok())
        }
        PoolCommand::Migrate {
            source,
            destination,
            size,
        } => {
            let resolve_local = |name: &str| match resolve_pool_target(name, pool_dir)? {
                PoolTarget::LocalPath(path) => Ok(path),
                _ => Err(Error::new(ErrorKind::Usage)
                    .with_message("pool migrate accepts local pool names or paths only")),
            };
            let size = size.as_deref().map(parse_size).transpose()?;
            let source = resolve_local(&source)?;
            let destination = resolve_local(&destination)?;
            plasmite::api::Pool::open(&source)?.migrate_plaintext(&destination, size)?;
            if output_mode.is_structured() {
                emit_output(
                    json!({ "source": source, "destination": destination }),
                    output_mode,
                )?;
            } else {
                println!(
                    "Copied {} to {}. The source remains available.",
                    source.display(),
                    destination.display()
                );
            }
            Ok(CommandResult::ok())
        }
        PoolCommand::Describe {
            name,
            about,
            example,
        } => {
            let description = description(about, example)?;
            let info = match resolve_pool_target(&name, pool_dir)? {
                PoolTarget::LocalPath(path) => {
                    let mut pool = LocalClient::new().open_pool(&PoolRef::path(path), false)?;
                    pool.set_description(description)?;
                    pool.info()?
                }
                PoolTarget::Remote { base_url, pool } => remote_client(base_url)?
                    .set_pool_description(&PoolRef::name(pool), description)?,
                PoolTarget::Udp { .. } => return Err(super::support::udp_unsupported()),
            };
            if output_mode.is_structured() {
                emit_output(pool_info_json(&name, &info), output_mode)?;
            } else {
                emit_pool_info_pretty(&name, &info)?;
            }
            Ok(CommandResult::ok())
        }
        PoolCommand::Info { name, .. } => {
            let info = match resolve_pool_target(&name, pool_dir)? {
                PoolTarget::LocalPath(path) => {
                    let client = LocalClient::new();
                    client.pool_info(&PoolRef::path(path)).map_err(|err| {
                        if err.kind() == ErrorKind::NotFound {
                            let base = Error::new(ErrorKind::NotFound).with_message("not found");
                            add_missing_pool_hint(base, &name)
                        } else {
                            err
                        }
                    })?
                }
                PoolTarget::Remote { base_url, pool } => {
                    remote_client(base_url)?.pool_info(&PoolRef::name(pool))?
                }
                PoolTarget::Udp { .. } => return Err(super::support::udp_unsupported()),
            };
            if output_mode.is_structured() {
                emit_output(pool_info_json(&name, &info), output_mode)?;
            } else {
                emit_pool_info_pretty(&name, &info)?;
            }
            Ok(CommandResult::ok())
        }
        PoolCommand::Delete { names, .. } => {
            if names.iter().any(|name| name.starts_with("udp://")) {
                return Err(super::support::udp_unsupported());
            }
            let client = LocalClient::new();
            let mut deleted = Vec::new();
            let mut failed = Vec::new();
            let mut table_rows = Vec::new();
            let mut first_error_kind = None;
            enum HumanDeleteStatus {
                Ok,
                Err { kind: ErrorKind, detail: String },
            }
            let mut human_rows = Vec::<(String, HumanDeleteStatus)>::new();

            for name in names {
                let result = if name.contains("://") {
                    Err(Error::new(ErrorKind::Usage)
                        .with_message("pool delete accepts local pool names or paths only")
                        .with_hint(
                            "Use pool names/paths for local delete, or call remote APIs directly.",
                        ))
                } else {
                    resolve_poolref(&name, pool_dir).and_then(|path| {
                        let pool_ref = PoolRef::path(path.clone());
                        client.delete_pool(&pool_ref).map_err(|err| {
                            if err.kind() == ErrorKind::NotFound {
                                Error::new(ErrorKind::NotFound)
                                    .with_message("pool not found")
                                    .with_path(&path)
                                    .with_hint("Create the pool first or check --dir.")
                            } else if err.kind() == ErrorKind::Permission {
                                Error::new(ErrorKind::Io)
                                    .with_message("failed to delete pool")
                                    .with_path(&path)
                            } else {
                                err
                            }
                        })?;
                        Ok(path)
                    })
                };

                match result {
                    Ok(path) => {
                        let display_path = short_display_path(path.as_path(), pool_dir);
                        deleted.push(json!({
                            "pool": name,
                            "path": path.display().to_string(),
                        }));
                        table_rows.push(vec![
                            name.clone(),
                            "OK".to_string(),
                            display_path,
                            String::new(),
                        ]);
                        human_rows.push((name, HumanDeleteStatus::Ok));
                    }
                    Err(err) => {
                        if first_error_kind.is_none() {
                            first_error_kind = Some(err.kind());
                        }
                        let display_path = err
                            .path()
                            .map(|path| short_display_path(path, pool_dir))
                            .unwrap_or_else(|| "-".to_string());
                        let detail = err.message().unwrap_or("error").to_string();
                        failed.push(json!({
                            "pool": name.clone(),
                            "error": error_json(&err)["error"].clone(),
                        }));
                        table_rows.push(vec![
                            name.clone(),
                            "ERR".to_string(),
                            display_path,
                            detail.clone(),
                        ]);
                        human_rows.push((
                            name,
                            HumanDeleteStatus::Err {
                                kind: err.kind(),
                                detail,
                            },
                        ));
                    }
                }
            }

            if output_mode.is_structured() {
                emit_output(
                    json!({
                        "deleted": deleted,
                        "failed": failed,
                    }),
                    output_mode,
                )?;
            } else if io::stdout().is_terminal() {
                let total = human_rows.len();
                let deleted_count = deleted.len();
                if total == 1 {
                    if let Some((name, status)) = human_rows.first() {
                        match status {
                            HumanDeleteStatus::Ok => {
                                super::output::write_stdout(
                                    format!(
                                        "Deleted pool \"{}\".\n",
                                        super::output_support::human_literal(name)
                                    )
                                    .as_bytes(),
                                )?;
                            }
                            HumanDeleteStatus::Err {
                                kind: ErrorKind::NotFound,
                                ..
                            } => {
                                super::output::write_stdout(
                                    format!(
                                        "Pool \"{}\" not found. Nothing to delete.\n",
                                        super::output_support::human_literal(name)
                                    )
                                    .as_bytes(),
                                )?;
                                super::output::write_stdout(b"\n")?;
                                super::output::write_stdout(
                                    format!(
                                        "  Pool directory: {}\n",
                                        pool_dir.map(display_pool_dir_for_humans).unwrap_or_else(
                                            || "not selected (explicit pool path)".to_string()
                                        )
                                    )
                                    .as_bytes(),
                                )?;
                                super::output::write_stdout(b"  List pools:     pls pool list\n")?;
                            }
                            HumanDeleteStatus::Err { detail, .. } => {
                                super::output::write_stdout(
                                    format!(
                                        "Failed to delete pool \"{}\".\n",
                                        super::output_support::human_literal(name)
                                    )
                                    .as_bytes(),
                                )?;
                                super::output::write_stdout(b"\n")?;
                                super::output::write_stdout(
                                    format!(
                                        "  Reason:         {}\n",
                                        super::output_support::human_literal(detail)
                                    )
                                    .as_bytes(),
                                )?;
                                super::output::write_stdout(
                                    format!(
                                        "  Pool directory: {}\n",
                                        pool_dir.map(display_pool_dir_for_humans).unwrap_or_else(
                                            || "not selected (explicit pool path)".to_string()
                                        )
                                    )
                                    .as_bytes(),
                                )?;
                            }
                        }
                    }
                } else if failed.is_empty() {
                    super::output::write_stdout(
                        format!("Deleted {deleted_count} pools.\n").as_bytes(),
                    )?;
                    super::output::write_stdout(b"\n")?;
                    for (name, status) in &human_rows {
                        if matches!(status, HumanDeleteStatus::Ok) {
                            super::output::write_stdout(
                                format!("  ✓ {}\n", super::output_support::human_literal(name))
                                    .as_bytes(),
                            )?;
                        }
                    }
                    super::output::write_stdout(b"\n")?;
                    super::output::write_stdout(
                        format!(
                            "  Pool directory: {}\n",
                            pool_dir
                                .map(display_pool_dir_for_humans)
                                .unwrap_or_else(|| "not selected (explicit pool path)".to_string())
                        )
                        .as_bytes(),
                    )?;
                } else {
                    super::output::write_stdout(
                        format!("Deleted {deleted_count} of {total} pools.\n").as_bytes(),
                    )?;
                    super::output::write_stdout(b"\n")?;
                    for (name, status) in &human_rows {
                        match status {
                            HumanDeleteStatus::Ok => super::output::write_stdout(
                                format!("  ✓ {}\n", super::output_support::human_literal(name))
                                    .as_bytes(),
                            )?,
                            HumanDeleteStatus::Err { detail, .. } => {
                                super::output::write_stdout(
                                    format!(
                                        "  ✗ {} — {}\n",
                                        super::output_support::human_literal(name),
                                        super::output_support::human_literal(detail)
                                    )
                                    .as_bytes(),
                                )?;
                            }
                        }
                    }
                    super::output::write_stdout(b"\n")?;
                    super::output::write_stdout(
                        format!(
                            "  Pool directory: {}\n",
                            pool_dir
                                .map(display_pool_dir_for_humans)
                                .unwrap_or_else(|| "not selected (explicit pool path)".to_string())
                        )
                        .as_bytes(),
                    )?;
                }
            } else {
                emit_table(&["NAME", "STATUS", "PATH", "DETAIL"], &table_rows)?;
            }
            if let Some(kind) = first_error_kind {
                Ok(CommandResult::with_code(to_exit_code(kind)))
            } else {
                Ok(CommandResult::ok())
            }
        }
        PoolCommand::List { server, .. } => {
            if server
                .as_deref()
                .is_some_and(|server| server.starts_with("udp://"))
            {
                return Err(super::support::udp_unsupported());
            }
            let pools = match server.as_deref() {
                Some(server) => {
                    let mut pools = remote_client(server.to_string())?
                        .list_pools()?
                        .into_iter()
                        .map(|info| {
                            // Remote paths use the server's separators, not this machine's.
                            let path = info.path.to_string_lossy();
                            let file = path.rsplit(['/', '\\']).next().unwrap_or("unknown");
                            let name = file.strip_suffix(".plasmite").unwrap_or(file);
                            PoolListRow::Pool {
                                name: name.to_string(),
                                path: info.path.display().to_string(),
                                file_size: info.file_size,
                                bounds: info.bounds,
                                mtime: None,
                                description: info.description,
                            }
                        })
                        .collect::<Vec<_>>();
                    pools.sort_by(|a, b| a.name().cmp(b.name()));
                    pools
                }
                None => {
                    let client = LocalClient::new();
                    list_pools(context.pool_dir()?, &client)?
                }
            };
            if output_mode.is_structured() {
                let pools = pools.iter().map(PoolListRow::json).collect::<Vec<_>>();
                emit_output(json!({ "pools": pools }), output_mode)?;
            } else {
                emit_pool_list_table(&pools, pool_dir, server.as_deref())?;
            }
            Ok(CommandResult::ok())
        }
    }
}

fn description(about: Option<String>, example: Option<String>) -> Result<PoolDescription, Error> {
    let example = example
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|err| {
            Error::new(ErrorKind::Usage)
                .with_message("pool example must be a JSON object")
                .with_source(err)
        })?;
    Ok(PoolDescription { about, example })
}
