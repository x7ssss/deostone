package io.deostone.modern.hud;

import io.deostone.modern.ui.Theme;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;

/**
 * Zero-allocation PvP Keystrokes overlay (WASD, LMB/RMB + live CPS, SPACE).
 */
public final class KeystrokesOverlay {
    public static final int WIDTH = 76;
    public static final int HEIGHT = 88;

    private static final int KEY_IDLE = 0xFF18181B;
    private static final int KEY_PRESSED = Theme.ACCENT; // 0xFFC93B3B

    private static final int CPS_BUF_LEN = 64;
    private static final long[] LMB_TIMESTAMPS = new long[CPS_BUF_LEN];
    private static final long[] RMB_TIMESTAMPS = new long[CPS_BUF_LEN];
    private static final boolean[] MOUSE_DOWN = new boolean[16];
    private static int lmbHead = 0;
    private static int rmbHead = 0;

    private final StringBuilder cpsBuf = new StringBuilder(12);
    private int cachedLmbCps = -1;
    private int cachedRmbCps = -1;
    private String cachedLmbText = "0 CPS";
    private String cachedRmbText = "0 CPS";

    public static void onMouseButton(int button, boolean pressed, boolean inGame) {
        if (button >= 0 && button < MOUSE_DOWN.length) {
            MOUSE_DOWN[button] = pressed;
        }
        if (pressed && inGame) {
            recordMouseClick(button);
        }
    }

    public static boolean isMouseDown(int button) {
        return button >= 0 && button < MOUSE_DOWN.length && MOUSE_DOWN[button];
    }

    public static void recordMouseClick(int button) {
        long now = System.currentTimeMillis();
        if (button == 0) {
            LMB_TIMESTAMPS[lmbHead++ & (CPS_BUF_LEN - 1)] = now;
        } else if (button == 1) {
            RMB_TIMESTAMPS[rmbHead++ & (CPS_BUF_LEN - 1)] = now;
        }
    }

    public void render(GuiGraphicsExtractor g, Minecraft mc, int x, int y, float alpha, boolean editorPreview) {
        Font font = mc.font;
        long now = System.currentTimeMillis();

        boolean wDown = !editorPreview && mc.options.keyUp.isDown();
        boolean aDown = !editorPreview && mc.options.keyLeft.isDown();
        boolean sDown = !editorPreview && mc.options.keyDown.isDown();
        boolean dDown = !editorPreview && mc.options.keyRight.isDown();
        boolean lmbDown = !editorPreview && mc.options.keyAttack.isDown();
        boolean rmbDown = !editorPreview && mc.options.keyUse.isDown();
        boolean spaceDown = !editorPreview && mc.options.keyJump.isDown();

        int lmbCps = countCps(LMB_TIMESTAMPS, now);
        int rmbCps = countCps(RMB_TIMESTAMPS, now);
        String lmbCpsText = formatLmbCps(lmbCps);
        String rmbCpsText = formatRmbCps(rmbCps);

        // Row 1: W
        drawKeyBox(g, font, x + 26, y, 24, 22, "W", wDown, alpha);

        // Row 2: A S D
        drawKeyBox(g, font, x, y + 24, 24, 22, "A", aDown, alpha);
        drawKeyBox(g, font, x + 26, y + 24, 24, 22, "S", sDown, alpha);
        drawKeyBox(g, font, x + 52, y + 24, 24, 22, "D", dDown, alpha);

        // Row 3: LMB / RMB with live CPS
        drawMouseBox(g, font, x, y + 48, 37, 22, "LMB", lmbCpsText, lmbDown, alpha);
        drawMouseBox(g, font, x + 39, y + 48, 37, 22, "RMB", rmbCpsText, rmbDown, alpha);

        // Row 4: SPACE
        drawSpaceBox(g, x, y + 72, WIDTH, 16, spaceDown, alpha);
    }

    private static void drawKeyBox(
            GuiGraphicsExtractor g,
            Font font,
            int x,
            int y,
            int w,
            int h,
            String label,
            boolean pressed,
            float alpha
    ) {
        int bg = Theme.withAlpha(pressed ? KEY_PRESSED : KEY_IDLE, alpha);
        int border = Theme.withAlpha(pressed ? KEY_PRESSED : Theme.BORDER, alpha);
        Theme.drawBorderedRect(g, x, y, w, h, bg, border);
        g.centeredText(font, label, x + w / 2, y + (h - 8) / 2, Theme.withAlpha(Theme.TEXT_PRIMARY, alpha));
    }

    private static void drawMouseBox(
            GuiGraphicsExtractor g,
            Font font,
            int x,
            int y,
            int w,
            int h,
            String label,
            String cpsText,
            boolean pressed,
            float alpha
    ) {
        int bg = Theme.withAlpha(pressed ? KEY_PRESSED : KEY_IDLE, alpha);
        int border = Theme.withAlpha(pressed ? KEY_PRESSED : Theme.BORDER, alpha);
        Theme.drawBorderedRect(g, x, y, w, h, bg, border);
        g.centeredText(font, label, x + w / 2, y + 3, Theme.withAlpha(Theme.TEXT_PRIMARY, alpha));
        int cpsColor = pressed ? Theme.TEXT_PRIMARY : Theme.TEXT_SECONDARY;
        g.centeredText(font, cpsText, x + w / 2, y + 12, Theme.withAlpha(cpsColor, alpha));
    }

    private static void drawSpaceBox(
            GuiGraphicsExtractor g,
            int x,
            int y,
            int w,
            int h,
            boolean pressed,
            float alpha
    ) {
        int bg = Theme.withAlpha(pressed ? KEY_PRESSED : KEY_IDLE, alpha);
        int border = Theme.withAlpha(pressed ? KEY_PRESSED : Theme.BORDER, alpha);
        Theme.drawBorderedRect(g, x, y, w, h, bg, border);
        int barW = 28;
        int barX = x + (w - barW) / 2;
        int barY = y + h / 2;
        int barColor = Theme.withAlpha(pressed ? Theme.TEXT_PRIMARY : Theme.TEXT_SECONDARY, alpha);
        g.fill(barX, barY, barX + barW, barY + 1, barColor);
    }

    private static int countCps(long[] buf, long now) {
        int count = 0;
        for (int i = 0; i < CPS_BUF_LEN; i++) {
            long t = buf[i];
            if (t > 0L && (now - t) <= 1000L) {
                count++;
            }
        }
        return count;
    }

    private String formatLmbCps(int cps) {
        if (cps != cachedLmbCps) {
            cachedLmbCps = cps;
            cpsBuf.setLength(0);
            cpsBuf.append(cps).append(" CPS");
            cachedLmbText = cpsBuf.toString();
        }
        return cachedLmbText;
    }

    private String formatRmbCps(int cps) {
        if (cps != cachedRmbCps) {
            cachedRmbCps = cps;
            cpsBuf.setLength(0);
            cpsBuf.append(cps).append(" CPS");
            cachedRmbText = cpsBuf.toString();
        }
        return cachedRmbText;
    }
}
