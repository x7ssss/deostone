package io.deostone.client.modules;

/**
 * Shared preset cyclers and #RRGGBBAA color parsing for Hitboxes, Hit Color, and Time Changer.
 */
public final class ClientPresets {
    private static final String[] HITBOX_HEX = {
            "#FFFFFFAA",
            "#C93B3BAA",
            "#38BDF8AA",
            "#22C55EAA",
            "#FACC15AA"
    };
    private static final String[] HITBOX_NAMES = {
            "White",
            "Red",
            "Cyan",
            "Green",
            "Gold"
    };

    private static final String[] TINT_HEX = {
            "#C93B3B66",
            "#FF2A2A77",
            "#EAEAEA55",
            "#3B82F666",
            "#E5A93B66",
            "#22C55E66"
    };
    private static final String[] TINT_NAMES = {
            "Crimson",
            "Scarlet",
            "White",
            "Blue",
            "Gold",
            "Green"
    };

    private static final String[] TIME_MODES = {"SERVER", "DAY", "SUNSET", "NIGHT"};
    private static final String[] PARTICLE_LIMIT_MODES = {"500", "1000", "2000", "UNLIMITED"};
    private static final int[] TILE_ENTITY_DISTANCES = {32, 64, 128};

    private static String cachedHexInput = null;
    private static final int[] CACHED_RGBA_INT = {255, 255, 255, 170};
    private static final float[] CACHED_RGBA_FLOAT = {0.788f, 0.231f, 0.231f, 0.40f};
    private static String cachedTintHexInput = null;

    private ClientPresets() {
    }

    public static String hitboxDisplayLabel(String hex) {
        int idx = indexOfIgnoreCase(HITBOX_HEX, hex);
        return idx >= 0 ? HITBOX_NAMES[idx] : "White";
    }

    public static String nextHitboxColor(String current) {
        int idx = indexOfIgnoreCase(HITBOX_HEX, current);
        return HITBOX_HEX[(idx + 1) % HITBOX_HEX.length];
    }

    public static String hitTintDisplayLabel(String hex) {
        int idx = indexOfIgnoreCase(TINT_HEX, hex);
        return idx >= 0 ? TINT_NAMES[idx] : "Crimson";
    }

    public static String nextHitTintColor(String current) {
        int idx = indexOfIgnoreCase(TINT_HEX, current);
        return TINT_HEX[(idx + 1) % TINT_HEX.length];
    }

    public static String normalizeTimePreset(String raw) {
        if ("DAY".equalsIgnoreCase(raw)) {
            return "DAY";
        }
        if ("SUNSET".equalsIgnoreCase(raw)) {
            return "SUNSET";
        }
        if ("NIGHT".equalsIgnoreCase(raw)) {
            return "NIGHT";
        }
        return "SERVER";
    }

    public static String nextTimePreset(String current) {
        String norm = normalizeTimePreset(current);
        int idx = indexOfIgnoreCase(TIME_MODES, norm);
        return TIME_MODES[(idx + 1) % TIME_MODES.length];
    }

    public static String timeDisplayLabel(String preset) {
        return switch (normalizeTimePreset(preset)) {
            case "DAY" -> "Day / 6000";
            case "SUNSET" -> "Sunset / 12500";
            case "NIGHT" -> "Night / 18000";
            default -> "Server Default";
        };
    }

    /**
     * Returns custom time ticks, or {@code -1L} when {@code SERVER} default is selected.
     */
    public static long timeTicksForPreset(String preset) {
        return switch (normalizeTimePreset(preset)) {
            case "DAY" -> 6000L;
            case "SUNSET" -> 12500L;
            case "NIGHT" -> 18000L;
            default -> -1L;
        };
    }

    public static int[] parseHitboxRgbaInt(String hex) {
        if (hex == null) {
            hex = "#FFFFFFAA";
        }
        if (!hex.equals(cachedHexInput)) {
            cachedHexInput = hex;
            parseRgbaIntoInts(hex, CACHED_RGBA_INT, 255, 255, 255, 170);
        }
        return CACHED_RGBA_INT;
    }

    public static float[] parseHitTintRgbaFloat(String hex) {
        if (hex == null) {
            hex = "#C93B3B66";
        }
        if (!hex.equals(cachedTintHexInput)) {
            cachedTintHexInput = hex;
            int[] tmp = new int[4];
            parseRgbaIntoInts(hex, tmp, 201, 59, 59, 102);
            CACHED_RGBA_FLOAT[0] = tmp[0] / 255.0f;
            CACHED_RGBA_FLOAT[1] = tmp[1] / 255.0f;
            CACHED_RGBA_FLOAT[2] = tmp[2] / 255.0f;
            CACHED_RGBA_FLOAT[3] = tmp[3] / 255.0f;
        }
        return CACHED_RGBA_FLOAT;
    }

    private static void parseRgbaIntoInts(String hex, int[] out, int dr, int dg, int db, int da) {
        String s = hex.startsWith("#") ? hex.substring(1) : hex;
        if (s.length() == 8) {
            try {
                out[0] = Integer.parseInt(s.substring(0, 2), 16);
                out[1] = Integer.parseInt(s.substring(2, 4), 16);
                out[2] = Integer.parseInt(s.substring(4, 6), 16);
                out[3] = Integer.parseInt(s.substring(6, 8), 16);
                return;
            } catch (NumberFormatException ignored) {
            }
        }
        out[0] = dr;
        out[1] = dg;
        out[2] = db;
        out[3] = da;
    }

    private static int indexOfIgnoreCase(String[] arr, String target) {
        if (target == null) {
            return -1;
        }
        for (int i = 0; i < arr.length; i++) {
            if (arr[i].equalsIgnoreCase(target)) {
                return i;
            }
        }
        return -1;
    }

    public static String normalizeParticleLimit(String raw) {
        if ("500".equals(raw)) {
            return "500";
        }
        if ("2000".equals(raw)) {
            return "2000";
        }
        if ("UNLIMITED".equalsIgnoreCase(raw)) {
            return "UNLIMITED";
        }
        return "1000";
    }

    public static String nextParticleLimit(String current) {
        String norm = normalizeParticleLimit(current);
        int idx = indexOfIgnoreCase(PARTICLE_LIMIT_MODES, norm);
        return PARTICLE_LIMIT_MODES[(idx + 1) % PARTICLE_LIMIT_MODES.length];
    }

    public static String particleLimitLabel(String preset) {
        String norm = normalizeParticleLimit(preset);
        return "UNLIMITED".equals(norm) ? "Unlimited" : norm;
    }

    /**
     * Returns active particle bucket cap, or {@code -1} when Unlimited.
     */
    public static int particleCapForPreset(String preset) {
        return switch (normalizeParticleLimit(preset)) {
            case "500" -> 500;
            case "2000" -> 2000;
            case "UNLIMITED" -> -1;
            default -> 1000;
        };
    }

    public static int normalizeTileEntityDistance(int raw) {
        if (raw == 32 || raw == 64 || raw == 128) {
            return raw;
        }
        return 64;
    }

    public static int nextTileEntityDistance(int current) {
        int norm = normalizeTileEntityDistance(current);
        for (int i = 0; i < TILE_ENTITY_DISTANCES.length; i++) {
            if (TILE_ENTITY_DISTANCES[i] == norm) {
                return TILE_ENTITY_DISTANCES[(i + 1) % TILE_ENTITY_DISTANCES.length];
            }
        }
        return 64;
    }

    public static String tileEntityDistanceLabel(int dist) {
        return normalizeTileEntityDistance(dist) + "m";
    }
}
