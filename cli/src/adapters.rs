//! `groupn adapters`: the network adapters the agent knows and the rule each has (M3.3), and the
//! applications that prefer adapters of their own (v0.3 M4.1). An adapter is given by its id, or
//! by its name when no other adapter has it.

use std::num::NonZeroU16;

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use contract::v1;
use shared::{
    APP_RULE_PREFIX, AdapterException, AdapterExceptions, AdapterId, AdapterRule, AdapterStatus,
    AgentStatus, AppId, AppPlatform, MAX_EXCEPTION_ADAPTERS,
};
use tonic::Code;

use crate::{Client, refused, show};

#[derive(Debug, Subcommand)]
pub enum AdaptersCommand {
    /// The adapters this device has, in the order they are tried, with each one's rule and why
    /// it is not used; then the adapters a rule names that are not present.
    List {
        /// Print JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Tries an adapter before every one with a higher number and every automatic one; the
    /// tunnel and the direct traffic leave from the first that works.
    Prefer {
        /// The adapter's id or name.
        adapter: String,
        /// 1 to 65535; lower numbers are tried first.
        #[arg(value_parser = clap::value_parser!(u16).range(1..))]
        priority: u16,
    },
    /// Never uses an adapter for the tunnel or for direct traffic.
    Never {
        /// The adapter's id or name.
        adapter: String,
    },
    /// Takes an adapter's rule away: the OS's metric decides again.
    Auto {
        /// The adapter's id or name.
        adapter: String,
    },
    /// The applications that prefer adapters of their own over the order above.
    #[command(subcommand)]
    App(AppCommand),
}

#[derive(Debug, Subcommand)]
pub enum AppCommand {
    /// The applications, the adapters each prefers, and which one each uses now.
    List,
    /// Has an application's internet connections, those through a hub too, leave by the first
    /// of these adapters that works, and by the device's own order while none does.
    Set {
        /// The application as a rule names it, such as app:/usr/bin/firefox.
        app: String,
        /// The adapters' ids or names, the first tried first.
        #[arg(required = true, num_args = 1..=MAX_EXCEPTION_ADAPTERS)]
        adapters: Vec<String>,
    },
    /// Has an application follow the device's own order again.
    Clear {
        /// The application as a rule names it.
        app: String,
    },
}

/// Runs one of the adapter commands.
///
/// # Errors
/// An adapter that is not named by one id, a refusal, or an answer this build cannot read.
pub async fn run(client: &mut Client, command: AdaptersCommand) -> Result<()> {
    match command {
        AdaptersCommand::List { json } => list(client, json).await,
        AdaptersCommand::Prefer { adapter, priority } => {
            let priority = NonZeroU16::new(priority).context("the priority is 1 to 65535")?;
            set(client, &adapter, AdapterRule::Prefer { priority }).await
        }
        AdaptersCommand::Never { adapter } => set(client, &adapter, AdapterRule::Never).await,
        AdaptersCommand::Auto { adapter } => clear(client, &adapter).await,
        AdaptersCommand::App(AppCommand::List) => {
            print!("{}", show::exceptions(&current(client).await?));
            Ok(())
        }
        AdaptersCommand::App(AppCommand::Set { app, adapters }) => {
            set_exception(client, &app, &adapters).await
        }
        AdaptersCommand::App(AppCommand::Clear { app }) => clear_exception(client, &app).await,
    }
}

/// An application as the user names it, with or without the `app:` a rule has.
fn application(text: &str) -> Result<AppId> {
    text.strip_prefix(APP_RULE_PREFIX)
        .unwrap_or(text)
        .parse()
        .with_context(|| format!("{text:?} names no application"))
}

async fn set_exception(client: &mut Client, app: &str, wanted: &[String]) -> Result<()> {
    let status = current(client).await?;
    let adapters = wanted
        .iter()
        .map(|adapter| resolve(&status.adapters, adapter))
        .collect::<Result<Vec<_>>>()?;
    let exception = AdapterException::new(application(app)?, adapters)
        .with_context(|| format!("name 1 to {MAX_EXCEPTION_ADAPTERS} adapters"))?;
    let request = v1::SetAdapterExceptionRequest {
        exception: Some(exception.clone().into()),
    };
    let answer = client.set_adapter_exception(request).await?;
    match answer.into_inner().result {
        Some(v1::set_adapter_exception_response::Result::Exception(_)) => {
            print!(
                "{}",
                show::exception_stored(&status, &exception, AppPlatform::current())
            );
            Ok(())
        }
        Some(v1::set_adapter_exception_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

async fn clear_exception(client: &mut Client, app: &str) -> Result<()> {
    let app = application(app)?;
    let request = v1::ClearAdapterExceptionRequest {
        app: app.to_string(),
    };
    let answer = client.clear_adapter_exception(request).await?;
    match answer.into_inner().result {
        Some(v1::clear_adapter_exception_response::Result::Cleared(cleared)) => {
            if cleared {
                println!("stored: {app} follows the device's adapter order");
            } else {
                println!("{app} preferred no adapter");
            }
            Ok(())
        }
        Some(v1::clear_adapter_exception_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

/// The adapters each application prefers; none from an agent before contract revision 28.
///
/// # Errors
/// A refusal, or an answer this build cannot read.
pub async fn exceptions(client: &mut Client) -> Result<AdapterExceptions> {
    let answer = match client
        .list_adapter_exceptions(v1::ListAdapterExceptionsRequest {})
        .await
    {
        Ok(answer) => answer.into_inner(),
        Err(status) if status.code() == Code::Unimplemented => {
            return Ok(AdapterExceptions::new());
        }
        Err(status) => return Err(status.into()),
    };
    match answer.result {
        Some(v1::list_adapter_exceptions_response::Result::Exceptions(exceptions)) => {
            AdapterExceptions::try_from(exceptions)
                .context("the agent sent exceptions this build cannot read")
        }
        Some(v1::list_adapter_exceptions_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

async fn list(client: &mut Client, json: bool) -> Result<()> {
    let status = current(client).await?;
    if json {
        println!("{}", serde_json::to_string(&status.adapters)?);
    } else {
        print!(
            "{}",
            show::adapters(&status.adapters, status.adapter_enforcement)
        );
        if !status.adapter_exceptions.is_empty() {
            print!("\n{}", show::exceptions(&status));
        }
    }
    Ok(())
}

async fn set(client: &mut Client, wanted: &str, rule: AdapterRule) -> Result<()> {
    let adapters = known(client).await?;
    let id = resolve(&adapters, wanted)?;
    let request = v1::SetAdapterRuleRequest {
        id: id.to_string(),
        rule: Some(rule.into()),
        profile: None,
    };
    let answer = client.set_adapter_rule(request).await?;
    match answer.into_inner().result {
        Some(v1::set_adapter_rule_response::Result::Entry(_)) => {
            println!("{}", show::adapter_rule_stored(&adapters, &id, rule));
            Ok(())
        }
        Some(v1::set_adapter_rule_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

async fn clear(client: &mut Client, wanted: &str) -> Result<()> {
    let adapters = known(client).await?;
    let id = resolve(&adapters, wanted)?;
    let request = v1::ClearAdapterRuleRequest {
        id: id.to_string(),
        profile: None,
    };
    let answer = client.clear_adapter_rule(request).await?;
    match answer.into_inner().result {
        Some(v1::clear_adapter_rule_response::Result::Cleared(cleared)) => {
            let line = if cleared {
                show::adapter_rule_stored(&adapters, &id, AdapterRule::Automatic)
            } else {
                format!("{} had no rule", show::adapter_label(&adapters, &id))
            };
            println!("{line}");
            Ok(())
        }
        Some(v1::clear_adapter_rule_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

/// The adapters in the agent's status: those it has, and those a rule names.
async fn known(client: &mut Client) -> Result<Vec<AdapterStatus>> {
    Ok(current(client).await?.adapters)
}

async fn current(client: &mut Client) -> Result<AgentStatus> {
    let mut stream = client
        .watch_status(v1::WatchStatusRequest {})
        .await?
        .into_inner();
    let status = stream
        .message()
        .await?
        .and_then(|message| message.status)
        .context("the agent sent no status")?;
    AgentStatus::try_from(status).context("the agent sent a status this build cannot read")
}

/// Finds the adapter `wanted` names: by id, else by name when exactly one adapter has it, else
/// the id of an adapter that is not known now, since adapters come and go and a rule may wait.
///
/// # Errors
/// More than one adapter has the name, or the text is no valid id.
fn resolve(adapters: &[AdapterStatus], wanted: &str) -> Result<AdapterId> {
    if let Some(found) = adapters
        .iter()
        .find(|adapter| adapter.id.as_str().eq_ignore_ascii_case(wanted))
    {
        return Ok(found.id.clone());
    }
    let named = |same: fn(&str, &str) -> bool| -> Vec<&AdapterStatus> {
        adapters
            .iter()
            .filter(|adapter| adapter.present && same(&adapter.name, wanted))
            .collect()
    };
    let mut candidates = named(|name, wanted| name == wanted);
    if candidates.is_empty() {
        candidates = named(str::eq_ignore_ascii_case);
    }
    match candidates.as_slice() {
        [] => wanted
            .parse()
            .with_context(|| format!("{wanted:?} is not an adapter id")),
        [one] => Ok(one.id.clone()),
        several => {
            let ids: Vec<&str> = several.iter().map(|adapter| adapter.id.as_str()).collect();
            bail!(
                "{wanted:?} names {} adapters; give an id: {}",
                several.len(),
                ids.join(", ")
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use shared::AdapterKind;

    use super::*;

    fn adapter(id: &str, name: &str) -> AdapterStatus {
        AdapterStatus {
            id: id.parse().unwrap(),
            name: name.to_owned(),
            kind: Some(AdapterKind::Wired),
            present: true,
            usable: true,
            rule: AdapterRule::Automatic,
            skipped: None,
            carries_tunnel: false,
            carries_direct: false,
        }
    }

    fn resolved(adapters: &[AdapterStatus], wanted: &str) -> String {
        resolve(adapters, wanted).unwrap().to_string()
    }

    #[test]
    fn test_an_adapter_is_found_by_its_id_in_any_case() {
        let adapters = [adapter("AA:BB:01", "eth0"), adapter("AA:BB:02", "eth1")];

        assert_eq!(resolved(&adapters, "aa:bb:02"), "AA:BB:02");
    }

    #[test]
    fn test_an_adapter_is_found_by_its_name_when_no_other_has_it() {
        let adapters = [adapter("{1}", "Ethernet"), adapter("{2}", "Wi-Fi")];

        assert_eq!(resolved(&adapters, "Wi-Fi"), "{2}");
        assert_eq!(
            resolved(&adapters, "wi-fi"),
            "{2}",
            "a name matches in any case"
        );
    }

    #[test]
    fn test_an_exact_name_beats_the_same_name_in_another_case() {
        let adapters = [adapter("{1}", "Eth"), adapter("{2}", "eth")];

        assert_eq!(resolved(&adapters, "eth"), "{2}");
    }

    #[test]
    fn test_a_name_two_adapters_have_is_refused_with_their_ids() {
        let adapters = [adapter("{1}", "Ethernet"), adapter("{2}", "Ethernet")];

        let error = resolve(&adapters, "Ethernet").unwrap_err().to_string();

        assert_eq!(error, "\"Ethernet\" names 2 adapters; give an id: {1}, {2}");
    }

    #[test]
    fn test_an_id_wins_over_a_name_that_is_the_same_text() {
        let adapters = [adapter("eth0", "lan"), adapter("{2}", "eth0")];

        assert_eq!(resolved(&adapters, "eth0"), "eth0");
    }

    #[test]
    fn test_an_unknown_text_is_taken_as_the_id_of_an_adapter_that_is_not_present() {
        let adapters = [adapter("{1}", "Ethernet")];

        assert_eq!(resolved(&adapters, "{GONE}"), "{GONE}");
        assert!(resolve(&adapters, "").is_err());
    }

    #[test]
    fn test_a_name_that_belongs_to_an_absent_adapter_is_not_a_match() {
        let mut gone = adapter("{1}", "Ethernet");
        gone.present = false;
        gone.name = String::new();

        assert_eq!(resolved(&[gone], "Ethernet"), "Ethernet");
    }
}
