use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, anyhow};
use clap::{Parser, Subcommand};
use owo_colors::OwoColorize;
use tokio::io::{AsyncBufReadExt, BufReader};
use crate::commands::{emit, install, lint};
use crate::output::emit_json;

fn use_color() -> bool {
    std::env::var("NO_COLOR").is_err() && std::io::stderr().is_terminal()
}

fn ok(msg: &str) {
    if use_color() {
        eprintln!("{} {}", "✓".green(), msg);
    } else {
        eprintln!("✓ {msg}");
    }
}

fn step(msg: &str) {
    if use_color() {
        eprintln!("{} {}", "⠋".cyan(), msg);
    } else {
        eprintln!("⠋ {msg}");
    }
}

fn warn(msg: &str) {
    if use_color() {
        eprintln!("{} {}", "⚠".yellow(), msg);
    } else {
        eprintln!("⚠ {msg}");
    }
}

fn err(msg: &str) {
    if use_color() {
        eprintln!("{} {}", "✗".red(), msg);
    } else {
        eprintln!("✗ {msg}");
    }
}

fn hint(msg: &str) {
    if use_color() {
        eprintln!("  {}", msg.dimmed());
    } else {
        eprintln!("  {msg}");
    }
}

fn cmd(msg: &str) {
    if use_color() {
        eprintln!("    {}", msg.cyan());
    } else {
        eprintln!("    {msg}");
    }
}

/// Narrate a step, but only to a person.
///
/// Every narration call goes through here rather than through `step` directly.
/// The reason is that narration is the one output that has no business existing
/// when a machine is reading: `Mode::Json` means stdout is a pipe or `--json`
/// was passed, and a progress line written then is either noise in a log or, if
/// anyone ever misroutes it, a parse error in the caller. Routing the decision
/// through one function means a new narration site cannot forget the check.
fn narrate(mode: crate::output::Mode, msg: &str) {
    if !mode.is_json() {
        step(msg);
    }
}

/// How long a step took, rendered the way a person reads durations.
///
/// Sub-second work is reported in milliseconds because "0.0s" tells a reader
/// nothing about whether the step was instant or merely fast.
fn elapsed_label(started: std::time::Instant) -> String {
    let elapsed = started.elapsed();
    if elapsed.as_secs() >= 1 {
        format!("{:.1}s", elapsed.as_secs_f64())
    } else {
        format!("{}ms", elapsed.as_millis())
    }
}

/// The getting-started block sits in `before_help` rather than `after_help`
/// because clap prints `after_help` below the Options list, which is the last
/// place a first-time reader looks. The two commands that start the loop belong
/// next to the command listing, not after the flag reference.
const GETTING_STARTED: &str = "Getting started:\n  surfacer skills get core      Read how it works\n  surfacer lint <ir-path>       Validate an IR\n  surfacer install <ir-path>    Install it as a command\n";

#[derive(Debug, Parser)]
#[command(
    name = "surfacer",
    version,
    about = "Generate the interface instead of writing it",
    before_help = GETTING_STARTED,
    after_help = "Learn more:\n  https://github.com/crafter-station/surfacer"
)]
pub struct Cli {
    /// No subcommand is a valid invocation: it reports what is in front of the
    /// user (a descriptor here, sites installed, or neither) and names the next
    /// command. Making this an `Option` is what allows that path to exist at
    /// all, since clap otherwise rejects the empty invocation before any code
    /// of ours runs.
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Generate an interface from an IR: a CLI, an MCP server, an OpenAPI doc.
    Emit(EmitArgs),
    /// Install an IR as a command on your PATH.
    Install(InstallArgs),
    /// Validate an IR and report what it describes.
    Lint(LintArgs),
    /// Run one operation from an installed site.
    Exec(ExecArgs),
    /// Log in to a site so its commands can reach authenticated pages.
    Auth(AuthArgs),
    /// Compare an installed site against its IR to detect drift.
    Check(CheckArgs),
    /// Compare two IRs and report what changed for a caller.
    Diff(DiffArgs),
    /// Open an interactive session against installed sites.
    Shell,
    /// Read the manual that ships inside this binary.
    Skills(SkillsArgs),
    /// Print this CLI's own command surface as JSON.
    Schema,
}

/// Serves the agent-facing manual that ships inside the binary.
///
/// The manual is embedded rather than published as a separate file so it
/// cannot drift from the version installed. A copy kept in a vault or a
/// skills directory goes stale silently; this one is whatever the running
/// binary was built from.
#[derive(Debug, Clone, clap::Args)]
pub struct SkillsArgs {
    #[command(subcommand)]
    pub action: SkillsAction,
}

#[derive(Debug, Clone, Subcommand)]
pub enum SkillsAction {
    /// List the available skill documents.
    List,
    /// Print one skill document to stdout.
    Get(SkillsGetArgs),
}

#[derive(Debug, Clone, clap::Args)]
pub struct SkillsGetArgs {
    /// Which document to print. Defaults to the only one that exists today.
    #[arg(default_value = "core")]
    pub name: String,
}

/// Two descriptors to compare.
///
/// Both are paths rather than a site name plus a path: a diff is most useful
/// before installing, when the question is whether the new IR is safe to
/// regenerate from, and at that point the new one is not installed yet.
#[derive(Debug, Clone, clap::Args)]
pub struct DiffArgs {
    /// The IR a caller was built against.
    pub before: PathBuf,

    /// The IR that would replace it.
    pub after: PathBuf,

    /// Print the result as JSON. Implied when stdout is not a terminal.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, clap::Args)]
pub struct CheckArgs {
    pub site: String,

    /// Print the result as JSON. Implied when stdout is not a terminal.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, clap::Args)]
pub struct AuthArgs {
    #[command(subcommand)]
    pub action: AuthAction,
}

#[derive(Debug, Clone, Subcommand)]
pub enum AuthAction {
    Login(AuthLoginArgs),
    Status(AuthStatusArgs),
    Logout(AuthLogoutArgs),
}

#[derive(Debug, Clone, clap::Args)]
pub struct AuthLoginArgs {
    pub site: String,
    #[arg(long)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, clap::Args)]
pub struct AuthStatusArgs {
    pub site: String,
}

#[derive(Debug, Clone, clap::Args)]
pub struct AuthLogoutArgs {
    pub site: String,
}

#[derive(Debug, Clone, clap::Args)]
#[command(disable_help_flag = true)]
pub struct ExecArgs {
    pub site: String,
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub args: Vec<String>,
}

#[derive(Debug, Clone, clap::Args)]
pub struct InstallArgs {
    pub source: String,

    #[arg(long = "dest")]
    pub dest: Option<PathBuf>,
}

#[derive(Debug, Clone, clap::Args)]
pub struct EmitArgs {
    #[command(subcommand)]
    pub target: EmitTargetArg,

    #[arg(long = "out-dir")]
    pub out_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Subcommand)]
pub enum EmitTargetArg {
    Cli { ir_path: PathBuf },
    JustBash { ir_path: PathBuf },
    TsCli { ir_path: PathBuf },
    Openapi { ir_path: PathBuf },
    Mcp { ir_path: PathBuf },
}

#[derive(Debug, Clone, clap::Args)]
pub struct LintArgs {
    pub ir_path: PathBuf,

    /// Print the result as JSON. Implied when stdout is not a terminal.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug)]
pub struct InstallProgressView {
    pub source_label: String,
    pub version_label: String,
}

#[derive(Debug)]
pub struct InstallSuccessView {
    pub site_name: String,
    pub command_count: usize,
    pub hint: String,
}

pub async fn run_cli(cli: Cli) -> anyhow::Result<()> {
    match cli.command {
        Some(Commands::Emit(args)) => emit::run(args).await,
        Some(Commands::Install(args)) => install::run(args).await,
        Some(Commands::Lint(args)) => lint::run(args),
        Some(Commands::Exec(args)) => exec_command(args).await,
        Some(Commands::Auth(args)) => auth_command(args).await,
        Some(Commands::Check(args)) => check_command(args).await,
        Some(Commands::Diff(args)) => diff_command(args),
        Some(Commands::Shell) => shell_command().await,
        Some(Commands::Skills(args)) => skills_command(args),
        Some(Commands::Schema) => schema_command(),
        None => zero_arg_command(),
    }
}

/// What a bare `surfacer` finds in front of it.
///
/// Naming the three states as a type keeps the decision (what is here?)
/// separate from the reporting (what do I say about it?), which is what makes
/// the first half testable without a terminal.
#[derive(Debug, PartialEq, Eq)]
pub enum WorkingContext {
    /// Exactly one descriptor in the working directory. The common case, and
    /// the only one where there is an obvious thing to act on.
    OneDescriptor(PathBuf),
    /// Several descriptors. Acting on one of them would be a guess, so this
    /// reports the list and asks.
    ManyDescriptors(Vec<PathBuf>),
    /// No descriptor here, but sites are installed. The user is a consumer of
    /// surfaces rather than an author of one right now.
    InstalledSites(Vec<String>),
    /// Neither. The only honest move is to say how to get an IR.
    Empty,
}

/// Find every `*.surfacer.json` directly in `dir`, sorted for a stable listing.
///
/// Not recursive on purpose: a bare command acts on what the user is standing
/// in, and walking the tree would surface descriptors from vendored
/// directories that the user never meant to point at.
fn descriptors_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".surfacer.json"))
        })
        .collect();
    found.sort();
    found
}

/// Resolve which of the three states we are in.
///
/// Descriptors win over installed sites: someone standing in a directory with
/// an IR is working on that IR, whatever else they have installed elsewhere.
pub fn resolve_context(dir: &Path, installed: Vec<String>) -> WorkingContext {
    let descriptors = descriptors_in(dir);
    match descriptors.len() {
        1 => WorkingContext::OneDescriptor(descriptors.into_iter().next().expect("length checked")),
        0 => {
            if installed.is_empty() {
                WorkingContext::Empty
            } else {
                WorkingContext::InstalledSites(installed)
            }
        }
        _ => WorkingContext::ManyDescriptors(descriptors),
    }
}

/// Read the names of installed sites, or none if the registry is unreadable.
///
/// A missing or corrupt registry is not worth failing a bare invocation over:
/// the answer in both cases is "nothing installed", which is already one of the
/// states this command reports.
fn installed_site_names() -> Vec<String> {
    let Ok(home) = home_dir() else {
        return Vec::new();
    };
    let registry_path = surfacer_ir::registry_path(&home);
    surfacer_ir::RegistryIndex::load(&registry_path)
        .map(|r| r.sites.into_iter().map(|s| s.site_name).collect())
        .unwrap_or_default()
}

/// The bare `surfacer` invocation.
///
/// RESTRICTION, load-bearing: this path is read-only. It lints, it lists, it
/// suggests, and it never installs. `install` writes an IR into `~/.surfacer`,
/// compiles a binary, and places it on the PATH, which are effects on the
/// user's machine that must be asked for. A zero-argument command is not an
/// ask. So the install is printed as a copyable next command, never run.
fn zero_arg_command() -> anyhow::Result<()> {
    let dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let context = resolve_context(&dir, installed_site_names());

    // A bare invocation is still a command, so a machine reading it gets the
    // same context as data rather than the prose written for a person. Without
    // this, piping `surfacer` would either print nothing or leak narration into
    // the pipe, and both break the agent-first rules this project enforces on
    // its own output.
    let mode = crate::output::Mode::resolve(false);
    if mode.is_json() {
        return zero_arg_json(&context);
    }

    match context {
        WorkingContext::OneDescriptor(path) => {
            // Linting is the read-only half of what a user standing next to a
            // descriptor wants: it says whether the thing is valid and what it
            // describes, without touching anything.
            lint::run(LintArgs {
                ir_path: path.clone(),
                json: false,
            })?;
            eprintln!();
            hint("Install it as a command:");
            cmd(&format!("surfacer install {}", path.display()));
            eprintln!();
            hint("Or emit an interface without installing:");
            cmd(&format!("surfacer emit ts-cli {}", path.display()));
            Ok(())
        }
        WorkingContext::ManyDescriptors(paths) => {
            warn(&format!("{} descriptors here. Pick one:", paths.len()));
            for path in &paths {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("(unnamed)");
                cmd(&format!("surfacer lint {name}"));
            }
            eprintln!();
            hint("Then install the one you want:");
            cmd("surfacer install <ir-path>");
            Ok(())
        }
        WorkingContext::InstalledSites(sites) => {
            ok(&format!("{} site(s) installed:", sites.len()));
            for site in &sites {
                cmd(&format!("{site} --help"));
            }
            eprintln!();
            hint("Check whether one drifted from its IR:");
            cmd(&format!(
                "surfacer check {}",
                sites.first().map(String::as_str).unwrap_or("<site>")
            ));
            Ok(())
        }
        WorkingContext::Empty => {
            warn("No .surfacer.json here, and no sites installed.");
            eprintln!();
            hint("Read how to get an IR:");
            cmd("surfacer skills get core");
            eprintln!();
            hint("Or install one you already have:");
            cmd("surfacer install <ir-path>");
            Ok(())
        }
    }
}

/// The same three states, as data.
fn zero_arg_json(context: &WorkingContext) -> anyhow::Result<()> {
    let value = match context {
        WorkingContext::OneDescriptor(path) => serde_json::json!({
            "context": "descriptor",
            "descriptors": [path.display().to_string()],
            "next": format!("surfacer lint {}", path.display()),
        }),
        WorkingContext::ManyDescriptors(paths) => serde_json::json!({
            "context": "descriptors",
            "descriptors": paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "next": "surfacer lint <ir-path>",
        }),
        WorkingContext::InstalledSites(sites) => serde_json::json!({
            "context": "installed",
            "sites": sites,
            "next": "surfacer check <site>",
        }),
        WorkingContext::Empty => serde_json::json!({
            "context": "empty",
            "descriptors": [],
            "sites": [],
            "next": "surfacer skills get core",
        }),
    };
    emit_json(&value);
    Ok(())
}

pub async fn exec_command(args: ExecArgs) -> anyhow::Result<()> {
    let home = home_dir()?;
    let ir_path = surfacer_ir::site_ir_path(&home, &args.site);

    if !ir_path.exists() {
        let registry_path = surfacer_ir::registry_path(&home);
        let registry = surfacer_ir::RegistryIndex::load(&registry_path).unwrap_or_else(|_| surfacer_ir::RegistryIndex { sites: Vec::new() });

        if let Some(entry) = registry.find(&args.site) {
            let descriptor = surfacer_ir::read_ir(&entry.ir_path)
                .with_context(|| format!("failed to read IR for site '{}'", args.site))?;
            return exec_with_ir(&descriptor, &args).await;
        }

        let installed = registry.sites.iter().map(|s| &s.site_name).collect::<Vec<_>>();
        if installed.is_empty() {
            // 127 rather than a generic user error: the site named is not a
            // thing that exists, which is the same class of mistake as a typo
            // in a command name. The emitted ts-cli answers 127 here too.
            return Err(crate::output::CodedError::unknown_command(format!(
                "site '{}' not found. No sites installed.\n\n  Install one with:\n    surfacer install <ir_path>",
                args.site
            )));
        }
        return Err(crate::output::CodedError::unknown_command(format!(
            "site '{}' not found. Installed sites:\n{}\n\n  Install with:\n    surfacer install <ir_path>",
            args.site,
            installed.iter().map(|s| format!("    {s}")).collect::<Vec<_>>().join("\n")
        )));
    }

    let descriptor = surfacer_ir::read_ir(&ir_path)
        .with_context(|| format!("failed to read IR for site '{}'", args.site))?;
    exec_with_ir(&descriptor, &args).await
}

/// An installed site's own surface, as data.
///
/// This is the shim's `schema`. It is answered here rather than in the shim
/// because the answer requires the descriptor, and the shim has no reader for
/// one. The shape matches what the emitted TypeScript CLI prints for the same
/// IR, so an agent that learned one interface reads the other without a second
/// parser, and `exitCodes` is carried because the two now share a taxonomy.
fn site_schema_command(descriptor: &surfacer_ir::SiteDescriptor) -> anyhow::Result<()> {
    let rows = surfacer_ir::command_help_rows(descriptor);
    let commands: Vec<serde_json::Value> = descriptor
        .operations
        .iter()
        .zip(rows.iter())
        .map(|(op, row)| {
            let params: Vec<serde_json::Value> = match &op.transport {
                surfacer_ir::OperationTransport::Http(http_op) => descriptor
                    .http
                    .as_ref()
                    .and_then(|h| h.endpoints.get(http_op.endpoint_index))
                    .map(|ep| {
                        ep.params
                            .iter()
                            .map(|p| {
                                serde_json::json!({
                                    "name": p.name,
                                    "example": p.example.clone().unwrap_or_default(),
                                    // The evidence behind calling it required,
                                    // reported rather than asserted: a caller
                                    // can weigh it instead of trusting a flag.
                                    "observedIn": p.observations,
                                    "callerControlled": p.varies,
                                    "required": p.observations > 0,
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                surfacer_ir::OperationTransport::Ax(_) => Vec::new(),
            };
            serde_json::json!({
                "name": row.command,
                "description": op.description,
                "summary": op.summary,
                "kind": op.operation_kind,
                "params": params,
            })
        })
        .collect();

    emit_json(&serde_json::json!({
        "name": descriptor.meta.site_name,
        "version": descriptor.meta.ir_version,
        "description": descriptor.meta.display_name,
        "sourceUrl": descriptor.meta.source_url,
        "exitCodes": {
            "0": "success",
            "1": "user error, the request itself was wrong",
            "2": "system error, the filesystem or network failed",
            "64": "EX_USAGE, a required parameter was not supplied",
            "127": "unknown command",
        },
        "commands": commands,
    }));
    Ok(())
}

/// Append the caller's `name=value` arguments to a URL as a query string.
///
/// This is the Rust counterpart of `withQuery` in the emitted TypeScript CLI.
/// Values are percent-encoded because a parameter is caller-supplied text: an
/// unencoded `&` or `=` in a value would otherwise be read by the target as
/// structure rather than content.
fn with_query(url: &str, argv: &[String]) -> String {
    let pairs: Vec<String> = argv
        .iter()
        .filter(|a| *a != "--json")
        .filter_map(|a| a.split_once('='))
        .map(|(name, value)| format!("{}={}", encode_component(name), encode_component(value)))
        .collect();

    if pairs.is_empty() {
        return url.to_string();
    }
    let separator = if url.contains('?') { '&' } else { '?' };
    format!("{url}{separator}{}", pairs.join("&"))
}

/// Percent-encode one query component.
///
/// Written out rather than pulled from a dependency because the crate already
/// depends on `url` for parsing only, and the unreserved set from RFC 3986 is
/// small enough that spelling it is clearer than adding an encoding crate.
fn encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The parameters an operation was always observed carrying that the caller did
/// not supply, or `None` when nothing is missing.
///
/// This is the Rust half of the rule the TypeScript runtime enforces in
/// `runtime/ts/params.ts`: a parameter present in every observation
/// (`observations > 0`) is required, and one seen only sometimes is reported by
/// `schema` but never enforced. Recon watched traffic and the target publishes
/// no spec, so "present in every observation" is the strongest claim the
/// evidence supports. The two implementations must agree, because the shim and
/// the emitted ts-cli describe the same surface.
fn missing_required_params(
    descriptor: &surfacer_ir::SiteDescriptor,
    operation: &surfacer_ir::OperationDescriptor,
    argv: &[String],
) -> Option<Vec<String>> {
    let surfacer_ir::OperationTransport::Http(http_op) = &operation.transport else {
        return None;
    };
    let endpoint = descriptor
        .http
        .as_ref()
        .and_then(|h| h.endpoints.get(http_op.endpoint_index))?;

    // Only `name=value` tokens count as supplied. A bare word is part of the
    // command path, which was already matched before this runs.
    let provided: std::collections::HashSet<&str> = argv
        .iter()
        .filter_map(|a| a.split_once('=').map(|(name, _)| name))
        .collect();

    let missing: Vec<String> = endpoint
        .params
        .iter()
        .filter(|p| p.observations > 0 && !provided.contains(p.name.as_str()))
        .map(|p| p.name.clone())
        .collect();

    if missing.is_empty() { None } else { Some(missing) }
}

async fn exec_with_ir(descriptor: &surfacer_ir::SiteDescriptor, args: &ExecArgs) -> anyhow::Result<()> {
    // Introspection, answered before anything else so the shim inherits it.
    // The shim forwards its whole argv here, so implementing `schema` at this
    // point is what gives every installed site the command without the shim
    // needing to read the IR itself.
    if args.args.first().map(|a| a.as_str()) == Some("schema") {
        return site_schema_command(descriptor);
    }

    let is_help = args.args.is_empty()
        || args.args.iter().any(|a| a == "--help" || a == "-h");

    let is_open = args.args.first().map(|a| a.as_str()) == Some("open");
    if is_open {
        let remaining: Vec<&str> = args.args[1..].iter().map(|s| s.as_str()).collect();

        let (from_cmd, index_str) = if remaining.len() >= 2 {
            if let Ok(idx) = remaining.last().unwrap().parse::<usize>() {
                (Some(remaining[..remaining.len()-1].join(" ")), idx)
            } else {
                // A malformed `open` is EX_USAGE, not an unknown command: the
                // command exists and the index is what was wrong.
                return Err(crate::output::CodedError::usage(format!("usage: {site} open [command] <index>\n\nExamples:\n  {site} open 1           Open item #1 from last listed command\n  {site} open news 3      Open item #3 from 'news' command", site = args.site)));
            }
        } else if remaining.len() == 1 {
            let Ok(idx) = remaining[0].parse::<usize>() else {
                return Err(crate::output::CodedError::usage(format!("usage: {site} open [command] <index>\n\nExamples:\n  {site} open 1           Open item #1\n  {site} open news 3      Open item #3 from 'news'", site = args.site)));
            };
            (None, idx)
        } else {
            return Err(crate::output::CodedError::usage(format!("usage: {site} open [command] <index>\n\n  List items first:\n    {site} --help", site = args.site)));
        };

        return open_item_by_index(descriptor, &args.site, index_str, from_cmd.as_deref()).await;
    }

    if is_help {
        let help = if crate::execute::use_color() {
            surfacer_emit_cli::build_help_text_colored(descriptor)
        } else {
            surfacer_emit_cli::build_help_text(descriptor)
        };
        println!("{help}");
        return Ok(());
    }

    let is_json = args.args.iter().any(|a| a == "--json");
    // The command key is built from the bare words only. A `name=value` token
    // is an argument to the command, not part of its path, and including it
    // here meant `site user id=Hunter17` looked up the operation
    // "user id=Hunter17", found nothing, and reported the command as unknown.
    // That is the invocation the README documents, and it could not run: every
    // operation taking a parameter was unreachable through `exec` and so
    // through every installed shim. The emitted ts-cli always split them
    // (`parseArgs` reads `name=value` separately), which is why the two
    // interfaces disagreed about the same descriptor.
    let cmd_args: Vec<&str> = args.args.iter()
        .map(|s| s.as_str())
        .filter(|s| *s != "--json")
        .filter(|s| !s.contains('='))
        .collect();

    let command_key = cmd_args.join(" ");
    let operation = descriptor.operations.iter().find(|op| {
        op.command_path.join(" ") == command_key
    });

    let Some(operation) = operation else {
        let available = surfacer_ir::command_help_rows(descriptor)
            .iter()
            .map(|r| format!("    {}  {}", r.command, r.description))
            .collect::<Vec<_>>()
            .join("\n");
        // The shim forwards this exit code verbatim, so this is the line that
        // gives an installed site the same 127 the ts-cli returns.
        return Err(crate::output::CodedError::unknown_command(format!(
            "unknown command '{}' for site '{}'\n\nAvailable commands:\n{}\n\n  List them any time:\n    {} --help\n",
            command_key, args.site, available, args.site
        )));
    };

    // A required parameter that was not supplied is a malformed invocation, not
    // an unknown command: the command exists and the fix is to add an argument.
    // Checking it here rather than after the fetch is what makes the difference
    // observable, since the target answers 200 with its own error page and the
    // command would otherwise exit zero on a request it never should have sent.
    if let Some(missing) = missing_required_params(descriptor, operation, &args.args) {
        return Err(crate::output::CodedError::usage(format!(
            "missing required parameter(s) for '{}': {}\n\n  Supply them as name=value:\n    {} {} {}",
            command_key,
            missing.join(", "),
            args.site,
            command_key,
            missing
                .iter()
                .map(|p| format!("{p}=<value>"))
                .collect::<Vec<_>>()
                .join(" ")
        )));
    }

    let url = match &operation.transport {
        surfacer_ir::OperationTransport::Http(http_op) => {
            let endpoint = descriptor.http.as_ref()
                .and_then(|h| h.endpoints.get(http_op.endpoint_index))
                .ok_or_else(|| anyhow!(
                    "endpoint index {} out of bounds for site '{}'. The IR is inconsistent.\n\n  Validate it:\n    surfacer lint <ir-path>",
                    http_op.endpoint_index, args.site
                ))?;
            let base = url::Url::parse(&descriptor.meta.source_url)
                .map(|u| format!("{}://{}", u.scheme(), u.host_str().unwrap_or("localhost")))
                .unwrap_or_else(|_| descriptor.meta.source_url.clone());
            // The supplied `name=value` arguments become the query string, the
            // same way the emitted ts-cli's `withQuery` builds it. Without this
            // the parameters were parsed and then dropped, so the request went
            // out bare and the target answered with its own error page.
            with_query(&format!("{}{}", base, endpoint.path), &args.args)
        }
        surfacer_ir::OperationTransport::Ax(_) => {
            return Err(anyhow!(
                "AX-based command execution is not yet implemented for '{}'.\n\n  See which commands do run:\n    {} --help",
                args.site, args.site
            ));
        }
    };

    if let Some(ref extractor) = operation.extractor {
        save_last_command(&args.site, &command_key);

        let session = crate::execute::get_session_name(&args.site);
        let html = if let Some(ref session_name) = session {
            crate::execute::fetch_authenticated_html(&url, session_name).await
                .with_context(|| format!("failed to fetch {url} with authenticated session"))?
        } else {
            crate::execute::fetch_raw_html(&url).await
                .with_context(|| format!("failed to fetch {url}"))?
        };

        if let Some(items) = crate::extract::extract_items(&html, extractor) {
            if is_json {
                let json = crate::execute::format_extracted_json(&items, &url, &descriptor.meta.display_name)?;
                println!("{json}");
            } else {
                let formatted = crate::execute::format_extracted_human(
                    &items, &args.site, &command_key, &descriptor.meta.display_name, descriptor,
                );
                println!("{formatted}");
            }
            return Ok(());
        }
    }

    let session = crate::execute::get_session_name(&args.site);
    let result = if let Some(ref session_name) = session {
        let html = crate::execute::fetch_authenticated_html(&url, session_name).await
            .with_context(|| format!("failed to fetch {url} with authenticated session"))?;
        let text = crate::execute::html_to_text_public(&html);
        crate::execute::ExecResult {
            status: 200,
            url: url.clone(),
            title: descriptor.meta.display_name.clone(),
            content: text,
            word_count: 0,
        }
    } else {
        crate::execute::fetch_page(&url).await
            .with_context(|| format!("failed to fetch {url}"))?
    };

    if is_json {
        let json = crate::execute::format_json(&result)?;
        println!("{json}");
    } else {
        let formatted = crate::execute::format_human(&result, &args.site, &command_key, descriptor);
        println!("{formatted}");
    }

    Ok(())
}

pub async fn emit_command(args: EmitArgs) -> anyhow::Result<std::path::PathBuf> {
    let (ir_path, target_label) = match &args.target {
        EmitTargetArg::Cli { ir_path } => (ir_path.clone(), "cli"),
        EmitTargetArg::JustBash { ir_path } => (ir_path.clone(), "just-bash"),
        EmitTargetArg::TsCli { ir_path } => (ir_path.clone(), "ts-cli"),
        EmitTargetArg::Openapi { ir_path } => (ir_path.clone(), "openapi"),
        EmitTargetArg::Mcp { ir_path } => (ir_path.clone(), "mcp"),
    };
    // Emit has no `--json` flag of its own, so the mode is decided by whether
    // stdout is a terminal. That is the whole point of resolving it rather than
    // narrating unconditionally: `surfacer emit ... | something` stays silent.
    let mode = crate::output::Mode::resolve(false);
    let started = std::time::Instant::now();

    narrate(mode, &format!("Reading IR from {}", ir_path.display()));
    let descriptor = surfacer_ir::read_ir(&ir_path)
        .with_context(|| format!("failed to read IR from {}", ir_path.display()))?;

    if let Err(errors) = surfacer_ir::lint_ir(&descriptor) {
        for error in errors {
            eprintln!("warning: {error}");
        }
    }

    narrate(
        mode,
        &format!(
            "Emitting {} target for {} ({} operations)",
            target_label,
            descriptor.meta.site_name,
            descriptor.operations.len()
        ),
    );

    // Targets that write a single generated file share everything but the
    // emitter, the extension, and what to tell the user afterwards.
    let single_file: Option<(&str, fn(&surfacer_ir::SiteDescriptor) -> String, &str)> =
        match target_label {
            "ts-cli" => Some(("ts", surfacer_emit_cli::emit_ts_cli, "TypeScript CLI")),
            "openapi" => Some((
                "openapi.json",
                surfacer_emit_cli::emit_openapi,
                "OpenAPI document",
            )),
            "mcp" => Some(("mcp.js", surfacer_emit_cli::emit_mcp_server, "MCP server")),
            _ => None,
        };

    if let Some((extension, emit, label)) = single_file {
        let out_dir = args.out_dir.unwrap_or_else(|| {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join("emit")
                .join(target_label)
        });
        std::fs::create_dir_all(&out_dir)
            .with_context(|| format!("failed to create {}", out_dir.display()))?;

        let site = &descriptor.meta.site_name;
        let source = emit(&descriptor);
        let source_path = out_dir.join(format!("{site}.{extension}"));
        std::fs::write(&source_path, &source)
            .with_context(|| format!("failed to write {}", source_path.display()))?;

        // The ts-cli module exports its surface instead of running it, so the
        // executable half is a separate file. Emitting both is what keeps the
        // target runnable while leaving the surface importable: a caller who
        // builds on an operation edits neither file, and regenerating cannot
        // destroy work that was never written here.
        if target_label == "ts-cli" {
            let entry = surfacer_emit_cli::emit_ts_entry(&descriptor);
            let entry_path = out_dir.join(format!("{site}.entry.ts"));
            std::fs::write(&entry_path, &entry)
                .with_context(|| format!("failed to write {}", entry_path.display()))?;
        }

        ok(&format!(
            "{label} written: {} ({}B) in {}",
            source_path.display(),
            source.len(),
            elapsed_label(started)
        ));
        eprintln!();

        match target_label {
            "ts-cli" => {
                // Both hints name the entry point, not the module: the module
                // has no `main`, so running it does nothing.
                let entry_display = out_dir.join(format!("{site}.entry.ts"));
                hint("Run it directly:");
                cmd(&format!("scriptc run {} -- --help", entry_display.display()));
                eprintln!();
                hint("Or compile a native binary (no runtime required):");
                cmd(&format!(
                    "scriptc build {} --dynamic -o {site}",
                    entry_display.display()
                ));
            }
            "openapi" => {
                hint("Feed it to any OpenAPI consumer:");
                cmd(&format!("npx @stainless-api/cli generate {}", source_path.display()));
                cmd(&format!("restish api configure {site} {}", source_path.display()));
            }
            "mcp" => {
                hint("Install its dependencies and register it:");
                cmd("npm install @modelcontextprotocol/server zod");
                cmd(&format!(
                    "claude mcp add {site} -- node {}",
                    source_path.display()
                ));
            }
            _ => {}
        }

        return Ok(source_path);
    }

    if target_label == "just-bash" {
        let out_dir = args.out_dir.unwrap_or_else(|| {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join("emit")
                .join("just-bash")
        });
        std::fs::create_dir_all(&out_dir)
            .with_context(|| format!("failed to create {}", out_dir.display()))?;

        let config_content = surfacer_emit_cli::emit_executor_config(&descriptor);
        let config_path = out_dir.join(format!("{}.config.js", descriptor.meta.site_name));
        std::fs::write(&config_path, &config_content)
            .with_context(|| format!("failed to write {}", config_path.display()))?;

        let size = config_content.len();
        ok(&format!(
            "ExecutorConfig written: {} ({}B) in {}",
            config_path.display(),
            size,
            elapsed_label(started)
        ));
        eprintln!();
        hint("Usage in just-bash:");
        cmd("import { Bash } from \"just-bash\";");
        cmd("import { createExecutor } from \"@just-bash/executor\";");
        cmd(&format!(
            "import {{ createSurfacerExecutor }} from \"./{}.config.js\";",
            descriptor.meta.site_name
        ));
        cmd("const executor = await createSurfacerExecutor(createExecutor);");
        cmd("const bash = new Bash({ javascript: { invokeTool: executor.invokeTool }, customCommands: executor.commands });");
        cmd(&format!("await bash.exec('{} --help');", descriptor.meta.site_name));

        return Ok(config_path);
    }

    let out_dir = args.out_dir.unwrap_or_else(|| {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("emit")
            .join("cli")
            .join(&descriptor.meta.site_name)
    });
    // This step shells out to rustc, so it is the one that visibly takes time.
    // Saying so before it starts is the difference between a pause a user reads
    // as work and one they read as a hang.
    narrate(mode, "Compiling the shim with rustc");
    let emitted = surfacer_emit_cli::emit_cli_shim(surfacer_emit_cli::CliEmitRequest {
        descriptor,
        out_dir,
    })?;

    ok(&format!("Shim compiled: {} ({}KB) in {}",
        emitted.binary_path.display(),
        emitted.binary_size / 1024,
        elapsed_label(started)
    ));
    eprintln!();
    hint("Next step:");
    cmd(&format!("surfacer install {}", ir_path.display()));

    Ok(emitted.binary_path)
}

pub async fn install_command(args: InstallArgs) -> anyhow::Result<InstallSuccessView> {
    let mode = crate::output::Mode::resolve(false);
    let started = std::time::Instant::now();

    let source_path = resolve_local_ir_source(&args.source)?;
    let source_label = source_path.display().to_string();

    let descriptor = surfacer_ir::read_ir(&source_path)
        .with_context(|| format!("failed to read IR from {}", source_path.display()))?;
    let progress = InstallProgressView {
        source_label,
        version_label: descriptor.meta.ir_version.clone(),
    };
    if !mode.is_json() {
        render_install_progress(&progress);
    }

    if let Err(errors) = surfacer_ir::lint_ir(&descriptor) {
        for error in errors {
            // A warning is a diagnostic. This was a `println!`, which put it on
            // stdout and made a piped install unparseable for the caller.
            warn(&format!("{error}"));
        }
    }

    let home_dir = home_dir()?;
    let site_ir_path = surfacer_ir::site_ir_path(&home_dir, &descriptor.meta.site_name);
    narrate(mode, &format!("Copying IR to {}", site_ir_path.display()));
    surfacer_ir::write_ir(&site_ir_path, &descriptor)
        .with_context(|| format!("failed to copy IR to {}", site_ir_path.display()))?;

    let shim_build_dir = std::env::temp_dir().join(format!(
        "surfacer-install-{}-{}",
        descriptor.meta.site_name,
        std::process::id()
    ));
    narrate(mode, "Compiling the shim with rustc");
    let emitted = surfacer_emit_cli::emit_cli_shim(surfacer_emit_cli::CliEmitRequest {
        descriptor: descriptor.clone(),
        out_dir: shim_build_dir,
    })?;

    let dest_dir = install_destination(&args)?;
    narrate(mode, &format!("Placing the command in {}", dest_dir.display()));
    std::fs::create_dir_all(&dest_dir)
        .with_context(|| format!("failed to create destination dir {}", dest_dir.display()))?;
    let installed_shim_path = dest_dir.join(&descriptor.meta.site_name);
    std::fs::copy(&emitted.binary_path, &installed_shim_path).with_context(|| {
        format!(
            "failed to copy shim from {} to {}",
            emitted.binary_path.display(),
            installed_shim_path.display()
        )
    })?;

    let registry_path = surfacer_ir::registry_path(&home_dir);
    let mut registry = surfacer_ir::RegistryIndex::load(&registry_path)
        .with_context(|| format!("failed to load registry at {}", registry_path.display()))?;
    registry.upsert(surfacer_ir::InstalledSiteEntry {
        site_name: descriptor.meta.site_name.clone(),
        ir_path: site_ir_path.clone(),
        shim_path: installed_shim_path.clone(),
    });
    registry
        .save(&registry_path)
        .with_context(|| format!("failed to write registry at {}", registry_path.display()))?;

    let meta_path = surfacer_ir::site_meta_path(&home_dir, &descriptor.meta.site_name);
    if let Some(parent) = meta_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create site metadata dir {}", parent.display()))?;
    }
    let install_record = surfacer_ir::InstallRecord {
        site_name: descriptor.meta.site_name.clone(),
        ir_path: site_ir_path,
        shim_path: installed_shim_path,
        installed_at: timestamp_string()?,
        source: surfacer_ir::InstallSource::LocalPath(surfacer_ir::LocalPathSource {
            path: source_path,
        }),
    };
    std::fs::write(&meta_path, serde_json::to_vec_pretty(&install_record)?)
        .with_context(|| format!("failed to write install metadata to {}", meta_path.display()))?;

    let in_path = std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .any(|p| std::path::Path::new(p) == dest_dir);

    let hint_text = if in_path {
        format!("Run: {} --help", descriptor.meta.site_name)
    } else {
        format!(
            "⚠ {} is not in your PATH. Add it:\n  echo 'export PATH=\"{}:$PATH\"' >> ~/.zshrc && source ~/.zshrc\n\nThen try:\n  {} --help",
            dest_dir.display(),
            dest_dir.display(),
            descriptor.meta.site_name
        )
    };

    let view = InstallSuccessView {
        site_name: descriptor.meta.site_name.clone(),
        command_count: descriptor.operations.len(),
        hint: hint_text,
    };
    ok(&format!(
        "Installed: {} ({} commands) in {}",
        view.site_name,
        view.command_count,
        elapsed_label(started)
    ));
    eprintln!("{}", view.hint);

    Ok(view)
}

pub fn render_install_progress(view: &InstallProgressView) {
    if use_color() {
        eprintln!("{} {} {} ({})",
            "⠋".cyan(),
            "Installing from".dimmed(),
            view.source_label.white(),
            format!("v{}", view.version_label).dimmed()
        );
    } else {
        eprintln!("⠋ Installing IR from {} (version {})", view.source_label, view.version_label);
    }
}

async fn open_item_by_index(
    descriptor: &surfacer_ir::SiteDescriptor,
    site_name: &str,
    index: usize,
    from_command: Option<&str>,
) -> anyhow::Result<()> {
    let operation = if let Some(cmd) = from_command {
        descriptor.operations.iter().find(|op| {
            op.command_path.join(" ") == cmd && op.extractor.is_some()
        }).or_else(|| {
            descriptor.operations.iter().find(|op| op.extractor.is_some())
        })
    } else {
        load_last_command(site_name)
            .and_then(|last| {
                descriptor.operations.iter().find(|op| {
                    op.command_path.join(" ") == last && op.extractor.is_some()
                })
            })
            .or_else(|| {
                descriptor.operations.iter().find(|op| op.extractor.is_some())
            })
    };

    let Some(operation) = operation else {
        return Err(anyhow!(
            "no extractors configured for site '{site_name}', so there is no list to open from.\n\n  Re-run recon to detect structure, then reinstall:\n    surfacer install <new-ir-path>"
        ));
    };

    let extractor = operation.extractor.as_ref().unwrap();
    let url = match &operation.transport {
        surfacer_ir::OperationTransport::Http(http_op) => {
            let endpoint = descriptor.http.as_ref()
                .and_then(|h| h.endpoints.get(http_op.endpoint_index))
                .with_context(|| format!(
                    "endpoint {} is missing from the IR for '{site_name}'.\n\n  Validate it:\n    surfacer lint <ir-path>",
                    http_op.endpoint_index
                ))?;
            let base = url::Url::parse(&descriptor.meta.source_url)
                .map(|u| format!("{}://{}", u.scheme(), u.host_str().unwrap_or("localhost")))
                .unwrap_or_else(|_| descriptor.meta.source_url.clone());
            format!("{}{}", base, endpoint.path)
        }
        _ => return Err(anyhow!(
            "open requires an HTTP operation, and '{site_name}' has none.\n\n  See which commands do run:\n    {site_name} --help"
        )),
    };

    step(&format!("Fetching {} to find item #{}...", operation.command_path.join(" "), index));
    let html = crate::execute::fetch_raw_html(&url).await?;

    let items = crate::extract::extract_items(&html, extractor).with_context(|| format!(
        "extraction found no items on the page, so the selectors in the IR no longer match.\n\n  Check whether the site moved:\n    surfacer check {site_name}"
    ))?;

    let item = items.iter().find(|i| i.index == index)
        .ok_or_else(|| crate::output::CodedError::usage(format!(
            "item #{index} not found. The page has {} items (1-{}).\n\n  Pick one in range:\n    {site_name} open 1",
            items.len(), items.len()
        )))?;

    let item_url = item.primary_url()
        .ok_or_else(|| anyhow!(
            "item #{index} has no URL field, so there is nothing to open.\n\n  See the item as data:\n    {site_name} {} --json",
            operation.command_path.join(" ")
        ))?;

    let title = item.primary_title().unwrap_or("(untitled)");
    ok(&format!("Opening: {}", title));
    hint(item_url);

    open_url_in_browser(item_url).await?;
    Ok(())
}

async fn shell_command() -> anyhow::Result<()> {
    crate::shell::run_shell().await
}

async fn auth_command(args: AuthArgs) -> anyhow::Result<()> {
    match args.action {
        AuthAction::Login(login) => auth_login(login).await,
        AuthAction::Status(status) => auth_status(status).await,
        AuthAction::Logout(logout) => auth_logout(logout).await,
    }
}

async fn auth_login(args: AuthLoginArgs) -> anyhow::Result<()> {
    let home = home_dir()?;
    let ir_path = surfacer_ir::site_ir_path(&home, &args.site);
    if !ir_path.exists() {
        return Err(crate::output::CodedError::unknown_command(format!(
            "site '{}' is not installed, so there is nothing to log in to.\n\n  Install it first:\n    surfacer install <ir-path>",
            args.site
        )));
    }

    let descriptor = surfacer_ir::read_ir(&ir_path)?;
    let login_url = args.url.clone().unwrap_or_else(|| descriptor.meta.source_url.clone());
    let session_name = format!("surfacer-{}", args.site);

    step(&format!("Opening {} for authentication...", login_url));
    hint("Log in normally in the browser window.");
    hint("Press ENTER here when you're logged in.");

    let browser = surfacer_probe::agent_browser::BrowserProcess {
        child_id: 0,
        cdp_port: 9222,
        profile_dir: std::path::PathBuf::new(),
    };
    let probe_opts = surfacer_probe::ProbeOptions {
        url: login_url.clone(),
        visible: true,
        output_dir: std::env::temp_dir().join(format!("surfacer-auth-{}", args.site)),
    };
    let session = surfacer_probe::agent_browser::connect_session(browser, &probe_opts).await
        .context("failed to connect to browser. Is Comet running with --remote-debugging-port=9222?")?;

    ok(&format!("Browser opened: {}", login_url));

    // If the descriptor wants a browser-bootstrapped token, record the login
    // navigation into a HAR so the token can be pulled from it after ENTER.
    let token_auth = find_browser_token_auth(&descriptor);
    if token_auth.is_some() {
        surfacer_probe::agent_browser::start_har_capture(&session).await
            .context("failed to start HAR capture for token login")?;
    }

    eprintln!();
    step("Waiting for you to log in... press ENTER when done.");
    wait_for_enter().await?;

    let session_dir = surfacer_ir::site_dir(&home, &args.site);
    std::fs::create_dir_all(&session_dir)?;
    let session_file = session_dir.join("session-name");
    std::fs::write(&session_file, &session_name)?;

    if let Some(auth) = token_auth {
        capture_and_store_token(&session, auth, &session_dir).await?;
    }

    ok(&format!("Session saved for '{}'. Commands will now use authenticated state.", args.site));
    hint(&format!("Try: {} --help", args.site));

    Ok(())
}

/// Find the first `BrowserBootstrappedToken` auth in the descriptor, checking
/// the HTTP surface default first, then per-operation overrides. `auth login`
/// only needs the token capture spec, which is site-wide in practice.
fn find_browser_token_auth(
    descriptor: &surfacer_ir::SiteDescriptor,
) -> Option<&surfacer_ir::BrowserBootstrappedTokenAuth> {
    if let Some(surfacer_ir::AuthMode::BrowserBootstrappedToken(auth)) =
        descriptor.http.as_ref().and_then(|h| h.auth.as_ref())
    {
        return Some(auth);
    }
    descriptor.operations.iter().find_map(|op| match op.auth.as_ref() {
        Some(surfacer_ir::AuthMode::BrowserBootstrappedToken(auth)) => Some(auth),
        _ => None,
    })
}

/// Stop the HAR, extract the token per the capture spec, decode its expiry, and
/// persist it as `token.json` next to `session-name`. Ports the proven logic in
/// crafter-research/sunat-cli/packages/cli/src/plataforma/session.ts.
async fn capture_and_store_token(
    session: &surfacer_probe::ProbeSession,
    auth: &surfacer_ir::BrowserBootstrappedTokenAuth,
    session_dir: &Path,
) -> anyhow::Result<()> {
    let har_path = surfacer_probe::agent_browser::stop_har_capture(session).await
        .context("failed to stop HAR capture for token login")?;
    let bytes = std::fs::read(&har_path)
        .with_context(|| format!("failed to read captured HAR at {}", har_path.display()))?;
    let har = surfacer_probe::har::parse_har(&bytes)?;

    let token = surfacer_probe::extract_token(&har, &auth.acquire.capture)?
        .ok_or_else(|| anyhow!(
            "no token found in the login network log. Navigate into the authenticated form first, then press ENTER (the token only appears once the form loads)."
        ))?;

    let expires_at = crate::token_cache::decode_exp(&token)?;
    let captured_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock before unix epoch")?
        .as_secs();
    let cache = crate::token_cache::TokenCache {
        token,
        expires_at,
        captured_at,
    };

    let token_file = session_dir.join("token.json");
    std::fs::write(&token_file, serde_json::to_string_pretty(&cache)?)
        .with_context(|| format!("failed to write {}", token_file.display()))?;

    ok(&format!("Token captured (expires at {expires_at})."));
    Ok(())
}

async fn auth_status(args: AuthStatusArgs) -> anyhow::Result<()> {
    let home = home_dir()?;
    let session_file = surfacer_ir::site_dir(&home, &args.site).join("session-name");

    if session_file.exists() {
        let session = std::fs::read_to_string(&session_file)?;
        ok(&format!("Site '{}' has authenticated session: {}", args.site, session));
    } else {
        warn(&format!("Site '{}' has no authenticated session.", args.site));
        hint(&format!("Run: surfacer auth login {}", args.site));
    }
    Ok(())
}

async fn auth_logout(args: AuthLogoutArgs) -> anyhow::Result<()> {
    let home = home_dir()?;
    let session_file = surfacer_ir::site_dir(&home, &args.site).join("session-name");

    if session_file.exists() {
        std::fs::remove_file(&session_file)?;
        ok(&format!("Logged out of '{}'.", args.site));
    } else {
        hint(&format!("Site '{}' was not logged in.", args.site));
    }
    Ok(())
}

/// This CLI's own command surface, as data.
///
/// An agent reads this instead of parsing `--help`, which is prose written for
/// a person and changes shape without notice. `version` lets a caller detect
/// that the surface it learned is no longer the one installed.
fn schema_command() -> anyhow::Result<()> {
    emit_json(&serde_json::json!({
        "name": "surfacer",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "Compile an IR describing a surface into working interfaces",
        "exitCodes": {
            "0": "success",
            "1": "user error, the request itself was wrong",
            "2": "system error, the filesystem or network failed",
            "64": "EX_USAGE, a required parameter was not supplied",
            "127": "unknown command or unknown site",
        },
        "commands": [
            {
                "name": "lint",
                "summary": "Validate an IR before anything downstream reads it",
                "args": [{ "name": "ir_path", "required": true }],
                "flags": ["--json"],
            },
            {
                "name": "install",
                "summary": "Register an IR under its site name",
                "args": [{ "name": "source", "required": true }],
                "flags": ["--dest"],
            },
            {
                "name": "emit",
                "summary": "Generate an interface from an IR",
                "args": [{ "name": "target", "required": true,
                           "values": ["cli", "ts-cli", "just-bash", "openapi", "mcp"] },
                         { "name": "ir_path", "required": true }],
                "flags": ["--out-dir"],
            },
            {
                "name": "exec",
                "summary": "Run an operation from an installed site",
                "args": [{ "name": "site", "required": true }],
            },
            {
                "name": "check",
                "summary": "Detect whether an installed site drifted from its IR",
                "args": [{ "name": "site", "required": true }],
                "flags": ["--json"],
            },
            {
                "name": "diff",
                "summary": "Compare two IRs and report what changed for a caller",
                "args": [
                    { "name": "before", "required": true },
                    { "name": "after", "required": true }
                ],
                "flags": ["--json"],
            },
            {
                "name": "auth",
                "summary": "Capture and manage a session for an authenticated site",
                "subcommands": ["login", "status", "logout"],
            },
            {
                "name": "shell",
                "summary": "Open an interactive session against installed sites",
                "args": [],
                "flags": [],
            },
            {
                "name": "skills",
                "summary": "Serve the agent-facing manual embedded in this binary",
                "subcommands": ["list", "get"],
            },
            {
                "name": "schema",
                "summary": "Print this command surface as JSON",
            },
        ],
    }));
    Ok(())
}

/// The agent-facing manual, embedded at build time.
///
/// Serving it from the binary rather than shipping a copy elsewhere is the
/// point: a manual kept in a second place drifts from the version installed,
/// and the reader has no way to tell it went stale. This one is always what
/// the running binary was built from.
const SKILL_CORE: &str = include_str!("../../../skills/surfacer/SKILL.md");

fn skills_command(args: SkillsArgs) -> anyhow::Result<()> {
    match args.action {
        SkillsAction::List => {
            // The listing is a diagnostic; only a requested document is data.
            eprintln!("core    How surfacer works: the loop, the six targets, drift, auth");
            hint("Print one with: surfacer skills get core");
            Ok(())
        }
        SkillsAction::Get(get) => match get.name.as_str() {
            "core" => {
                println!("{SKILL_CORE}");
                Ok(())
            }
            // A document that does not exist is the same class of mistake as a
            // command that does not exist, so it carries the same code.
            other => Err(crate::output::CodedError::unknown_command(format!(
                "unknown skill '{other}'.\n\n  See what exists:\n    surfacer skills list"
            ))),
        },
    }
}

/// Detect whether an installed site drifted out from under its IR.
///
/// Known limitation: this only covers `descriptor.http`. It takes up to three
/// endpoints as canaries and fingerprints each with a HEAD-style request, so
/// the whole check is an HTTP reachability comparison.
///
/// An IR for a non-HTTP terrain (a file format, a hardware interface, a pure
/// AX surface) has no `http` surface to sample, so it exits early with "no
/// endpoints to check" and the drift check tells that site nothing. That is a
/// known limitation, not a bug: the canary technique does not generalize to
/// terrains where there is no endpoint to probe. Those terrains need their own
/// drift signal (a format version, a firmware revision, an AX tree hash), which
/// this command does not implement.
pub async fn check_command(args: CheckArgs) -> anyhow::Result<()> {
    let home = home_dir()?;
    let ir_path = surfacer_ir::site_ir_path(&home, &args.site);
    if !ir_path.exists() {
        return Err(crate::output::CodedError::unknown_command(format!(
            "site '{}' is not installed, so there is no IR to check against.\n\n  Install it first:\n    surfacer install <ir-path>",
            args.site
        )));
    }

    let descriptor = surfacer_ir::read_ir(&ir_path)?;
    let fingerprint_path = surfacer_ir::site_dir(&home, &args.site).join("fingerprint.json");

    let base = url::Url::parse(&descriptor.meta.source_url)
        .map(|u| format!("{}://{}", u.scheme(), u.host_str().unwrap_or("localhost")))
        .unwrap_or_else(|_| descriptor.meta.source_url.clone());

    let canaries: Vec<&surfacer_ir::HttpEndpoint> = descriptor
        .http
        .as_ref()
        .map(|h| h.endpoints.iter().take(3).collect())
        .unwrap_or_default();

    let mode = crate::output::Mode::resolve(args.json);

    if canaries.is_empty() {
        if mode.is_json() {
            // A terrain with no endpoints is not an error, it is a site this
            // check cannot speak about. Saying so as data keeps a caller from
            // reading silence as "no drift".
            emit_json(&serde_json::json!({
                "site": args.site,
                "checked": false,
                "reason": "no HTTP endpoints to check drift against",
                "technique": descriptor.provenance.technique,
            }));
            return Ok(());
        }
        warn("No HTTP endpoints to check drift against.");
        return Ok(());
    }

    let started = std::time::Instant::now();
    narrate(
        mode,
        &format!(
            "Checking {} canary endpoint(s) for {}",
            canaries.len(),
            args.site
        ),
    );

    let mut current: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for ep in &canaries {
        let url = format!("{}{}", base, ep.path);
        // Each canary is a network round trip, so naming the one in flight is
        // what keeps a slow target from looking like a stalled command.
        narrate(mode, &format!("  fetching {}", ep.path));
        match reqwest_head(&url).await {
            Ok(sig) => {
                current.insert(ep.path.clone(), sig);
            }
            Err(e) => {
                warn(&format!("  {} failed: {}", ep.path, e));
            }
        }
    }

    if current.is_empty() {
        err("Could not reach any canary endpoints.");
        // Unreachable is a system failure, and this error must classify as one
        // so a caller retries it. Wrapping an io::Error is what `exit_code_for`
        // reads, so the code says 2 rather than "the request was wrong".
        return Err(anyhow::Error::new(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            format!("site '{}' unreachable at {}", args.site, base),
        ))
        .context(format!(
            "drift check failed for '{}'.\n\n  Confirm the site is up, then re-run:\n    surfacer check {}",
            args.site, args.site
        )));
    }

    if !fingerprint_path.exists() {
        let json = serde_json::to_string_pretty(&current)?;
        std::fs::write(&fingerprint_path, &json)?;
        if mode.is_json() {
            emit_json(&serde_json::json!({
                "site": args.site,
                "checked": true,
                "baseline": true,
                "drifted": [],
                "endpoints": current.len(),
                "technique": descriptor.provenance.technique,
            }));
            return Ok(());
        }
        ok(&format!(
            "Baseline fingerprint saved ({} endpoints) in {}",
            current.len(),
            elapsed_label(started)
        ));
        hint("Run it again later to detect drift:");
        cmd(&format!("surfacer check {}", args.site));
        return Ok(());
    }

    let stored: std::collections::BTreeMap<String, String> =
        serde_json::from_str(&std::fs::read_to_string(&fingerprint_path)?)?;

    let mut drifted = Vec::new();
    let mut matched = 0;

    for (path, current_sig) in &current {
        if let Some(stored_sig) = stored.get(path) {
            if current_sig != stored_sig {
                drifted.push(path.clone());
            } else {
                matched += 1;
            }
        } else {
            drifted.push(path.clone());
        }
    }

    if mode.is_json() {
        // `fingerprintUpdated` is not decoration: when drift is found the
        // baseline is rewritten, so the next run reports clean whether or not
        // anything was fixed. A caller polling this command has to know that
        // this result is the one that carried the signal.
        let updated = !drifted.is_empty();
        if updated {
            let json = serde_json::to_string_pretty(&current)?;
            std::fs::write(&fingerprint_path, &json)?;
        }
        emit_json(&serde_json::json!({
            "site": args.site,
            "checked": true,
            "baseline": false,
            "drifted": drifted,
            "matched": matched,
            "endpoints": current.len(),
            "technique": descriptor.provenance.technique,
            "sourceUrl": descriptor.meta.source_url,
            "fingerprintUpdated": updated,
        }));
        return Ok(());
    }

    if drifted.is_empty() {
        ok(&format!(
            "No drift detected ({}/{} endpoints match) in {}",
            matched,
            current.len(),
            elapsed_label(started)
        ));
    } else {
        warn(&format!("Drift detected in {} endpoint(s):", drifted.len()));
        for path in &drifted {
            hint(&format!("  {path}"));
        }
        eprintln!();
        // How to refresh the IR depends on where it came from. Telling the
        // author of an agent-made IR to regenerate it mechanically would throw
        // away the judgment that produced it, so the two cases differ.
        match descriptor.provenance.technique {
            surfacer_ir::ProvenanceTechnique::Agent => {
                hint("The site may have changed. Re-run the recon skill on it and reinstall:");
                cmd(&format!("/surfacer {}", descriptor.meta.source_url));
                cmd("surfacer install <new-ir-path>");
            }
            _ => {
                hint("The site may have changed. Replace the IR with an updated one:");
                cmd("surfacer install <new-ir-path>");
            }
        }

        let json = serde_json::to_string_pretty(&current)?;
        std::fs::write(&fingerprint_path, &json)?;
        hint("Fingerprint updated.");
    }

    Ok(())
}

async fn reqwest_head(url: &str) -> anyhow::Result<String> {
    let output = tokio::process::Command::new("curl")
        .args(["-sf", "-o", "/dev/null", "-w", "%{http_code}|%{content_type}|%{size_download}", url])
        .output()
        .await
        .context("failed to curl")?;

    if !output.status.success() {
        // Rendered inline next to the endpoint path, so it stays to one line
        // and the caller-facing next command lives at the call site, which is
        // the only place that knows the site name.
        return Err(anyhow!(
            "unreachable (curl exited {})",
            output.status.code().unwrap_or(-1)
        ));
    }

    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn save_last_command(site_name: &str, command: &str) {
    if let Ok(home) = std::env::var("HOME") {
        let state_path = surfacer_ir::site_dir(&std::path::PathBuf::from(home), site_name)
            .join("last-command");
        let _ = std::fs::write(state_path, command);
    }
}

fn load_last_command(site_name: &str) -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let state_path = surfacer_ir::site_dir(&std::path::PathBuf::from(home), site_name)
        .join("last-command");
    std::fs::read_to_string(state_path).ok()
}

async fn open_url_in_browser(url: &str) -> anyhow::Result<()> {
    let cmd = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "start"
    } else {
        "xdg-open"
    };

    tokio::process::Command::new(cmd)
        .arg(url)
        .spawn()
        .with_context(|| format!("failed to open browser with {cmd}"))?;

    Ok(())
}

fn home_dir() -> anyhow::Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is not set")
}

fn install_destination(args: &InstallArgs) -> anyhow::Result<PathBuf> {
    match &args.dest {
        Some(path) => Ok(path.clone()),
        None => Ok(home_dir()?.join(".local").join("bin")),
    }
}

fn resolve_local_ir_source(source: &str) -> anyhow::Result<PathBuf> {
    let path = PathBuf::from(source);
    if path.exists() {
        return Ok(path);
    }
    // The old message blamed the source kind for every failure, which sent
    // someone who simply mistyped a filename looking for a remote-source
    // feature that was never the problem. A path-shaped argument that is not
    // there is a missing file, and only a URL is actually unsupported.
    if source.contains("://") {
        return Err(anyhow!(
            "remote IR sources are not supported in this build, only local file paths.\n\n  Download it first, then install the file:\n    surfacer install ./<name>.surfacer.json"
        ));
    }
    Err(anyhow::Error::new(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        format!("no such file: {source}"),
    ))
    .context(format!(
        "no IR at `{source}`.\n\n  List the descriptors here:\n    ls *.surfacer.json"
    )))
}

async fn wait_for_enter() -> anyhow::Result<()> {
    let stdin = tokio::io::stdin();
    let mut reader = BufReader::new(stdin);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .await
        .context("failed to read ENTER confirmation from stdin")?;
    Ok(())
}

fn timestamp_string() -> anyhow::Result<String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock before unix epoch")?
        .as_secs();
    Ok(format!("{now}"))
}

pub fn flush_stdout() -> anyhow::Result<()> {
    io::stdout().flush().context("failed to flush stdout")
}

#[cfg(test)]
mod auth_login_tests {
    use super::find_browser_token_auth;
    use surfacer_ir::{
        AuthMode, BrowserAcquisition, BrowserBootstrappedTokenAuth, CredentialLocation,
        HttpSurface, Provenance, ProvenanceTechnique, RenewalStrategy, SiteDescriptor, SiteMeta,
        TokenCapture, TokenTtl, TokenUse,
    };

    fn descriptor_with_surface_auth(auth: Option<AuthMode>) -> SiteDescriptor {
        SiteDescriptor {
            meta: SiteMeta {
                site_name: "sunat".into(),
                display_name: "SUNAT".into(),
                source_url: "https://www.sunat.gob.pe".into(),
                ir_version: "0.1.0".into(),
            },
            provenance: Provenance {
                generated_at: "2026-08-09T00:00:00Z".into(),
                technique: ProvenanceTechnique::Http,
                classifier_bucket: "FormSessionLegacy".into(),
                probe_duration_sec: 1,
            },
            operations: Vec::new(),
            http: Some(HttpSurface {
                endpoints: Vec::new(),
                auth,
            }),
            ax: None,
        }
    }

    fn browser_token_mode() -> AuthMode {
        AuthMode::BrowserBootstrappedToken(BrowserBootstrappedTokenAuth {
            acquire: BrowserAcquisition {
                login_url: "https://e-menu.sunat.gob.pe/login".into(),
                capture: TokenCapture::RequestQueryParam {
                    url_contains: "servletAcceso".into(),
                    param: "idCache".into(),
                },
                session_ref: Some("sunat".into()),
            },
            use_: TokenUse {
                location: CredentialLocation::Header,
                name: "IdCache".into(),
                value_prefix: None,
            },
            ttl: TokenTtl {
                seconds: 3600,
                on_expiry: RenewalStrategy::PromptReauth,
            },
        })
    }

    #[test]
    fn finds_browser_token_auth_on_surface() {
        let descriptor = descriptor_with_surface_auth(Some(browser_token_mode()));
        let found = find_browser_token_auth(&descriptor).expect("expected browser token auth");
        assert!(matches!(
            found.acquire.capture,
            TokenCapture::RequestQueryParam { .. }
        ));
    }

    #[test]
    fn descriptor_without_browser_auth_does_not_capture() {
        // A public surface (auth None) must return None, so auth login never
        // starts HAR capture or looks for a token.
        let descriptor = descriptor_with_surface_auth(Some(AuthMode::None));
        assert!(find_browser_token_auth(&descriptor).is_none());

        // And a descriptor with no surface auth at all.
        let bare = descriptor_with_surface_auth(None);
        assert!(find_browser_token_auth(&bare).is_none());
    }
}

#[cfg(test)]
mod zero_arg_tests {
    use super::{WorkingContext, missing_required_params, resolve_context};

    /// A temp directory unique to the test that asks for it, so these can run
    /// in parallel without one test's descriptors appearing in another's scan.
    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "surfacer-zero-arg-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn touch(dir: &std::path::Path, name: &str) {
        std::fs::write(dir.join(name), "{}").expect("write descriptor");
    }

    #[test]
    fn one_descriptor_is_the_thing_to_act_on() {
        let dir = temp_dir("one");
        touch(&dir, "news.surfacer.json");

        match resolve_context(&dir, Vec::new()) {
            WorkingContext::OneDescriptor(path) => {
                assert_eq!(path.file_name().unwrap(), "news.surfacer.json");
            }
            other => panic!("expected one descriptor, got {other:?}"),
        }
    }

    #[test]
    fn several_descriptors_are_never_picked_for_the_user() {
        // Choosing one of these would be a guess, and the guess is the failure
        // mode: a bare command that acts on the wrong IR is worse than one that
        // asks which.
        let dir = temp_dir("many");
        touch(&dir, "b.surfacer.json");
        touch(&dir, "a.surfacer.json");

        match resolve_context(&dir, Vec::new()) {
            WorkingContext::ManyDescriptors(paths) => {
                assert_eq!(paths.len(), 2);
                // Sorted, so the listing is stable across runs.
                assert_eq!(paths[0].file_name().unwrap(), "a.surfacer.json");
            }
            other => panic!("expected many descriptors, got {other:?}"),
        }
    }

    #[test]
    fn installed_sites_are_reported_when_there_is_no_descriptor() {
        let dir = temp_dir("installed");
        let context = resolve_context(&dir, vec!["news-ycombinator-com".to_string()]);
        assert_eq!(
            context,
            WorkingContext::InstalledSites(vec!["news-ycombinator-com".to_string()])
        );
    }

    #[test]
    fn nothing_here_and_nothing_installed_is_the_empty_state() {
        let dir = temp_dir("empty");
        assert_eq!(resolve_context(&dir, Vec::new()), WorkingContext::Empty);
    }

    #[test]
    fn a_descriptor_wins_over_installed_sites() {
        // Someone standing in a directory with an IR is working on that IR,
        // whatever else is installed on the machine.
        let dir = temp_dir("both");
        touch(&dir, "news.surfacer.json");
        let context = resolve_context(&dir, vec!["other-site".to_string()]);
        assert!(matches!(context, WorkingContext::OneDescriptor(_)));
    }

    #[test]
    fn unrelated_json_files_are_not_descriptors() {
        // `.surfacer.json` is the suffix, not `.json`. A package.json sitting
        // next to an IR must not be offered as one.
        let dir = temp_dir("unrelated");
        touch(&dir, "package.json");
        touch(&dir, "tsconfig.json");
        assert_eq!(resolve_context(&dir, Vec::new()), WorkingContext::Empty);
    }

    fn descriptor_with_params(params: Vec<surfacer_ir::ParamDescriptor>) -> surfacer_ir::SiteDescriptor {
        surfacer_ir::SiteDescriptor {
            meta: surfacer_ir::SiteMeta {
                site_name: "x".into(),
                display_name: "X".into(),
                source_url: "https://x.test".into(),
                ir_version: "0.1.0".into(),
            },
            provenance: surfacer_ir::Provenance {
                generated_at: "0".into(),
                technique: surfacer_ir::ProvenanceTechnique::Http,
                classifier_bucket: "HtmlRendered".into(),
                probe_duration_sec: 1,
            },
            operations: vec![surfacer_ir::OperationDescriptor {
                command_path: vec!["user".into()],
                summary: "User".into(),
                description: "Look up a user".into(),
                operation_kind: surfacer_ir::OperationKind::Read,
                transport: surfacer_ir::OperationTransport::Http(surfacer_ir::HttpOperation {
                    endpoint_index: 0,
                }),
                extractor: None,
                auth: None,
            }],
            http: Some(surfacer_ir::HttpSurface {
                endpoints: vec![surfacer_ir::HttpEndpoint {
                    namespace: vec!["user".into()],
                    method: surfacer_ir::HttpMethod::Get,
                    path: "/user".into(),
                    description: "User".into(),
                    operation_kind: surfacer_ir::OperationKind::Read,
                    sample_request_content_type: None,
                    sample_response_content_type: Some("text/html".into()),
                    params,
                }],
                auth: None,
            }),
            ax: None,
        }
    }

    fn param(name: &str, observations: u32) -> surfacer_ir::ParamDescriptor {
        surfacer_ir::ParamDescriptor {
            name: name.into(),
            varies: true,
            example: Some("sample".into()),
            observations,
        }
    }

    #[test]
    fn a_parameter_seen_in_every_observation_is_required() {
        let descriptor = descriptor_with_params(vec![param("id", 4)]);
        let op = &descriptor.operations[0];
        let missing = missing_required_params(&descriptor, op, &["user".to_string()]);
        assert_eq!(missing, Some(vec!["id".to_string()]));
    }

    #[test]
    fn supplying_the_parameter_satisfies_the_check() {
        let descriptor = descriptor_with_params(vec![param("id", 4)]);
        let op = &descriptor.operations[0];
        let missing =
            missing_required_params(&descriptor, op, &["user".to_string(), "id=Hunter17".to_string()]);
        assert_eq!(missing, None);
    }

    #[test]
    fn a_parameter_never_observed_is_not_enforced() {
        // The rule is evidence, not a contract. A parameter recon never saw
        // carried cannot be claimed as required, so it must not block a call.
        let descriptor = descriptor_with_params(vec![param("optional", 0)]);
        let op = &descriptor.operations[0];
        assert_eq!(
            missing_required_params(&descriptor, op, &["user".to_string()]),
            None
        );
    }

    #[test]
    fn a_name_value_argument_is_not_part_of_the_command_path() {
        use super::with_query;

        // The regression this guards: `site user id=Hunter17` used to build the
        // command key "user id=Hunter17", match no operation, and report the
        // documented invocation as an unknown command.
        let url = with_query("https://x.test/user", &["user".to_string(), "id=Hunter17".to_string()]);
        assert_eq!(url, "https://x.test/user?id=Hunter17");
    }

    #[test]
    fn a_command_with_no_arguments_gets_no_query_string() {
        use super::with_query;
        assert_eq!(
            with_query("https://x.test/front", &["front".to_string()]),
            "https://x.test/front"
        );
    }

    #[test]
    fn the_json_flag_never_reaches_the_target() {
        use super::with_query;
        // `--json` is how the caller asks this CLI for machine output. Sending
        // it upstream would make it a parameter of someone else's request.
        assert_eq!(
            with_query("https://x.test/user", &["user".to_string(), "--json".to_string()]),
            "https://x.test/user"
        );
    }

    #[test]
    fn values_are_percent_encoded() {
        use super::with_query;
        // An unencoded `&` in a value would be read by the target as the start
        // of another parameter, which silently changes the request.
        let url = with_query("https://x.test/q", &["q=a b&c=d".to_string()]);
        assert_eq!(url, "https://x.test/q?q=a%20b%26c%3Dd");
    }

    #[test]
    fn a_url_that_already_has_a_query_gets_an_ampersand() {
        use super::with_query;
        assert_eq!(
            with_query("https://x.test/p?page=2", &["id=7".to_string()]),
            "https://x.test/p?page=2&id=7"
        );
    }

    #[test]
    fn this_matches_the_typescript_runtime_rule() {
        // runtime/ts/params.ts enforces `observations > 0 && !provided`. Both
        // interfaces describe the same surface, so a call that is valid through
        // the shim must be valid through the emitted ts-cli and the reverse.
        let descriptor = descriptor_with_params(vec![param("required", 3), param("never", 0)]);
        let op = &descriptor.operations[0];
        assert_eq!(
            missing_required_params(&descriptor, op, &["user".to_string()]),
            Some(vec!["required".to_string()])
        );
    }
}

/// Report what changed between two IRs.
///
/// The exit code carries the verdict so a pipeline can gate on it without
/// parsing anything: 0 when a caller written against `before` still works, 1
/// when something it depended on is gone or moved. That split is the whole
/// point of the command, since regenerating over a breaking change is what
/// silently detaches generated code from the code written against it.
pub fn diff_command(args: DiffArgs) -> anyhow::Result<()> {
    let before = surfacer_ir::read_ir(&args.before)
        .with_context(|| format!("failed to read IR from {}", args.before.display()))?;
    let after = surfacer_ir::read_ir(&args.after)
        .with_context(|| format!("failed to read IR from {}", args.after.display()))?;

    let mode = crate::output::Mode::resolve(args.json);
    let diff = surfacer_ir::diff_ir(&before, &after);
    let breaking = diff.is_breaking();

    if mode.is_json() {
        emit_json(&serde_json::json!({
            "before": before.meta.ir_version,
            "after": after.meta.ir_version,
            "site": after.meta.site_name,
            "breaking": breaking,
            "added": diff.added,
            "removed": diff.removed,
            "changed": diff.changed,
        }));
    } else {
        render_diff_human(&before, &after, &diff);
    }

    if breaking {
        // A breaking diff is the caller's problem to resolve, not a failure of
        // this command, so it exits 1 rather than 2. `surfacer diff || handle`
        // reads correctly either way.
        return Err(crate::output::CodedError::usage(
            "the new IR removes or changes operations a caller may depend on",
        ));
    }
    Ok(())
}

fn render_diff_human(
    before: &surfacer_ir::SiteDescriptor,
    after: &surfacer_ir::SiteDescriptor,
    diff: &surfacer_ir::IrDiff,
) {
    if diff.is_empty() {
        ok(&format!(
            "No change for a caller: {} ({} -> {})",
            after.meta.site_name, before.meta.ir_version, after.meta.ir_version
        ));
        return;
    }

    // Removals lead because they are the only change that cannot be discovered
    // later by reading the new help text.
    if !diff.removed.is_empty() {
        err(&format!("{} operation(s) removed:", diff.removed.len()));
        for command in &diff.removed {
            cmd(&format!("- {command}"));
        }
        eprintln!();
    }

    if !diff.changed.is_empty() {
        warn(&format!("{} operation(s) changed:", diff.changed.len()));
        for op in &diff.changed {
            cmd(&format!("~ {}", op.command));
            for change in &op.changes {
                eprintln!("      {}", describe_change(change));
            }
        }
        eprintln!();
    }

    if !diff.added.is_empty() {
        ok(&format!("{} operation(s) added:", diff.added.len()));
        for command in &diff.added {
            cmd(&format!("+ {command}"));
        }
        eprintln!();
    }

    if diff.is_breaking() {
        hint("Code written against the old surface may no longer compile.");
        hint("Review it before regenerating.");
    } else {
        hint("Nothing a caller depended on was removed or moved.");
    }
}

fn describe_change(change: &surfacer_ir::SignatureChange) -> String {
    use surfacer_ir::SignatureChange as C;
    match change {
        C::Method { before, after } => format!("method: {before} -> {after}"),
        C::Path { before, after } => format!("path: {before} -> {after}"),
        C::ParamRemoved { name } => format!("param removed: {name}"),
        C::ParamAdded { name } => format!("param added: {name}"),
        C::Auth { before, after } => format!("auth: {before} -> {after}"),
    }
}
