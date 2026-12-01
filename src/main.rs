//! elamon-tui: a terminal client for Elamon. The command line: pairing, the paired computers,
//! forgetting one, JSON for scripts, and opening one in the terminal (app::run).
mod actions;
mod app;
mod arrange;
mod draw;
mod format;
mod net;
mod proto;
mod store;
mod theme;
mod ui;

use std::io::{BufRead, Write};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};

use format::clean;
use net::pair::{self, Target};
use net::{Client, tls};
use proto::{PairRequest, Previous, WIDGETS};
use store::Machine;

#[derive(Parser)]
#[command(
	name = "elamon-tui",
	version,
	about = "A terminal client for Elamon: the dashboards of a paired computer, live"
)]
#[command(args_conflicts_with_subcommands = true)]
struct Cli {
	#[command(subcommand)]
	command: Option<Command>,
	/// The computer to open: its name or id (without it, the one opened last, or the only one)
	computer: Option<String>,
	/// Print the computer's `ui` (its dashboards, as this client gets them) as JSON, and exit
	#[arg(long)]
	dump_ui: bool,
	/// Print one reading of a dashboard (`/api/v1/snapshot`) as JSON, and exit
	#[arg(long, value_name = "DASHBOARD")]
	snapshot: Option<String>,
}

#[derive(Subcommand)]
enum Command {
	/// Pair with a computer: the link `elamond pair` shows (elamon://pair?…), or its address
	Pair {
		/// An elamon://pair link, or host[:port]
		target: String,
		/// The six-digit code `elamond pair` shows (asked for when left out)
		#[arg(long)]
		code: Option<String>,
		/// What this client is called on the computer
		#[arg(long)]
		name: Option<String>,
		/// The Certificate line `elamond pair` printed, to compare without being asked (by address only)
		#[arg(long, value_name = "HEX")]
		fingerprint: Option<String>,
	},
	/// The paired computers
	List,
	/// Unpair from a computer (it is told, when it can be reached) and forget it here
	Forget {
		/// Its name or id
		computer: String,
	},
}

#[tokio::main]
async fn main() {
	let cli = Cli::parse();
	if let Err(e) = run(cli).await {
		eprintln!("elamon-tui: {e:#}");
		std::process::exit(1);
	}
}

async fn run(cli: Cli) -> Result<()> {
	match cli.command {
		Some(Command::Pair {
			target,
			code,
			name,
			fingerprint,
		}) => pair_with(&target, code, name, fingerprint).await,
		Some(Command::List) => list(),
		Some(Command::Forget { computer }) => forget(&computer).await,
		None => {
			let machines = store::load_machines()?;
			let machine = machines.find(cli.computer.as_deref())?.clone();
			if cli.dump_ui {
				return print_json(&machine, &format!("/api/v1/ui?widgets={WIDGETS}")).await;
			}
			if let Some(d) = cli.snapshot {
				return print_json(
					&machine,
					&format!("/api/v1/snapshot?dashboard={}&widgets={WIDGETS}", net::client::enc(&d)),
				)
				.await;
			}
			let id = machine.id.clone();
			store::update_machines(|ms| ms.last = Some(id))?;
			app::run(machine).await
		}
	}
}

fn client_of(machine: &Machine) -> Result<Client> {
	let id = machine.id.clone();
	Client::new(&machine.paired(), move |hosts| {
		let _ = store::set_hosts(&id, hosts);
	})
}

async fn print_json(machine: &Machine, path: &str) -> Result<()> {
	let client = client_of(machine)?;
	let v = client.get_value(path).await?;
	println!("{}", serde_json::to_string_pretty(&v)?);
	Ok(())
}

fn list() -> Result<()> {
	let ms = store::load_machines()?;
	if ms.machines.is_empty() {
		println!("No computer is paired. Run elamond pair on it, then: elamon-tui pair <its address or link>");
		return Ok(());
	}
	for m in &ms.machines {
		let last = if ms.last.as_deref() == Some(m.id.as_str()) { "*" } else { " " };
		let hosts = if m.hosts.is_empty() {
			"no address".into()
		} else {
			m.hosts.join(", ")
		};
		// All of it as the computer said it at pairing: made safe to print.
		println!(
			"{last} {}  ({})  {}  port {}  {}",
			clean(&m.name),
			clean(&m.id),
			if m.role.is_empty() { "?".into() } else { clean(&m.role) },
			m.port,
			clean(&hosts)
		);
	}
	Ok(())
}

async fn forget(query: &str) -> Result<()> {
	let ms = store::load_machines()?;
	let m = ms.find(Some(query))?.clone();
	let client = client_of(&m)?;
	let name = clean(&m.name);
	let revoke = if m.client_id.is_empty() {
		"<this client's id>".to_owned()
	} else {
		clean(&m.client_id)
	};
	match client.post::<()>("/api/v1/unpair", None, std::time::Duration::from_secs(15)).await {
		Ok(_) => println!("{name} unpaired this client."),
		Err(e) if e.is_unauthorized() => println!("{name} had unpaired this client already."),
		// A service before 0.6.2 has no /unpair: forgotten all the same, revoked there by hand.
		Err(e) if e.code() == Some("not_found") => {
			println!("{name}'s elamond is too old to be told. Forgotten here; to unpair it there too, run on it: elamond revoke {revoke}")
		}
		Err(e) => println!(
			"{name} couldn't be told ({}). Forgotten here; to unpair it there too, run on it: elamond revoke {revoke}",
			e.words(),
		),
	}
	store::update_machines(|ms| {
		ms.machines.retain(|x| x.id != m.id);
		if ms.last.as_deref() == Some(m.id.as_str()) {
			ms.last = None;
		}
	})?;
	store::forget(&m.id);
	Ok(())
}

/// Asks the person something on the terminal; their answer, trimmed.
fn ask(prompt: &str) -> Result<String> {
	print!("{prompt}");
	std::io::stdout().flush()?;
	let mut line = String::new();
	if std::io::stdin().lock().read_line(&mut line)? == 0 {
		bail!("no answer (the input ended)");
	}
	Ok(line.trim().to_owned())
}

/// What this client is called on the computer unless `--name` says: this computer's name.
fn default_device() -> String {
	// Linux says it in /proc; elsewhere (macOS) `hostname` does, without its domain.
	let host = std::fs::read_to_string("/proc/sys/kernel/hostname")
		.ok()
		.or_else(|| {
			let out = std::process::Command::new("hostname").arg("-s").output().ok()?;
			String::from_utf8(out.stdout).ok()
		})
		.map(|h| h.trim().to_owned())
		.filter(|h| !h.is_empty());
	match host {
		Some(h) => format!("{h} terminal"),
		None => "Terminal".into(),
	}
}

/// Whether `given` (as `elamond pair` prints it, or whole, with spaces or colons) is the start of `fp`.
/// The line's own word may come with it ("Certificate:  1F0E …"): its letters are no figures of it.
fn same_fingerprint(given: &str, fp: &str) -> bool {
	let given = given.trim();
	let given = match given.get(..11) {
		Some(head) if head.eq_ignore_ascii_case("certificate") => &given[11..],
		_ => given,
	};
	let hex: String = given
		.chars()
		.filter(|c| c.is_ascii_hexdigit())
		.collect::<String>()
		.to_ascii_lowercase();
	hex.len() >= 32 && fp.starts_with(&hex)
}

async fn pair_with(target: &str, code: Option<String>, name: Option<String>, fingerprint: Option<String>) -> Result<()> {
	let device = name.unwrap_or_else(default_device);
	let code = match code {
		Some(c) => Some(pair::clean_code(&c).ok_or_else(|| anyhow!("the code is six digits"))?),
		None => None,
	};
	match pair::parse_target(target).map_err(|e| anyhow!("{e}"))? {
		Target::Link(link) => {
			let http = pair::pinned(&link.fingerprint)?;
			// Each address of the link in turn; a computer is taken only with the link's id.
			let mut last = None;
			let mut found = None;
			for host in &link.hosts {
				match pair::hello(&http, host, link.port).await {
					Ok(h) if h.id == link.id => {
						found = Some((host.clone(), h));
						break;
					}
					Ok(h) => last = Some(format!("{host} is another computer ({})", clean(&h.name))),
					// Not yet paired: the link names the certificate.
					Err(net::Error::Certificate) => {
						last = Some(format!(
							"{host} presents another certificate than the link names: not that computer"
						))
					}
					Err(e) => last = Some(format!("{host}: {}", e.words())),
				}
			}
			let Some((host, hello)) = found else {
				bail!(
					"couldn't reach {} at any address of the link (last: {})",
					if link.name.is_empty() {
						"the computer".into()
					} else {
						clean(&link.name)
					},
					last.unwrap_or_default()
				);
			};
			check_api(hello.api)?;
			println!(
				"Pairing with {} at {host} (certificate {})",
				clean(&hello.name),
				tls::printed(&link.fingerprint)
			);
			let code = code.unwrap_or(link.code);
			finish_pair(&http, &host, link.port, &link.fingerprint, &hello.id, code, device).await
		}
		Target::Host { host, port } => {
			let port = port.unwrap_or(pair::DEFAULT_PORT);
			println!("Reaching {host} port {port}…");
			let fp = pair::presented_fingerprint(&host, port)
				.await
				.map_err(|e| anyhow!("{}", e.words()))?;
			let http = pair::pinned(&fp)?;
			let hello = pair::hello(&http, &host, port).await.map_err(|e| anyhow!("{}", e.words()))?;
			check_api(hello.api)?;
			if let Some(said) = hello.fingerprint.as_deref()
				&& !said.eq_ignore_ascii_case(&fp)
			{
				bail!(
					"the computer says its certificate is {}, but it presents {fp}: not pairing",
					clean(said)
				);
			}
			// Whatever answers there says this name, before anyone compared anything: one line,
			// nothing in it the terminal would act on (a line of its own, an escape hiding the next).
			println!();
			println!("  Computer:     {}", clean(&hello.name));
			println!("  Certificate:  {}", tls::printed(&fp));
			println!("                ({})", tls::colons(&fp));
			println!();
			println!("  Compare it with the Certificate line elamond pair printed on the computer: they must be the same.");
			let same = match &fingerprint {
				Some(given) => {
					let same = same_fingerprint(given, &fp);
					println!("  As given with --fingerprint: {}", if same { "the same" } else { "NOT the same" });
					same
				}
				None => matches!(ask("  Is it the same? [y/N] ")?.to_lowercase().as_str(), "y" | "yes"),
			};
			if !same {
				bail!("not paired: the certificate isn't the one elamond pair printed. Something else may answer at {host}.");
			}
			let code = match code {
				Some(c) => c,
				None => {
					let typed = ask("  The code elamond pair shows: ")?;
					pair::clean_code(&typed).ok_or_else(|| anyhow!("the code is six digits"))?
				}
			};
			finish_pair(&http, &host, port, &fp, &hello.id, code, device).await
		}
	}
}

fn check_api(api: u64) -> Result<()> {
	if api != proto::API {
		bail!(
			"the computer speaks API {api}; this client speaks {}. Update elamond or elamon-tui.",
			proto::API
		);
	}
	Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn finish_pair(http: &reqwest::Client, host: &str, port: u16, fp: &str, id: &str, code: String, device: String) -> Result<()> {
	// Pairing again with a computer paired already, over the same certificate: its entry and token
	// as proof that it is the same client (never sent to a certificate not pinned for it).
	let ms = store::load_machines()?;
	let previous = ms
		.machines
		.iter()
		.find(|m| m.id == id && m.fingerprint.eq_ignore_ascii_case(fp))
		.map(|m| Previous {
			client_id: m.client_id.clone(),
			token: m.token.clone(),
		});
	println!("  Confirm on the computer: elamond pair asks there whether to let “{device}” in…");
	let answer = pair::pair(
		http,
		host,
		port,
		&PairRequest {
			code,
			device: device.clone(),
			previous,
		},
	)
	.await
	.map_err(|e| anyhow!("{}", e.words()))?;
	if answer.id != id {
		bail!("the computer answered as another one ({}): not paired", clean(&answer.id));
	}
	let mut hosts = vec![host.to_owned()];
	for e in &answer.endpoints {
		let e = net::client::normal_host(e);
		if net::client::valid_host(&e) && !hosts.contains(&e) {
			hosts.push(e);
		}
	}
	hosts.truncate(net::client::HOSTS_MAX);
	let paired = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|d| d.as_secs() as i64)
		.unwrap_or(0);
	let m = Machine {
		id: answer.id.clone(),
		name: answer.name.clone(),
		fingerprint: fp.to_ascii_lowercase(),
		token: answer.token.clone(),
		client_id: answer.client_id.clone(),
		role: answer.role.clone(),
		profile: answer.profile.clone(),
		port,
		hosts,
		device,
		paired,
	};
	store::update_machines(|ms| {
		ms.put(m);
		ms.last = Some(answer.id.clone());
	})
	.context("paired, but couldn't keep it")?;
	println!(
		"  Paired with “{}” as {}. Open it: elamon-tui",
		clean(&answer.name),
		if answer.role.is_empty() { "?".into() } else { clean(&answer.role) }
	);
	Ok(())
}

#[cfg(test)]
mod tests {
	#[test]
	fn a_fingerprint_compared_as_printed() {
		let fp = "1f0e8d2c3b4a59687766554433221100ffeeddccbbaa99887766554433221100";
		assert!(super::same_fingerprint("1F0E 8D2C 3B4A 5968 7766 5544 3322 1100", fp));
		assert!(super::same_fingerprint("1F:0E:8D:2C:3B:4A:59:68:77:66:55:44:33:22:11:00:FF", fp));
		assert!(!super::same_fingerprint("1F0E 8D2C", fp));
		assert!(!super::same_fingerprint("1F0E 8D2C 3B4A 5968 7766 5544 3322 1101", fp));
		assert!(super::same_fingerprint(
			"  Certificate:  1F0E 8D2C 3B4A 5968 7766 5544 3322 1100",
			fp
		));
		assert!(!super::same_fingerprint("Certificate", fp));
	}
}
