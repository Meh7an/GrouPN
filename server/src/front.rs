//! The nginx front (v0.3 M1.3): when nginx already serves HTTPS sites on the public port, its
//! stream module takes that port instead and routes each TLS connection by its server name,
//! before any TLS ends. The hub's REALITY name goes to the hub on a loopback port; every other
//! name goes to the sites, whose listens move to a loopback port and read the client's address
//! from the PROXY protocol, so they see what they saw before.
//!
//! Everything is worked out from `nginx -T` before the setup backs up, so a configuration the
//! front cannot move is refused while nothing has changed. Every line it changes in nginx's
//! files keeps the old line in a comment marked [`MARK`].

use std::{fmt::Write as _, path::Path};

use overlay_core::FileMode;
use shared::setup::{FrontListen, NginxFront, front_listen, listen_port};

use crate::{
    host::{Host, HostError},
    wait::{Patience, WaitError, wait_ready},
};

/// nginx's unit, reloaded once the front's configuration passes `nginx -t`.
pub const NGINX_UNIT: &str = "nginx.service";

/// The front's stream block, included at the top level of nginx's main configuration.
pub const STREAM_CONF: &str = "/etc/nginx/groupn-front.conf";

/// The sites' real-address settings, included in nginx's `http` block.
pub const HTTP_CONF: &str = "/etc/nginx/groupn-front-http.conf";

/// Ends every line the front adds to nginx's files and starts every line it turns off.
const MARK: &str = "# GrouPN front";

/// How long the stream proxy keeps a connection that carries nothing either way. A tunnel
/// carries its keepalives well within it.
const PROXY_TIMEOUT: &str = "1h";

/// The header line `nginx -T` prints before each file it read.
const DUMP_HEADER: &str = "# configuration file ";

/// Why the front cannot be set up.
#[derive(Debug, thiserror::Error)]
pub enum FrontError {
    #[error(transparent)]
    Host(#[from] HostError),
    #[error("nginx -T printed no configuration file")]
    NoConfig,
    #[error("{0} has a stream block already; the front would need to share it")]
    Stream(String),
    #[error(
        "{0} sets the client's address itself (real_ip_header or set_real_ip_from), which the \
         front's PROXY protocol would replace"
    )]
    RealIp(String),
    #[error(
        "{file}: `{line}` listens on TCP {port} in a way the front does not move (another \
         address, a parameter other than ssl, http2 or default_server, or more than one line); \
         move it by hand or give --port to leave nginx alone"
    )]
    Listen {
        file: String,
        line: String,
        port: u16,
    },
    #[error(
        "{file} listens on TCP {port}, which the front would take on 127.0.0.1; run the setup \
         again so the plan picks other ports"
    )]
    PortNamed { file: String, port: u16 },
    #[error("{0} has no `http {{` line for the front's real-address settings")]
    NoHttp(String),
    #[error("no server in nginx's configuration listens on TCP {0}")]
    NoListen(u16),
    #[error("nginx did not come up with the front: {0}")]
    Wait(#[from] WaitError),
}

/// One file the front writes, with the owner and mode the file had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontWrite {
    pub path: String,
    pub contents: String,
    /// `UID:GID MODE` as `stat` printed it; `None` for a new file.
    pub was: Option<String>,
}

/// What the front changes, worked out before anything is backed up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub writes: Vec<FrontWrite>,
}

impl Prepared {
    /// Every path the front writes, for the backup.
    pub fn paths(&self) -> Vec<String> {
        self.writes.iter().map(|write| write.path.clone()).collect()
    }
}

/// Reads nginx's configuration with `nginx -T` and works out every file the front changes.
///
/// # Errors
/// [`FrontError`] for a configuration the front refuses, or a failed read.
pub fn prepare(host: &impl Host, front: &NginxFront) -> Result<Prepared, FrontError> {
    let dump = host.run(&["nginx", "-T"])?;
    let files = dumped_files(&dump);
    if files.is_empty() {
        return Err(FrontError::NoConfig);
    }
    for (path, text) in &files {
        refuse_conflicts(path, text, front)?;
    }
    let module = front
        .module
        .as_deref()
        .filter(|_| !files.iter().any(|(_, text)| loads_stream(text)));
    let mut writes = Vec::new();
    let mut moved_any = false;
    let mut ipv6 = false;
    for (index, (path, _)) in files.iter().enumerate() {
        let target = resolve(host, path)?;
        let Some(text) = host.read_file(Path::new(&target))? else {
            continue;
        };
        let text = String::from_utf8_lossy(&text).into_owned();
        let moved = move_listens(path, &text, front)?;
        let mut contents = moved.as_ref().map(|moved| moved.text.clone());
        if let Some(moved) = &moved {
            moved_any = true;
            ipv6 |= moved.ipv6;
        }
        if index == 0 {
            let main = contents.as_deref().unwrap_or(&text);
            contents = Some(main_with_front(path, main, module)?);
        }
        if let Some(contents) = contents {
            let was = host.run(&["stat", "-c", "%u:%g %a", &target])?;
            writes.push(FrontWrite {
                path: target,
                contents,
                was: Some(was.trim().to_owned()).filter(|was| !was.is_empty()),
            });
        }
    }
    if !moved_any {
        return Err(FrontError::NoListen(front.public_port));
    }
    writes.push(FrontWrite {
        path: HTTP_CONF.to_owned(),
        contents: http_conf(),
        was: None,
    });
    writes.push(FrontWrite {
        path: STREAM_CONF.to_owned(),
        contents: stream_conf(front, ipv6),
        was: None,
    });
    Ok(Prepared { writes })
}

/// Writes the prepared files, gives the changed ones back their owner and mode, checks the
/// result with `nginx -t`, reloads nginx and waits for the front's loopback hop.
///
/// # Errors
/// [`FrontError`] at the first step that fails; the caller rolls back.
pub fn apply(
    host: &impl Host,
    prepared: &Prepared,
    front: &NginxFront,
    patience: Patience,
) -> Result<(), FrontError> {
    for write in &prepared.writes {
        host.write_file(
            Path::new(&write.path),
            write.contents.as_bytes(),
            FileMode::Public,
        )?;
        if let Some((owner, mode)) = write.was.as_deref().and_then(|was| was.split_once(' ')) {
            host.run(&["chown", owner, &write.path])?;
            host.run(&["chmod", mode, &write.path])?;
        }
    }
    host.run(&["nginx", "-t"])?;
    host.run(&["systemctl", "reload", NGINX_UNIT])?;
    wait_ready(host, &[NGINX_UNIT], front.hop_port, patience)?;
    Ok(())
}

/// The files `nginx -T` printed, each with its text, in the order nginx read them: the main
/// configuration first.
fn dumped_files(dump: &str) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = Vec::new();
    for line in dump.lines() {
        if let Some(path) = line
            .strip_prefix(DUMP_HEADER)
            .and_then(|rest| rest.strip_suffix(':'))
        {
            files.push((path.to_owned(), String::new()));
        } else if let Some((_, text)) = files.last_mut() {
            text.push_str(line);
            text.push('\n');
        }
    }
    files
}

/// The path a configuration path points to, so a symlinked site is changed where it lives.
fn resolve(host: &impl Host, path: &str) -> Result<String, HostError> {
    let target = host.run(&["readlink", "-f", path])?;
    let target = target.trim();
    Ok(if target.is_empty() {
        path.to_owned()
    } else {
        target.to_owned()
    })
}

/// A line without its comment.
fn code(line: &str) -> &str {
    line.split_once('#').map_or(line, |(code, _)| code).trim()
}

/// The directive a line of code starts with.
fn directive(code: &str) -> &str {
    code.split(|c: char| c.is_whitespace() || c == '{' || c == ';')
        .next()
        .unwrap_or_default()
}

/// Refuses what the front would collide with: a stream block, settings that already decide the
/// client's address, and a listen on one of the front's loopback ports, which nginx accepts
/// next to the front's own but with other options.
fn refuse_conflicts(path: &str, text: &str, front: &NginxFront) -> Result<(), FrontError> {
    let own = [front.sites_port, front.hop_port, front.hub_port];
    for line in text.lines() {
        let code = code(line);
        match directive(code) {
            "stream" if code.contains('{') => {
                return Err(FrontError::Stream(path.to_owned()));
            }
            "real_ip_header" | "set_real_ip_from" => {
                return Err(FrontError::RealIp(path.to_owned()));
            }
            "listen" => {
                let arguments = code.trim_start_matches("listen").trim_end_matches(';');
                if let Some(port) = listen_port(arguments).filter(|port| own.contains(port)) {
                    return Err(FrontError::PortNamed {
                        file: path.to_owned(),
                        port,
                    });
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn loads_stream(text: &str) -> bool {
    text.lines().any(|line| {
        let code = code(line);
        directive(code) == "load_module" && code.contains("ngx_stream_module")
    })
}

/// One `listen` on the public port.
struct PublicListen {
    line: usize,
    server: Option<usize>,
    ipv6: bool,
    parameters: Vec<String>,
}

/// A file whose public listens moved.
struct Moved {
    text: String,
    ipv6: bool,
}

/// Moves each server's listens on the public port to the sites' loopback port with
/// `proxy_protocol`: one listen per server stays (its IPv4 one when it has both, as the stream
/// front takes IPv6 itself), and the others are turned off. `None` when the file has none.
fn move_listens(path: &str, text: &str, front: &NginxFront) -> Result<Option<Moved>, FrontError> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut found: Vec<PublicListen> = Vec::new();
    let mut blocks: Vec<Option<usize>> = Vec::new();
    let mut servers = 0;
    for (index, line) in lines.iter().enumerate() {
        let code = code(line);
        if directive(code) == "listen" {
            let server = blocks.iter().rev().find_map(|block| *block);
            if let Some(listen) = public_listen(path, line, front.public_port)? {
                found.push(PublicListen {
                    line: index,
                    server,
                    ..listen
                });
            }
        }
        let mut opens_server = directive(code) == "server";
        for c in code.chars() {
            match c {
                '{' => {
                    let block = opens_server.then(|| {
                        servers += 1;
                        servers
                    });
                    opens_server = false;
                    blocks.push(block);
                }
                '}' => {
                    blocks.pop();
                }
                _ => {}
            }
        }
    }
    if found.is_empty() {
        return Ok(None);
    }
    let mut new_lines: Vec<String> = lines.iter().map(|line| (*line).to_owned()).collect();
    let mut kept: Vec<Option<usize>> = Vec::new();
    let ipv6 = found.iter().any(|listen| listen.ipv6);
    let mut order: Vec<&PublicListen> = found.iter().collect();
    order.sort_by_key(|listen| (listen.server, listen.ipv6, listen.line));
    for listen in order {
        let original = lines[listen.line];
        let carriage = if original.ends_with('\r') { "\r" } else { "" };
        let original = original.trim_end_matches('\r');
        let indent = &original[..original.len() - original.trim_start().len()];
        let was = original.trim();
        new_lines[listen.line] = if kept.contains(&listen.server) {
            format!("{indent}{MARK}: was {was}{carriage}")
        } else {
            kept.push(listen.server);
            let mut words = vec![format!("listen 127.0.0.1:{}", front.sites_port)];
            words.extend(listen.parameters.iter().cloned());
            words.push("proxy_protocol;".to_owned());
            format!("{indent}{} {MARK}: was {was}{carriage}", words.join(" "))
        };
    }
    Ok(Some(Moved {
        text: new_lines.join("\n"),
        ipv6,
    }))
}

/// Reads a `listen` line: `None` when it is on another port, a [`PublicListen`] (without its
/// place) when the front can move it. A listen that does not end on its own line is refused.
fn public_listen(path: &str, line: &str, port: u16) -> Result<Option<PublicListen>, FrontError> {
    let code = code(line);
    let arguments = code.strip_suffix(';').unwrap_or(code);
    let arguments = arguments.strip_prefix("listen").unwrap_or(arguments);
    match front_listen(arguments, port) {
        FrontListen::Other => Ok(None),
        FrontListen::Movable { ipv6, parameters } if code.ends_with(';') => {
            Ok(Some(PublicListen {
                line: 0,
                server: None,
                ipv6,
                parameters,
            }))
        }
        FrontListen::Movable { .. } | FrontListen::Refused => Err(FrontError::Listen {
            file: path.to_owned(),
            line: line.trim().to_owned(),
            port,
        }),
    }
}

/// The main configuration with the front's lines: the stream module loaded first when nginx
/// does not load it yet, the real-address settings in the `http` block, and the stream block
/// at the top level after it.
fn main_with_front(path: &str, text: &str, module: Option<&str>) -> Result<String, FrontError> {
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    let mut depth = 0usize;
    let mut http = None;
    for (index, line) in lines.iter().enumerate() {
        let code = code(line);
        if depth == 0 && directive(code) == "http" && code.contains('{') {
            http = Some(index);
            break;
        }
        depth += code.matches('{').count();
        depth = depth.saturating_sub(code.matches('}').count());
    }
    let http = http.ok_or_else(|| FrontError::NoHttp(path.to_owned()))?;
    lines.insert(http + 1, format!("    include {HTTP_CONF}; {MARK}"));
    if let Some(module) = module {
        lines.insert(0, format!("load_module {module}; {MARK}"));
    }
    let mut text = lines.join("\n");
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let _ = writeln!(text, "include {STREAM_CONF}; {MARK}");
    Ok(text)
}

fn http_conf() -> String {
    format!(
        "{MARK}: written by groupn-server setup. The sites behind nginx's stream front read the\n\
         # client's address from the PROXY protocol, as they read it from the connection before.\n\
         set_real_ip_from 127.0.0.1;\n\
         real_ip_header proxy_protocol;\n"
    )
}

fn stream_conf(front: &NginxFront, ipv6: bool) -> String {
    let NginxFront {
        sni,
        public_port,
        sites_port,
        hop_port,
        hub_port,
        ..
    } = front;
    let ipv6 = if ipv6 {
        format!("        listen [::]:{public_port};\n")
    } else {
        String::new()
    };
    format!(
        "{MARK}: written by groupn-server setup. TLS on TCP {public_port} goes by its server name\n\
         # to the GrouPN hub or to the sites; `groupn-server setup --rollback` takes it away.\n\
         stream {{\n\
         \x20   proxy_timeout {PROXY_TIMEOUT};\n\
         \n\
         \x20   map $ssl_preread_server_name $groupn_front {{\n\
         \x20       {sni} 127.0.0.1:{hop_port};\n\
         \x20       default 127.0.0.1:{sites_port};\n\
         \x20   }}\n\
         \n\
         \x20   server {{\n\
         \x20       listen {public_port};\n\
         {ipv6}\
         \x20       ssl_preread on;\n\
         \x20       proxy_protocol on;\n\
         \x20       proxy_pass $groupn_front;\n\
         \x20   }}\n\
         \n\
         \x20   # The hub does not read the PROXY header, so this hop takes it off.\n\
         \x20   server {{\n\
         \x20       listen 127.0.0.1:{hop_port} proxy_protocol;\n\
         \x20       proxy_pass 127.0.0.1:{hub_port};\n\
         \x20   }}\n\
         }}\n"
    )
}

/// An nginx with one symlinked site on 443, for this module's tests and the setup's.
#[cfg(test)]
pub(crate) mod fake {
    use std::net::{Ipv4Addr, SocketAddrV4};

    use shared::setup::NginxFront;

    use super::{DUMP_HEADER, NGINX_UNIT};
    use crate::host::fake::FakeHost;

    pub const MAIN: &str = "/etc/nginx/nginx.conf";
    pub const SITE: &str = "/etc/nginx/sites-enabled/example.conf";
    pub const SITE_TARGET: &str = "/etc/nginx/sites-available/example.conf";

    pub fn front() -> NginxFront {
        NginxFront {
            sni: "www.microsoft.com".parse().unwrap(),
            public_port: 443,
            sites_port: 4443,
            hop_port: 8444,
            hub_port: 8443,
            module: Some("/usr/lib/nginx/modules/ngx_stream_module.so".to_owned()),
        }
    }

    pub const MAIN_TEXT: &str = "worker_processes  1;\n\
        \n\
        events {\n\
        \x20   worker_connections  1024;\n\
        }\n\
        \n\
        http {\n\
        \x20   include       mime.types;\n\
        \x20   include /etc/nginx/sites-enabled/*.*;\n\
        \x20   server {\n\
        \x20       listen       80 default_server;\n\
        \x20   #    listen       443 ssl;\n\
        \x20   }\n\
        }\n";

    pub const SITE_TEXT: &str = "server {\n\
        \x20   server_name example.com;\n\
        \x20   listen 443 ssl;\n\
        \x20   listen [::]:443 ssl;\n\
        \x20   location / {\n\
        \x20       proxy_set_header X-Real-IP $remote_addr;\n\
        \x20   }\n\
        }\n\
        server {\n\
        \x20   server_name only6.example.com;\n\
        \x20   listen [::]:443 ssl http2 ipv6only=on;\n\
        }\n\
        server {\n\
        \x20   listen 80;\n\
        \x20   listen [::]:80;\n\
        \x20   return 301 https://$host$request_uri;\n\
        }\n";

    pub fn dump() -> String {
        format!(
            "{DUMP_HEADER}{MAIN}:\n{MAIN_TEXT}\n{DUMP_HEADER}/etc/nginx/mime.types:\ntypes {{\n}}\n\n\
             {DUMP_HEADER}{SITE}:\n{SITE_TEXT}\n"
        )
    }

    /// `host` with that nginx running, printing `dump` for `nginx -T`, its hop answering.
    pub fn with_nginx(host: FakeHost, dump: &str) -> FakeHost {
        host.with_run_output("nginx -T", dump)
            .with_run_output(&format!("readlink -f {SITE}"), &format!("{SITE_TARGET}\n"))
            .with_run_output(&format!("readlink -f {MAIN}"), &format!("{MAIN}\n"))
            .with_run_output(
                &format!("stat -c %u:%g %a {SITE_TARGET}"),
                "1000:1000 644\n",
            )
            .with_run_output(&format!("stat -c %u:%g %a {MAIN}"), "0:0 644\n")
            .with_file(MAIN, MAIN_TEXT)
            .with_file(SITE_TARGET, SITE_TEXT)
            .with_file("/etc/nginx/mime.types", "types {\n}\n")
            .with_active_unit(NGINX_UNIT)
            .with_listener(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 8444), NGINX_UNIT)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{
        fake::{MAIN, MAIN_TEXT, SITE, SITE_TARGET, SITE_TEXT, dump, front, with_nginx},
        *,
    };
    use crate::host::fake::FakeHost;

    const PATIENCE: Patience = Patience {
        tries: 2,
        interval: Duration::ZERO,
    };

    fn host(dump: &str) -> FakeHost {
        with_nginx(FakeHost::default(), dump)
    }

    #[test]
    fn test_listens_move_to_the_sites_port_once_per_server_and_the_rest_turn_off() {
        let moved = move_listens(SITE, SITE_TEXT, &front()).unwrap().unwrap();
        assert!(moved.ipv6);
        let lines: Vec<&str> = moved.text.lines().collect();
        assert_eq!(
            lines[2],
            "    listen 127.0.0.1:4443 ssl proxy_protocol; # GrouPN front: was listen 443 ssl;"
        );
        assert_eq!(lines[3], "    # GrouPN front: was listen [::]:443 ssl;");
        assert_eq!(
            lines[10],
            "    listen 127.0.0.1:4443 ssl http2 proxy_protocol; # GrouPN front: was listen \
             [::]:443 ssl http2 ipv6only=on;"
        );
        assert_eq!(lines[13], "    listen 80;");
        assert_eq!(lines[14], "    listen [::]:80;");
        assert_eq!(moved.text.lines().count(), SITE_TEXT.lines().count());
        assert!(moved.text.ends_with("}\n"));
    }

    #[test]
    fn test_a_file_without_public_listens_is_left_and_comments_are_not_listens() {
        assert!(move_listens(MAIN, MAIN_TEXT, &front()).unwrap().is_none());
    }

    #[test]
    fn test_listens_the_front_cannot_move_are_refused() {
        for line in [
            "listen 443 ssl reuseport;",
            "listen 443 quic;",
            "listen 203.0.113.10:443 ssl;",
            "listen 443 ssl",
            "listen *:443 ssl backlog=511;",
        ] {
            let text = format!("server {{\n    {line}\n}}\n");
            assert!(
                matches!(
                    move_listens(SITE, &text, &front()),
                    Err(FrontError::Listen { port: 443, .. })
                ),
                "{line}"
            );
        }
        for line in [
            "listen 4443 ssl;",
            "listen 127.0.0.1:8080;",
            "listen unix:/run/a;",
        ] {
            let text = format!("server {{\n    {line}\n}}\n");
            assert!(
                move_listens(SITE, &text, &front()).unwrap().is_none(),
                "{line}"
            );
        }
    }

    #[test]
    fn test_main_config_loads_the_module_first_includes_the_http_part_and_ends_with_stream() {
        let text = main_with_front(MAIN, MAIN_TEXT, front().module.as_deref()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            "load_module /usr/lib/nginx/modules/ngx_stream_module.so; # GrouPN front"
        );
        let http = lines.iter().position(|line| *line == "http {").unwrap();
        assert_eq!(
            lines[http + 1],
            "    include /etc/nginx/groupn-front-http.conf; # GrouPN front"
        );
        assert_eq!(
            lines.last().unwrap(),
            &"include /etc/nginx/groupn-front.conf; # GrouPN front"
        );
        let built_in = main_with_front(MAIN, MAIN_TEXT, None).unwrap();
        assert!(!built_in.contains("load_module"));
        assert!(matches!(
            main_with_front(MAIN, "events {\n}\n", None),
            Err(FrontError::NoHttp(_))
        ));
    }

    #[test]
    fn test_stream_conf_sends_the_reality_name_through_the_hop_and_the_rest_to_the_sites() {
        let text = stream_conf(&front(), true);
        for line in [
            "        www.microsoft.com 127.0.0.1:8444;",
            "        default 127.0.0.1:4443;",
            "        listen 443;",
            "        listen [::]:443;",
            "        ssl_preread on;",
            "        proxy_protocol on;",
            "        listen 127.0.0.1:8444 proxy_protocol;",
            "        proxy_pass 127.0.0.1:8443;",
            "    proxy_timeout 1h;",
        ] {
            assert!(text.lines().any(|found| found == line), "{line}\n{text}");
        }
        assert!(!stream_conf(&front(), false).contains("[::]"));
    }

    #[test]
    fn test_prepare_changes_the_main_config_and_the_symlinked_site_where_it_lives() {
        let host = host(&dump());
        let prepared = prepare(&host, &front()).unwrap();
        assert_eq!(
            prepared.paths(),
            [MAIN, SITE_TARGET, HTTP_CONF, STREAM_CONF]
        );
        assert_eq!(prepared.writes[1].was.as_deref(), Some("1000:1000 644"));
        assert!(prepared.writes[3].contents.contains("listen [::]:443;"));
        assert!(
            host.file(SITE_TARGET).unwrap() == SITE_TEXT,
            "nothing written yet"
        );
    }

    #[test]
    fn test_prepare_refuses_a_stream_block_real_ip_settings_and_no_public_listen() {
        let stream = dump().replace("types {", "stream {\n}\ntypes {");
        assert!(matches!(
            prepare(&host(&stream), &front()),
            Err(FrontError::Stream(_))
        ));
        let real_ip = dump().replace("server_name example.com;", "set_real_ip_from 10.0.0.0/8;");
        assert!(matches!(
            prepare(&host(&real_ip), &front()),
            Err(FrontError::RealIp(path)) if path == SITE
        ));
        let named = dump().replace("listen [::]:80;", "listen 127.0.0.1:4443 ssl;");
        assert!(matches!(
            prepare(&host(&named), &front()),
            Err(FrontError::PortNamed { port: 4443, .. })
        ));
        let none = format!("{DUMP_HEADER}{MAIN}:\n{MAIN_TEXT}\n");
        let host = host(&none);
        assert!(matches!(
            prepare(&host, &front()),
            Err(FrontError::NoListen(443))
        ));
        assert!(matches!(
            prepare(&FakeHost::default(), &front()),
            Err(FrontError::NoConfig)
        ));
    }

    #[test]
    fn test_prepare_does_not_load_a_module_nginx_loads_already() {
        let loaded = dump().replace(
            "worker_processes  1;",
            "load_module modules/ngx_stream_module.so;\nworker_processes  1;",
        );
        let prepared = prepare(&host(&loaded), &front()).unwrap();
        assert!(
            !prepared.writes[0]
                .contents
                .lines()
                .any(|line| line.starts_with("load_module")),
            "{}",
            prepared.writes[0].contents
        );
    }

    #[test]
    fn test_apply_writes_keeps_owners_checks_reloads_and_waits_for_the_hop() {
        let host = host(&dump());
        let prepared = prepare(&host, &front()).unwrap();
        host.take_calls();
        apply(&host, &prepared, &front(), PATIENCE).unwrap();
        assert!(host.file(SITE_TARGET).unwrap().contains("127.0.0.1:4443"));
        assert!(host.file(STREAM_CONF).unwrap().contains("stream {"));
        assert_eq!(
            host.runs(),
            [
                "chown 0:0 /etc/nginx/nginx.conf",
                "chmod 644 /etc/nginx/nginx.conf",
                "chown 1000:1000 /etc/nginx/sites-available/example.conf",
                "chmod 644 /etc/nginx/sites-available/example.conf",
                "nginx -t",
                "systemctl reload nginx.service",
            ]
        );
    }

    #[test]
    fn test_apply_stops_at_a_failed_nginx_test() {
        let host = host(&dump()).failing_run("nginx -t");
        let prepared = prepare(&host, &front()).unwrap();
        assert!(matches!(
            apply(&host, &prepared, &front(), PATIENCE),
            Err(FrontError::Host(_))
        ));
        assert!(!host.runs().iter().any(|run| run.starts_with("systemctl")));
    }

    #[test]
    fn test_dump_splits_into_files_in_order() {
        let files = dumped_files(&dump());
        let paths: Vec<&str> = files.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(paths, [MAIN, "/etc/nginx/mime.types", SITE]);
        assert!(files[2].1.starts_with("server {\n"));
    }
}
