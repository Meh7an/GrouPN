//! From a process' executable on macOS to the application a rule names.
//!
//! An application is a bundle, a directory ending in `.app`, and a browser or an editor makes its
//! network traffic in a helper process inside it (`Foo.app/Contents/Frameworks/.../Foo Helper`).
//! A flow's owner is therefore the *outermost* `.app` above the executable, named by its path
//! (`/Applications/Foo.app`), so that every helper is the application. A rule may name that
//! application three ways, and the router decides a flow by whichever has a rule: the bundle's
//! identifier (`CFBundleIdentifier`), the bundle's path, and the path of its main executable
//! (`Contents/MacOS/<CFBundleExecutable>`). A process outside any bundle is named by its
//! executable's path alone.
//!
//! The identifier is read from `Contents/Info.plist` by a small parser of the XML form, with no
//! dependency. Apple's tools also write the binary form (`bplist00`); this does not read it, nor
//! UTF-16 text. Such a bundle has no usable identity here, so its processes are named by their
//! executable's path, and a rule by bundle id cannot match them; a rule by path can. About one
//! installed application in twenty has a binary plist.
//!
//! Only the file is read, so it runs and is tested on every OS.

use std::{
    collections::HashMap,
    fs::File,
    io::Read,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use shared::AppId;

use super::processes::Processes;

/// How many bundles are remembered.
const CAPACITY: usize = 256;
/// How long what was read from a bundle is remembered.
const TTL: Duration = Duration::from_secs(10 * 60);
/// The most of an `Info.plist` that is read.
const MAX_PLIST: u64 = 4 * 1024 * 1024;

/// What an `Info.plist` says about its bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    /// `CFBundleIdentifier`.
    pub id: String,
    /// `CFBundleExecutable`: the file name of the main executable in `Contents/MacOS`.
    pub executable: Option<String>,
}

/// The outermost bundle above the executable `path`: its path, without a trailing separator.
/// `None` when no directory of the path ends in `.app` (compared without regard to case) or the
/// executable is itself the last component.
pub fn outermost_app(path: &str) -> Option<&str> {
    let mut end = 0;
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        end += part.len();
        let is_app = part.len() > ".app".len()
            && part
                .get(part.len() - ".app".len()..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case(".app"));
        if is_app && parts.peek().is_some() {
            return path.get(..end);
        }
        end += 1;
    }
    None
}

/// The identifier and main executable an XML property list gives its top-level dictionary;
/// `None` for a binary or non-UTF-8 list, and for one with no identifier.
pub fn parse_plist(bytes: &[u8]) -> Option<Info> {
    if bytes.starts_with(b"bplist") {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let mut id = None;
    let mut executable = None;
    // How deep inside dictionaries and arrays the scan is; the top-level dictionary is depth 1.
    let mut depth = 0usize;
    let mut key: Option<String> = None;
    let mut reading_key = false;
    let mut reading_string = false;
    for token in Tokens(text) {
        match token {
            Token::Open("dict" | "array") => {
                depth += 1;
                key = None;
            }
            Token::Close("dict" | "array") => {
                depth = depth.saturating_sub(1);
                key = None;
            }
            Token::Open("key") if depth == 1 => reading_key = true,
            Token::Open("string") if depth == 1 => reading_string = true,
            Token::Open(_) | Token::Empty if depth == 1 => key = None,
            Token::Text(text) if reading_key => key = Some(unescape(text.trim())),
            Token::Text(text) if reading_string => {
                match key.as_deref() {
                    Some("CFBundleIdentifier") => id = Some(unescape(text.trim())),
                    Some("CFBundleExecutable") => executable = Some(unescape(text.trim())),
                    _ => {}
                }
                key = None;
            }
            Token::Close("key") => reading_key = false,
            Token::Close("string") => reading_string = false,
            _ => {}
        }
        if id.is_some() && executable.is_some() {
            break;
        }
    }
    Some(Info {
        id: id.filter(|id| !id.is_empty())?,
        executable: executable.filter(|name| !name.is_empty()),
    })
}

#[derive(Debug, Clone, Copy)]
enum Token<'a> {
    Open(&'a str),
    Close(&'a str),
    Empty,
    Text(&'a str),
}

/// The elements and text of an XML document; declarations, comments and doctypes are skipped.
struct Tokens<'a>(&'a str);

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let rest = self.0;
            if rest.is_empty() {
                return None;
            }
            let Some(rest) = rest.strip_prefix('<') else {
                let end = rest.find('<').unwrap_or(rest.len());
                let (text, after) = rest.split_at(end);
                self.0 = after;
                if text.trim().is_empty() {
                    continue;
                }
                return Some(Token::Text(text));
            };
            if let Some(after) = rest.strip_prefix("![CDATA[") {
                let end = after.find("]]>")?;
                self.0 = &after[end + 3..];
                return Some(Token::Text(&after[..end]));
            }
            let skipped = if rest.starts_with("!--") {
                "-->"
            } else if rest.starts_with('?') {
                "?>"
            } else {
                ">"
            };
            let end = rest.find(skipped)?;
            self.0 = &rest[end + skipped.len()..];
            let tag = &rest[..end];
            if tag.starts_with(['!', '?']) {
                continue;
            }
            let name_of = |tag: &'a str| tag.split(char::is_whitespace).next().unwrap_or_default();
            return Some(if let Some(closing) = tag.strip_prefix('/') {
                Token::Close(name_of(closing.trim_end()))
            } else if tag.ends_with('/') {
                Token::Empty
            } else {
                Token::Open(name_of(tag))
            });
        }
    }
}

/// The text with the five predefined entities and numeric character references resolved.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let resolved = rest.find(';').and_then(|end| {
            let entity = &rest[1..end];
            let character = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => entity.strip_prefix('#').and_then(|number| {
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    };
                    char::from_u32(code)
                }),
            }?;
            Some((character, end + 1))
        });
        match resolved {
            Some((character, used)) => {
                out.push(character);
                rest = &rest[used..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[derive(Debug)]
struct Entry {
    /// What the bundle's `Info.plist` gave; `None` when it has none that can be read.
    info: Option<Arc<Info>>,
    at: Instant,
}

/// The bundles seen lately, with what their `Info.plist` said.
#[derive(Debug)]
pub struct Bundles {
    entries: Mutex<HashMap<String, Entry>>,
    capacity: usize,
    ttl: Duration,
}

impl Default for Bundles {
    fn default() -> Self {
        Self::with_limits(CAPACITY, TTL)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn read_info(app: &str) -> Option<Info> {
    let mut bytes = Vec::new();
    File::open(Path::new(app).join("Contents/Info.plist"))
        .ok()?
        .take(MAX_PLIST)
        .read_to_end(&mut bytes)
        .ok()?;
    parse_plist(&bytes)
}

impl Bundles {
    fn with_limits(capacity: usize, ttl: Duration) -> Self {
        Self {
            entries: Mutex::default(),
            capacity,
            ttl,
        }
    }

    /// What the bundle at `app` says about itself, read once for as long as it is remembered.
    fn info_at(&self, app: &str, now: Instant) -> Option<Arc<Info>> {
        if let Some(entry) = lock(&self.entries).get(app)
            && now.saturating_duration_since(entry.at) < self.ttl
        {
            return entry.info.clone();
        }
        let info = read_info(app).map(Arc::new);
        let mut entries = lock(&self.entries);
        if entries.len() >= self.capacity && !entries.contains_key(app) {
            let ttl = self.ttl;
            entries.retain(|_, entry| now.saturating_duration_since(entry.at) < ttl);
        }
        if entries.len() >= self.capacity && !entries.contains_key(app) {
            let oldest = entries
                .iter()
                .min_by_key(|(_, entry)| entry.at)
                .map(|(path, _)| path.clone());
            if let Some(oldest) = oldest {
                entries.remove(&oldest);
            }
        }
        entries.insert(
            app.to_owned(),
            Entry {
                info: info.clone(),
                at: now,
            },
        );
        info
    }

    /// The text that names the application running the executable `path`: its outermost bundle's
    /// path when that bundle's `Info.plist` can be read, else `path` itself.
    pub fn owner(&self, path: &str) -> String {
        self.owner_at(path, Instant::now())
    }

    fn owner_at(&self, path: &str, now: Instant) -> String {
        match outermost_app(path) {
            Some(app) if self.info_at(app, now).is_some() => app.to_owned(),
            _ => path.to_owned(),
        }
    }

    /// The other names of the application `owner`, which [`owner`](Self::owner) returned: its
    /// bundle identifier and the path of its main executable. None for a process that is no
    /// bundle's.
    pub fn aliases(&self, owner: &str) -> Vec<AppId> {
        self.aliases_at(owner, Instant::now())
    }

    fn aliases_at(&self, owner: &str, now: Instant) -> Vec<AppId> {
        if outermost_app(&format!("{owner}/")) != Some(owner) {
            return Vec::new();
        }
        let Some(info) = self.info_at(owner, now) else {
            return Vec::new();
        };
        let executable = info
            .executable
            .as_ref()
            .filter(|name| !name.contains(['/', '\0']))
            .map(|name| format!("{owner}/Contents/MacOS/{name}"));
        [Some(info.id.clone()), executable]
            .into_iter()
            .flatten()
            .filter_map(|name| name.parse().ok())
            .collect()
    }
}

/// What macOS says about a process: the two answers [`Applications`] builds on.
pub trait Executables: Send + Sync {
    /// When the process `pid` started, in any unit that is the same for the same process.
    fn started(&self, pid: u32) -> Option<u64>;

    /// The path of the process' executable. Both fail alike for a process that is gone or that
    /// the caller may not read (it is not root, or the process is the kernel's).
    fn path(&self, pid: u32) -> Option<String>;
}

/// Names processes as the applications rules name them, by their bundle or their executable.
#[derive(Debug)]
pub struct Applications<E> {
    executables: E,
    bundles: Bundles,
}

impl<E: Executables> Applications<E> {
    pub fn new(executables: E) -> Self {
        Self {
            executables,
            bundles: Bundles::default(),
        }
    }
}

impl<E: Executables> Processes for Applications<E> {
    fn started(&self, pid: u32) -> Option<u64> {
        self.executables.started(pid)
    }

    /// The path is read between two reads of the start time, so a pid that was reused in between
    /// is named by neither process.
    fn image(&self, pid: u32) -> Option<(u64, String)> {
        let started = self.executables.started(pid)?;
        let path = self.executables.path(pid)?;
        (self.executables.started(pid)? == started).then(|| (started, self.bundles.owner(&path)))
    }

    /// Only pid 0, the kernel, is no process; pid 4 is an ordinary daemon here.
    fn is_system(&self, pid: u32) -> bool {
        pid == 0
    }

    fn aliases(&self, owner: &AppId) -> Vec<AppId> {
        self.bundles.aliases(owner.as_str())
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        net::{Ipv4Addr, SocketAddrV4},
    };

    use router::{FlowKey, FlowOwners, Lookup};
    use shared::Protocol;

    use super::{
        super::{
            Owners,
            walk::{Descriptors, Walk, fixtures::*},
        },
        *,
    };

    const FIREFOX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleDocumentTypes</key>
	<array>
		<dict>
			<key>CFBundleIdentifier</key>
			<string>nested.must.not.count</string>
			<key>CFBundleExecutable</key>
			<string>nested</string>
		</dict>
	</array>
	<!-- <key>CFBundleIdentifier</key><string>commented.out</string> -->
	<key>LSUIElement</key>
	<true/>
	<key>CFBundleName</key>
	<string/>
	<key>CFBundleExecutable</key>
	<string>firefox</string>
	<key>CFBundleIdentifier</key>
	<string>org.mozilla.firefox</string>
</dict>
</plist>
"#;

    fn id(text: &str) -> AppId {
        text.parse().unwrap()
    }

    /// A directory that is removed when dropped.
    struct Dir(std::path::PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("groupn-bundle-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self, relative: &str) -> String {
            format!("{}/{relative}", self.0.display())
        }

        fn write(&self, relative: &str, bytes: &[u8]) {
            let path = self.path(relative);
            fs::create_dir_all(Path::new(&path).parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_the_plist_gives_the_top_level_identifier_and_executable_only() {
        let info = parse_plist(FIREFOX.as_bytes()).unwrap();

        assert_eq!(info.id, "org.mozilla.firefox");
        assert_eq!(info.executable.as_deref(), Some("firefox"));
    }

    #[test]
    fn test_a_plist_without_an_executable_or_with_entities_and_cdata() {
        let plist = "<plist><dict><key>CFBundleIdentifier</key>\
            <string>a&amp;b.&#67;&#x44;</string></dict></plist>";
        let cdata = "<plist><dict><key>CFBundleIdentifier</key>\
            <string><![CDATA[x.y<z]]></string></dict></plist>";

        assert_eq!(
            parse_plist(plist.as_bytes()),
            Some(Info {
                id: "a&b.CD".to_owned(),
                executable: None,
            })
        );
        assert_eq!(parse_plist(cdata.as_bytes()).unwrap().id, "x.y<z");
    }

    #[test]
    fn test_a_binary_or_unreadable_or_identifierless_plist_gives_nothing() {
        assert_eq!(parse_plist(b"bplist00\xd1\x01\x02"), None);
        assert_eq!(parse_plist(&[0xff, 0xfe, b'<', 0]), None);
        assert_eq!(parse_plist(b""), None);
        assert_eq!(parse_plist(b"<plist><dict></dict></plist>"), None);
        assert_eq!(
            parse_plist(b"<plist><dict><key>CFBundleIdentifier</key><string></string></dict>"),
            None
        );
        assert_eq!(parse_plist(b"<plist><dict><key>CFBundleIdent"), None);
        assert_eq!(parse_plist(b"<<<>>>&&;<!--"), None);
    }

    #[test]
    fn test_unescape_leaves_what_it_cannot_resolve() {
        assert_eq!(unescape("a &amp; b &lt;&gt;&quot;&apos;"), "a & b <>\"'");
        let kept = "&unknown; &#xZZ; &#1114112; & done";
        assert_eq!(unescape(kept), kept);
        assert_eq!(unescape("no entity"), "no entity");
    }

    #[test]
    fn test_the_outermost_app_is_the_application_whatever_helper_runs() {
        let helper = "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome \
            Framework.framework/Versions/1/Helpers/Google Chrome Helper.app/Contents/MacOS/\
            Google Chrome Helper";

        assert_eq!(
            outermost_app("/Applications/Firefox.app/Contents/MacOS/firefox"),
            Some("/Applications/Firefox.app")
        );
        assert_eq!(
            outermost_app(helper),
            Some("/Applications/Google Chrome.app")
        );
        assert_eq!(
            outermost_app("/Applications/Utilities/Foo.APP/Contents/MacOS/foo"),
            Some("/Applications/Utilities/Foo.APP")
        );
    }

    #[test]
    fn test_a_path_with_no_bundle_above_the_executable_has_no_outermost_app() {
        assert_eq!(outermost_app("/usr/bin/curl"), None);
        assert_eq!(
            outermost_app("/opt/tool.app"),
            None,
            "the executable itself"
        );
        assert_eq!(
            outermost_app("/opt/.app/bin/x"),
            None,
            "no name before the suffix"
        );
        assert_eq!(outermost_app("/opt/my.application/bin/x"), None);
        assert_eq!(outermost_app(""), None);
        assert_eq!(outermost_app("/é.app/x"), Some("/é.app"));
    }

    #[test]
    fn test_a_process_in_a_bundle_is_owned_by_the_bundle_and_known_by_its_id_and_executable() {
        let dir = Dir::new("owner");
        dir.write("Foo.app/Contents/Info.plist", FIREFOX.as_bytes());
        let bundles = Bundles::default();
        let helper = dir.path("Foo.app/Contents/MacOS/sub.app/Contents/MacOS/helper");
        let main = dir.path("Foo.app/Contents/MacOS/firefox");

        assert_eq!(bundles.owner(&helper), dir.path("Foo.app"));
        assert_eq!(bundles.owner(&main), dir.path("Foo.app"));
        assert_eq!(
            bundles.aliases(&dir.path("Foo.app")),
            [
                id("org.mozilla.firefox"),
                id(&dir.path("Foo.app/Contents/MacOS/firefox"))
            ]
        );
    }

    #[test]
    fn test_a_process_outside_a_bundle_or_in_one_with_no_readable_plist_is_owned_by_its_path() {
        let dir = Dir::new("plain");
        dir.write("Bin.app/Contents/Info.plist", b"bplist00\x00");
        dir.write("Empty.app/Contents/MacOS/x", b"");
        dir.write("tool", b"");
        let bundles = Bundles::default();

        for path in [
            "/usr/bin/curl".to_owned(),
            dir.path("tool"),
            dir.path("Bin.app/Contents/MacOS/bin"),
            dir.path("Empty.app/Contents/MacOS/x"),
            dir.path("Missing.app/Contents/MacOS/x"),
        ] {
            assert_eq!(bundles.owner(&path), path);
            assert!(bundles.aliases(&path).is_empty(), "{path}");
        }
        assert!(bundles.aliases(&dir.path("Bin.app")).is_empty());
    }

    #[test]
    fn test_an_executable_name_with_a_separator_is_not_a_path_alias() {
        let dir = Dir::new("evil");
        let plist = "<plist><dict><key>CFBundleIdentifier</key><string>a.b</string>\
            <key>CFBundleExecutable</key><string>../x</string></dict></plist>";
        dir.write("E.app/Contents/Info.plist", plist.as_bytes());
        let bundles = Bundles::default();

        assert_eq!(bundles.aliases(&dir.path("E.app")), [id("a.b")]);
    }

    #[test]
    fn test_what_a_bundle_said_is_read_once_until_it_expires() {
        let dir = Dir::new("ttl");
        dir.write("Foo.app/Contents/Info.plist", FIREFOX.as_bytes());
        let bundles = Bundles::with_limits(8, Duration::from_secs(60));
        let app = dir.path("Foo.app");
        let exe = dir.path("Foo.app/Contents/MacOS/firefox");
        let now = Instant::now();
        assert_eq!(bundles.owner_at(&exe, now), app);

        fs::remove_file(dir.path("Foo.app/Contents/Info.plist")).unwrap();

        assert_eq!(
            bundles.owner_at(&exe, now + Duration::from_secs(59)),
            app,
            "remembered"
        );
        assert_eq!(
            bundles.owner_at(&exe, now + Duration::from_secs(60)),
            exe,
            "read again, and gone"
        );
    }

    /// Processes by pid, with a start time that moves on by one at each question when `ticking`.
    #[derive(Default)]
    struct Running {
        paths: HashMap<u32, String>,
        asked: Mutex<u64>,
        ticking: bool,
    }

    impl Executables for Running {
        fn started(&self, pid: u32) -> Option<u64> {
            let mut asked = lock(&self.asked);
            *asked += u64::from(self.ticking);
            self.paths.contains_key(&pid).then_some(7 + *asked)
        }

        fn path(&self, pid: u32) -> Option<String> {
            self.paths.get(&pid).cloned()
        }
    }

    #[test]
    fn test_applications_name_a_process_by_its_bundle_and_know_the_other_names() {
        let dir = Dir::new("apps");
        dir.write("Foo.app/Contents/Info.plist", FIREFOX.as_bytes());
        let helper =
            dir.path("Foo.app/Contents/Frameworks/Foo Helper.app/Contents/MacOS/Foo Helper");
        let apps = Applications::new(Running {
            paths: HashMap::from([(10, helper), (11, "/usr/bin/curl".to_owned())]),
            ..Running::default()
        });

        assert_eq!(apps.image(10), Some((7, dir.path("Foo.app"))));
        assert_eq!(apps.image(11), Some((7, "/usr/bin/curl".to_owned())));
        assert_eq!(apps.image(12), None, "no such process");
        assert_eq!(apps.started(10), Some(7));
        assert_eq!(
            apps.aliases(&id(&dir.path("Foo.app"))),
            [
                id("org.mozilla.firefox"),
                id(&dir.path("Foo.app/Contents/MacOS/firefox"))
            ]
        );
        assert!(apps.aliases(&id("/usr/bin/curl")).is_empty());
        assert!(apps.is_system(0));
        assert!(!apps.is_system(4));
    }

    /// One helper process with one connection, as the descriptors of macOS show it.
    struct OneConnection(Vec<u8>);

    impl Descriptors for OneConnection {
        fn pids(&mut self) -> std::io::Result<Vec<u32>> {
            Ok(vec![1, 10])
        }

        fn sockets(&mut self, pid: u32, visit: &mut dyn FnMut(&[u8])) {
            if pid == 10 {
                visit(&self.0);
            }
        }
    }

    #[test]
    fn test_a_flow_of_a_helper_is_owned_by_its_application_and_known_by_its_bundle_id() {
        let dir = Dir::new("flow");
        dir.write("Foo.app/Contents/Info.plist", FIREFOX.as_bytes());
        let helper =
            dir.path("Foo.app/Contents/Frameworks/Foo Helper.app/Contents/MacOS/Foo Helper");
        let local = SocketAddrV4::new(Ipv4Addr::new(198, 19, 0, 1), 50000);
        let remote = SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 7), 443);
        let owners = Owners::new(
            Walk::new(OneConnection(fdinfo(TCP, local, remote))),
            Applications::new(Running {
                paths: HashMap::from([(10, helper)]),
                ..Running::default()
            }),
        );
        let flow = |port| FlowKey {
            protocol: Protocol::Tcp,
            local: SocketAddrV4::new(*local.ip(), port),
            remote,
        };

        let found = owners.lookups(&[flow(50000), flow(50001)]);

        assert_eq!(
            found,
            [Lookup::Owned(id(&dir.path("Foo.app"))), Lookup::Missing]
        );
        assert_eq!(
            owners.aliases(&id(&dir.path("Foo.app")))[0],
            id("org.mozilla.firefox")
        );
    }

    #[test]
    fn test_a_pid_reused_while_it_was_named_is_named_by_neither_process() {
        let apps = Applications::new(Running {
            paths: HashMap::from([(10, "/usr/bin/curl".to_owned())]),
            ticking: true,
            ..Running::default()
        });

        assert_eq!(apps.image(10), None);
    }

    #[test]
    fn test_a_full_memory_drops_the_expired_then_the_oldest() {
        let dir = Dir::new("full");
        for name in ["A", "B", "C", "D"] {
            dir.write(
                &format!("{name}.app/Contents/Info.plist"),
                FIREFOX.as_bytes(),
            );
        }
        let bundles = Bundles::with_limits(3, Duration::from_secs(60));
        let now = Instant::now();
        for (second, name) in ["A", "B", "C"].into_iter().enumerate() {
            let exe = dir.path(&format!("{name}.app/Contents/MacOS/x"));
            bundles.owner_at(&exe, now + Duration::from_secs(second as u64));
        }

        bundles.owner_at(
            &dir.path("D.app/Contents/MacOS/x"),
            now + Duration::from_secs(10),
        );

        let entries = lock(&bundles.entries);
        assert_eq!(entries.len(), 3);
        assert!(!entries.contains_key(&dir.path("A.app")), "the oldest went");
        assert!(entries.contains_key(&dir.path("D.app")));
    }
}
