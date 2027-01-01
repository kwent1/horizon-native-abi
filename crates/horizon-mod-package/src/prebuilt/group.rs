//! Version 2 records for one author-combined exact-build client patch. Every member carries
//! the same bounded group record; the patch itself belongs only to the first resolved member.
use super::{
    Build, GROUP_RECORD_VERSION, Library, RECORD_VERSION, Role, SERVER_RECORD_VERSION, TARGETS,
    digest, library_file,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const MAX_MEMBERS: usize = 64;
const MAX_FUNCTIONS: usize = 4096;
const MAX_SUPPORT: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupInput {
    pub id: String,
    pub version: String,
    pub source_sha256: String,
    /// Hash of the published inputs remaining in a source-less package, including its manifest.
    pub retained_sha256: String,
    /// The resolved code dependencies, sorted by id, all earlier in this group.
    pub dependencies: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupPlan {
    pub horizon: String,
    pub target: String,
    pub rust: String,
    pub sdk_sha256: String,
    /// The launcher's actual code-link order, not ZIP order.
    pub members: Vec<GroupInput>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupMember {
    pub id: String,
    pub link: String,
    pub links: BTreeMap<String, String>,
    pub library: Library,
    pub support: Vec<Library>,
    /// Canonical function keys attributed by the patch compiler, not guessed from row kinds.
    pub bodies: Vec<String>,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub plan: GroupPlan,
    pub key: String,
    pub owner: String,
    pub members: Vec<GroupMember>,
    pub patch: Library,
    pub commitment: String,
}

fn sorted_unique(values: &[String], limit: usize, length: usize) -> bool {
    values.len() <= limit
        && values
            .iter()
            .all(|s| !s.is_empty() && s.len() <= length && !s.chars().any(char::is_control))
        && values.windows(2).all(|pair| pair[0] < pair[1])
}

fn hash_record(domain: &[u8], value: &impl Serialize) -> Result<String, String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    hash.update(domain);
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
    Ok(format!("{:x}", hash.finalize()))
}

impl GroupPlan {
    fn validate(&self) -> Result<(), String> {
        if !crate::manifest::revision(&self.horizon)
            || !TARGETS.contains(&self.target.as_str())
            || self.rust.is_empty()
            || self.rust.len() > 80
            || self
                .rust
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
            || !digest(&self.sdk_sha256)
            || !(2..=MAX_MEMBERS).contains(&self.members.len())
        {
            return Err("invalid author-combined client group build or member count".into());
        }
        let mut seen = BTreeSet::new();
        for member in &self.members {
            if !crate::manifest::valid_mod_id(&member.id)
                || member.version.len() > 128
                || semver::Version::parse(&member.version).is_err()
                || !digest(&member.source_sha256)
                || !digest(&member.retained_sha256)
                || !sorted_unique(&member.dependencies, MAX_MEMBERS, 64)
                || member
                    .dependencies
                    .iter()
                    .any(|dependency| !seen.contains(dependency.as_str()))
                || !seen.insert(member.id.as_str())
            {
                return Err(format!(
                    "invalid or unordered author-combined group member {:?}",
                    member.id
                ));
            }
        }
        Ok(())
    }

    /// Names the compile before its output bytes are known. The domain is client-only; server
    /// ready-made builds have their own format, not another interpretation of this one.
    pub fn key(&self) -> Result<String, String> {
        self.validate()?;
        hash_record(b"horizon-ready-client-group-plan-v2\0", self)
    }
}

impl Group {
    pub fn new(plan: GroupPlan, members: Vec<GroupMember>, patch: Library) -> Result<Self, String> {
        let key = plan.key()?;
        let owner = plan.members[0].id.clone();
        let mut group = Self {
            plan,
            key,
            owner,
            members,
            patch,
            commitment: String::new(),
        };
        group.commitment = group.committed()?;
        group.validate()?;
        Ok(group)
    }

    fn committed(&self) -> Result<String, String> {
        // Only output identity is here; the pre-output key never depends on output bytes.
        hash_record(
            b"horizon-ready-client-group-artifacts-v2\0",
            &(
                &self.plan,
                &self.key,
                &self.owner,
                &self.members,
                &self.patch,
            ),
        )
    }

    pub fn member(&self, id: &str) -> Option<(&GroupInput, &GroupMember)> {
        self.plan
            .members
            .iter()
            .zip(&self.members)
            .find(|(input, member)| input.id == id && member.id == id)
    }

    pub fn patch_name(&self) -> String {
        let name = format!("horizon_patch_group_{}", self.key);
        if self.plan.target.contains("-windows-") {
            format!("{name}.dll")
        } else if self.plan.target.ends_with("-darwin") {
            format!("lib{name}.dylib")
        } else {
            format!("lib{name}.so")
        }
    }

    pub fn changes(&self) -> (Vec<String>, Vec<String>) {
        let bodies: BTreeSet<_> = self
            .members
            .iter()
            .flat_map(|m| m.bodies.iter().cloned())
            .collect();
        let lines: BTreeSet<_> = self
            .members
            .iter()
            .flat_map(|m| m.lines.iter().cloned())
            .filter(|line| !bodies.contains(line))
            .collect();
        (bodies.into_iter().collect(), lines.into_iter().collect())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.key != self.plan.key()?
            || self.owner != self.plan.members[0].id
            || self.members.len() != self.plan.members.len()
        {
            return Err("author-combined group has another plan, owner or member count".into());
        }
        let patch_id = format!("horizon_patch_group_{}", self.key);
        let identity = |id: &str, version: &str| {
            format!("{} {id} {version} {}", self.plan.horizon, self.plan.rust)
        };
        if self.patch.file != self.patch_name()
            || self.patch.role != Role::Patch
            || self.patch.identity != identity(&patch_id, "0")
            || !digest(&self.patch.sha256)
        {
            return Err("author-combined group has an invalid patch identity".into());
        }
        let mut names = BTreeMap::new();
        names.insert(self.patch.file.to_ascii_lowercase(), &self.patch);
        let mut linked: BTreeMap<&str, &str> = BTreeMap::new();
        for (input, member) in self.plan.members.iter().zip(&self.members) {
            if member.id != input.id
                || !digest(&member.link)
                || member.link != member.library.sha256
                || member.links.len() != input.dependencies.len()
                || input.dependencies.iter().any(|dep| {
                    member.links.get(dep).map(String::as_str) != linked.get(dep.as_str()).copied()
                })
                || member.library.role != Role::Mod
                || member.library.identity != identity(&input.id, &input.version)
                || member.support.len() > MAX_SUPPORT
                || member
                    .support
                    .iter()
                    .any(|lib| lib.role != Role::Support || !lib.identity.is_empty())
                || !sorted_unique(&member.bodies, MAX_FUNCTIONS, 1024)
                || !sorted_unique(&member.lines, MAX_FUNCTIONS, 1024)
                || member
                    .lines
                    .iter()
                    .any(|line| member.bodies.binary_search(line).is_ok())
                || member
                    .support
                    .windows(2)
                    .any(|pair| pair[0].file >= pair[1].file)
            {
                return Err(format!(
                    "{}: invalid author-combined group member identity",
                    input.id
                ));
            }
            linked.insert(&member.id, &member.link);
            for library in std::iter::once(&member.library).chain(&member.support) {
                if !library_file(&library.file)
                    || !digest(&library.sha256)
                    || (library.role != Role::Mod
                        && (library.role != Role::Support || !library.identity.is_empty()))
                {
                    return Err(format!(
                        "{}: invalid group library {:?}",
                        input.id, library.file
                    ));
                }
                if let Some(other) = names.insert(library.file.to_ascii_lowercase(), library)
                    && (library.role != Role::Support || other != library)
                {
                    return Err(format!(
                        "{}: conflicting group library {:?}",
                        input.id, library.file
                    ));
                }
            }
        }
        if self.changes().0.is_empty() {
            return Err("author-combined group has no compiled body patch".into());
        }
        if self.commitment != self.committed()? {
            return Err("author-combined group artifact commitment differs".into());
        }
        Ok(())
    }
}

impl Build {
    /// Validate a member against the common commitment. The owner alone names the patch and
    /// its whole function union; other members still carry independent per-member attribution.
    pub fn validate_group(&self) -> Result<(), String> {
        let Some(group) = &self.group else {
            return if [RECORD_VERSION, SERVER_RECORD_VERSION].contains(&self.version) {
                Ok(())
            } else {
                Err("group record is missing".into())
            };
        };
        if self.version == SERVER_RECORD_VERSION || self.server.is_some() {
            return Err("dedicated-server group packages are not supported".into());
        }
        if self.version != GROUP_RECORD_VERSION {
            return Err(
                "standalone prebuilt format cannot contain an author-combined group".into(),
            );
        }
        group.validate()?;
        let (input, member) = group
            .member(&self.id)
            .ok_or("group does not contain its package's mod")?;
        if self.horizon != group.plan.horizon
            || self.target != group.plan.target
            || self.rust != group.plan.rust
            || self.sdk_sha256 != group.plan.sdk_sha256
            || self.mod_version != input.version
            || self.source_sha256 != input.source_sha256
            || self.link != member.link
            || self.links != member.links
        {
            return Err(format!(
                "{}: build differs from its author-combined group",
                self.id
            ));
        }
        let mut expected = vec![member.library.clone()];
        expected.extend(member.support.iter().cloned());
        let changes = if self.id == group.owner {
            expected.push(group.patch.clone());
            group.changes()
        } else {
            (Vec::new(), Vec::new())
        };
        let mut actual = self.libraries.clone();
        expected.sort_by(|a, b| a.file.cmp(&b.file));
        actual.sort_by(|a, b| a.file.cmp(&b.file));
        if actual != expected || self.patches != changes.0 || self.lines != changes.1 {
            return Err(format!(
                "{}: group library ownership or function union differs",
                self.id
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
