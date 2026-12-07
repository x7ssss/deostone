package io.deostone.modern.ui;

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

    private Theme() {}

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
