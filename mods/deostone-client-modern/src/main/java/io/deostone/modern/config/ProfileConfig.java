package io.deostone.modern.config;

import com.google.gson.Gson;
import com.google.gson.GsonBuilder;
import com.mojang.blaze3d.platform.InputConstants;
import net.fabricmc.loader.api.FabricLoader;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.AtomicMoveNotSupportedException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * Atomic JSON profile persistence under config/deostone/profiles/<id>.json with rolling .bak backups.
 */
public final class ProfileConfig {
    private static final Gson GSON = new GsonBuilder().setPrettyPrinting().create();

    public String profileId = "default";
    public String theme = "Crimson";
    public boolean cleanView = false;
    public Map<String, ModuleState> modules = new LinkedHashMap<>();

    public static final class ModuleState {
        public boolean enabled = true;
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

        // HUD Telemetry
        public boolean showFps = true;
        public boolean showPing = true;
        public boolean showCoords = true;
        public boolean showFacing = false;
        public boolean hideBackground = false;

        // Keystrokes
        public boolean keystrokesArrows = false;
        public boolean keystrokesShowSpace = true;
        public boolean keystrokesShowSneak = false;
        public boolean keystrokesShowMouse = true;
        public boolean keystrokesShowCps = true;
        public int keystrokesFadeMs = 75;
        public String keystrokesColorMode = "Theme Accent";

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
    }

    public ModuleState getOrCreate(String id, boolean defaultEnabled, int defaultX, int defaultY) {
        return modules.computeIfAbsent(id, k -> new ModuleState(defaultEnabled, defaultX, defaultY));
    }

    public static Path profilePath(String id) {
        String safe = (id == null || id.isBlank()) ? "default" : id.replaceAll("[^a-zA-Z0-9._-]", "_");
        return FabricLoader.getInstance()
                .getConfigDir()
                .resolve("deostone")
                .resolve("profiles")
                .resolve(safe + ".json");
    }

    public static ProfileConfig load(String id) {
        Path path = profilePath(id);
        Path bak = Path.of(path + ".bak");

        ProfileConfig loaded = tryRead(path);
        if (loaded == null && Files.isRegularFile(bak)) {
            loaded = tryRead(bak);
        }
        if (loaded == null) {
            loaded = new ProfileConfig();
        }
        loaded.profileId = (id == null || id.isBlank()) ? "default" : id;
        if (loaded.theme == null || loaded.theme.isBlank()) {
            loaded.theme = "Crimson";
        }
        if (loaded.modules == null) {
            loaded.modules = new LinkedHashMap<>();
        }
        return loaded;
    }

    private static ProfileConfig tryRead(Path path) {
        if (!Files.isRegularFile(path)) {
            return null;
        }
        try {
            String raw = Files.readString(path, StandardCharsets.UTF_8);
            return GSON.fromJson(raw, ProfileConfig.class);
        } catch (Exception ignored) {
            return null;
        }
    }

    public void save() {
        Path path = profilePath(profileId);
        Path bak = Path.of(path + ".bak");
        Path tmp = Path.of(path + ".tmp");

        try {
            Files.createDirectories(path.getParent());
            if (Files.isRegularFile(path)) {
                Files.copy(path, bak, StandardCopyOption.REPLACE_EXISTING);
            }
            Files.writeString(tmp, GSON.toJson(this), StandardCharsets.UTF_8);
            try {
                Files.move(tmp, path, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
            } catch (AtomicMoveNotSupportedException e) {
                Files.move(tmp, path, StandardCopyOption.REPLACE_EXISTING);
            }
        } catch (IOException ignored) {
            // Keep game responsive if config directory is temporarily read-only
        }
    }
}
