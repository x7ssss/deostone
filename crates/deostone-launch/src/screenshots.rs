use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::downloader::DataLayout;
use crate::error::{LaunchError, Result};

/// Metadata for a single PNG screenshot in an instance's `screenshots/` directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenshotEntry {
    pub filename: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub modified_unix_secs: u64,
    pub timestamp_display: String,
}

/// Lists PNG screenshots for `instance_id`, sorted newest-first.
pub fn list_screenshots(instance_id: &str) -> Result<Vec<ScreenshotEntry>> {
    let layout = DataLayout::resolve(None)?;
    let screenshots_dir = layout.instance_dir(instance_id).join("screenshots");
    list_screenshots_in_dir(&screenshots_dir)
}

/// Lists PNG screenshots inside `screenshots_dir`, sorted newest-first.
pub fn list_screenshots_in_dir(screenshots_dir: &Path) -> Result<Vec<ScreenshotEntry>> {
    if !screenshots_dir.is_dir() {
        return Ok(Vec::new());
    }

    let entries = fs::read_dir(screenshots_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to read screenshots dir {}", screenshots_dir.display()),
            e,
        )
    })?;

    let mut items: Vec<(u128, ScreenshotEntry)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_png = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"));
        if !is_png {
            continue;
        }

        let Some(filename) = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(ToOwned::to_owned)
        else {
            continue;
        };

        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        let size_bytes = meta.len();
        let modified_dur = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .unwrap_or_default();
        let modified_unix_secs = modified_dur.as_secs();
        let modified_nanos = modified_dur.as_nanos();
        let timestamp_display = format_unix_timestamp_utc(modified_unix_secs);

        items.push((
            modified_nanos,
            ScreenshotEntry {
                filename,
                path,
                size_bytes,
                modified_unix_secs,
                timestamp_display,
            },
        ));
    }

    items.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.filename.cmp(&a.1.filename))
    });

    Ok(items.into_iter().map(|(_, entry)| entry).collect())
}

/// Decodes a PNG file and copies its RGBA image data to the OS clipboard.
pub fn copy_png_to_clipboard(path: &Path) -> std::result::Result<(), String> {
    let file = File::open(path).map_err(|e| format!("open failed: {e}"))?;
    let mut decoder = png::Decoder::new(file);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("png header failed: {e}"))?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("png decode failed: {e}"))?;
    let bytes = &buf[..info.buffer_size()];

    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => bytes
            .chunks_exact(3)
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => bytes
            .chunks_exact(2)
            .flat_map(|c| [c[0], c[0], c[0], c[1]])
            .collect(),
        png::ColorType::Grayscale => bytes
            .iter()
            .flat_map(|&g| [g, g, g, 255])
            .collect(),
        png::ColorType::Indexed => {
            return Err("unexpected indexed color after EXPAND".to_string());
        }
    };

    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("clipboard init failed: {e}"))?;
    clipboard
        .set_image(arboard::ImageData {
            width: info.width as usize,
            height: info.height as usize,
            bytes: std::borrow::Cow::Owned(rgba),
        })
        .map_err(|e| format!("clipboard set_image failed: {e}"))?;
    Ok(())
}

/// Copies a PNG screenshot at `path` into the OS clipboard.
pub fn copy_screenshot_to_clipboard(path: &Path) -> Result<()> {
    copy_png_to_clipboard(path).map_err(LaunchError::Other)
}

/// Renames a screenshot file in-place within its parent directory, preserving `.png`.
pub fn rename_screenshot(path: &Path, new_name: &str) -> Result<PathBuf> {
    if !path.is_file() {
        return Err(LaunchError::Other(format!(
            "screenshot not found: {}",
            path.display()
        )));
    }
    let trimmed = new_name.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return Err(LaunchError::Other(
            "invalid screenshot filename".to_string(),
        ));
    }

    let final_name = if trimmed.to_ascii_lowercase().ends_with(".png") {
        trimmed.to_string()
    } else {
        format!("{trimmed}.png")
    };

    let parent = path
        .parent()
        .ok_or_else(|| LaunchError::Other("screenshot has no parent directory".to_string()))?;
    let dest = parent.join(&final_name);
    if dest == path {
        return Ok(dest);
    }
    if dest.exists() {
        return Err(LaunchError::Other(format!(
            "a screenshot named '{final_name}' already exists"
        )));
    }

    fs::rename(path, &dest).map_err(|e| {
        LaunchError::io(
            format!(
                "failed to rename screenshot {} to {}",
                path.display(),
                dest.display()
            ),
            e,
        )
    })?;
    Ok(dest)
}

/// Deletes a screenshot file at `path`.
pub fn delete_screenshot(path: &Path) -> Result<()> {
    if !path.is_file() {
        return Err(LaunchError::Other(format!(
            "screenshot not found: {}",
            path.display()
        )));
    }
    fs::remove_file(path).map_err(|e| {
        LaunchError::io(
            format!("failed to delete screenshot {}", path.display()),
            e,
        )
    })
}

/// Formats a Unix timestamp in seconds as `YYYY-MM-DD HH:MM UTC`.
fn format_unix_timestamp_utc(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;

    // Howard Hinnant's civil_from_days algorithm (proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };

    format!("{year:04}-{m:02}-{d:02} {hour:02}:{minute:02} UTC")
}
