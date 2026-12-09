// SPDX-FileCopyrightText: 2026 Mohamed Hammad <Mohamed.Hammad@SpacecraftSoftware.org>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Self-documenting introspection: `vacuum schema` and `vacuum describe`
//! (the CLI Standard §2 Rule 4).
//!
//! `schema` emits a JSON Schema (Draft 2020-12) of the command surface — the
//! per-command `parameters` objects drop directly into the Anthropic / MCP
//! function-calling APIs (agentic-cli §5). `describe` emits a compact
//! capability manifest for quick agent orientation.

use std::io::IsTerminal as _;

use serde_json::{Value, json};
use vacuum_cleaners::all_cleaners;
use vacuum_core::Category;
use vacuum_tui::Protocol;

use crate::agent::OutputMode;
use crate::envelope;
use crate::error::{CliError, CliResult};

/// The canonical exit-code map (the CLI Standard §4), surfaced through introspection.
fn exit_codes() -> Value {
    json!({
        "0": "success",
        "1": "general failure",
        "2": "usage error (bad arguments) — fix invocation, do not retry",
        "3": "resource not found",
        "4": "permission denied / refused by safety guard",
        "5": "conflict (already exists)",
        "127": "required external tool not found — install it"
    })
}

/// All category slugs, derived from the core enum so the two never drift.
fn category_slugs() -> Vec<&'static str> {
    Category::ALL.iter().map(|c| c.slug()).collect()
}

/// Every cleaner, derived from the catalog so the two never drift.
///
/// Cleaner ids are what `--cleaner` accepts, and several cleaners may share a
/// category, so an agent cannot infer them from the category list alone.
fn cleaner_manifest() -> Vec<Value> {
    all_cleaners()
        .iter()
        .map(|cleaner| {
            json!({
                "id": cleaner.id(),
                "name": cleaner.name(),
                "category": cleaner.category().slug(),
            })
        })
        .collect()
}

/// Cleaner ids alone, for schema enums.
fn cleaner_ids() -> Vec<&'static str> {
    all_cleaners().iter().map(|cleaner| cleaner.id()).collect()
}

/// The shared object schema for the `--category` / `--root` selectors.
fn selection_properties() -> Value {
    json!({
        "category": {
            "type": "array",
            "items": { "type": "string", "enum": category_slugs() },
            "description": "Restrict to these categories. Defaults to all."
        },
        "root": {
            "type": "array",
            "items": { "type": "string" },
            "description": "Roots to operate within. Defaults to VACUUM_ROOTS, then the config file, then $HOME."
        },
        "cleaner": {
            "type": "array",
            "items": { "type": "string", "enum": cleaner_ids() },
            "description": "Restrict to these cleaners by id. Narrower than category: several cleaners share a category and their candidates may overlap. Defaults to all."
        },
        "stale-days": {
            "type": "integer",
            "minimum": 0,
            "description": "Days of disuse after which a build artifact counts as stale. Defaults to 30."
        }
    })
}

/// The `clean` command's schema entry (extracted to keep `command_schema` lean).
fn clean_command() -> Value {
    json!({
        "name": "clean",
        "summary": "Remove reclaimable space. Dry-run unless --apply; trash unless --purge.",
        "parameters": {
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "category": selection_properties()["category"].clone(),
                "root": selection_properties()["root"].clone(),
                "apply": {
                    "type": "boolean",
                    "default": false,
                    "description": "Actually act. Without it, the run is a dry run."
                },
                "purge": {
                    "type": "boolean",
                    "default": false,
                    "description": "Delete permanently instead of moving to trash."
                },
                "yes": {
                    "type": "boolean",
                    "default": false,
                    "description": "Skip confirmation (required for non-interactive --apply)."
                }
            }
        },
        "examples": [
            "vacuum clean --category build-artifacts --json",
            "vacuum clean --category caches --apply --yes --json"
        ]
    })
}

/// The `empty-trash` command's schema entry.
fn empty_trash_command() -> Value {
    json!({
        "name": "empty-trash",
        "summary": "Permanently empty the OS trash. Dry-run unless --apply.",
        "parameters": {
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "apply": {
                    "type": "boolean",
                    "default": false,
                    "description": "Actually purge. Without it, the run is a dry run."
                },
                "yes": {
                    "type": "boolean",
                    "default": false,
                    "description": "Skip confirmation (required for non-interactive --apply)."
                }
            }
        },
        "examples": [
            "vacuum empty-trash --json",
            "vacuum empty-trash --apply --yes --json"
        ]
    })
}

/// Build the full command-surface schema (raw JSON Schema, Anthropic/MCP-ready).
fn command_schema() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "vacuum",
        "description": "Fast, safe disk-space recovery for the terminal (CLI + TUI).",
        "version": env!("CARGO_PKG_VERSION"),
        "categories": category_slugs(),
        "exit_codes": exit_codes(),
        "commands": [
            {
                "name": "scan",
                "summary": "Report the largest disk-space consumers under each path (read-only).",
                "parameters": {
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "paths": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Paths to scan. Defaults to VACUUM_ROOTS, then the config file, then $HOME."
                        },
                        "limit": {
                            "type": "integer",
                            "minimum": 1,
                            "default": 20,
                            "description": "Top consumers to show per path."
                        }
                    }
                },
                "examples": [
                    "vacuum scan --json",
                    "vacuum scan ~/Downloads --limit 10 --json"
                ]
            },
            {
                "name": "list",
                "summary": "List reclaimable candidates by category (read-only).",
                "parameters": {
                    "type": "object",
                    "additionalProperties": false,
                    "properties": selection_properties()
                },
                "examples": [
                    "vacuum list --json",
                    "vacuum list --category build-artifacts --json --fields label,bytes"
                ]
            },
            clean_command(),
            empty_trash_command(),
            {
                "name": "schema",
                "summary": "Emit this JSON Schema of the command surface.",
                "parameters": { "type": "object", "additionalProperties": false, "properties": {} },
                "examples": [ "vacuum schema" ]
            },
            {
                "name": "describe",
                "summary": "Emit a compact capability manifest.",
                "parameters": { "type": "object", "additionalProperties": false, "properties": {} },
                "examples": [ "vacuum describe --json" ]
            },
            {
                "name": "tui",
                "summary": "Launch the interactive TUI over the given roots. Interactive — not for agent use.",
                "parameters": {
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "paths": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Roots to scan. Defaults to VACUUM_ROOTS, then the config file, then $HOME."
                        },
                        "root": selection_properties()["root"].clone(),
                        "accessible": {
                            "type": "boolean",
                            "default": false,
                            "description": "Standard §18 accessible mode: no animation, progress as text. Also SPACECRAFT_A11Y=1."
                        },
                        "term-protocols": {
                            "type": "string",
                            "pattern": "^\\s*([+-]?(keyboard|graphics|animation|clipboard|clipboard-rich|progress|pointer|all)\\s*(,\\s*|$))*$",
                            "description": "Terminal protocol overrides, e.g. -all or -keyboard,+progress. Beats SPACECRAFT_TERM_PROTOCOLS name by name."
                        },
                        "theme": {
                            "type": "string",
                            "enum": theme_slugs(true),
                            "description": "Color theme slug (Standard §11.6). Defaults to [theme] name in the config file, then the per-user steelbore theme.toml, then SPACECRAFT_THEME, then /etc/steelbore/theme.toml, then steelbore."
                        }
                    }
                },
                "examples": [
                    "vacuum tui",
                    "vacuum tui /spacecraft-software --root ~/code",
                    "vacuum tui --accessible --term-protocols=-progress",
                    "vacuum tui --theme tokyonight"
                ]
            }
        ]
    })
}

/// Run `vacuum schema`: emit the raw JSON Schema to stdout (never enveloped, so
/// it drops straight into a function-calling `input_schema`).
pub fn run_schema() -> CliResult<()> {
    let schema = command_schema();
    let rendered = if std::io::stdout().is_terminal() {
        serde_json::to_string_pretty(&schema)
    } else {
        serde_json::to_string(&schema)
    }
    .map_err(|err| CliError::internal(&anyhow::Error::from(err)))?;
    println!("{rendered}");
    Ok(())
}

/// The TUI's terminal protocols and how to override them. These are only ever
/// emitted to an interactive terminal: under an agent, CI, or a pipe, none is
/// sent and no probe runs.
fn term_protocols_manifest() -> Value {
    let (used, unused): (Vec<_>, Vec<_>) = Protocol::ALL
        .into_iter()
        .partition(|protocol| protocol.used());
    let names = |list: Vec<Protocol>| list.into_iter().map(Protocol::name).collect::<Vec<_>>();
    json!({
        "used": names(used),
        "not_used": names(unused),
        "override_flag": "--term-protocols",
        "override_env": vacuum_tui::protocols::OVERRIDE_ENV,
        "syntax": "+name forces on, -name forces off, comma-separated; `all` names every protocol; the flag beats the variable name by name",
        "agent_mode": "no sequences and no probe"
    })
}

/// Theme slugs from the vendored palette contract; `explicit` adds the
/// fidelity palettes, which only `--theme` and the config file may name.
fn theme_slugs(explicit: bool) -> Vec<String> {
    vacuum_theme::Registry::embedded()
        .map(|registry| {
            let mut slugs = registry.selectable();
            if explicit {
                slugs.extend_from_slice(registry.fidelity());
            }
            slugs
        })
        .unwrap_or_default()
}

/// How the TUI picks its colors (Standard §11.6.3).
fn theme_manifest() -> Value {
    json!({
        "default": vacuum_theme::PROJECT_THEME,
        "flag": "--theme",
        "config": "[theme] name",
        "env": "SPACECRAFT_THEME",
        "declaration_files": ["$XDG_CONFIG_HOME/steelbore/theme.toml", "/etc/steelbore/theme.toml"],
        "base_precedence": ["--theme", "[theme] name", "per-user declaration active", "SPACECRAFT_THEME", "system declaration active", "default"],
        "variant_precedence": ["pinned slug (only from the deciding source, and only --theme, [theme] name, the per-user declaration, or SPACECRAFT_THEME)", "NO_COLOR / --no-color => steelbore-mono", "accessible mode => <base>-high-contrast, or steelbore-mono when the palette has none", "declaration high-contrast => <base>-high-contrast, or steelbore-mono when the palette has none"],
        "slugs": theme_slugs(false),
        "explicit_only": vacuum_theme::Registry::embedded().map(|registry| registry.fidelity().to_vec()).unwrap_or_default(),
        "unknown_slug": "skipped with a warning; resolution falls to the next source"
    })
}

/// Run `vacuum describe`: a capability manifest, enveloped like any data command.
pub fn run_describe(mode: OutputMode, command_line: &str) -> CliResult<()> {
    let manifest = json!({
        "tool": "vacuum",
        "summary": "Fast, safe disk-space recovery for the terminal.",
        "commands": ["scan", "list", "clean", "empty-trash", "schema", "describe", "tui"],
        "categories": category_slugs(),
        "cleaners": cleaner_manifest(),
        "term_protocols": term_protocols_manifest(),
        "theme": theme_manifest(),
        "accessibility": {
            "flag": "--accessible",
            "off_flag": "--no-accessible",
            "env": "SPACECRAFT_A11Y",
            "config": "[accessibility] enabled",
            "hints": ["NO_COLOR", "TERM=dumb"],
            "default": false
        },
        "safety": {
            "dry_run_default": true,
            "trash_default": true,
            "purge_flag": "--purge",
            "never_follows_symlinks": true,
            "never_escalates_privileges": true
        }
    });

    match mode {
        OutputMode::Json | OutputMode::Jsonl => {
            envelope::emit(command_line, &manifest).map_err(|err| CliError::internal(&err))?;
        }
        OutputMode::Human => {
            println!("vacuum — fast, safe disk-space recovery for the terminal.");
            println!("\nCommands: scan, list, clean, empty-trash, schema, describe, tui");
            println!("Categories: {}", category_slugs().join(", "));
            println!("\nSafety: dry-run by default, trash unless --purge, never follows symlinks,");
            println!("never escalates privileges. Run `vacuum schema` for the full surface.");
        }
    }
    Ok(())
}
