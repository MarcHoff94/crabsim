//! The ACP registry (spec issue 174, PR 3): the agents crabsim's chat offers, as the registry
//! lists them, and how each would be installed on a platform. A download is offered only with the
//! SHA-256 the registry gives for it, as the owner chose on 2026-11-30, then an npm package where
//! crabsim has a Node.js runtime to fetch for the platform; agents through `uvx` aren't offered.
//! Read leniently: an entry missing its id, name or version is left out, anything else unknown is
//! ignored.

use serde_json::Value;

/// Where the registry's latest list is.
pub const URL: &str = "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

/// The agent the picker suggests, first in its list: Claude's ACP adapter.
pub const SUGGESTED: &str = "claude-acp";

/// The registry's list.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Registry {
    pub agents: Vec<Listed>,
}

/// An agent as the registry lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub license: String,
    pub license_url: Option<String>,
    /// Its website, or else its repository.
    pub website: Option<String>,
    pub authors: Vec<String>,
    /// Its downloads, by the registry's name of a platform.
    downloads: Vec<(String, Value)>,
    npm: Option<Value>,
    uv: bool,
}

/// How an agent is installed on a platform.
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    Download(Download),
    Npm(Npm),
}

/// A download of an agent, checked by its SHA-256.
#[derive(Debug, Clone, PartialEq)]
pub struct Download {
    pub url: String,
    pub sha256: String,
    pub archive: Archive,
    /// The program to run, as a path inside what was unpacked, one part a step.
    pub program: Vec<String>,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// What a download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Archive {
    Zip,
    TarGz,
    TarBz2,
    /// The program itself.
    Program,
}

impl Archive {
    /// Told by how its address ends, as the registry's are.
    pub fn of(url: &str) -> Archive {
        let url = url.to_ascii_lowercase();
        if url.ends_with(".zip") {
            Archive::Zip
        } else if url.ends_with(".tar.gz") || url.ends_with(".tgz") {
            Archive::TarGz
        } else if url.ends_with(".tar.bz2") || url.ends_with(".tbz2") {
            Archive::TarBz2
        } else {
            Archive::Program
        }
    }
}

/// An npm package at the version the registry pins it at.
#[derive(Debug, Clone, PartialEq)]
pub struct Npm {
    pub package: String,
    pub version: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl Registry {
    /// Reads the registry's JSON.
    pub fn read(text: &str) -> Result<Registry, String> {
        let value: Value = serde_json::from_str(text).map_err(|error| format!("it isn't JSON ({error})"))?;
        let agents = value["agents"].as_array().ok_or("it lists no agents")?;
        Ok(Registry { agents: agents.iter().filter_map(Listed::read).collect() })
    }

    /// The suggested agent first, then the rest by name.
    pub fn in_order(&self) -> Vec<&Listed> {
        let mut agents: Vec<&Listed> = self.agents.iter().collect();
        agents.sort_by_key(|listed| (!listed.suggested(), listed.name.to_lowercase()));
        agents
    }

    pub fn get(&self, id: &str) -> Option<&Listed> {
        self.agents.iter().find(|listed| listed.id == id)
    }
}

impl Listed {
    fn read(value: &Value) -> Option<Listed> {
        let text = |key: &str| value[key].as_str().map(str::to_string);
        let distribution = &value["distribution"];
        Some(Listed {
            id: text("id")?,
            name: text("name")?,
            version: text("version")?,
            description: text("description").unwrap_or_default(),
            license: text("license").unwrap_or_default(),
            license_url: text("license_url"),
            website: text("website").or_else(|| text("repository")),
            authors: words(&value["authors"]),
            downloads: distribution["binary"].as_object().map(|downloads| downloads.iter().map(|(platform, download)| (platform.clone(), download.clone())).collect()).unwrap_or_default(),
            npm: distribution.get("npx").filter(|npm| npm.is_object()).cloned(),
            uv: distribution.get("uvx").is_some(),
        })
    }

    /// Whether this is the agent the picker suggests.
    pub fn suggested(&self) -> bool {
        self.id == SUGGESTED
    }

    /// How it is installed on `platform`, named as the registry names platforms, or why it can't
    /// be: a download checked by its SHA-256 first, then its npm package where crabsim has a
    /// Node.js runtime for the platform.
    pub fn route(&self, platform: Option<&str>) -> Result<Route, String> {
        let Some(platform) = platform else { return Err("crabsim doesn't know this platform's name in the registry, so it has no download for this platform".to_string()) };
        let download = self.downloads.iter().find(|(named, _)| named == platform).map(|(_, download)| download);
        let unchecked = download.is_some_and(|download| download["sha256"].as_str().is_none_or(str::is_empty));
        if let Some(download) = download.filter(|_| !unchecked).and_then(read_download) {
            return Ok(Route::Download(download));
        }
        if let Some(npm) = &self.npm {
            let spec = npm["package"].as_str().unwrap_or_default();
            let Some((package, version)) = spec.rsplit_once('@').filter(|(package, version)| !package.is_empty() && !version.is_empty()) else {
                return Err(format!("Its npm package, {spec}, has no version for crabsim to pin it at."));
            };
            if crate::install::node_for(platform).is_none() {
                return Err(format!("It runs on Node.js, which crabsim has no build of to fetch for {platform}."));
            }
            return Ok(Route::Npm(Npm { package: package.to_string(), version: version.to_string(), args: words(&npm["args"]), env: pairs(&npm["env"]) }));
        }
        if unchecked {
            return Err(format!("The registry gives no checksum for its download for {platform}, so crabsim can't check what it downloads."));
        }
        if self.uv {
            return Err("It runs through uv, Python's package runner, which crabsim doesn't install.".to_string());
        }
        Err(format!("It has no download for {platform}."))
    }
}

fn read_download(value: &Value) -> Option<Download> {
    let url = value["archive"].as_str()?.to_string();
    let command = value["cmd"].as_str()?;
    let program: Vec<String> = command.split(['/', '\\']).filter(|part| !part.is_empty() && *part != ".").map(str::to_string).collect();
    if program.is_empty() || program.iter().any(|part| part == "..") {
        return None;
    }
    Some(Download { archive: Archive::of(&url), url, sha256: value["sha256"].as_str()?.to_ascii_lowercase(), program, args: words(&value["args"]), env: pairs(&value["env"]) })
}

fn words(value: &Value) -> Vec<String> {
    value.as_array().map(|words| words.iter().filter_map(|word| word.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn pairs(value: &Value) -> Vec<(String, String)> {
    value.as_object().map(|pairs| pairs.iter().filter_map(|(key, value)| value.as_str().map(|value| (key.clone(), value.to_string()))).collect()).unwrap_or_default()
}

/// This platform as the registry names it, such as `windows-x86_64`, if it names it.
pub fn platform() -> Option<&'static str> {
    let musl = cfg!(target_env = "musl");
    Some(match (std::env::consts::OS, std::env::consts::ARCH, musl) {
        ("windows", "x86_64", _) => "windows-x86_64",
        ("windows", "aarch64", _) => "windows-aarch64",
        ("macos", "x86_64", _) => "darwin-x86_64",
        ("macos", "aarch64", _) => "darwin-aarch64",
        ("linux", "x86_64", false) => "linux-x86_64",
        ("linux", "aarch64", false) => "linux-aarch64",
        ("linux", "x86_64", true) => "linux-x86_64-musl",
        ("linux", "aarch64", true) => "linux-aarch64-musl",
        _ => return None,
    })
}
