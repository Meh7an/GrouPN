//! `groupn profiles`: the hubs this device has joined (v0.3 M2.1), several connected at once, one
//! of them the selected profile that `connect`, `disconnect`, `profile` and `exit` act on.

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use contract::v1;
use shared::{ConnectionState, ProfileNames, ProfileStatus};

use crate::{Client, done, refused};

#[derive(Debug, Subcommand)]
pub enum ProfilesCommand {
    /// Every profile, the selected one first, with its overlay, its address and its state (the
    /// default).
    List {
        /// Print JSON, one profile per line.
        #[arg(long)]
        json: bool,
    },
    /// Connects a profile beside the others; the selected one connects as `connect` does.
    Connect { profile: String },
    /// Disconnects a profile; the selected one disconnects as `disconnect` does.
    Disconnect { profile: String },
    /// Makes a profile the selected one, which carries the internet in the internet and full
    /// profiles; the links of both stay up.
    Select { profile: String },
    /// Renames a profile; a name another profile has gets a number after it.
    Rename { profile: String, name: String },
    /// Disconnects and forgets a profile that is not the selected one.
    Remove { profile: String },
}

pub async fn run(client: &mut Client, command: Option<ProfilesCommand>) -> Result<()> {
    match command.unwrap_or(ProfilesCommand::List { json: false }) {
        ProfilesCommand::List { json } => list(client, json).await,
        ProfilesCommand::Connect { profile } => {
            let answer = client
                .connect_profile(v1::ConnectProfileRequest { profile })
                .await?;
            done(answer.into_inner().result.map(|result| match result {
                v1::connect_profile_response::Result::Done(_) => Ok(()),
                v1::connect_profile_response::Result::Error(error) => Err(error),
            }))
        }
        ProfilesCommand::Disconnect { profile } => {
            let answer = client
                .disconnect_profile(v1::DisconnectProfileRequest { profile })
                .await?;
            done(answer.into_inner().result.map(|result| match result {
                v1::disconnect_profile_response::Result::Done(_) => Ok(()),
                v1::disconnect_profile_response::Result::Error(error) => Err(error),
            }))
        }
        ProfilesCommand::Select { profile } => {
            let answer = client
                .select_profile(v1::SelectProfileRequest { profile })
                .await?;
            done(answer.into_inner().result.map(|result| match result {
                v1::select_profile_response::Result::Done(_) => Ok(()),
                v1::select_profile_response::Result::Error(error) => Err(error),
            }))
        }
        ProfilesCommand::Rename { profile, name } => {
            let answer = client
                .rename_profile(v1::RenameProfileRequest { profile, name })
                .await?;
            match answer.into_inner().result {
                Some(v1::rename_profile_response::Result::Name(name)) => {
                    println!("renamed to {name}");
                    Ok(())
                }
                Some(v1::rename_profile_response::Result::Error(error)) => Err(refused(error)),
                None => bail!("the agent sent an empty answer"),
            }
        }
        ProfilesCommand::Remove { profile } => {
            let answer = client
                .remove_profile(v1::RemoveProfileRequest { profile })
                .await?;
            done(answer.into_inner().result.map(|result| match result {
                v1::remove_profile_response::Result::Done(_) => Ok(()),
                v1::remove_profile_response::Result::Error(error) => Err(error),
            }))
        }
    }
}

/// The names of this device's hub profiles, for the rules and levels that name one.
///
/// # Errors
/// A refusal, or an answer this build cannot read.
pub async fn names(client: &mut Client) -> Result<ProfileNames> {
    let profiles = statuses(client).await?;
    Ok(profiles
        .into_iter()
        .map(|profile| (profile.id, profile.name))
        .collect())
}

async fn list(client: &mut Client, json: bool) -> Result<()> {
    let profiles = statuses(client).await?;
    if json {
        for profile in &profiles {
            println!("{}", serde_json::to_string(profile)?);
        }
    } else {
        print!("{}", table(&profiles));
    }
    Ok(())
}

async fn statuses(client: &mut Client) -> Result<Vec<ProfileStatus>> {
    let answer = client.list_profiles(v1::ListProfilesRequest {}).await?;
    let list = match answer.into_inner().result {
        Some(v1::list_profiles_response::Result::Profiles(list)) => list,
        Some(v1::list_profiles_response::Result::Error(error)) => return Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    };
    list.profiles
        .into_iter()
        .map(ProfileStatus::try_from)
        .collect::<Result<Vec<_>, _>>()
        .context("the agent sent profiles this build cannot read")
}

/// The profiles as a table: a star marks the selected one.
fn table(profiles: &[ProfileStatus]) -> String {
    if profiles.is_empty() {
        return "no profile is imported yet\n".to_owned();
    }
    let rows: Vec<[String; 5]> = profiles
        .iter()
        .map(|profile| {
            let mark = if profile.selected { "*" } else { " " };
            [
                format!("{mark} {}", profile.name),
                profile.overlay.to_string(),
                profile.address.to_string(),
                state(profile),
                profile.slot.to_string(),
            ]
        })
        .collect();
    let header = ["  NAME", "OVERLAY", "ADDRESS", "STATE", "LINK"].map(str::to_owned);
    let widths: Vec<usize> = (0..5)
        .map(|column| {
            std::iter::once(&header)
                .chain(&rows)
                .map(|row| row[column].len())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut text = String::new();
    for row in std::iter::once(&header).chain(&rows) {
        let cells: Vec<String> = row
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        text.push_str(cells.join("  ").trim_end());
        text.push('\n');
    }
    text
}

fn state(profile: &ProfileStatus) -> String {
    if let Some(why) = &profile.refused {
        return format!("refused: {why}");
    }
    match profile.connection {
        ConnectionState::Off => "off".to_owned(),
        ConnectionState::Connecting { .. } => "connecting".to_owned(),
        ConnectionState::Connected { selection, .. } if profile.selected => {
            format!("connected ({} via {})", selection.profile, selection.exit)
        }
        ConnectionState::Connected { .. } => "connected (overlay)".to_owned(),
        ConnectionState::Reconnecting { .. } => "reconnecting".to_owned(),
        ConnectionState::Down { .. } => "down".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use shared::{Exit, Profile, Selection, Timestamp, tunnel::Slot};

    use super::*;

    fn profile(
        name: &str,
        overlay: &str,
        selected: bool,
        connection: ConnectionState,
    ) -> ProfileStatus {
        let overlay: shared::Ipv4Network = overlay.parse().unwrap();
        let [a, b, c, _] = overlay.network().octets();
        ProfileStatus {
            id: shared::ProfileId::from_hub_key(shared::WgPublicKey::from_bytes([b; 32])),
            name: name.parse().unwrap(),
            overlay,
            address: std::net::Ipv4Addr::new(a, b, c, 22),
            slot: Slot::new(if selected { 0 } else { 1 }).unwrap(),
            selected,
            connection,
            refused: None,
            exit_up: None,
            lan_direct: Default::default(),
        }
    }

    #[test]
    fn test_table_marks_the_selected_profile_and_says_what_the_others_carry() {
        let selection = Selection {
            profile: Profile::Full,
            exit: Exit::Reality,
        };
        let since = Timestamp::from_unix_seconds(1);
        let rows = [
            profile(
                "dehost",
                "10.66.0.0/24",
                true,
                ConnectionState::Connected { selection, since },
            ),
            profile(
                "oracle",
                "10.67.0.0/24",
                false,
                ConnectionState::Connected { selection, since },
            ),
        ];

        assert_eq!(
            table(&rows),
            "  NAME    OVERLAY       ADDRESS     STATE                         LINK\n\
             * dehost  10.66.0.0/24  10.66.0.22  connected (full via reality)  0\n  \
             oracle  10.67.0.0/24  10.67.0.22  connected (overlay)           1\n"
        );
    }

    #[test]
    fn test_a_refused_profile_says_why() {
        let mut old = profile("old", "10.66.0.0/24", false, ConnectionState::Off);
        old.refused = Some("old's overlay overlaps dehost's".to_owned());

        assert_eq!(state(&old), "refused: old's overlay overlaps dehost's");
        assert_eq!(table(&[]), "no profile is imported yet\n");
    }
}
