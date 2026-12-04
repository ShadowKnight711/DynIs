//! Goals (personal build): reads study plans (a .zip, a folder, or a .md
//! file) for the importer, and keeps the goals in `goals.json` in the app's
//! data folder (%APPDATA%\com.kevin.dynis). Parsing happens in the UI
//! (src/goals.ts); this module only does file access.

use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager};

/// One markdown file from a plan.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PlanFile {
    pub name: String,
    pub text: String,
}

const MAX_FILES: usize = 200;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

fn is_markdown(name: &str) -> bool {
    let lower = name.to_lowercase();
    (lower.ends_with(".md") || lower.ends_with(".markdown")) && !lower.contains("__macosx")
}

/// Markdown files inside a zip (any folder depth).
pub fn read_zip(path: &Path) -> Result<Vec<PlanFile>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("Couldn't open the zip: {e}"))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("That isn't a readable zip: {e}"))?;
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().to_string();
        if !entry.is_file() || !is_markdown(&name) || entry.size() > MAX_FILE_BYTES {
            continue;
        }
        let mut text = String::new();
        if entry.read_to_string(&mut text).is_ok() {
            out.push(PlanFile { name, text });
        }
        if out.len() >= MAX_FILES {
            break;
        }
    }
    Ok(out)
}

/// Markdown files in a folder and its subfolders (two levels).
pub fn read_folder(dir: &Path) -> Vec<PlanFile> {
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0)];
    while let Some((d, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() && depth < 2 {
                stack.push((p, depth + 1));
            } else if p.is_file() && is_markdown(&p.to_string_lossy()) {
                if std::fs::metadata(&p).map(|m| m.len()).unwrap_or(u64::MAX) > MAX_FILE_BYTES {
                    continue;
                }
                if let Ok(text) = std::fs::read_to_string(&p) {
                    out.push(PlanFile { name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), text });
                }
            }
            if out.len() >= MAX_FILES {
                return out;
            }
        }
    }
    out
}

/// The markdown files of a study plan: a .zip, a folder, or one .md file.
#[tauri::command]
pub fn goals_read_plans(path: String) -> Result<Vec<PlanFile>, String> {
    let p = PathBuf::from(&path);
    let files = if p.is_dir() {
        read_folder(&p)
    } else if path.to_lowercase().ends_with(".zip") {
        read_zip(&p)?
    } else if is_markdown(&path) {
        vec![PlanFile {
            name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            text: std::fs::read_to_string(&p).map_err(|e| e.to_string())?,
        }]
    } else {
        return Err("Choose a .zip, a folder, or a .md file.".into());
    };
    if files.is_empty() {
        return Err("No markdown (.md) study plans were found there.".into());
    }
    Ok(files)
}

fn goals_path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|d| d.join("goals.json"))
}

/// The saved goals (an empty object before the first import).
#[tauri::command]
pub fn goals_load(app: AppHandle) -> serde_json::Value {
    goals_path(&app)
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

/// Saves the goals and tells every window (`goals-changed`).
#[tauri::command]
pub fn goals_save(app: AppHandle, data: serde_json::Value) -> Result<(), String> {
    let path = goals_path(&app).ok_or("No app data folder.")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec(&data).map_err(|e| e.to_string())?;
    crate::utils::atomic_write_file(&path, &bytes)?;
    let _ = app.emit("goals-changed", &data);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reads_markdown_from_a_zip_and_a_folder() {
        let dir = std::env::temp_dir().join(format!("dynis-goals-{}", std::process::id()));
        let _ = std::fs::create_dir_all(dir.join("plans"));
        std::fs::write(dir.join("plans/DM_MATH_F213_Plan.md"), "# DM\n| Time | What |").unwrap();
        std::fs::write(dir.join("plans/notes.txt"), "not a plan").unwrap();
        let folder = read_folder(&dir);
        assert_eq!(folder.len(), 1);
        assert_eq!(folder[0].name, "DM_MATH_F213_Plan.md");

        let zip_path = dir.join("plans.zip");
        let mut zw = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("Plans/M3_MATH_F211_Plan.md", opts).unwrap();
        zw.write_all(b"# M3").unwrap();
        zw.start_file("__MACOSX/Plans/._M3_MATH_F211_Plan.md", opts).unwrap();
        zw.write_all(b"junk").unwrap();
        zw.start_file("Plans/readme.txt", opts).unwrap();
        zw.write_all(b"x").unwrap();
        zw.finish().unwrap();
        let zipped = read_zip(&zip_path).unwrap();
        assert_eq!(zipped, vec![PlanFile { name: "Plans/M3_MATH_F211_Plan.md".into(), text: "# M3".into() }]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}


/// Layout measurements from the island (sizes only, no content), written to
/// diagnostics.log so overflow can be checked in the real running app.
#[tauri::command]
pub fn ui_layout_log(detail: String) {
    let clean: String = detail
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || " .,:=-_/[]()".contains(*c))
        .take(600)
        .collect();
    crate::diagnostics::record("layout", &clean);
}