mod cache;
mod gpg;
mod op;
mod proc;
mod ssh;

use std::collections::{HashMap, HashSet};
use std::process::ExitCode;

use anyhow::{Context, Error, Result, bail};
use clap::{Parser, Subcommand};
use colored::Colorize;

#[derive(Parser)]
#[command(
    name = "keyloader",
    version,
    about = "Load GPG and SSH keys from 1Password into gpg-agent and ssh-agent"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List the key items in 1Password and refresh the local cache
    Discover,
    /// Show which cached keys are usable locally (no 1Password access)
    Status,
    /// Import/add missing keys into gpg-agent and ssh-agent
    Load {
        /// Print what would happen without changing anything
        #[arg(long)]
        dry_run: bool,
        /// Reload keys even when they are already available locally
        #[arg(long)]
        force: bool,
        /// SSH key lifetime (e.g. 6h, 30m, 1h30m); refreshes already loaded SSH keys
        #[arg(long, value_name = "DURATION", value_parser = parse_time)]
        time: Option<u64>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Discover => discover(),
        Command::Status => status(),
        Command::Load {
            dry_run,
            force,
            time,
        } => load(dry_run, force, time),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        // Locked/signed-out 1Password and a not-yet-created cache are
        // expected states, not faults: exit 2 so scripts can tell
        // them apart from real errors.
        Err(err) if is_soft(&err) => {
            eprintln!("{} {err}", "keyloader:".yellow());
            ExitCode::from(2)
        }
        Err(err) => {
            eprintln!("{} {err:#}", "keyloader: error:".red().bold());
            ExitCode::FAILURE
        }
    }
}

fn parse_time(value: &str) -> std::result::Result<u64, String> {
    ssh::parse_duration(value)
        .filter(|seconds| *seconds <= i32::MAX as u64)
        .ok_or_else(|| "expected a positive duration (e.g. 6h, 30m, 1h30m, or seconds), at most 2147483647 seconds".to_string())
}

fn is_soft(err: &Error) -> bool {
    err.downcast_ref::<op::OpUnavailable>().is_some()
        || err.downcast_ref::<cache::NoCache>().is_some()
}

fn header(title: &str, source: &str) {
    println!("{}  {}", title.bold(), format!("· {source}").dimmed());
}

fn none_line(what: &str) {
    println!("  {}", format!("({what})").dimmed());
}

fn remaining_since(started_at: u64, lifetime: u64) -> u64 {
    started_at
        .saturating_add(lifetime)
        .saturating_sub(cache::now())
}

/// The cache `discover` maintains; `status` and `load` refuse to guess
/// without it rather than silently falling back to a 1Password roundtrip.
fn load_cache() -> Result<cache::Cache> {
    cache::load()?.ok_or_else(|| cache::NoCache.into())
}

/// Per-section column widths so vault and detail columns line up.
struct Columns {
    title: usize,
    vault: usize,
}

impl Columns {
    fn of(items: &[cache::Item]) -> Self {
        let max = |f: fn(&cache::Item) -> &str| {
            items
                .iter()
                .map(|i| f(i).chars().count())
                .max()
                .unwrap_or(0)
        };
        Columns {
            title: max(|i| &i.summary.title),
            vault: max(|i| &i.summary.vault.name),
        }
    }

    /// `  <glyph> <title> (<vault>)  <rest>`, padded to this section's
    /// column widths. Padding is applied outside the color codes:
    /// `{:width$}` would count the invisible ANSI escapes.
    fn line(&self, glyph: colored::ColoredString, item: &cache::Item, rest: &str) {
        let title = &item.summary.title;
        let vault = &item.summary.vault.name;
        let tpad = " ".repeat(self.title.saturating_sub(title.chars().count()));
        let vpad = " ".repeat(self.vault.saturating_sub(vault.chars().count()));
        println!(
            "  {glyph} {}{tpad}  {}{vpad}  {rest}",
            title.bold(),
            format!("({vault})").dimmed()
        );
    }
}

fn discover() -> Result<()> {
    // Fingerprints learned by `load` exist only in the local cache;
    // carry them into the refreshed cache — except when the item was
    // edited in 1Password since (version bump), which may mean a
    // rotated key, so the next `load` re-imports and re-learns.
    let previous = cache::load().ok().flatten();
    let learned: HashMap<String, (Option<u64>, String)> = previous
        .as_ref()
        .map(|old| {
            old.gpg
                .iter()
                .filter_map(|item| {
                    Some((
                        item.summary.id.clone(),
                        (item.summary.version, item.fingerprint.clone()?),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();

    let ssh_items = fetch_items(op::list_ssh_items()?)?;
    header(
        "SSH keys",
        &format!("1Password category \"{}\"", op::SSH_CATEGORY),
    );
    discover_section(&ssh_items);

    println!();
    let mut gpg_items = fetch_items(op::list_gpg_items()?)?;
    for item in &mut gpg_items {
        if item.fingerprint.is_none()
            && let Some((version, fingerprint)) = learned.get(&item.summary.id)
            && *version == item.summary.version
        {
            item.fingerprint = Some(fingerprint.clone());
        }
    }
    header("GPG keys", &format!("1Password tag \"{}\"", op::GPG_TAG));
    discover_section(&gpg_items);

    let mut refreshed = cache::Cache::new(ssh_items, gpg_items);
    if let Some(previous) = &previous {
        refreshed.carry_tracking_from(previous);
    }
    let path = cache::store(&refreshed)?;
    println!();
    println!("{}", format!("cached to {}", path.display()).dimmed());
    Ok(())
}

/// Resolve item summaries into cacheable entries by fetching each
/// item's fingerprint from 1Password.
fn fetch_items(items: Vec<op::ItemSummary>) -> Result<Vec<cache::Item>> {
    items
        .into_iter()
        .map(|summary| {
            let detail = op::get_item(&summary.id)?;
            Ok(cache::Item {
                fingerprint: detail.field(op::FIELD_FINGERPRINT).map(str::to_string),
                summary,
            })
        })
        .collect()
}

fn discover_section(items: &[cache::Item]) {
    if items.is_empty() {
        none_line("none");
        return;
    }
    let columns = Columns::of(items);
    for item in items {
        let fpr = item.fingerprint.as_deref().unwrap_or("-");
        columns.line("•".cyan(), item, &fpr.dimmed().to_string());
    }
}

fn status() -> Result<()> {
    let cached_items = load_cache()?;
    let age = cached_items.age();

    let loaded = ssh::loaded_fingerprints()?;
    let ssh_retention = ssh::retention_policy();
    header("SSH keys", &format!("ssh-agent · discovered {age}"));
    if cached_items.ssh.is_empty() {
        none_line("none in 1Password");
    }
    let columns = Columns::of(&cached_items.ssh);
    for item in &cached_items.ssh {
        let (glyph, state) = match item.fingerprint.as_deref() {
            Some(fpr) if loaded.contains(fpr) => {
                let mut state = "loaded in ssh-agent".to_string();
                let retention = cached_items
                    .ssh_lifetimes
                    .get(&item.summary.id)
                    .map(|seconds| ssh::RetentionPolicy::Limited(*seconds));
                match (
                    retention.as_ref().unwrap_or(&ssh_retention),
                    cached_items.ssh_loaded_at.get(&item.summary.id),
                ) {
                    (ssh::RetentionPolicy::Limited(lifetime), Some(loaded_at)) => {
                        let remaining = remaining_since(*loaded_at, *lifetime);
                        if remaining > 0 {
                            state.push_str(&format!(
                                ", ~{} remaining",
                                cache::human_duration(remaining)
                            ));
                        } else {
                            state.push_str(", remaining time unknown (tracked expiry passed)");
                        }
                    }
                    (ssh::RetentionPolicy::Forever, _) => {
                        state.push_str(", until ssh-agent exits");
                    }
                    _ => state.push_str(", remaining time unknown"),
                }
                ("✓".green(), state)
            }
            Some(_) => ("✗".yellow(), "not loaded".to_string()),
            None => (
                "?".yellow(),
                "unknown (item has no fingerprint field)".to_string(),
            ),
        };
        columns.line(glyph, item, &state);
    }

    println!();
    let cached_grips = gpg::cached_keygrips()?;
    let gpg_max_ttl = gpg::max_cache_ttl().ok();
    header("GPG keys", &format!("gpg-agent · discovered {age}"));
    if cached_items.gpg.is_empty() {
        none_line("none in 1Password");
    }
    let columns = Columns::of(&cached_items.gpg);
    for item in &cached_items.gpg {
        let (glyph, state) = match item.fingerprint.as_deref() {
            None => (
                "?".yellow(),
                "unknown; `keyloader load` will learn its fingerprint".to_string(),
            ),
            Some(fpr) => match gpg::secret_key(fpr)? {
                None => ("✗".yellow(), "not in keyring".to_string()),
                Some(key) => {
                    let hot = key
                        .keygrips
                        .iter()
                        .filter(|grip| cached_grips.contains(*grip))
                        .count();
                    let total = key.keygrips.len();
                    let glyph = if hot == total {
                        "✓".green()
                    } else {
                        "◐".yellow()
                    };
                    let mut state =
                        format!("in keyring, passphrase cached for {hot}/{total} keygrip(s)");
                    let mut reported_remaining = false;
                    if let (Some(max_ttl), Some(tracked)) = (
                        gpg_max_ttl,
                        cached_items.gpg_preset_at.get(&item.summary.id),
                    ) {
                        let remaining: Vec<u64> = key
                            .keygrips
                            .iter()
                            .filter(|grip| cached_grips.contains(*grip))
                            .filter_map(|grip| tracked.get(grip))
                            .map(|preset_at| remaining_since(*preset_at, max_ttl))
                            .filter(|remaining| *remaining > 0)
                            .collect();
                        if let Some(next) = remaining.iter().min() {
                            reported_remaining = true;
                            state.push_str(&format!(
                                ", next expiry in ~{}",
                                cache::human_duration(*next)
                            ));
                            if remaining.len() < hot {
                                state.push_str(" (other expiry times unknown)");
                            }
                        }
                    }
                    if hot > 0 && !reported_remaining {
                        state.push_str(", remaining time unknown");
                    }
                    (glyph, state)
                }
            },
        };
        columns.line(glyph, item, &state);
    }
    Ok(())
}

fn load(dry_run: bool, force: bool, time: Option<u64>) -> Result<()> {
    if time.is_some() {
        eprintln!(
            "keyloader: --time applies only to SSH keys; GPG passphrase caching uses gpg-agent's max-cache-ttl."
        );
    }
    let mut cached_items = load_cache()?;
    let mut failures = 0;
    let mut changed = false;

    // `→` marks lines that only describe what would happen.
    let ok = if dry_run { "→".cyan() } else { "✓".green() };

    let loaded = ssh::loaded_fingerprints()?;
    for item in &cached_items.ssh {
        match load_ssh_item(item, &loaded, dry_run, force, time) {
            Ok((msg, loaded_now)) => {
                if loaded_now {
                    cached_items
                        .ssh_loaded_at
                        .insert(item.summary.id.clone(), cache::now());
                    if let Some(seconds) = time {
                        cached_items
                            .ssh_lifetimes
                            .insert(item.summary.id.clone(), seconds);
                    } else {
                        cached_items.ssh_lifetimes.remove(&item.summary.id);
                    }
                    changed = true;
                }
                println!(
                    "  {ok} {} {} — {msg}",
                    "ssh".dimmed(),
                    item.summary.title.bold()
                )
            }
            Err(err) => {
                eprintln!(
                    "  {} {} {} — {err:#}",
                    "✗".red(),
                    "ssh".dimmed(),
                    item.summary.title.bold()
                );
                failures += 1;
            }
        }
    }

    let cached_grips = gpg::cached_keygrips()?;
    let mut learned = false;
    for item in &mut cached_items.gpg {
        let had_fingerprint = item.fingerprint.is_some();
        match load_gpg_item(item, &cached_grips, dry_run, force) {
            Ok((msg, preset_grips)) => {
                if !preset_grips.is_empty() {
                    let preset_at = cache::now();
                    let tracked = cached_items
                        .gpg_preset_at
                        .entry(item.summary.id.clone())
                        .or_default();
                    for grip in preset_grips {
                        tracked.insert(grip, preset_at);
                    }
                    changed = true;
                }
                println!(
                    "  {ok} {} {} — {msg}",
                    "gpg".dimmed(),
                    item.summary.title.bold()
                )
            }
            Err(err) => {
                eprintln!(
                    "  {} {} {} — {err:#}",
                    "✗".red(),
                    "gpg".dimmed(),
                    item.summary.title.bold()
                );
                failures += 1;
            }
        }
        learned |= !had_fingerprint && item.fingerprint.is_some();
    }
    changed |= learned;
    if changed {
        cache::store(&cached_items)?;
    }

    if failures > 0 {
        bail!(
            "{failures} key(s) failed to load (if a key changed in 1Password, re-run `keyloader discover`)"
        );
    }
    Ok(())
}

fn load_ssh_item(
    item: &cache::Item,
    loaded: &HashSet<String>,
    dry_run: bool,
    force: bool,
    time: Option<u64>,
) -> Result<(&'static str, bool)> {
    let force = force || time.is_some();
    if !force
        && let Some(fpr) = &item.fingerprint
        && loaded.contains(fpr)
    {
        return Ok(("already loaded", false));
    }
    if dry_run {
        return Ok((
            if force {
                "would re-add to ssh-agent"
            } else {
                "would add to ssh-agent"
            },
            false,
        ));
    }
    let key = op::read_ssh_private_key(&item.summary.vault.id, &item.summary.id)?;
    ssh::add_key(&key, time)?;
    Ok((
        if force {
            "re-added to ssh-agent"
        } else {
            "added to ssh-agent"
        },
        true,
    ))
}

fn load_gpg_item(
    item: &mut cache::Item,
    cached_grips: &HashSet<String>,
    dry_run: bool,
    force: bool,
) -> Result<(String, Vec<String>)> {
    let known = item
        .fingerprint
        .as_deref()
        .map(gpg::secret_key)
        .transpose()?
        .flatten();

    let (key, mut done) = match (known, force) {
        (known, true) if dry_run => {
            let action = if known.is_some() {
                "would re-import into keyring"
            } else {
                "would import into keyring"
            };
            (known, action.to_string())
        }
        (_, true) => {
            let armored =
                op::reveal_field(&item.summary.id, op::FIELD_SECRET_KEY)?.with_context(|| {
                    format!("item has no `{}` field to import", op::FIELD_SECRET_KEY)
                })?;
            let imported = gpg::import(&armored)?;
            let done = match &item.fingerprint {
                Some(declared) if !declared.eq_ignore_ascii_case(&imported) => bail!(
                    "imported key {imported} but the item's `{}` field says {declared}; \
                     fix or remove the field, then re-run `keyloader discover`",
                    op::FIELD_FINGERPRINT
                ),
                Some(_) => "re-imported into keyring".to_string(),
                None => {
                    item.fingerprint = Some(imported.clone());
                    format!("imported into keyring, learned fingerprint {imported}")
                }
            };
            (gpg::secret_key(&imported)?, done)
        }
        (Some(key), false) => (Some(key), "already in keyring".to_string()),
        (None, false) if dry_run => {
            return Ok(("would import into keyring".to_string(), Vec::new()));
        }
        (None, false) => {
            let armored =
                op::reveal_field(&item.summary.id, op::FIELD_SECRET_KEY)?.with_context(|| {
                    format!("item has no `{}` field to import", op::FIELD_SECRET_KEY)
                })?;
            let imported = gpg::import(&armored)?;
            let done = match &item.fingerprint {
                Some(declared) if !declared.eq_ignore_ascii_case(&imported) => bail!(
                    "imported key {imported} but the item's `{}` field says {declared}; \
                     fix or remove the field, then re-run `keyloader discover`",
                    op::FIELD_FINGERPRINT
                ),
                Some(_) => "imported into keyring".to_string(),
                None => {
                    item.fingerprint = Some(imported.clone());
                    format!("imported into keyring, learned fingerprint {imported}")
                }
            };
            // Re-list to learn the imported key's keygrips for presetting.
            (gpg::secret_key(&imported)?, done)
        }
    };

    let Some(key) = key.filter(|k| !k.keygrips.is_empty()) else {
        return Ok((done, Vec::new()));
    };
    let grips_to_preset: Vec<&String> = key
        .keygrips
        .iter()
        .filter(|grip| force || !cached_grips.contains(*grip))
        .collect();
    if grips_to_preset.is_empty() {
        done.push_str(", passphrase already cached");
        return Ok((done, Vec::new()));
    }
    let Some(passphrase) = op::reveal_field(&item.summary.id, op::FIELD_PASSPHRASE)? else {
        done.push_str(", no `passphrase` field so nothing preset in gpg-agent");
        return Ok((done, Vec::new()));
    };
    if dry_run {
        done.push_str(&format!(
            ", would preset passphrase for {} keygrip(s)",
            grips_to_preset.len()
        ));
        return Ok((done, Vec::new()));
    }
    for grip in &grips_to_preset {
        gpg::preset_passphrase(grip, &passphrase)?;
    }
    gpg::ensure_cached(&grips_to_preset, &gpg::cached_keygrips()?)?;
    done.push_str(&format!(
        ", passphrase preset for {} keygrip(s)",
        grips_to_preset.len()
    ));
    Ok((done, grips_to_preset.into_iter().cloned().collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_time_for_load() {
        let cli = Cli::try_parse_from(["keyloader", "load", "--time", "6h"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Load {
                time: Some(21600),
                ..
            }
        ));
        assert_eq!(parse_time("1h30m").unwrap(), 5400);
        assert_eq!(parse_time("90").unwrap(), 90);
        for value in [
            "",
            "0",
            "-1",
            "forever",
            "6hours",
            "2147483648",
            "18446744073709551615w",
        ] {
            assert!(
                Cli::try_parse_from(["keyloader", "load", "--time", value]).is_err(),
                "{value}"
            );
        }
    }

    #[test]
    fn timed_load_refreshes_existing_ssh_keys() {
        let item = cache::Item {
            summary: serde_json::from_str(
                r#"{"id":"abc","title":"key","vault":{"id":"v1","name":"Personal"}}"#,
            )
            .unwrap(),
            fingerprint: Some("SHA256:abc".into()),
        };
        let loaded = HashSet::from(["SHA256:abc".to_string()]);
        assert_eq!(
            load_ssh_item(&item, &loaded, true, false, None).unwrap(),
            ("already loaded", false)
        );
        assert_eq!(
            load_ssh_item(&item, &loaded, true, false, Some(21600)).unwrap(),
            ("would re-add to ssh-agent", false)
        );
    }

    #[test]
    fn parses_force_for_load() {
        let cli = Cli::try_parse_from(["keyloader", "load", "--force"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Load {
                dry_run: false,
                force: true,
                time: None
            }
        ));
    }

    #[test]
    fn parses_force_with_dry_run() {
        let cli = Cli::try_parse_from(["keyloader", "load", "--dry-run", "--force"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Load {
                dry_run: true,
                force: true,
                time: None
            }
        ));
    }
}
