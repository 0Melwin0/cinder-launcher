//! Minecraft: Bedrock Edition. Microsoft Store installs, updates and licenses
//! it; Cinder finds it and starts it.

use serde::Serialize;
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

type Res<T> = Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edition {
    Release,
    Preview,
}

#[derive(Serialize)]
pub struct Installed {
    edition: Edition,
    version: String,
}

#[tauri::command]
pub async fn bedrock_installed() -> Res<Vec<Installed>> {
    tokio::task::spawn_blocking(|| {
        [Edition::Release, Edition::Preview].into_iter().filter_map(|edition| store::version(edition).map(|version| Installed { edition, version })).collect()
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn bedrock_launch(edition: Edition) -> Res<()> {
    tokio::task::spawn_blocking(move || store::launch(edition)).await.map_err(|e| e.to_string())?
}

/// Start Bedrock and connect to a server on this computer. The game only
/// follows such a link while it starts, and ignores it once it's open.
#[tauri::command]
pub async fn bedrock_join(app: AppHandle, port: u16) -> Res<()> {
    let open = tokio::task::spawn_blocking(|| {
        let mut sys = sysinfo::System::new();
        sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        sys.processes().values().any(|p| p.name().eq_ignore_ascii_case("Minecraft.Windows.exe"))
    })
    .await
    .map_err(|e| e.to_string())?;
    if open {
        return Err(format!("Minecraft Bedrock is already open. Close it and try again, or add the server in the game: address localhost, port {port}."));
    }
    app.opener().open_url(format!("minecraft://connect/?serverUrl=127.0.0.1&serverPort={port}"), None::<&str>).map_err(|e| e.to_string())
}

/// 1.26.7101.0 is what players know as 26.71; 1.21.12004.0 as 1.21.120.
#[cfg_attr(not(windows), allow(dead_code))]
fn name_of(major: u16, minor: u16, build: u16) -> String {
    if major == 1 && minor >= 26 {
        format!("{minor}.{}", build / 100)
    } else {
        format!("{major}.{minor}.{}", build / 100)
    }
}

#[cfg(windows)]
mod store {
    use super::{name_of, Edition, Res};
    use windows::core::{Result, HSTRING};
    use windows::ApplicationModel::Package;
    use windows::Management::Deployment::PackageManager;

    fn find(edition: Edition) -> Result<Option<Package>> {
        let family = match edition {
            Edition::Release => "Microsoft.MinecraftUWP_8wekyb3d8bbwe",
            Edition::Preview => "Microsoft.MinecraftWindowsBeta_8wekyb3d8bbwe",
        };
        // An empty user means the current one.
        Ok(PackageManager::new()?.FindPackagesByUserSecurityIdPackageFamilyName(&HSTRING::new(), &HSTRING::from(family))?.into_iter().next())
    }

    pub fn version(edition: Edition) -> Option<String> {
        match find(edition).and_then(|p| p.map(|p| p.Id()?.Version()).transpose()) {
            Ok(v) => v.map(|v| name_of(v.Major, v.Minor, v.Build)),
            Err(e) => {
                tracing::info!(error = %e, "could not look for Bedrock");
                None
            }
        }
    }

    pub fn launch(edition: Edition) -> Res<()> {
        let go = || -> Result<Option<bool>> {
            let Some(p) = find(edition)? else { return Ok(None) };
            let entry = p.GetAppListEntriesAsync()?.join()?.GetAt(0)?;
            entry.LaunchAsync()?.join().map(Some)
        };
        match go() {
            Ok(Some(true)) => Ok(()),
            Ok(Some(false)) => Err("Windows didn't start Minecraft Bedrock. Try it from the Start menu; it may need an update or a repair.".into()),
            Ok(None) => Err("Minecraft Bedrock isn't installed.".into()),
            Err(e) => Err(format!("Minecraft Bedrock couldn't be started: {}", e.message())),
        }
    }
}

#[cfg(not(windows))]
mod store {
    use super::{Edition, Res};
    pub fn version(_: Edition) -> Option<String> {
        None
    }
    pub fn launch(_: Edition) -> Res<()> {
        Err("Minecraft Bedrock only runs on Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_names() {
        assert_eq!(super::name_of(1, 26, 7101), "26.71");
        assert_eq!(super::name_of(1, 21, 12004), "1.21.120");
    }
}
