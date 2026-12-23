//! Install plans (with dependencies and conflict checks), applying them, and
//! update checks.

use crate::{ContentManager, InstalledItem, ModsError, Source};
use launcher_download::{Engine, Job, Progress};
use launcher_providers::modrinth::accepted_loaders;
use launcher_providers::{
    pick_version, ContentKind, DependencyKind, Project, ProjectVersion, Provider, Providers, VersionFile, VersionFilter,
};
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

/// The instance content is installed into.
#[derive(Clone, Debug)]
pub struct Target {
    pub game_version: String,
    /// `None` for vanilla.
    pub loader: Option<String>,
}

impl Target {
    pub fn filter(&self, kind: ContentKind) -> Result<VersionFilter, ModsError> {
        if kind == ContentKind::Modpack {
            return Err(ModsError::Invalid("A modpack installs as its own instance, not into an existing one.".into()));
        }
        let loaders = if kind.uses_loader() {
            let l = self
                .loader
                .as_deref()
                .ok_or_else(|| ModsError::Invalid("Mods need a mod loader: this is a vanilla instance.".into()))?;
            accepted_loaders(l)
        } else {
            vec![]
        };
        Ok(VersionFilter { game_version: Some(self.game_version.clone()), loaders })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct PlannedFile {
    pub kind: ContentKind,
    pub provider: Provider,
    pub project_id: String,
    pub title: String,
    pub icon_url: Option<String>,
    pub version: ProjectVersion,
    pub file: VersionFile,
    /// File of an older version of the same project, removed after install.
    pub replaces: Option<String>,
    /// `None` when the user asked for it; else the title that needs it.
    pub required_by: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Conflict {
    /// No version of a needed project fits this instance.
    Missing { title: String, required_by: Option<String> },
    /// Two projects declare each other incompatible.
    Incompatible { title: String, with: String },
    /// The author only allows downloads from the website.
    ManualDownload { title: String, filename: String, page_url: String, sha1: Option<String> },
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct InstallPlan {
    pub files: Vec<PlannedFile>,
    /// Titles that are already present and needed nothing.
    pub already_installed: Vec<String>,
    pub conflicts: Vec<Conflict>,
}

impl InstallPlan {
    /// Nothing beyond the one requested file, and nothing to warn about.
    pub fn is_simple(&self) -> bool {
        self.files.len() <= 1 && self.conflicts.is_empty()
    }
}

/// Work out what installing `project` (optionally a specific `version`)
/// means for an instance: the file itself, its required dependencies
/// (recursively), and anything that conflicts.
#[allow(clippy::too_many_arguments)]
pub async fn plan_install(
    providers: &Providers,
    installed: &[InstalledItem],
    target: &Target,
    provider: Provider,
    kind: ContentKind,
    project: &str,
    version: Option<&str>,
) -> Result<InstallPlan, ModsError> {
    let filter = target.filter(kind)?;
    let mut plan = InstallPlan::default();
    // project id → (file name, version id), per provider.
    let present: HashMap<(Provider, String), (String, String)> = installed
        .iter()
        .filter_map(|i| i.source.as_ref().map(|s| ((s.provider, s.project_id.clone()), (i.filename.clone(), s.version_id.clone()))))
        .collect();
    let installed_incompat: Vec<(String, String)> = installed
        .iter()
        .filter(|i| i.enabled)
        .filter_map(|i| i.source.as_ref().map(|s| (i, s)))
        .flat_map(|(i, s)| {
            s.dependencies
                .iter()
                .filter(|d| d.kind == DependencyKind::Incompatible)
                .filter_map(|d| d.project_id.clone().map(|p| (p, i.title.clone())))
                .collect::<Vec<_>>()
        })
        .collect();

    struct Want {
        project: Option<String>,
        version: Option<String>,
        required_by: Option<String>,
    }
    let mut queue = VecDeque::from([Want { project: Some(project.to_string()), version: version.map(str::to_string), required_by: None }]);
    let mut done: HashSet<String> = HashSet::new();
    let mut titles: HashMap<String, String> = HashMap::new();

    while let Some(want) = queue.pop_front() {
        let requested = want.required_by.is_none();
        // Resolve the version first when only a version id is known.
        let (project_id, chosen): (String, Option<ProjectVersion>) = match (&want.project, &want.version) {
            (Some(p), Some(v)) => (p.clone(), Some(providers.version(provider, p, v).await?)),
            (None, Some(v)) => {
                let pv = providers.version(provider, "", v).await?;
                (pv.project_id.clone(), Some(pv))
            }
            (Some(p), None) => (p.clone(), None),
            (None, None) => continue,
        };
        if !done.insert(project_id.clone()) {
            continue;
        }
        let info: Option<Project> = providers.project(provider, &project_id).await.ok();
        // Use the canonical id (a slug may have been given).
        let project_id = info.as_ref().map(|p| p.id.clone()).unwrap_or(project_id);
        done.insert(project_id.clone());
        let title = info.as_ref().map(|p| p.title.clone()).unwrap_or_else(|| project_id.clone());
        titles.insert(project_id.clone(), title.clone());
        let existing = present.get(&(provider, project_id.clone()));

        if !requested && existing.is_some() {
            plan.already_installed.push(title);
            continue;
        }
        let chosen = match chosen {
            Some(v) => Some(v),
            None => pick_version(&providers.versions(provider, &project_id, &filter).await?).cloned(),
        };
        let Some(v) = chosen else {
            plan.conflicts.push(Conflict::Missing { title, required_by: want.required_by });
            continue;
        };
        if existing.is_some_and(|(_, vid)| *vid == v.id) {
            plan.already_installed.push(title);
            continue;
        }
        let Some(file) = v.primary_file().cloned() else {
            plan.conflicts.push(Conflict::Missing { title, required_by: want.required_by });
            continue;
        };
        crate::check_filename(&file.filename)?;
        if file.url.is_none() {
            plan.conflicts.push(Conflict::ManualDownload {
                title: title.clone(),
                filename: file.filename.clone(),
                page_url: v.page_url.clone(),
                sha1: file.sha1.clone(),
            });
        }
        for (incompatible_with, by) in &installed_incompat {
            if *incompatible_with == project_id {
                plan.conflicts.push(Conflict::Incompatible { title: title.clone(), with: by.clone() });
            }
        }
        if kind.uses_loader() {
            for d in &v.dependencies {
                match d.kind {
                    DependencyKind::Required => queue.push_back(Want {
                        project: d.project_id.clone(),
                        version: d.version_id.clone(),
                        required_by: Some(title.clone()),
                    }),
                    DependencyKind::Incompatible => {
                        if let Some(p) = &d.project_id {
                            if let Some(i) = installed.iter().find(|i| i.enabled && i.source.as_ref().is_some_and(|s| s.project_id == *p)) {
                                plan.conflicts.push(Conflict::Incompatible { title: title.clone(), with: i.title.clone() });
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if file.url.is_some() {
            plan.files.push(PlannedFile {
                kind,
                provider,
                project_id: project_id.clone(),
                icon_url: info.as_ref().and_then(|p| p.icon_url.clone()),
                title,
                replaces: existing.map(|(f, _)| f.clone()),
                required_by: want.required_by,
                version: v,
                file,
            });
        }
    }
    // Incompatibilities inside the plan itself.
    let planned: HashSet<&String> = plan.files.iter().map(|f| &f.project_id).collect();
    for f in &plan.files {
        for d in &f.version.dependencies {
            if d.kind == DependencyKind::Incompatible {
                if let Some(p) = d.project_id.as_ref().filter(|p| planned.contains(p)) {
                    plan.conflicts.push(Conflict::Incompatible { title: f.title.clone(), with: titles.get(p).cloned().unwrap_or_else(|| p.clone()) });
                }
            }
        }
    }
    Ok(plan)
}

/// Download every planned file, then swap out replaced versions and record
/// sources. Nothing is removed unless all downloads succeeded.
pub async fn apply(plan: &InstallPlan, content: &ContentManager, engine: &Engine, progress: Arc<Progress>) -> Result<Vec<String>, ModsError> {
    let mut jobs = Vec::new();
    for f in &plan.files {
        let url = f.file.url.as_ref().expect("plans only hold downloadable files");
        let dest = content.folder(f.kind).join(&f.file.filename);
        // Same file name as the version being replaced: make sure the old
        // content can't pass for the new one.
        if f.replaces.as_deref() == Some(f.file.filename.as_str()) {
            let _ = std::fs::remove_file(&dest);
        }
        let mut job = Job::new(url, &dest);
        if let Some(sha1) = &f.file.sha1 {
            job = job.sha1(sha1);
        }
        if f.file.size > 0 {
            job = job.size(f.file.size);
        }
        jobs.push(job);
    }
    let report = engine.download_all(jobs, progress).await;
    if let Some((_, first)) = report.failed.first() {
        return Err(ModsError::Invalid(format!("{} download(s) failed; first: {first}", report.failed.len())));
    }
    let mut names = Vec::new();
    for f in &plan.files {
        if let Some(old) = f.replaces.as_deref().filter(|o| *o != f.file.filename) {
            content.remove(f.kind, old)?;
        }
        content.record(
            f.kind,
            &f.file.filename,
            Source {
                provider: f.provider,
                project_id: f.project_id.clone(),
                version_id: f.version.id.clone(),
                version_number: f.version.version_number.clone(),
                title: f.title.clone(),
                icon_url: f.icon_url.clone(),
                dependencies: f.version.dependencies.clone(),
            },
        )?;
        names.push(f.file.filename.clone());
    }
    Ok(names)
}

#[derive(Clone, Debug, Serialize)]
pub struct Update {
    pub kind: ContentKind,
    pub filename: String,
    pub title: String,
    pub provider: Provider,
    pub project_id: String,
    pub current: String,
    pub latest: ProjectVersion,
}

/// Newer versions for installed content. Files added by hand are looked up
/// on Modrinth by hash first; matches are remembered in `content.json`.
pub async fn check_updates(providers: &Providers, content: &ContentManager, items: &[InstalledItem], target: &Target) -> Result<Vec<Update>, ModsError> {
    // 1. Identify unknown files on Modrinth.
    let unknown: Vec<&InstalledItem> = items.iter().filter(|i| i.source.is_none()).collect();
    let mut sources: HashMap<String, Source> = HashMap::new(); // sha1 → source
    if !unknown.is_empty() {
        let found = providers.modrinth.versions_by_hash(&unknown.iter().map(|i| i.sha1.clone()).collect::<Vec<_>>()).await?;
        let ids: Vec<String> = found.values().map(|v| v.project_id.clone()).collect::<HashSet<_>>().into_iter().collect();
        let briefs: HashMap<String, (String, Option<String>)> = providers
            .modrinth
            .projects_brief(&ids)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|(id, t, icon)| (id, (t, icon)))
            .collect();
        let mut adopt = HashMap::new();
        for i in &unknown {
            if let Some(v) = found.get(&i.sha1) {
                let (title, icon_url) = briefs.get(&v.project_id).cloned().unwrap_or_else(|| (i.title.clone(), None));
                let src = Source {
                    provider: Provider::Modrinth,
                    project_id: v.project_id.clone(),
                    version_id: v.id.clone(),
                    version_number: v.version_number.clone(),
                    title,
                    icon_url,
                    dependencies: v.dependencies.clone(),
                };
                adopt.insert((i.kind, i.filename.clone()), src.clone());
                sources.insert(i.sha1.clone(), src);
            }
        }
        content.adopt(&adopt)?;
    }
    let source_of = |i: &InstalledItem| i.source.clone().or_else(|| sources.get(&i.sha1).cloned());

    let mut updates = Vec::new();
    // 2. Modrinth: one request per content kind.
    for kind in crate::KINDS {
        let Ok(filter) = target.filter(kind) else { continue };
        let mine: Vec<(&InstalledItem, Source)> = items
            .iter()
            .filter(|i| i.kind == kind)
            .filter_map(|i| source_of(i).filter(|s| s.provider == Provider::Modrinth).map(|s| (i, s)))
            .collect();
        if mine.is_empty() {
            continue;
        }
        let latest = providers.modrinth.latest_by_hash(&mine.iter().map(|(i, _)| i.sha1.clone()).collect::<Vec<_>>(), &filter).await?;
        for (i, s) in mine {
            if let Some(v) = latest.get(&i.sha1).filter(|v| v.id != s.version_id) {
                updates.push(Update {
                    kind,
                    filename: i.filename.clone(),
                    title: s.title.clone(),
                    provider: Provider::Modrinth,
                    project_id: s.project_id.clone(),
                    current: s.version_number.clone(),
                    latest: v.clone(),
                });
            }
        }
    }
    // 3. CurseForge: per project (needs a key).
    if providers.curseforge.has_key() {
        for i in items {
            let Some(s) = source_of(i).filter(|s| s.provider == Provider::CurseForge) else { continue };
            let Ok(filter) = target.filter(i.kind) else { continue };
            let list = providers.curseforge.versions(&s.project_id, &filter).await?;
            if let Some(v) = pick_version(&list).filter(|v| v.id != s.version_id && v.published > String::new()) {
                // Only newer files count as updates.
                let current_date = list.iter().find(|x| x.id == s.version_id).map(|x| x.published.clone()).unwrap_or_default();
                if v.published > current_date {
                    updates.push(Update {
                        kind: i.kind,
                        filename: i.filename.clone(),
                        title: s.title.clone(),
                        provider: Provider::CurseForge,
                        project_id: s.project_id.clone(),
                        current: s.version_number.clone(),
                        latest: v.clone(),
                    });
                }
            }
        }
    }
    Ok(updates)
}
