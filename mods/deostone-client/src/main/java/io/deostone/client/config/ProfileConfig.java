package io.deostone.client.config;

public final class ProfileConfig {
    public String id = "default";

    // Performance & Visual modules
    public boolean mouseDelayFix = true;
    public boolean clearVisuals = true;
    public boolean clearVisualsLowFire = true;
    public boolean clearVisualsClearWater = true;
    public boolean clearVisualsReducedHurtCam = true;
    public boolean fullbright = true;
    public boolean oldAnimations = true;
    public boolean chatQol = true;
    public boolean particleControls = true;
    public boolean disableParticlePhysics = true;
    public String maxParticlesPreset = "1000";
    public boolean disableBlockBreakParticles = false;
    public boolean optimizedWorldSwap = true;
    public boolean fastReloads = true;
    public boolean entityDetailLimits = false;
    public boolean hideGroundedArrows = false;
    public boolean unstackedGroundItems = false;
    public int tileEntityMaxDistance = 64;

    // PvP / UHC modules
    public boolean toggleSprint = true;
    public boolean toggleSneak = false;
    public boolean snaplook = true;
    public boolean freelook = false;
    public boolean zoom = true;
    public boolean uhcItemScaler = false;
    public float uhcItemScale = 1.75f;

    // Hitboxes & Hit Color (default OFF)
    public boolean hitboxesAndTint = false;
    public String hitboxColor = "#FFFFFFAA";
    public boolean hideEyeLine = true;
    public String hitTintColor = "#C93B3B66";

    // Time & Weather Changer (default OFF)
    public boolean timeWeatherChanger = false;
    public String timePreset = "SERVER";
    public boolean disableWeather = true;

    // Vanilla HUD Cleanup (default ON)
    public boolean hudVanillaCleanup = true;
    public boolean hideScoreboardNumbers = true;
    public boolean cleanScoreboardBackground = true;
    public boolean showOwnNametagInF5 = true;
    public boolean tntCountdownEnabled = true;

    // HUD widgets
    public boolean hudTelemetry = true;
    public boolean telemetryShowFps = true;
    public boolean telemetryShowCps = true;
    public boolean telemetryShowPing = true;
    public boolean telemetryShowCoords = true;

    public boolean hudCombatStatus = true;
    public boolean combatShowArmor = true;
    public boolean combatShowPotions = true;

    public boolean hudUhcBorder = true;

    public boolean hudKeystrokes = false;
    public String keystrokesLabelMode = "AUTO";
    public boolean keystrokesShowMouse = true;
    public boolean keystrokesShowCps = true;
    public boolean keystrokesShowSpace = true;

    // Anchor-relative HUD coordinates (normalized 0.0..1.0)
    public float telemetryAnchorX = 0.01f;
    public float telemetryAnchorY = 0.015f;
    public float combatAnchorX = 0.01f;
    public float combatAnchorY = 0.85f;
    public float borderAnchorX = 0.50f;
    public float borderAnchorY = 0.02f;
    public float keystrokesAnchorX = 0.01f;
    public float keystrokesAnchorY = 0.14f;
}
