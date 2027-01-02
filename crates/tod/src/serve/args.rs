use std::ffi::OsString;
use std::net::Ipv4Addr;

use super::agent::{Agent, OnLaunch};
use super::projects::Project;

pub const USAGE: &str = "usage: tod serve --mode shadow [--bind ADDRESS] --port PORT --destination private --region REGION [--secret NAME]";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Shadow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    Private,
    Publish,
    Test,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region(String);

impl Region {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub struct Reference(String);

impl Reference {
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0
    }
}

/// ```compile_fail,E0616
/// use tod::serve::{args::Args, projects::Project};
/// fn configure(args: &mut Args, project: Project) {
///     args.projects.push(project);
/// }
/// ```
pub struct Args {
    bind: Ipv4Addr,
    port: u16,
    region: Region,
    secret: Option<Reference>,
    pub agent: Option<(Agent, OnLaunch)>,
    /// The id that `TOD_ROOT` names: `wire` serves the root that stands under it, and makes none.
    pub root: Option<tod_core::records::ScopeId>,
    #[cfg_attr(
        not(all(feature = "host-os", feature = "listener-https")),
        allow(dead_code, reason = "`wire` and `served` alone read the projects")
    )]
    pub(super) projects: Vec<Project>,
}

impl Args {
    #[must_use]
    pub const fn bind(&self) -> Ipv4Addr {
        self.bind
    }

    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }

    #[must_use]
    pub const fn region(&self) -> &Region {
        &self.region
    }

    #[must_use]
    pub const fn secret(&self) -> Option<&Reference> {
        self.secret.as_ref()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage;

impl std::fmt::Display for Usage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(USAGE)
    }
}

impl std::error::Error for Usage {}

#[must_use]
pub const fn admitted(mode: Mode, destination: Destination) -> bool {
    match (mode, destination) {
        (Mode::Shadow, Destination::Private) => true,
        (Mode::Shadow, Destination::Publish | Destination::Test) => false,
    }
}

#[derive(Default)]
struct Seen {
    mode: Option<Mode>,
    bind: Option<Ipv4Addr>,
    port: Option<u16>,
    destination: Option<Destination>,
    region: Option<Region>,
    secret: Option<Reference>,
}

pub fn parse(words: impl IntoIterator<Item = OsString>) -> Result<Args, Usage> {
    let mut seen = Seen::default();
    let mut words = words.into_iter();
    while let Some(option) = words.next() {
        let value = words.next().ok_or(Usage)?;
        let value = value.into_string().map_err(|_| Usage)?;
        let fresh = match option.to_str().ok_or(Usage)? {
            "--mode" => seen.mode.replace(mode(&value)?).is_none(),
            "--bind" => seen.bind.replace(bind(&value)?).is_none(),
            "--port" => seen.port.replace(port(&value)?).is_none(),
            "--destination" => seen.destination.replace(destination(&value)?).is_none(),
            "--region" => seen.region.replace(region(value)?).is_none(),
            "--secret" => seen.secret.replace(Reference(value)).is_none(),
            _ => false,
        };
        if !fresh {
            return Err(Usage);
        }
    }
    let (mode, destination) = (seen.mode.ok_or(Usage)?, seen.destination.ok_or(Usage)?);
    admitted(mode, destination).then_some(()).ok_or(Usage)?;
    Ok(Args {
        bind: seen.bind.unwrap_or(Ipv4Addr::LOCALHOST),
        port: seen.port.ok_or(Usage)?,
        region: seen.region.ok_or(Usage)?,
        secret: seen.secret,
        agent: None,
        root: None,
        projects: Vec::new(),
    })
}

fn mode(value: &str) -> Result<Mode, Usage> {
    match value {
        "shadow" => Ok(Mode::Shadow),
        _ => Err(Usage),
    }
}

fn destination(value: &str) -> Result<Destination, Usage> {
    match value {
        "private" => Ok(Destination::Private),
        "publish" => Ok(Destination::Publish),
        "test" => Ok(Destination::Test),
        _ => Err(Usage),
    }
}

fn bind(value: &str) -> Result<Ipv4Addr, Usage> {
    let address: Ipv4Addr = value.parse().map_err(|_| Usage)?;
    (address.is_loopback() || address.is_private())
        .then_some(address)
        .ok_or(Usage)
}

fn port(value: &str) -> Result<u16, Usage> {
    if !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Usage);
    }
    value.parse().map_err(|_| Usage)
}

fn region(value: String) -> Result<Region, Usage> {
    let form = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    let first = value.bytes().next().is_some_and(form);
    let rest = value.bytes().all(|byte| form(byte) || byte == b'-');
    (first && rest && value.len() <= 32)
        .then_some(Region(value))
        .ok_or(Usage)
}
