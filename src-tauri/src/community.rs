//! The template library: its index and thumbnails, read from GitHub through whichever mirror
//! answers and kept in the app's data folder so the list works offline. A template downloaded
//! from it is kept with the user's own.

use base64::Engine;
use disc_core::holo::community::{self, Index, Template};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Manager};

pub const REPOSITORY: &str = "POPCORNBOOM/Discratcher-templates";
/// Where the index and thumbnails are published; template files are read at their own commit.
const DIST: &str = "dist";
/// The first mirror that answered last time, tried first next time.
static PREFERRED: AtomicUsize = AtomicUsize::new(0);

fn mirrors(reference: &str, path: &str) -> [String; 2] {
    [
        format!("https://raw.githubusercontent.com/{REPOSITORY}/{reference}/{path}"),
        format!("https://cdn.jsdelivr.net/gh/{REPOSITORY}@{reference}/{path}"),
    ]
}

fn root(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?.join("community");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn client() -> Result<reqwest::Client, String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .user_agent(concat!("Discratcher/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())
}

/// `path` at `reference`, from the mirror that answered last, then the others.
async fn fetch(client: &reqwest::Client, reference: &str, path: &str) -> Result<Vec<u8>, String> {
    let urls = mirrors(reference, path);
    let first = PREFERRED.load(Ordering::Relaxed) % urls.len();
    let mut last = String::new();
    for i in (0..urls.len()).map(|k| (first + k) % urls.len()) {
        let got = async {
            let r = client.get(&urls[i]).header("Accept-Language", "en").send().await.map_err(|e| e.to_string())?;
            if !r.status().is_success() {
                return Err(format!("HTTP {}", r.status().as_u16()));
            }
            r.bytes().await.map(|b| b.to_vec()).map_err(|e| e.to_string())
        }
        .await;
        match got {
            Ok(bytes) => {
                PREFERRED.store(i, Ordering::Relaxed);
                return Ok(bytes);
            }
            Err(e) => last = e,
        }
    }
    Err(format!("无法连接模板库：{last}"))
}

#[derive(serde::Serialize)]
pub struct Listing {
    templates: Vec<Template>,
    /// The copy kept from an earlier visit, because no mirror answered.
    offline: bool,
}

/// The commit `dist` is at now, from GitHub itself: a file read at a commit is never stale,
/// where the mirrors keep a branch's for minutes.
async fn dist_now(client: &reqwest::Client) -> Result<String, String> {
    let r = client
        .get(format!("https://api.github.com/repos/{REPOSITORY}/commits/{DIST}"))
        .header("Accept", "application/vnd.github.sha")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("HTTP {}", r.status().as_u16()));
    }
    let sha = r.text().await.map_err(|e| e.to_string())?;
    let sha = sha.trim();
    if sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()) { Ok(sha.into()) } else { Err("无法读取模板库版本".into()) }
}

/// The library's templates: fresh when a mirror answers, else as kept from last time. `latest`,
/// for a refresh asked for, reads them as they are this moment, past the mirrors' caches.
#[tauri::command]
pub async fn community_index(app: AppHandle, latest: Option<bool>) -> Result<Listing, String> {
    let kept = root(&app)?.join("index.json");
    let client = client()?;
    let at = match latest {
        Some(true) => dist_now(&client).await.unwrap_or_else(|_| DIST.into()),
        _ => DIST.into(),
    };
    let fresh = match fetch(&client, &at, "index.json").await {
        Ok(bytes) => Index::parse(&bytes).map(|i| (i, bytes)),
        Err(e) => Err(e),
    };
    match fresh {
        Ok((index, bytes)) => {
            let _ = std::fs::write(&kept, bytes);
            Ok(Listing { templates: index.templates, offline: false })
        }
        Err(e) => match std::fs::read(&kept).ok().and_then(|b| Index::parse(&b).ok()) {
            Some(index) => Ok(Listing { templates: index.templates, offline: true }),
            None => Err(e),
        },
    }
}

/// A template's thumbnail as a data URL, kept once fetched.
#[tauri::command]
pub async fn community_thumb(app: AppHandle, path: String) -> Result<String, String> {
    if !path.starts_with("thumbs/") || path.contains("..") || path.contains('\\') {
        return Err("缩略图路径无效".into());
    }
    let kept = root(&app)?.join(&path);
    let bytes = match std::fs::read(&kept) {
        Ok(b) => b,
        Err(_) => {
            let b = fetch(&client()?, DIST, &path).await?;
            if let Some(dir) = kept.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&kept, &b);
            b
        }
    };
    Ok(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

/// A template from the library, downloaded and checked into the templates folder beside the
/// user's own, where it is then used like them; an older version of it gives way. Returns the
/// name it is kept under there.
#[tauri::command]
pub async fn community_template_download(app: AppHandle, template: Template) -> Result<String, String> {
    let root = crate::templates_root(&app)?;
    let installed = community::installed_dir(&root, &template);
    if community::source_of(&installed).is_none() {
        let client = client()?;
        let mut files = std::collections::HashMap::new();
        let base = format!("templates/{}", template.id);
        for f in &template.files {
            files.insert(f.path.clone(), fetch(&client, &template.rev, &format!("{base}/{}", f.path)).await?);
        }
        let t = template.clone();
        let root = root.clone();
        crate::blocking(move || community::install(&root, &t, &mut |p| files.remove(p).ok_or_else(|| format!("模板文件缺失：{p}"))).map(|_| ())).await?;
    }
    installed.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or_else(|| "模板路径无效".into())
}

/// Write a submission package for `scene` in the app's cache, for the user to drop into the
/// submission form; `thumb` is a PNG data URL. Returns where it is.
#[tauri::command]
pub async fn community_export(app: AppHandle, scene: disc_core::holo::model3d::Scene, name: String, description: String, thumb: String) -> Result<String, String> {
    let png = thumb.split_once("base64,").map(|(_, b)| b).ok_or("缩略图无效")?;
    let png = base64::engine::general_purpose::STANDARD.decode(png).map_err(|e| e.to_string())?;
    let dir = app.path().app_cache_dir().map_err(|e| e.to_string())?.join("submissions");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file: String = name.trim().chars().map(|c| if r#"/\:*?"<>|"#.contains(c) || c.is_control() { '_' } else { c }).collect();
    let out = dir.join(format!("{}.zip", if file.is_empty() { "template".into() } else { file }));
    crate::blocking(move || {
        community::export(&scene, &name, &description, &png, env!("CARGO_PKG_VERSION"), &out)?;
        Ok(out.to_string_lossy().into_owned())
    })
    .await
}
