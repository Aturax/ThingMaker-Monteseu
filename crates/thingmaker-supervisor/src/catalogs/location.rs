//! Where a catalog lives, as the person typed it, checked before git sees it.
//!
//! Accepted: `owner/name` (GitHub), `https://` URLs, `ssh://` URLs and
//! scp-style `user@host:path`. Refused: local paths and `file://`, git's
//! command transports (`ext::`, `fd::`), plain-text `http://`, anything that
//! starts with `-` (git would read it as an option), whitespace and control
//! characters, and passwords inside a URL (a token belongs in the keychain).

use std::path::Path;

/// The catalog every ThingMaker starts with; the person may remove it.
pub const DEFAULT_CATALOG_LOCATION: &str = "Monteseu/thingmaker-teams";
pub const DEFAULT_CATALOG_ID: &str = "default";

const MAX_LOCATION_BYTES: usize = 2048;
const MAX_BRANCH_BYTES: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Transport {
    /// `https://host[:port]`, where an access token is sent.
    Https { origin: String },
    Ssh,
    /// Only for tests: a local repository, which real sources refuse.
    Local,
}

/// A checked git remote: a URL git can be handed after `--`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    url: String,
    transport: Transport,
}

impl Remote {
    /// Checks and normalizes a location the person typed.
    pub fn parse(location: &str) -> Result<Remote, String> {
        let location = location.trim();
        if location.is_empty() {
            return Err("Type where the catalog lives: owner/name, an https address or an SSH one.".into());
        }
        if location.len() > MAX_LOCATION_BYTES {
            return Err("That location is too long.".into());
        }
        if location.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("A catalog location cannot contain spaces or control characters.".into());
        }
        if location.starts_with('-') {
            return Err("A catalog location cannot start with a dash.".into());
        }
        let lower = location.to_ascii_lowercase();
        if lower.starts_with("http://") {
            return Err("Plain http:// is not accepted, since it is not encrypted. Use https:// instead.".into());
        }
        if lower.starts_with("file:") || lower.contains("::") || looks_local(location) {
            return Err("A catalog must be a git server address, not a folder or a git command transport.".into());
        }
        if let Some(rest) = strip_prefix_ignore_case(location, "https://") {
            return parse_url("https", rest);
        }
        if let Some(rest) = strip_prefix_ignore_case(location, "ssh://") {
            return parse_url("ssh", rest);
        }
        if lower.contains("://") {
            return Err("Only https:// and ssh:// addresses are accepted.".into());
        }
        if let Some(remote) = parse_scp(location)? {
            return Ok(remote);
        }
        if let Some(remote) = parse_shorthand(location) {
            return Ok(remote);
        }
        Err("Not a catalog location ThingMaker understands. Use owner/name for GitHub, an https:// address, or an SSH one such as git@host:owner/name.git.".into())
    }

    /// A local repository, accepted only by tests: the commands never build one.
    #[doc(hidden)]
    pub fn local_for_tests(path: &Path) -> Remote {
        Remote { url: path.to_string_lossy().into_owned(), transport: Transport::Local }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// `https://host[:port]` for an https remote, where a token may be sent.
    pub fn https_origin(&self) -> Option<&str> {
        match &self.transport {
            Transport::Https { origin } => Some(origin),
            _ => None,
        }
    }

    pub(crate) fn is_local(&self) -> bool {
        self.transport == Transport::Local
    }

    /// Whether this is the default catalog's repository.
    pub fn is_default_repository(&self) -> bool {
        Remote::parse(DEFAULT_CATALOG_LOCATION).is_ok_and(|default| default.url == self.url)
    }
}

/// The id a source is known by: `default` for the default catalog on its
/// default branch, otherwise a short stable hash of where it lives.
pub fn source_id(remote: &Remote, branch: Option<&str>) -> String {
    if branch.is_none() && remote.is_default_repository() {
        return DEFAULT_CATALOG_ID.into();
    }
    let key = format!("{}\n{}", remote.url, branch.unwrap_or(""));
    blake3::hash(key.as_bytes()).to_hex()[..12].to_string()
}

/// Whether a string is an id `source_id` could have made, so it is safe as a
/// folder name.
pub fn valid_source_id(id: &str) -> bool {
    id == DEFAULT_CATALOG_ID || (id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
}

/// Checks a branch name the person typed. Empty means the default branch.
pub fn parse_branch(branch: Option<&str>) -> Result<Option<String>, String> {
    let Some(branch) = branch.map(str::trim).filter(|branch| !branch.is_empty()) else { return Ok(None) };
    let valid = branch.len() <= MAX_BRANCH_BYTES
        && !branch.starts_with(['-', '/', '.'])
        && !branch.ends_with(['/', '.'])
        && !branch.contains("..")
        && !branch.contains("//")
        && !branch.ends_with(".lock")
        && branch.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b));
    if valid { Ok(Some(branch.to_string())) } else { Err("That branch name is not one ThingMaker can use.".into()) }
}

fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.get(..prefix.len()).filter(|start| start.eq_ignore_ascii_case(prefix)).map(|_| &text[prefix.len()..])
}

fn looks_local(location: &str) -> bool {
    let bytes = location.as_bytes();
    location.starts_with(['/', '\\', '.', '~'])
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && !location.contains('@'))
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && !host.starts_with(['-', '.'])
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

fn valid_user(user: &str) -> bool {
    !user.is_empty() && !user.starts_with('-') && user.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-~".contains(&b))
}

/// A repository path: no option-looking start, no parent folders, no query.
fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('-')
        && !path.contains(['?', '#', '\\'])
        && !path.split('/').any(|part| part == "..")
}

fn parse_url(scheme: &str, rest: &str) -> Result<Remote, String> {
    let (authority, path) = rest.split_once('/').ok_or_else(|| "That address has no repository path.".to_string())?;
    let path = path.trim_end_matches('/');
    let (user, host_port) = match authority.rsplit_once('@') {
        Some((user, host_port)) => (Some(user), host_port),
        None => (None, authority),
    };
    if let Some(user) = user {
        if user.contains(':') {
            return Err("Leave passwords and tokens out of the address: store a token for this catalog instead.".into());
        }
        if !valid_user(user) {
            return Err("The user name in that address is not valid.".into());
        }
    }
    let (host, port) = match host_port.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (host_port, None),
    };
    if !valid_host(host) {
        return Err("The server name in that address is not valid.".into());
    }
    if let Some(port) = port
        && (port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err("The port in that address is not valid.".into());
    }
    if !valid_path(path) {
        return Err("The repository path in that address is not valid.".into());
    }
    let host = host.to_ascii_lowercase();
    let host_port = match port {
        Some(port) => format!("{host}:{port}"),
        None => host.clone(),
    };
    let path = if host == "github.com" && scheme == "https" { github_path(path) } else { path.to_string() };
    let user = user.map(|user| format!("{user}@")).unwrap_or_default();
    let url = format!("{scheme}://{user}{host_port}/{path}");
    let transport = if scheme == "https" { Transport::Https { origin: format!("https://{host_port}") } } else { Transport::Ssh };
    Ok(Remote { url, transport })
}

/// `user@host:path`, git's scp-like SSH form. `None` when it is not that form.
fn parse_scp(location: &str) -> Result<Option<Remote>, String> {
    let Some((user, rest)) = location.split_once('@') else { return Ok(None) };
    let Some((host, path)) = rest.split_once(':') else { return Ok(None) };
    if !valid_user(user) || !valid_host(host) {
        return Err("The user or server in that SSH address is not valid.".into());
    }
    let path = path.trim_end_matches('/');
    if !valid_path(path) || path.starts_with(':') {
        return Err("The repository path in that SSH address is not valid.".into());
    }
    Ok(Some(Remote { url: format!("{user}@{}:{path}", host.to_ascii_lowercase()), transport: Transport::Ssh }))
}

/// `owner/name`, a GitHub repository.
fn parse_shorthand(location: &str) -> Option<Remote> {
    let (owner, name) = location.split_once('/')?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    let owner_ok = !owner.is_empty() && owner.len() <= 39 && !owner.starts_with('-') && owner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let name_ok = !name.is_empty() && name.len() <= 100 && name != "." && name != ".."
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    if !owner_ok || !name_ok {
        return None;
    }
    let path = github_path(&format!("{owner}/{name}"));
    Some(Remote { url: format!("https://github.com/{path}"), transport: Transport::Https { origin: "https://github.com".into() } })
}

/// GitHub ignores case and an optional `.git`, so one repository has one form.
fn github_path(path: &str) -> String {
    let path = path.to_ascii_lowercase();
    let path = path.strip_suffix(".git").unwrap_or(&path);
    format!("{path}.git")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(location: &str) -> String {
        Remote::parse(location).unwrap_or_else(|error| panic!("{location}: {error}")).url().to_string()
    }

    #[test]
    fn accepted_locations_are_normalized() {
        assert_eq!(url("Monteseu/thingmaker-teams"), "https://github.com/monteseu/thingmaker-teams.git");
        assert_eq!(url("  owner/name.git "), "https://github.com/owner/name.git");
        assert_eq!(url("HTTPS://GitHub.com/Owner/Name/"), "https://github.com/owner/name.git");
        assert_eq!(url("https://git.example.com:8443/Team/Catalog"), "https://git.example.com:8443/Team/Catalog");
        assert_eq!(url("https://me@git.example.com/team/catalog.git"), "https://me@git.example.com/team/catalog.git");
        assert_eq!(url("git@GitHub.com:Owner/Name.git"), "git@github.com:Owner/Name.git");
        assert_eq!(url("ssh://git@git.example.com:2222/team/catalog.git"), "ssh://git@git.example.com:2222/team/catalog.git");
        assert_eq!(Remote::parse("owner/name").unwrap().https_origin(), Some("https://github.com"));
        assert_eq!(Remote::parse("https://git.example.com:8443/a/b").unwrap().https_origin(), Some("https://git.example.com:8443"));
        assert_eq!(Remote::parse("git@host:a/b").unwrap().https_origin(), None);
    }

    #[test]
    fn unsafe_or_unknown_locations_are_refused() {
        for location in [
            "", "   ", "file:///tmp/repo", "FILE://x/y", "/tmp/repo", "./repo", "../repo", "~/repo", "C:\\repos\\x", "C:/repos/x", "\\\\server\\share",
            "ext::sh -c touch% /tmp/pwned", "ext::sh", "fd::3", "http://example.com/a/b", "-uhelp", "--upload-pack=touch", "owner/name with space",
            "owner/na\tme", "owner/na\u{7}me", "https://user:secret@example.com/a/b", "https://example.com", "https://example.com/", "https://-oProxy/a",
            "ssh://-oProxyCommand=x/a", "git@-oProxyCommand=x:a", "git@host:-a", "git@host::a", "ftp://example.com/a", "https://example.com/a/../b",
            "https://example.com/a?b", "owner", "owner/name/extra", "a@b", "-owner/name",
        ] {
            assert!(Remote::parse(location).is_err(), "{location:?} should be refused");
        }
    }

    #[test]
    fn ids_are_stable_short_and_default_only_for_the_default() {
        let default = Remote::parse(DEFAULT_CATALOG_LOCATION).unwrap();
        assert_eq!(source_id(&default, None), "default");
        assert_eq!(source_id(&Remote::parse("https://github.com/Monteseu/thingmaker-teams").unwrap(), None), "default");
        let branched = source_id(&default, Some("next"));
        assert_ne!(branched, "default");
        assert!(valid_source_id(&branched));
        let other = Remote::parse("owner/name").unwrap();
        assert_eq!(source_id(&other, None), source_id(&Remote::parse("OWNER/name.git").unwrap(), None));
        assert_ne!(source_id(&other, None), source_id(&other, Some("main")));
        assert!(!valid_source_id("../x"));
        assert!(!valid_source_id("ABCDEF123456"));
    }

    #[test]
    fn branches_are_checked() {
        assert_eq!(parse_branch(None).unwrap(), None);
        assert_eq!(parse_branch(Some("  ")).unwrap(), None);
        assert_eq!(parse_branch(Some("release/2.0")).unwrap().as_deref(), Some("release/2.0"));
        for bad in ["-b", "a b", "a..b", "a/", ".x", "x.lock", "a:b", "a~1", "a\nb"] {
            assert!(parse_branch(Some(bad)).is_err(), "{bad:?} should be refused");
        }
    }
}
