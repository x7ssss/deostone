use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::{LaunchError, Result};
use crate::pools::has_active_session_for_account;

const SKINS_DIR_NAME: &str = "skins";
const SKINS_INDEX_FILE: &str = "index.json";
const SKIN_PROFILE_CACHE_FILE: &str = "profile-cache.json";

const MC_PROFILE_URL: &str = "https://api.minecraftservices.com/minecraft/profile";
const MC_SKINS_URL: &str = "https://api.minecraftservices.com/minecraft/profile/skins";
const MC_CAPES_ACTIVE_URL: &str = "https://api.minecraftservices.com/minecraft/profile/capes/active";

/// Mojang's maximum allowed PNG file size for skin uploads (24 KiB).
pub const MAX_SKIN_FILE_BYTES: usize = 24_576;

/// Sentinel stored in `InstanceMetadata.cape_id` when the user explicitly chooses to hide their cape.
pub const CAPE_HIDDEN_SENTINEL: &str = "hidden";

/// Logical 2D preview canvas dimensions (before integer nearest-neighbor scaling).
pub const PREVIEW_LOGICAL_WIDTH: u32 = 16;
pub const PREVIEW_LOGICAL_HEIGHT: u32 = 32;

/// Minecraft player model arm variant (`classic` = 4px wide arms, `slim` = 3px wide arms).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkinVariant {
    #[default]
    Classic,
    Slim,
}

impl SkinVariant {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Slim => "slim",
        }
    }

    pub fn from_label(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("slim") {
            Self::Slim
        } else {
            Self::Classic
        }
    }
}

/// Entry persisted in `<data_dir>/skins/index.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkinEntry {
    pub id: String,
    pub name: String,
    pub sha256: String,
    pub variant: SkinVariant,
}

/// Lightweight local skin library index persisted at `<data_dir>/skins/index.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkinLibraryIndex {
    pub skins: Vec<SkinEntry>,
}

/// Validated skin PNG payload ready for storage or 2D preview compositing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedSkinPng {
    pub width: u32,
    pub height: u32,
    pub sha256: String,
    pub rgba: Vec<u8>,
}

/// Rendered nearest-neighbor 2D front-view pixel-art preview (`RGBA8`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkinPreviewRgba {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Owned Mojang cape metadata fetched from `GET /minecraft/profile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MojangCape {
    pub id: String,
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub state: String,
}

/// Desired cape state for a launch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "cape_id", rename_all = "snake_case")]
pub enum DesiredCapeState {
    Equip(String),
    Hidden,
}

/// Cached Mojang profile & last-applied skin/cape state for a single Microsoft account UUID.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountSkinProfileCache {
    pub account_uuid: String,
    pub capes: Vec<MojangCape>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_cape_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_skin_variant: Option<SkinVariant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_applied_skin_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_applied_skin_variant: Option<SkinVariant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_applied_cape_state: Option<DesiredCapeState>,
    pub fetched_at_unix: u64,
}

/// On-disk store of per-account Mojang profile caches (`<data_dir>/skins/profile-cache.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkinProfileCacheStore {
    pub accounts: BTreeMap<String, AccountSkinProfileCache>,
}

/// Action required to synchronize cape state with Mojang.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapeSyncAction {
    NoChange,
    Equip(String),
    Hide,
}

/// Computed delta between an instance's desired skin/cape and the cached account state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkinCapeDelta {
    pub upload_skin: bool,
    pub cape_action: CapeSyncAction,
}

impl SkinCapeDelta {
    pub fn is_noop(&self) -> bool {
        !self.upload_skin && self.cape_action == CapeSyncAction::NoChange
    }
}

/// Outcome of pre-launch skin & cape synchronization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkinSyncOutcome {
    /// Skipped silently (offline account, or instance has no skin/cape override).
    SkippedNotApplicable,
    /// Skipped because cached state already matches desired skin & cape (0 HTTP calls).
    SkippedUpToDate,
    /// Skipped with a non-blocking warning because another session for the same Microsoft
    /// account UUID is actively running.
    SkippedConcurrentSession(String),
    /// Uploaded changed skin and/or updated cape state.
    Synced {
        skin_uploaded: bool,
        cape_updated: bool,
    },
    /// Non-blocking warning (network offline, 429 rate-limited, missing local skin file, etc.).
    Warning(String),
}

pub fn skins_dir(data_root: &Path) -> PathBuf {
    data_root.join(SKINS_DIR_NAME)
}

pub fn skins_index_path(data_root: &Path) -> PathBuf {
    skins_dir(data_root).join(SKINS_INDEX_FILE)
}

pub fn skin_png_path(data_root: &Path, sha256: &str) -> PathBuf {
    skins_dir(data_root).join(format!("{}.png", sha256.trim().to_ascii_lowercase()))
}

pub fn skin_profile_cache_path(data_root: &Path) -> PathBuf {
    skins_dir(data_root).join(SKIN_PROFILE_CACHE_FILE)
}

pub fn normalize_account_uuid(uuid: &str) -> String {
    uuid.trim()
        .chars()
        .filter(|c| *c != '-')
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Strictly validates raw PNG bytes against Mojang's skin constraints:
/// - non-empty and `<= 24576` bytes
/// - valid PNG stream
/// - exact dimensions `64x64` or legacy `64x32`
pub fn validate_skin_png(bytes: &[u8]) -> Result<ValidatedSkinPng> {
    if bytes.is_empty() {
        return Err(LaunchError::Other("skin PNG file is empty".to_string()));
    }
    if bytes.len() > MAX_SKIN_FILE_BYTES {
        return Err(LaunchError::Other(format!(
            "skin PNG is too large ({} bytes); Mojang's maximum allowed size is {} bytes (24 KiB)",
            bytes.len(),
            MAX_SKIN_FILE_BYTES
        )));
    }

    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| LaunchError::Other(format!("invalid PNG image: {e}")))?;

    let info = reader.info();
    let width = info.width;
    let height = info.height;
    let valid_dims = (width == 64 && height == 64) || (width == 64 && height == 32);
    if !valid_dims {
        return Err(LaunchError::Other(format!(
            "skin PNG must be 64x64 or 64x32 pixels, got {width}x{height}"
        )));
    }

    let mut buf = vec![0u8; reader.output_buffer_size()];
    let frame = reader
        .next_frame(&mut buf)
        .map_err(|e| LaunchError::Other(format!("corrupt or truncated PNG image: {e}")))?;
    let raw = &buf[..frame.buffer_size()];

    let pixel_count = (width as usize) * (height as usize);
    let rgba = match frame.color_type {
        png::ColorType::Rgba => {
            if raw.len() < pixel_count * 4 {
                return Err(LaunchError::Other("incomplete RGBA PNG frame".to_string()));
            }
            raw[..pixel_count * 4].to_vec()
        }
        png::ColorType::Rgb => {
            if raw.len() < pixel_count * 3 {
                return Err(LaunchError::Other("incomplete RGB PNG frame".to_string()));
            }
            let mut out = Vec::with_capacity(pixel_count * 4);
            for chunk in raw[..pixel_count * 3].chunks_exact(3) {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            if raw.len() < pixel_count * 2 {
                return Err(LaunchError::Other(
                    "incomplete grayscale-alpha PNG frame".to_string(),
                ));
            }
            let mut out = Vec::with_capacity(pixel_count * 4);
            for chunk in raw[..pixel_count * 2].chunks_exact(2) {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            if raw.len() < pixel_count {
                return Err(LaunchError::Other(
                    "incomplete grayscale PNG frame".to_string(),
                ));
            }
            let mut out = Vec::with_capacity(pixel_count * 4);
            for &g in &raw[..pixel_count] {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        other => {
            return Err(LaunchError::Other(format!(
                "unsupported PNG color type: {other:?}"
            )));
        }
    };

    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let sha256 = format!("{:x}", hasher.finalize());

    Ok(ValidatedSkinPng {
        width,
        height,
        sha256,
        rgba,
    })
}

/// Loads `<data_root>/skins/index.json`, returning an empty index if missing or unreadable.
pub fn load_skin_index(data_root: &Path) -> SkinLibraryIndex {
    let path = skins_index_path(data_root);
    let Ok(bytes) = fs::read(path) else {
        return SkinLibraryIndex::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Atomically writes `<data_root>/skins/index.json`.
pub fn save_skin_index(data_root: &Path, index: &SkinLibraryIndex) -> Result<()> {
    let dir = skins_dir(data_root);
    fs::create_dir_all(&dir).map_err(|e| {
        LaunchError::io(format!("failed to create skins dir {}", dir.display()), e)
    })?;
    let path = skins_index_path(data_root);
    let json = serde_json::to_vec_pretty(index)
        .map_err(|e| LaunchError::json("failed to serialize skins index.json", e))?;
    let tmp = dir.join(format!("index.{}.json.part", Uuid::new_v4()));
    fs::write(&tmp, json).map_err(|e| {
        LaunchError::io(
            format!("failed to write temp skins index {}", tmp.display()),
            e,
        )
    })?;
    let _ = fs::remove_file(&path);
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        LaunchError::io(format!("failed to save skins index {}", path.display()), e)
    })
}

/// Imports a skin PNG from disk, validating dimensions & size before storing it under
/// `<data_root>/skins/<sha256>.png` and updating `<data_root>/skins/index.json`.
pub fn import_skin_png(
    data_root: &Path,
    source_path: &Path,
    name: Option<&str>,
    variant: SkinVariant,
) -> Result<SkinEntry> {
    let meta = fs::metadata(source_path).map_err(|e| {
        LaunchError::io(
            format!("failed to stat skin PNG {}", source_path.display()),
            e,
        )
    })?;
    if meta.len() as usize > MAX_SKIN_FILE_BYTES {
        return Err(LaunchError::Other(format!(
            "skin PNG is too large ({} bytes); Mojang's maximum allowed size is {} bytes (24 KiB)",
            meta.len(),
            MAX_SKIN_FILE_BYTES
        )));
    }
    let bytes = fs::read(source_path).map_err(|e| {
        LaunchError::io(
            format!("failed to read skin PNG {}", source_path.display()),
            e,
        )
    })?;
    let fallback_name = source_path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Imported Skin");
    let display_name = name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_name);
    import_skin_png_bytes(data_root, &bytes, display_name, variant)
}

/// Validates and stores raw skin PNG bytes in the local library.
pub fn import_skin_png_bytes(
    data_root: &Path,
    bytes: &[u8],
    name: &str,
    variant: SkinVariant,
) -> Result<SkinEntry> {
    let validated = validate_skin_png(bytes)?;
    let dir = skins_dir(data_root);
    fs::create_dir_all(&dir).map_err(|e| {
        LaunchError::io(format!("failed to create skins dir {}", dir.display()), e)
    })?;

    let blob_path = skin_png_path(data_root, &validated.sha256);
    if !blob_path.is_file() {
        let tmp = dir.join(format!("{}.{}.png.part", validated.sha256, Uuid::new_v4()));
        fs::write(&tmp, bytes).map_err(|e| {
            LaunchError::io(format!("failed to write skin PNG {}", tmp.display()), e)
        })?;
        if let Err(e) = fs::rename(&tmp, &blob_path) {
            let _ = fs::remove_file(&tmp);
            if !blob_path.is_file() {
                return Err(LaunchError::io(
                    format!("failed to store skin PNG {}", blob_path.display()),
                    e,
                ));
            }
        }
    }

    let clean_name = name.trim();
    let final_name = if clean_name.is_empty() {
        "Imported Skin".to_string()
    } else {
        clean_name.to_string()
    };

    let mut index = load_skin_index(data_root);
    if let Some(existing) = index
        .skins
        .iter_mut()
        .find(|s| s.sha256.eq_ignore_ascii_case(&validated.sha256))
    {
        existing.variant = variant;
        if !clean_name.is_empty() {
            existing.name = final_name;
        }
        let cloned = existing.clone();
        save_skin_index(data_root, &index)?;
        return Ok(cloned);
    }

    let base_id = format!("skin-{}", &validated.sha256[..12.min(validated.sha256.len())]);
    let mut id = base_id.clone();
    let mut suffix = 2u32;
    while index.skins.iter().any(|s| s.id == id) {
        id = format!("{base_id}-{suffix}");
        suffix += 1;
    }

    let entry = SkinEntry {
        id,
        name: final_name,
        sha256: validated.sha256,
        variant,
    };
    index.skins.push(entry.clone());
    save_skin_index(data_root, &index)?;
    Ok(entry)
}

/// Updates the `variant` (`classic` or `slim`) for a saved skin in `index.json`.
pub fn set_skin_variant(
    data_root: &Path,
    skin_id: &str,
    variant: SkinVariant,
) -> Result<SkinEntry> {
    let mut index = load_skin_index(data_root);
    let Some(entry) = index.skins.iter_mut().find(|s| s.id == skin_id) else {
        return Err(LaunchError::Other(format!(
            "skin '{skin_id}' not found in local skin library"
        )));
    };
    entry.variant = variant;
    let updated = entry.clone();
    save_skin_index(data_root, &index)?;
    Ok(updated)
}

/// Deletes a skin entry from `index.json` and removes its `<sha256>.png` blob if unreferenced.
pub fn delete_skin(data_root: &Path, skin_id: &str) -> Result<()> {
    let mut index = load_skin_index(data_root);
    let Some(pos) = index.skins.iter().position(|s| s.id == skin_id) else {
        return Ok(());
    };
    let removed = index.skins.remove(pos);
    let still_referenced = index
        .skins
        .iter()
        .any(|s| s.sha256.eq_ignore_ascii_case(&removed.sha256));
    save_skin_index(data_root, &index)?;
    if !still_referenced {
        let _ = fs::remove_file(skin_png_path(data_root, &removed.sha256));
    }
    Ok(())
}

/// Renders a crisp nearest-neighbor 2D front-view pixel-art preview (`16*scale x 32*scale` RGBA8)
/// directly from validated skin PNG bytes:
/// - Head + Hat overlay
/// - Torso + Jacket overlay (`64x64`)
/// - Left & Right Arms respecting `Classic` (4px wide) vs `Slim` (3px wide) + Sleeves (`64x64`)
/// - Left & Right Legs + Pants (`64x64`)
/// - Legacy `64x32` skins mirror the right arm/leg onto the left arm/leg.
pub fn render_skin_preview_2d_rgba(
    png_bytes: &[u8],
    variant: SkinVariant,
    scale: u32,
) -> Result<SkinPreviewRgba> {
    let skin = validate_skin_png(png_bytes)?;
    Ok(compose_skin_preview_2d_rgba(&skin, variant, scale))
}

/// Loads a saved skin from `<data_root>/skins/<sha256>.png` and renders its 2D preview.
pub fn render_saved_skin_preview_2d_rgba(
    data_root: &Path,
    entry: &SkinEntry,
    scale: u32,
) -> Result<SkinPreviewRgba> {
    let path = skin_png_path(data_root, &entry.sha256);
    let bytes = fs::read(&path).map_err(|e| {
        LaunchError::io(format!("failed to read skin PNG {}", path.display()), e)
    })?;
    render_skin_preview_2d_rgba(&bytes, entry.variant, scale)
}

/// Renders a neutral pixel-art placeholder silhouette (`16*scale x 32*scale`) when no custom
/// skin is selected (Account Default).
pub fn render_default_skin_placeholder_rgba(scale: u32) -> SkinPreviewRgba {
    let s = scale.max(1);
    let mut canvas = vec![0u8; (PREVIEW_LOGICAL_WIDTH * PREVIEW_LOGICAL_HEIGHT * 4) as usize];

    let fill_rect = |dst: &mut [u8], x0: u32, y0: u32, w: u32, h: u32, color: [u8; 4]| {
        for y in y0..(y0 + h) {
            for x in x0..(x0 + w) {
                let idx = ((y * PREVIEW_LOGICAL_WIDTH + x) * 4) as usize;
                dst[idx..idx + 4].copy_from_slice(&color);
            }
        }
    };

    // Subtle Steve-proportioned neutral silhouette matching Deostone's dark theme
    fill_rect(&mut canvas, 4, 0, 8, 8, [68, 68, 76, 255]); // Head
    fill_rect(&mut canvas, 5, 3, 2, 1, [161, 161, 170, 255]); // Left eye
    fill_rect(&mut canvas, 9, 3, 2, 1, [161, 161, 170, 255]); // Right eye
    fill_rect(&mut canvas, 4, 8, 8, 12, [54, 54, 62, 255]); // Torso
    fill_rect(&mut canvas, 0, 8, 4, 12, [46, 46, 54, 255]); // Right arm
    fill_rect(&mut canvas, 12, 8, 4, 12, [46, 46, 54, 255]); // Left arm
    fill_rect(&mut canvas, 4, 20, 4, 12, [38, 38, 45, 255]); // Right leg
    fill_rect(&mut canvas, 8, 20, 4, 12, [42, 42, 49, 255]); // Left leg

    upscale_nearest_rgba(&canvas, PREVIEW_LOGICAL_WIDTH, PREVIEW_LOGICAL_HEIGHT, s)
}

/// Pure compositor from an already-validated [`ValidatedSkinPng`] to nearest-neighbor RGBA8.
pub fn compose_skin_preview_2d_rgba(
    skin: &ValidatedSkinPng,
    variant: SkinVariant,
    scale: u32,
) -> SkinPreviewRgba {
    let s = scale.max(1);
    let is_modern = skin.height == 64;
    let mut canvas = vec![0u8; (PREVIEW_LOGICAL_WIDTH * PREVIEW_LOGICAL_HEIGHT * 4) as usize];

    // Head base (8x8) + Hat overlay (8x8)
    blit_region(skin, &mut canvas, 8, 8, 4, 0, 8, 8, false, false);
    blit_region(skin, &mut canvas, 40, 8, 4, 0, 8, 8, false, true);

    // Torso base (8x12) + Jacket overlay (modern 64x64)
    blit_region(skin, &mut canvas, 20, 20, 4, 8, 8, 12, false, false);
    if is_modern {
        blit_region(skin, &mut canvas, 20, 36, 4, 8, 8, 12, false, true);
    }

    // Arms (classic 4px wide at x=0 & x=12; slim 3px wide at x=1 & x=12)
    let (arm_w, right_arm_dst_x) = match variant {
        SkinVariant::Classic => (4, 0),
        SkinVariant::Slim => (3, 1),
    };
    // Right arm (viewer's left)
    blit_region(skin, &mut canvas, 44, 20, right_arm_dst_x, 8, arm_w, 12, false, false);
    if is_modern {
        blit_region(skin, &mut canvas, 44, 36, right_arm_dst_x, 8, arm_w, 12, false, true);
    }
    // Left arm (viewer's right)
    if is_modern {
        blit_region(skin, &mut canvas, 36, 52, 12, 8, arm_w, 12, false, false);
        blit_region(skin, &mut canvas, 52, 52, 12, 8, arm_w, 12, false, true);
    } else {
        blit_region(skin, &mut canvas, 44, 20, 12, 8, arm_w, 12, true, false);
    }

    // Right leg (viewer's left)
    blit_region(skin, &mut canvas, 4, 20, 4, 20, 4, 12, false, false);
    if is_modern {
        blit_region(skin, &mut canvas, 4, 36, 4, 20, 4, 12, false, true);
    }
    // Left leg (viewer's right)
    if is_modern {
        blit_region(skin, &mut canvas, 20, 52, 8, 20, 4, 12, false, false);
        blit_region(skin, &mut canvas, 4, 52, 8, 20, 4, 12, false, true);
    } else {
        blit_region(skin, &mut canvas, 4, 20, 8, 20, 4, 12, true, false);
    }

    upscale_nearest_rgba(&canvas, PREVIEW_LOGICAL_WIDTH, PREVIEW_LOGICAL_HEIGHT, s)
}

#[allow(clippy::too_many_arguments)]
fn blit_region(
    skin: &ValidatedSkinPng,
    dst: &mut [u8],
    src_x: u32,
    src_y: u32,
    dst_x: u32,
    dst_y: u32,
    w: u32,
    h: u32,
    flip_x: bool,
    overlay: bool,
) {
    for dy in 0..h {
        let sy = src_y + dy;
        if sy >= skin.height {
            continue;
        }
        let ty = dst_y + dy;
        if ty >= PREVIEW_LOGICAL_HEIGHT {
            continue;
        }
        for dx in 0..w {
            let sx = if flip_x { src_x + (w - 1 - dx) } else { src_x + dx };
            if sx >= skin.width {
                continue;
            }
            let tx = dst_x + dx;
            if tx >= PREVIEW_LOGICAL_WIDTH {
                continue;
            }
            let sidx = ((sy * skin.width + sx) * 4) as usize;
            let didx = ((ty * PREVIEW_LOGICAL_WIDTH + tx) * 4) as usize;
            let sr = skin.rgba[sidx];
            let sg = skin.rgba[sidx + 1];
            let sb = skin.rgba[sidx + 2];
            let sa = skin.rgba[sidx + 3];

            if !overlay {
                // Base body layers in Minecraft skins are always rendered opaque.
                dst[didx] = sr;
                dst[didx + 1] = sg;
                dst[didx + 2] = sb;
                dst[didx + 3] = 255;
            } else if sa == 255 {
                dst[didx] = sr;
                dst[didx + 1] = sg;
                dst[didx + 2] = sb;
                dst[didx + 3] = 255;
            } else if sa > 0 {
                // Porter-Duff source-over alpha blend for semi-transparent overlays.
                let a = sa as u32;
                let inv_a = 255 - a;
                let dr = dst[didx] as u32;
                let dg = dst[didx + 1] as u32;
                let db = dst[didx + 2] as u32;
                let da = dst[didx + 3] as u32;
                dst[didx] = ((sr as u32 * a + dr * inv_a) / 255) as u8;
                dst[didx + 1] = ((sg as u32 * a + dg * inv_a) / 255) as u8;
                dst[didx + 2] = ((sb as u32 * a + db * inv_a) / 255) as u8;
                dst[didx + 3] = (a + (da * inv_a) / 255).min(255) as u8;
            }
        }
    }
}

fn upscale_nearest_rgba(src: &[u8], src_w: u32, src_h: u32, scale: u32) -> SkinPreviewRgba {
    let dst_w = src_w * scale;
    let dst_h = src_h * scale;
    let mut out = vec![0u8; (dst_w * dst_h * 4) as usize];
    for sy in 0..src_h {
        for sx in 0..src_w {
            let sidx = ((sy * src_w + sx) * 4) as usize;
            let px = &src[sidx..sidx + 4];
            for oy in 0..scale {
                let dy = sy * scale + oy;
                for ox in 0..scale {
                    let dx = sx * scale + ox;
                    let didx = ((dy * dst_w + dx) * 4) as usize;
                    out[didx..didx + 4].copy_from_slice(px);
                }
            }
        }
    }
    SkinPreviewRgba {
        width: dst_w,
        height: dst_h,
        rgba: out,
    }
}

/// Loads `<data_root>/skins/profile-cache.json`.
pub fn load_skin_profile_cache(data_root: &Path) -> SkinProfileCacheStore {
    let path = skin_profile_cache_path(data_root);
    let Ok(bytes) = fs::read(path) else {
        return SkinProfileCacheStore::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Atomically writes `<data_root>/skins/profile-cache.json`.
pub fn save_skin_profile_cache(data_root: &Path, store: &SkinProfileCacheStore) -> Result<()> {
    let dir = skins_dir(data_root);
    fs::create_dir_all(&dir).map_err(|e| {
        LaunchError::io(format!("failed to create skins dir {}", dir.display()), e)
    })?;
    let path = skin_profile_cache_path(data_root);
    let json = serde_json::to_vec_pretty(store)
        .map_err(|e| LaunchError::json("failed to serialize skin profile-cache.json", e))?;
    let tmp = dir.join(format!("profile-cache.{}.json.part", Uuid::new_v4()));
    fs::write(&tmp, json).map_err(|e| {
        LaunchError::io(
            format!("failed to write temp skin profile cache {}", tmp.display()),
            e,
        )
    })?;
    let _ = fs::remove_file(&path);
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        LaunchError::io(
            format!("failed to save skin profile cache {}", path.display()),
            e,
        )
    })
}

/// Parses an instance's optional `cape_id` into a [`DesiredCapeState`]:
/// - `None` or empty -> `None` (keep account default, no cape API call)
/// - `Some("hidden")` -> `Some(DesiredCapeState::Hidden)`
/// - `Some("<uuid>")` -> `Some(DesiredCapeState::Equip("<uuid>"))`
pub fn parse_desired_cape(cape_id: Option<&str>) -> Option<DesiredCapeState> {
    let raw = cape_id?.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.eq_ignore_ascii_case(CAPE_HIDDEN_SENTINEL) {
        Some(DesiredCapeState::Hidden)
    } else {
        Some(DesiredCapeState::Equip(raw.to_string()))
    }
}

/// Computes the exact Mojang API delta needed for this launch.
/// Returns `upload_skin = false` and `cape_action = NoChange` whenever the cached
/// last-applied state already matches the desired skin/cape.
pub fn compute_skin_cape_delta(
    desired_skin: Option<(&str, SkinVariant)>,
    desired_cape: Option<&DesiredCapeState>,
    cached: Option<&AccountSkinProfileCache>,
) -> SkinCapeDelta {
    let upload_skin = match desired_skin {
        None => false,
        Some((sha256, variant)) => {
            let already_applied = cached.is_some_and(|c| {
                c.last_applied_skin_sha256
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(sha256))
                    && c.last_applied_skin_variant == Some(variant)
            });
            !already_applied
        }
    };

    let cape_action = match desired_cape {
        None => CapeSyncAction::NoChange,
        Some(DesiredCapeState::Hidden) => {
            let already_hidden = cached.is_some_and(|c| {
                if let Some(ref last) = c.last_applied_cape_state {
                    *last == DesiredCapeState::Hidden
                } else {
                    c.fetched_at_unix > 0 && c.active_cape_id.is_none()
                }
            });
            if already_hidden {
                CapeSyncAction::NoChange
            } else {
                CapeSyncAction::Hide
            }
        }
        Some(DesiredCapeState::Equip(target_id)) => {
            let already_equipped = cached.is_some_and(|c| {
                if let Some(DesiredCapeState::Equip(ref last_id)) = c.last_applied_cape_state {
                    last_id.eq_ignore_ascii_case(target_id)
                } else {
                    c.active_cape_id
                        .as_deref()
                        .is_some_and(|id| id.eq_ignore_ascii_case(target_id))
                }
            });
            if already_equipped {
                CapeSyncAction::NoChange
            } else {
                CapeSyncAction::Equip(target_id.clone())
            }
        }
    };

    SkinCapeDelta {
        upload_skin,
        cape_action,
    }
}

#[derive(Debug, Deserialize)]
struct MojangProfileApiResponse {
    #[serde(default)]
    skins: Vec<MojangSkinApiEntry>,
    #[serde(default)]
    capes: Vec<MojangCape>,
}

#[derive(Debug, Deserialize)]
struct MojangSkinApiEntry {
    #[serde(default)]
    state: String,
    #[serde(default)]
    variant: String,
}

fn skins_http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent("DeostoneLauncher/1.0")
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| LaunchError::Other(format!("failed to build skins HTTP client: {e}")))
}

/// Fetches the Microsoft account's Mojang profile (`GET /minecraft/profile`) to refresh
/// owned capes and active skin/cape state, updating `<data_root>/skins/profile-cache.json`.
pub async fn fetch_and_cache_mojang_profile(
    data_root: &Path,
    account_uuid: &str,
    mc_access_token: &str,
) -> Result<AccountSkinProfileCache> {
    let client = skins_http_client()?;
    let resp = client
        .get(MC_PROFILE_URL)
        .bearer_auth(mc_access_token)
        .send()
        .await
        .map_err(|e| LaunchError::Other(format!("failed to reach Mojang profile API: {e}")))?;

    let status = resp.status();
    if status.as_u16() == 429 {
        return Err(LaunchError::Other(
            "Mojang profile API rate-limited (HTTP 429)".to_string(),
        ));
    }
    if !status.is_success() {
        return Err(LaunchError::Other(format!(
            "Mojang profile API returned HTTP {}",
            status.as_u16()
        )));
    }

    let profile: MojangProfileApiResponse = resp
        .json()
        .await
        .map_err(|e| LaunchError::Other(format!("failed to parse Mojang profile JSON: {e}")))?;

    let norm_uuid = normalize_account_uuid(account_uuid);
    let active_cape_id = profile
        .capes
        .iter()
        .find(|c| c.state.eq_ignore_ascii_case("ACTIVE"))
        .map(|c| c.id.clone());
    let active_skin_variant = profile
        .skins
        .iter()
        .find(|s| s.state.eq_ignore_ascii_case("ACTIVE"))
        .map(|s| SkinVariant::from_label(&s.variant));

    let mut store = load_skin_profile_cache(data_root);
    let entry = store
        .accounts
        .entry(norm_uuid.clone())
        .or_insert_with(|| AccountSkinProfileCache {
            account_uuid: norm_uuid.clone(),
            ..Default::default()
        });
    entry.account_uuid = norm_uuid;
    entry.capes = profile.capes;
    entry.active_cape_id = active_cape_id;
    entry.active_skin_variant = active_skin_variant;
    entry.fetched_at_unix = unix_now_secs();
    let updated = entry.clone();
    let _ = save_skin_profile_cache(data_root, &store);
    Ok(updated)
}

/// Builds an RFC 7578 `multipart/form-data` payload for `POST /minecraft/profile/skins`
/// without pulling in extra HTTP multipart crate dependencies.
pub fn build_skin_upload_multipart_body(
    variant: SkinVariant,
    png_bytes: &[u8],
    boundary: &str,
) -> Vec<u8> {
    let mut body = Vec::with_capacity(png_bytes.len() + 256);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"variant\"\r\n\r\n{}\r\n",
            variant.as_str()
        )
        .as_bytes(),
    );
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"skin.png\"\r\nContent-Type: image/png\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(png_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

/// Pre-launch delta-only skin & cape synchronizer for Microsoft accounts.
///
/// Guarantees:
/// - Silently skips offline / non-MSA launches and instances with no skin/cape override.
/// - Checks `<data_root>/pool/.active-sessions` for sibling sessions under the same
///   account UUID; if one is running, skips upload with a non-blocking warning.
/// - Computes delta against `<data_root>/skins/profile-cache.json` and only sends HTTP
///   requests for fields that actually changed.
/// - Never fails a launch: network errors, timeouts, and HTTP `429` rate limits are
///   converted into [`SkinSyncOutcome::Warning`].
pub async fn sync_instance_skin_and_cape_pre_launch(
    data_root: &Path,
    is_microsoft_account: bool,
    account_uuid: &str,
    mc_access_token: &str,
    instance_skin_id: Option<&str>,
    instance_cape_id: Option<&str>,
) -> SkinSyncOutcome {
    if !is_microsoft_account || mc_access_token.trim().is_empty() || mc_access_token == "0" {
        return SkinSyncOutcome::SkippedNotApplicable;
    }

    let clean_skin_id = instance_skin_id.map(str::trim).filter(|s| !s.is_empty());
    let desired_cape = parse_desired_cape(instance_cape_id);
    if clean_skin_id.is_none() && desired_cape.is_none() {
        return SkinSyncOutcome::SkippedNotApplicable;
    }

    // Resolve desired local skin entry & PNG bytes before touching the network.
    let resolved_skin: Option<(SkinEntry, Vec<u8>)> = if let Some(sid) = clean_skin_id {
        let index = load_skin_index(data_root);
        let Some(entry) = index.skins.into_iter().find(|s| s.id == sid) else {
            return SkinSyncOutcome::Warning(format!(
                "Selected skin '{sid}' was not found in local skin library; launching without skin upload."
            ));
        };
        let path = skin_png_path(data_root, &entry.sha256);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                return SkinSyncOutcome::Warning(format!(
                    "Failed to read skin PNG {}: {e}; launching without skin upload.",
                    path.display()
                ));
            }
        };
        if let Err(e) = validate_skin_png(&bytes) {
            return SkinSyncOutcome::Warning(format!(
                "Local skin '{}' failed validation ({e}); launching without skin upload.",
                entry.name
            ));
        }
        Some((entry, bytes))
    } else {
        None
    };

    // Concurrent-session collision guard: never overwrite an active sibling session's skin/cape.
    if has_active_session_for_account(data_root, account_uuid) {
        return SkinSyncOutcome::SkippedConcurrentSession(
            "Another Deostone session is already running under this Microsoft account; skipping skin/cape upload to avoid overwriting the active session.".to_string(),
        );
    }

    let norm_uuid = normalize_account_uuid(account_uuid);
    let mut cache_store = load_skin_profile_cache(data_root);
    let cached = cache_store.accounts.get(&norm_uuid);
    let desired_skin_ref = resolved_skin
        .as_ref()
        .map(|(entry, _)| (entry.sha256.as_str(), entry.variant));
    let delta = compute_skin_cape_delta(desired_skin_ref, desired_cape.as_ref(), cached);

    if delta.is_noop() {
        return SkinSyncOutcome::SkippedUpToDate;
    }

    let client = match skins_http_client() {
        Ok(c) => c,
        Err(e) => {
            return SkinSyncOutcome::Warning(format!(
                "Could not initialize HTTP client for skin sync ({e}); continuing launch."
            ));
        }
    };

    let mut skin_uploaded = false;
    let mut cape_updated = false;
    let mut warnings: Vec<String> = Vec::new();

    if delta.upload_skin {
        if let Some((ref entry, ref png_bytes)) = resolved_skin {
            let boundary = format!("----DeostoneSkinBoundary{}", Uuid::new_v4().simple());
            let body = build_skin_upload_multipart_body(entry.variant, png_bytes, &boundary);
            match client
                .post(MC_SKINS_URL)
                .bearer_auth(mc_access_token)
                .header(
                    reqwest::header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(body)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    skin_uploaded = true;
                    let acc = cache_store
                        .accounts
                        .entry(norm_uuid.clone())
                        .or_insert_with(|| AccountSkinProfileCache {
                            account_uuid: norm_uuid.clone(),
                            ..Default::default()
                        });
                    acc.last_applied_skin_sha256 = Some(entry.sha256.clone());
                    acc.last_applied_skin_variant = Some(entry.variant);
                    acc.active_skin_variant = Some(entry.variant);
                }
                Ok(resp) if resp.status().as_u16() == 429 => {
                    warnings.push(
                        "Mojang skin upload rate-limited (HTTP 429); continuing launch.".to_string(),
                    );
                }
                Ok(resp) => {
                    warnings.push(format!(
                        "Mojang skin upload returned HTTP {}; continuing launch.",
                        resp.status().as_u16()
                    ));
                }
                Err(e) => {
                    warnings.push(format!(
                        "Mojang skin upload unreachable ({e}); continuing launch."
                    ));
                }
            }
        }
    }

    match delta.cape_action {
        CapeSyncAction::NoChange => {}
        CapeSyncAction::Equip(ref cape_id) => {
            let payload = serde_json::json!({ "capeId": cape_id });
            match client
                .put(MC_CAPES_ACTIVE_URL)
                .bearer_auth(mc_access_token)
                .json(&payload)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    cape_updated = true;
                    let acc = cache_store
                        .accounts
                        .entry(norm_uuid.clone())
                        .or_insert_with(|| AccountSkinProfileCache {
                            account_uuid: norm_uuid.clone(),
                            ..Default::default()
                        });
                    acc.active_cape_id = Some(cape_id.clone());
                    acc.last_applied_cape_state = Some(DesiredCapeState::Equip(cape_id.clone()));
                }
                Ok(resp) if resp.status().as_u16() == 429 => {
                    warnings.push(
                        "Mojang cape equip rate-limited (HTTP 429); continuing launch.".to_string(),
                    );
                }
                Ok(resp) => {
                    warnings.push(format!(
                        "Mojang cape equip returned HTTP {}; continuing launch.",
                        resp.status().as_u16()
                    ));
                }
                Err(e) => {
                    warnings.push(format!(
                        "Mojang cape equip unreachable ({e}); continuing launch."
                    ));
                }
            }
        }
        CapeSyncAction::Hide => {
            match client
                .delete(MC_CAPES_ACTIVE_URL)
                .bearer_auth(mc_access_token)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    cape_updated = true;
                    let acc = cache_store
                        .accounts
                        .entry(norm_uuid.clone())
                        .or_insert_with(|| AccountSkinProfileCache {
                            account_uuid: norm_uuid.clone(),
                            ..Default::default()
                        });
                    acc.active_cape_id = None;
                    acc.last_applied_cape_state = Some(DesiredCapeState::Hidden);
                }
                Ok(resp) if resp.status().as_u16() == 429 => {
                    warnings.push(
                        "Mojang cape hide rate-limited (HTTP 429); continuing launch.".to_string(),
                    );
                }
                Ok(resp) => {
                    warnings.push(format!(
                        "Mojang cape hide returned HTTP {}; continuing launch.",
                        resp.status().as_u16()
                    ));
                }
                Err(e) => {
                    warnings.push(format!(
                        "Mojang cape hide unreachable ({e}); continuing launch."
                    ));
                }
            }
        }
    }

    if skin_uploaded || cape_updated {
        let _ = save_skin_profile_cache(data_root, &cache_store);
    }

    if !warnings.is_empty() && !skin_uploaded && !cape_updated {
        SkinSyncOutcome::Warning(warnings.join(" | "))
    } else {
        SkinSyncOutcome::Synced {
            skin_uploaded,
            cape_updated,
        }
    }
}
