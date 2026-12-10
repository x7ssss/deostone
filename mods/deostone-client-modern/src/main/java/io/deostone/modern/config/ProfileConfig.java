package io.deostone.modern.config;

import com.google.gson.Gson;
import com.google.gson.GsonBuilder;
import com.mojang.blaze3d.platform.InputConstants;
import net.fabricmc.loader.api.FabricLoader;

import java.io.IOException;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.AtomicMoveNotSupportedException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * Atomic JSON profile persistence under config/deostone/profiles/<id>.json
 * with <id>_backup.json fallback and range-clamped sanitization.
 */
public final class ProfileConfig {
    private static final Gson GSON = new GsonBuilder().setPrettyPrinting().create();

    public String profileId = "default";
    public String theme = "Crimson";
    public boolean cleanView = false;
    public Map<String, ModuleState> modules = new LinkedHashMap<>();

    public static final class ModuleState {
        public boolean enabled = true;
        public boolean favorite = false;
        public int hudX = 8;
        public int hudY = 8;
        public boolean toggleSneak = false;
        public double zoomFactor = 0.28;
        public boolean smoothZoom = true;

        // Custom Crosshair
        public String crosshairShape = "Cross";
        public int crosshairGap = 2;
        public int crosshairThickness = 1;
        public String crosshairColor = "White";

        // SnapLook
        public int snaplookKey = InputConstants.KEY_V;

        // Nick Hider
        public String nickAlias = "Deostone";

        // Shared HUD flags
        public boolean hideBackground = false;
        public boolean hideInF3 = true;

        // HUD Telemetry
        public boolean showFps = true;
        public boolean showPing = true;
        public boolean showCoords = true;
        public boolean showNetherCoords = false;
        public boolean showBiome = false;
        public boolean hideXyz = false;
        public boolean showFacing = false;

        // Chat QoL
        public boolean chatTimestamps = false;
        public String chatTimestampFormat = "24h";
        public boolean chatStackDuplicates = true;
        public boolean chatCtrlClickCopy = true;
        public boolean chatExtendedHistory = true;

        // Scrollable Tooltips
        public boolean tooltipPrioritizeTop = true;

        // Unfocused Limiter
        public int unfocusedFps = 30;
        public int minimizedFps = 10;
        public boolean muteWhenUnfocused = false;
        public int unfocusedVolume = 25;

        // Keystrokes
        public boolean keystrokesArrows = false;
        public boolean keystrokesShowSpace = true;
        public boolean keystrokesShowSneak = false;
        public boolean keystrokesShowMouse = true;
        public boolean keystrokesShowCps = true;
        public int keystrokesFadeMs = 75;
        public String keystrokesColorMode = "Theme Accent";

        // Armor Status
        public String armorLayout = "Stat-Dense";
        public String armorDurabilityFormat = "Percent";
        public String armorOrientation = "Vertical";
        public boolean armorHideUnbreakable = true;
        public boolean armorLowDurabilityAlert = true;

        // Potion Status
        public String potionDisplayMode = "Full";
        public boolean potionHideVanillaIcons = true;
        public boolean potionHideAmbient = false;
        public int potionBlinkThreshold = 10;
        public boolean potionReversedText = false;

        // Screen Clarity
        public boolean noPumpkinBlur = true;
        public boolean noVignette = false;

        // Time & Weather
        public String timePreset = "Server";
        public String weatherPreset = "Server";

        // PvP Visuals
        public boolean lowFire = true;
        public boolean reducedHurtCam = true;

        // Totem Counter
        public boolean totemPopAlert = true;

        public ModuleState() {}

        public ModuleState(boolean enabled, int hudX, int hudY) {
            this.enabled = enabled;
            this.hudX = hudX;
            this.hudY = hudY;
        }

        public void sanitize() {
            hudX = clampInt(hudX, 0, 8192);
            hudY = clampInt(hudY, 0, 8192);
            if (Double.isNaN(zoomFactor) || Double.isInfinite(zoomFactor)) {
                zoomFactor = 0.28;
            } else {
                zoomFactor = Math.max(0.05, Math.min(0.75, zoomFactor));
            }
            crosshairGap = clampInt(crosshairGap, 1, 6);
            crosshairThickness = clampInt(crosshairThickness, 1, 2);
            if (snaplookKey <= 0) {
                snaplookKey = InputConstants.KEY_V;
            }
            if (nickAlias == null || nickAlias.isBlank()) {
                nickAlias = "Deostone";
            }
            keystrokesFadeMs = clampInt(keystrokesFadeMs, 0, 300);
            potionBlinkThreshold = clampInt(potionBlinkThreshold, 0, 60);
            unfocusedFps = clampInt(unfocusedFps, 10, 60);
            minimizedFps = clampInt(minimizedFps, 5, 30);
            unfocusedVolume = clampInt(unfocusedVolume, 0, 100);

            crosshairShape = normalizeOrDefault(crosshairShape, "Cross", "Cross", "Dot", "Cross+Dot");
            crosshairColor = normalizeOrDefault(crosshairColor, "White", "White", "Red", "Cyan", "Green");
            chatTimestampFormat = normalizeOrDefault(chatTimestampFormat, "24h", "24h", "12h");
            keystrokesColorMode = normalizeOrDefault(
                    keystrokesColorMode,
                    "Theme Accent",
                    "Theme Accent", "White", "Static Chroma", "Wave Chroma"
            );
            armorLayout = normalizeOrDefault(armorLayout, "Stat-Dense", "Stat-Dense", "Vanilla Hotbar");
            armorDurabilityFormat = normalizeOrDefault(
                    armorDurabilityFormat,
                    "Percent",
                    "Bar Only", "Raw", "Percent", "Current / Max", "Bar + Percent"
            );
            armorOrientation = normalizeOrDefault(armorOrientation, "Vertical", "Vertical", "Horizontal");
            potionDisplayMode = normalizeOrDefault(potionDisplayMode, "Full", "Full", "Compact", "Duration Bars");
            timePreset = normalizeOrDefault(timePreset, "Server", "Server", "Day", "Noon", "Sunset", "Midnight");
            weatherPreset = normalizeOrDefault(weatherPreset, "Server", "Server", "Clear", "Rain");
        }
    }

    public ModuleState getOrCreate(String id, boolean defaultEnabled, int defaultX, int defaultY) {
        ModuleState state = modules.computeIfAbsent(id, k -> new ModuleState(defaultEnabled, defaultX, defaultY));
        state.sanitize();
        return state;
    }

    public static Path profilePath(String id) {
        String safe = safeId(id);
        return FabricLoader.getInstance()
                .getConfigDir()
                .resolve("deostone")
                .resolve("profiles")
                .resolve(safe + ".json");
    }

    public static Path backupPath(Path mainPath) {
        String name = mainPath.getFileName().toString();
        String stem = name.endsWith(".json") ? name.substring(0, name.length() - 5) : name;
        return mainPath.resolveSibling(stem + "_backup.json");
    }

    private static String safeId(String id) {
        return (id == null || id.isBlank()) ? "default" : id.replaceAll("[^a-zA-Z0-9._-]", "_");
    }

    public static ProfileConfig load(String id) {
        Path path = profilePath(id);
        Path backup = backupPath(path);
        Path legacyBak = Path.of(path + ".bak");

        ProfileConfig loaded = tryRead(path);
        if (loaded == null && Files.isRegularFile(backup)) {
            loaded = tryRead(backup);
        }
        if (loaded == null && Files.isRegularFile(legacyBak)) {
            loaded = tryRead(legacyBak);
        }
        if (loaded == null) {
            loaded = new ProfileConfig();
        }
        loaded.profileId = safeId(id);
        loaded.sanitize();
        return loaded;
    }

    public void sanitize() {
        if (theme == null || theme.isBlank()) {
            theme = "Crimson";
        }
        if (modules == null) {
            modules = new LinkedHashMap<>();
        } else {
            Iterator<Map.Entry<String, ModuleState>> it = modules.entrySet().iterator();
            while (it.hasNext()) {
                Map.Entry<String, ModuleState> entry = it.next();
                if (entry.getKey() == null || entry.getValue() == null) {
                    it.remove();
                } else {
                    entry.getValue().sanitize();
                }
            }
        }
    }

    private static ProfileConfig tryRead(Path path) {
        if (!Files.isRegularFile(path)) {
            return null;
        }
        try {
            String raw = Files.readString(path, StandardCharsets.UTF_8);
            if (raw == null || raw.isBlank()) {
                return null;
            }
            return GSON.fromJson(raw, ProfileConfig.class);
        } catch (Exception ignored) {
            return null;
        }
    }

    public void save() {
        sanitize();
        Path path = profilePath(profileId);
        Path backup = backupPath(path);
        Path tmp = Path.of(path + ".tmp");

        try {
            Files.createDirectories(path.getParent());
            byte[] jsonBytes = GSON.toJson(this).getBytes(StandardCharsets.UTF_8);
            try (OutputStream out = Files.newOutputStream(tmp)) {
                out.write(jsonBytes);
                out.flush();
            }
            if (Files.isRegularFile(path)) {
                Files.copy(path, backup, StandardCopyOption.REPLACE_EXISTING);
            }
            try {
                Files.move(tmp, path, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
            } catch (AtomicMoveNotSupportedException e) {
                Files.move(tmp, path, StandardCopyOption.REPLACE_EXISTING);
            }
        } catch (IOException ignored) {
            // Keep game responsive if config directory is temporarily read-only
        }
    }

    private static int clampInt(int value, int min, int max) {
        return Math.max(min, Math.min(max, value));
    }

    private static String normalizeOrDefault(String value, String fallback, String... allowed) {
        if (value != null) {
            for (String candidate : allowed) {
                if (candidate.equalsIgnoreCase(value)) {
                    return candidate;
                }
            }
        }
        return fallback;
    }
}
