package io.deostone.modern.ui;

import io.deostone.modern.config.ProfileConfig;
import net.minecraft.client.gui.GuiGraphicsExtractor;

public final class Theme {
    public static final int BG = 0xFF111113;
    public static final int CARD = 0xFF18181B;
    public static final int CARD_HOVER = 0xFF202025;
    public static final int BORDER = 0xFF27272A;
    public static final int ACCENT = 0xFFC93B3B;
    public static final int ACCENT_DIM = 0x55C93B3B;
    public static final int TEXT_PRIMARY = 0xFFEAEAEA;
    public static final int TEXT_SECONDARY = 0xFF8E8E93;
    public static final int HUD_BG = 0xB8111113;

    public static final String[] PRESETS = {"Crimson", "Ice", "Emerald", "Violet", "Mono", "Chroma"};

    private Theme() {}

    public static String normalizePreset(String preset) {
        if (preset == null) {
            return PRESETS[0];
        }
        for (String candidate : PRESETS) {
            if (candidate.equalsIgnoreCase(preset)) {
                return candidate;
            }
        }
        return PRESETS[0];
    }

    public static String nextPreset(String current) {
        for (int i = 0; i < PRESETS.length; i++) {
            if (PRESETS[i].equalsIgnoreCase(current)) {
                return PRESETS[(i + 1) % PRESETS.length];
            }
        }
        return PRESETS[0];
    }

    public static int accent(ProfileConfig config) {
        return accent(config != null ? config.theme : null);
    }

    public static int accent(String preset) {
        if (preset == null) {
            return ACCENT;
        }
        return switch (preset) {
            case "Ice" -> 0xFF3B82F6;
            case "Emerald" -> 0xFF10B981;
            case "Violet" -> 0xFF8B5CF6;
            case "Mono" -> 0xFFE4E4E7;
            case "Chroma" -> chromaColor(System.currentTimeMillis(), 0.0f);
            default -> ACCENT;
        };
    }

    public static int chromaColor(long nowMs, float phaseOffset) {
        float hue = (((nowMs % 3000L) / 3000.0f) - phaseOffset) % 1.0f;
        if (hue < 0.0f) {
            hue += 1.0f;
        }
        return hsbToArgb(hue, 0.78f, 0.96f);
    }

    private static int hsbToArgb(float h, float s, float b) {
        float r = b;
        float g = b;
        float bl = b;
        if (s > 0.0f) {
            float sector = (h - (float) Math.floor(h)) * 6.0f;
            int idx = (int) sector;
            float f = sector - idx;
            float p = b * (1.0f - s);
            float q = b * (1.0f - s * f);
            float t = b * (1.0f - s * (1.0f - f));
            switch (idx) {
                case 0 -> { r = b; g = t; bl = p; }
                case 1 -> { r = q; g = b; bl = p; }
                case 2 -> { r = p; g = b; bl = t; }
                case 3 -> { r = p; g = q; bl = b; }
                case 4 -> { r = t; g = p; bl = b; }
                default -> { r = b; g = p; bl = q; }
            }
        }
        int ir = Math.max(0, Math.min(255, Math.round(r * 255.0f)));
        int ig = Math.max(0, Math.min(255, Math.round(g * 255.0f)));
        int ib = Math.max(0, Math.min(255, Math.round(bl * 255.0f)));
        return 0xFF000000 | (ir << 16) | (ig << 8) | ib;
    }

    public static int lerpColor(int fromArgb, int toArgb, float t) {
        float clamped = Math.max(0.0f, Math.min(1.0f, t));
        int a0 = (fromArgb >>> 24) & 0xFF;
        int r0 = (fromArgb >>> 16) & 0xFF;
        int g0 = (fromArgb >>> 8) & 0xFF;
        int b0 = fromArgb & 0xFF;
        int a1 = (toArgb >>> 24) & 0xFF;
        int r1 = (toArgb >>> 16) & 0xFF;
        int g1 = (toArgb >>> 8) & 0xFF;
        int b1 = toArgb & 0xFF;
        int a = Math.round(a0 + (a1 - a0) * clamped);
        int r = Math.round(r0 + (r1 - r0) * clamped);
        int g = Math.round(g0 + (g1 - g0) * clamped);
        int b = Math.round(b0 + (b1 - b0) * clamped);
        return (a << 24) | (r << 16) | (g << 8) | b;
    }

    public static int contrastText(int bgArgb) {
        int r = (bgArgb >>> 16) & 0xFF;
        int g = (bgArgb >>> 8) & 0xFF;
        int b = bgArgb & 0xFF;
        float luminance = 0.299f * r + 0.587f * g + 0.114f * b;
        return luminance > 165.0f ? 0xFF111113 : TEXT_PRIMARY;
    }

    public static void drawBorderedRect(GuiGraphicsExtractor g, int x, int y, int w, int h, int fill, int border) {
        g.fill(x, y, x + w, y + h, fill);
        g.fill(x, y, x + w, y + 1, border);
        g.fill(x, y + h - 1, x + w, y + h, border);
        g.fill(x, y, x + 1, y + h, border);
        g.fill(x + w - 1, y, x + w, y + h, border);
    }

    public static int withAlpha(int argb, float alphaFactor) {
        int a = Math.max(0, Math.min(255, Math.round(((argb >>> 24) & 0xFF) * alphaFactor)));
        return (a << 24) | (argb & 0x00FFFFFF);
    }
}
