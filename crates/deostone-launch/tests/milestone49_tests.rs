use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

use deostone_launch::{
    AccountSkinProfileCache, CAPE_HIDDEN_SENTINEL, CapeSyncAction, DataLayout, DesiredCapeState,
    LaunchProfileKind, MAX_SKIN_FILE_BYTES, ModLoader, PoolSessionGuard, SkinSyncOutcome,
    SkinVariant, build_skin_upload_multipart_body, compute_skin_cape_delta, create_instance,
    delete_skin, has_active_session_for_account, import_skin_png_bytes, load_instance,
    load_skin_index, normalize_account_uuid, parse_desired_cape, render_skin_preview_2d_rgba,
    save_instance_metadata, save_skin_profile_cache, set_skin_variant, skin_png_path,
    sync_instance_skin_and_cape_pre_launch, validate_skin_png, SkinProfileCacheStore,
};
use uuid::Uuid;

fn temp_test_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("deostone-m49-{prefix}-{}", Uuid::new_v4()));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(Cursor::new(&mut out), width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("write PNG header");
        writer.write_image_data(rgba).expect("write PNG data");
    }
    out
}

fn set_pixel(rgba: &mut [u8], width: u32, x: u32, y: u32, color: [u8; 4]) {
    let idx = ((y * width + x) * 4) as usize;
    rgba[idx..idx + 4].copy_from_slice(&color);
}

fn get_pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
}

fn make_patterned_skin_png(height: u32) -> Vec<u8> {
    let width = 64u32;
    let mut rgba = vec![0u8; (width * height * 4) as usize];

    // Head base (8,8..16,16) = blue
    for y in 8..16 {
        for x in 8..16 {
            set_pixel(&mut rgba, width, x, y, [10, 40, 200, 255]);
        }
    }
    // Hat overlay top row (40,8..48,9) = opaque red
    for x in 40..48 {
        set_pixel(&mut rgba, width, x, 8, [220, 20, 20, 255]);
    }
    // Torso base (20,20..28,32) = green
    for y in 20..32 {
        for x in 20..28 {
            set_pixel(&mut rgba, width, x, y, [30, 180, 60, 255]);
        }
    }
    // Right arm base (44,20..48,32) = orange
    for y in 20..32 {
        for x in 44..48 {
            set_pixel(&mut rgba, width, x, y, [240, 140, 20, 255]);
        }
    }
    // Right leg base (4,20..8,32) = purple
    for y in 20..32 {
        for x in 4..8 {
            set_pixel(&mut rgba, width, x, y, [120, 40, 190, 255]);
        }
    }

    if height == 64 {
        // Left arm base (36,52..40,64) = cyan
        for y in 52..64 {
            for x in 36..40 {
                set_pixel(&mut rgba, width, x, y, [20, 210, 220, 255]);
            }
        }
        // Left leg base (20,52..24,64) = yellow
        for y in 52..64 {
            for x in 20..24 {
                set_pixel(&mut rgba, width, x, y, [230, 220, 30, 255]);
            }
        }
    }

    encode_rgba_png(width, height, &rgba)
}

#[test]
fn skin_png_validation_accepts_64x64_and_64x32_and_rejects_invalid_and_oversized() {
    let png_64 = make_patterned_skin_png(64);
    let ok_64 = validate_skin_png(&png_64).expect("64x64 PNG must be accepted");
    assert_eq!((ok_64.width, ok_64.height), (64, 64));
    assert_eq!(ok_64.sha256.len(), 64);

    let png_32 = make_patterned_skin_png(32);
    let ok_32 = validate_skin_png(&png_32).expect("legacy 64x32 PNG must be accepted");
    assert_eq!((ok_32.width, ok_32.height), (64, 32));

    // Reject wrong dimensions (128x128)
    let bad_dims = encode_rgba_png(128, 128, &vec![255u8; 128 * 128 * 4]);
    let err_dims = validate_skin_png(&bad_dims).expect_err("128x128 must be rejected");
    assert!(
        err_dims.to_string().contains("64x64 or 64x32"),
        "unexpected error: {err_dims}"
    );

    // Reject oversized (> 24576 bytes)
    let mut oversized = png_64.clone();
    oversized.resize(MAX_SKIN_FILE_BYTES + 1, 0);
    let err_size = validate_skin_png(&oversized).expect_err("oversized PNG must be rejected");
    assert!(
        err_size.to_string().contains("24576"),
        "unexpected error: {err_size}"
    );

    // Reject non-PNG garbage
    let err_corrupt = validate_skin_png(b"not-a-png-at-all").expect_err("garbage must fail");
    assert!(err_corrupt.to_string().contains("invalid PNG"));

    // Import + index persistence + variant update + delete cleanup
    let root = temp_test_dir("library");
    let imported =
        import_skin_png_bytes(&root, &png_64, "PvP Knight", SkinVariant::Classic).unwrap();
    assert_eq!(imported.name, "PvP Knight");
    assert_eq!(imported.variant, SkinVariant::Classic);
    assert!(skin_png_path(&root, &imported.sha256).is_file());

    let updated = set_skin_variant(&root, &imported.id, SkinVariant::Slim).unwrap();
    assert_eq!(updated.variant, SkinVariant::Slim);
    assert_eq!(load_skin_index(&root).skins.len(), 1);

    delete_skin(&root, &imported.id).unwrap();
    assert!(load_skin_index(&root).skins.is_empty());
    assert!(!skin_png_path(&root, &imported.sha256).exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn skin_preview_2d_compositing_distinguishes_classic_vs_slim_and_hat_overlay() {
    let png_64 = make_patterned_skin_png(64);

    // Classic (4px wide arms at x=0..4 and x=12..16)
    let classic = render_skin_preview_2d_rgba(&png_64, SkinVariant::Classic, 1).unwrap();
    assert_eq!((classic.width, classic.height), (16, 32));
    // Hat overlay row y=0 on head x=4..12 must be red
    assert_eq!(get_pixel(&classic.rgba, 16, 4, 0), [220, 20, 20, 255]);
    // Uncovered head row y=1 must be blue
    assert_eq!(get_pixel(&classic.rgba, 16, 4, 1), [10, 40, 200, 255]);
    // Classic outer arm columns x=0 (right arm, orange) and x=15 (left arm, cyan) are opaque
    assert_eq!(get_pixel(&classic.rgba, 16, 0, 10), [240, 140, 20, 255]);
    assert_eq!(get_pixel(&classic.rgba, 16, 15, 10), [20, 210, 220, 255]);

    // Slim (3px wide arms at x=1..4 and x=12..15; x=0 and x=15 remain transparent!)
    let slim = render_skin_preview_2d_rgba(&png_64, SkinVariant::Slim, 1).unwrap();
    assert_eq!(get_pixel(&slim.rgba, 16, 0, 10)[3], 0);
    assert_eq!(get_pixel(&slim.rgba, 16, 15, 10)[3], 0);
    assert_eq!(get_pixel(&slim.rgba, 16, 1, 10), [240, 140, 20, 255]);
    assert_eq!(get_pixel(&slim.rgba, 16, 14, 10), [20, 210, 220, 255]);

    // Nearest-neighbor 4x upscale produces 64x128
    let scaled = render_skin_preview_2d_rgba(&png_64, SkinVariant::Classic, 4).unwrap();
    assert_eq!((scaled.width, scaled.height), (64, 128));
    assert_eq!(get_pixel(&scaled.rgba, 64, 0, 40), [240, 140, 20, 255]);

    // Legacy 64x32 mirrors right arm (orange) onto left arm (x=12..16)
    let png_32 = make_patterned_skin_png(32);
    let legacy = render_skin_preview_2d_rgba(&png_32, SkinVariant::Classic, 1).unwrap();
    assert_eq!(get_pixel(&legacy.rgba, 16, 12, 10), [240, 140, 20, 255]);
}

#[test]
fn delta_check_skips_unchanged_skin_and_cape_and_detects_changes() {
    let sha = "abcdef1234567890abcdef1234567890abcdef1234567890abcdef1234567890";
    let cape_uuid = "a1b2c3d4-0000-4000-8000-000000000001";

    // Cold cache -> both skin upload and cape equip needed
    let cold = compute_skin_cape_delta(
        Some((sha, SkinVariant::Classic)),
        Some(&DesiredCapeState::Equip(cape_uuid.to_string())),
        None,
    );
    assert!(cold.upload_skin);
    assert_eq!(cold.cape_action, CapeSyncAction::Equip(cape_uuid.to_string()));
    assert!(!cold.is_noop());

    // Matching cache -> strict no-op (0 Mojang API calls)
    let cached = AccountSkinProfileCache {
        account_uuid: "11111111222233334444555555555555".to_string(),
        capes: Vec::new(),
        active_cape_id: Some(cape_uuid.to_string()),
        active_skin_variant: Some(SkinVariant::Classic),
        last_applied_skin_sha256: Some(sha.to_string()),
        last_applied_skin_variant: Some(SkinVariant::Classic),
        last_applied_cape_state: Some(DesiredCapeState::Equip(cape_uuid.to_string())),
        fetched_at_unix: 1_700_000_000,
    };
    let unchanged = compute_skin_cape_delta(
        Some((sha, SkinVariant::Classic)),
        Some(&DesiredCapeState::Equip(cape_uuid.to_string())),
        Some(&cached),
    );
    assert!(unchanged.is_noop());

    // Variant change only -> upload skin, skip cape
    let variant_changed = compute_skin_cape_delta(
        Some((sha, SkinVariant::Slim)),
        Some(&DesiredCapeState::Equip(cape_uuid.to_string())),
        Some(&cached),
    );
    assert!(variant_changed.upload_skin);
    assert_eq!(variant_changed.cape_action, CapeSyncAction::NoChange);

    // Cape hide only -> skip skin, hide cape
    let cape_hidden = compute_skin_cape_delta(
        Some((sha, SkinVariant::Classic)),
        parse_desired_cape(Some(CAPE_HIDDEN_SENTINEL)).as_ref(),
        Some(&cached),
    );
    assert!(!cape_hidden.upload_skin);
    assert_eq!(cape_hidden.cape_action, CapeSyncAction::Hide);

    // Multipart body sanity check
    let mp = build_skin_upload_multipart_body(SkinVariant::Slim, b"PNGDATA", "BOUND");
    let mp_str = String::from_utf8_lossy(&mp);
    assert!(mp_str.contains("name=\"variant\"\r\n\r\nslim"));
    assert!(mp_str.contains("filename=\"skin.png\""));
}

#[test]
fn pre_launch_sync_skips_up_to_date_and_concurrent_sibling_session() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("build tokio runtime");
    rt.block_on(async {
        let root = temp_test_dir("sync");
        let png_64 = make_patterned_skin_png(64);
        let entry = import_skin_png_bytes(&root, &png_64, "Runner", SkinVariant::Slim).unwrap();
        let account_uuid = "11111111-2222-3333-4444-555555555555";
        let cape_uuid = "c0ffee00-0000-4000-8000-000000000002";

        // 1. Offline account is skipped silently
        let offline = sync_instance_skin_and_cape_pre_launch(
            &root,
            false,
            account_uuid,
            "0",
            Some(&entry.id),
            Some(cape_uuid),
        )
        .await;
        assert_eq!(offline, SkinSyncOutcome::SkippedNotApplicable);

        // 2. Concurrent sibling session under the same Microsoft UUID skips upload with warning
        let guard = PoolSessionGuard::acquire_for_account(&root, Some(account_uuid))
            .expect("acquire sibling session lock");
        assert!(has_active_session_for_account(
            &root,
            "11111111222233334444555555555555"
        ));
        let concurrent = sync_instance_skin_and_cape_pre_launch(
            &root,
            true,
            account_uuid,
            "fake-msa-token",
            Some(&entry.id),
            Some(cape_uuid),
        )
        .await;
        assert!(
            matches!(concurrent, SkinSyncOutcome::SkippedConcurrentSession(_)),
            "expected SkippedConcurrentSession, got {concurrent:?}"
        );
        drop(guard);
        assert!(!has_active_session_for_account(&root, account_uuid));

        // 3. Cached matching state returns SkippedUpToDate without touching network
        let mut store = SkinProfileCacheStore::default();
        let norm = normalize_account_uuid(account_uuid);
        store.accounts.insert(
            norm.clone(),
            AccountSkinProfileCache {
                account_uuid: norm,
                capes: Vec::new(),
                active_cape_id: Some(cape_uuid.to_string()),
                active_skin_variant: Some(SkinVariant::Slim),
                last_applied_skin_sha256: Some(entry.sha256.clone()),
                last_applied_skin_variant: Some(SkinVariant::Slim),
                last_applied_cape_state: Some(DesiredCapeState::Equip(cape_uuid.to_string())),
                fetched_at_unix: 1_700_000_000,
            },
        );
        save_skin_profile_cache(&root, &store).unwrap();

        let up_to_date = sync_instance_skin_and_cape_pre_launch(
            &root,
            true,
            account_uuid,
            "fake-msa-token",
            Some(&entry.id),
            Some(cape_uuid),
        )
        .await;
        assert_eq!(up_to_date, SkinSyncOutcome::SkippedUpToDate);

        // 4. InstanceMetadata persists skin_id and cape_id round-trip
        let layout = DataLayout { root: root.clone() };
        let mut inst = create_instance(
            &layout,
            "Skin Test",
            "1.8.9",
            ModLoader::Ornithe,
            LaunchProfileKind::Performance,
        )
        .unwrap();
        inst.skin_id = Some(entry.id.clone());
        inst.cape_id = Some(CAPE_HIDDEN_SENTINEL.to_string());
        save_instance_metadata(&inst.instance_dir(&layout), &inst).unwrap();
        let reloaded = load_instance(&layout, &inst.id).unwrap();
        assert_eq!(reloaded.skin_id.as_deref(), Some(entry.id.as_str()));
        assert_eq!(reloaded.cape_id.as_deref(), Some(CAPE_HIDDEN_SENTINEL));

        let _ = fs::remove_dir_all(&root);
    });
}
