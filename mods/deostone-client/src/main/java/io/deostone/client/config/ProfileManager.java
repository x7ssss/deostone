package io.deostone.client.config;

import com.google.gson.Gson;
import com.google.gson.GsonBuilder;
import io.deostone.client.DeostoneClientMod;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.charset.StandardCharsets;
import java.nio.file.AtomicMoveNotSupportedException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.List;
import java.util.stream.Stream;

/**
 * Crash-safe atomic profile & global config store under {@code config/deostone/}.
 * Uses {@code .tmp} + {@code FileChannel#force(true)} + {@code .bak} rotation.
 */
public final class ProfileManager {
    private static final Gson GSON = new GsonBuilder().setPrettyPrinting().create();
    private static final String[] BUILTIN_PROFILES = {"default", "pvp", "uhc"};

    private final Path rootDir;
    private final Path profilesDir;
    private final Path globalFile;

    private GlobalConfig globalConfig;
    private ProfileConfig activeProfile;

    public ProfileManager(Path gameDir) {
        this.rootDir = gameDir.resolve("config").resolve("deostone");
        this.profilesDir = this.rootDir.resolve("profiles");
        this.globalFile = this.rootDir.resolve("global.json");
        this.globalConfig = new GlobalConfig();
        this.activeProfile = new ProfileConfig();
    }

    public void load() {
        try {
            Files.createDirectories(profilesDir);
        } catch (IOException ignored) {
        }

        seedBuiltInProfilesIfMissing();

        GlobalConfig loadedGlobal = readWithBackup(globalFile, GlobalConfig.class);
        if (loadedGlobal != null && loadedGlobal.activeProfileId != null && !loadedGlobal.activeProfileId.isBlank()) {
            this.globalConfig = loadedGlobal;
        } else {
            this.globalConfig = new GlobalConfig();
            saveGlobal();
        }

        loadProfile(this.globalConfig.activeProfileId);
    }

    public void loadProfile(String profileId) {
        String safeId = sanitizeId(profileId);
        Path profileFile = profilesDir.resolve(safeId + ".json");
        ProfileConfig loaded = readWithBackup(profileFile, ProfileConfig.class);
        if (loaded != null) {
            loaded.id = safeId;
            this.activeProfile = loaded;
        } else {
            ProfileConfig fresh = createSeededProfile(safeId);
            this.activeProfile = fresh;
            saveActiveProfile();
        }
        this.globalConfig.activeProfileId = safeId;
    }

    public List<String> availableProfileIds() {
        List<String> ids = new ArrayList<>();
        for (String builtin : BUILTIN_PROFILES) {
            ids.add(builtin);
        }
        try (Stream<Path> files = Files.list(profilesDir)) {
            files.filter(Files::isRegularFile)
                    .map(p -> p.getFileName().toString())
                    .filter(name -> name.endsWith(".json"))
                    .map(name -> sanitizeId(name.substring(0, name.length() - 5)))
                    .sorted()
                    .forEach(id -> {
                        if (!ids.contains(id)) {
                            ids.add(id);
                        }
                    });
        } catch (IOException ignored) {
        }
        return ids;
    }

    public String cycleNextProfile() {
        saveActiveProfile();
        List<String> ids = availableProfileIds();
        String current = sanitizeId(activeProfile.id);
        int idx = ids.indexOf(current);
        String next = (idx >= 0 && idx + 1 < ids.size()) ? ids.get(idx + 1) : ids.get(0);
        loadProfile(next);
        saveGlobal();
        DeostoneClientMod.compliance().reapplyIfConnected();
        DeostoneClientMod.zoom().reset();
        DeostoneClientMod.oldAnimations().reset();
        return next;
    }

    private void seedBuiltInProfilesIfMissing() {
        for (String id : BUILTIN_PROFILES) {
            Path target = profilesDir.resolve(id + ".json");
            if (!Files.exists(target)) {
                writeAtomicWithBackup(target, createSeededProfile(id));
            }
        }
    }

    private static ProfileConfig createSeededProfile(String id) {
        ProfileConfig cfg = new ProfileConfig();
        cfg.id = id;
        if ("pvp".equals(id)) {
            cfg.hudTelemetry = true;
            cfg.hudCombatStatus = true;
            cfg.oldAnimations = true;
            cfg.clearVisuals = true;
            cfg.clearVisualsLowFire = true;
            cfg.uhcItemScaler = false;
            cfg.hudUhcBorder = false;
        } else if ("uhc".equals(id)) {
            cfg.hudTelemetry = true;
            cfg.telemetryShowCoords = true;
            cfg.hudCombatStatus = true;
            cfg.hudUhcBorder = true;
            cfg.uhcItemScaler = true;
            cfg.fullbright = true;
        }
        return cfg;
    }

    public GlobalConfig global() {
        return globalConfig;
    }

    public ProfileConfig activeProfile() {
        return activeProfile;
    }

    public void saveGlobal() {
        writeAtomicWithBackup(globalFile, globalConfig);
    }

    public void saveActiveProfile() {
        String safeId = sanitizeId(activeProfile.id);
        activeProfile.id = safeId;
        writeAtomicWithBackup(profilesDir.resolve(safeId + ".json"), activeProfile);
    }

    private static String sanitizeId(String id) {
        if (id == null || id.isBlank()) {
            return "default";
        }
        StringBuilder sb = new StringBuilder(id.length());
        for (int i = 0; i < id.length(); i++) {
            char c = id.charAt(i);
            if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '_') {
                sb.append(c);
            }
        }
        return sb.length() == 0 ? "default" : sb.toString();
    }

    private <T> T readWithBackup(Path target, Class<T> clazz) {
        T primary = tryReadJson(target, clazz);
        if (primary != null) {
            return primary;
        }
        Path backup = target.resolveSibling(target.getFileName().toString() + ".bak");
        return tryReadJson(backup, clazz);
    }

    private static <T> T tryReadJson(Path path, Class<T> clazz) {
        if (!Files.isRegularFile(path)) {
            return null;
        }
        try {
            String raw = Files.readString(path, StandardCharsets.UTF_8);
            return GSON.fromJson(raw, clazz);
        } catch (Exception ignored) {
            return null;
        }
    }

    private static void writeAtomicWithBackup(Path target, Object value) {
        try {
            Path parent = target.getParent();
            if (parent != null) {
                Files.createDirectories(parent);
            }
            byte[] bytes = GSON.toJson(value).getBytes(StandardCharsets.UTF_8);
            Path tmp = target.resolveSibling(target.getFileName().toString() + ".tmp");
            Path bak = target.resolveSibling(target.getFileName().toString() + ".bak");

            try (FileChannel ch = FileChannel.open(tmp, StandardOpenOption.CREATE, StandardOpenOption.WRITE, StandardOpenOption.TRUNCATE_EXISTING)) {
                ByteBuffer buf = ByteBuffer.wrap(bytes);
                while (buf.hasRemaining()) {
                    ch.write(buf);
                }
                ch.force(true);
            }

            if (Files.exists(target)) {
                Files.copy(target, bak, StandardCopyOption.REPLACE_EXISTING);
            }

            try {
                Files.move(tmp, target, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
            } catch (AtomicMoveNotSupportedException e) {
                Files.move(tmp, target, StandardCopyOption.REPLACE_EXISTING);
            }
        } catch (IOException ignored) {
        }
    }
}
