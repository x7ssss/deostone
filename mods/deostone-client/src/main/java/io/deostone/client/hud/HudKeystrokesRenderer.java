package io.deostone.client.hud;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import io.deostone.client.modules.ModuleDescriptor;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiElement;
import net.minecraft.client.options.GameOptions;
import net.minecraft.client.options.KeyBinding;
import net.minecraft.client.render.Window;
import net.minecraft.client.render.platform.GlStateManager;

/**
 * Zero-allocation matte-dark Keystrokes HUD widget with AUTO/WASD/ARROWS label modes,
 * optional mouse CPS buttons, optional spacebar bar, and dynamic bounds height.
 */
public final class HudKeystrokesRenderer {
    private static final int COL_BG = 0xCC111113;
    private static final int COL_BG_ACTIVE = 0xE6C93B3B;
    private static final int COL_BORDER = 0xFF27272A;
    private static final int COL_ACCENT = 0xFFC93B3B;
    private static final int COL_TEXT = 0xFFEAEAEA;
    private static final int COL_MUTED = 0xFF8E8E93;

    private static final int KEY_SIZE = 20;
    private static final int KEY_H = 18;
    private static final int GAP = 2;
    private static final int TOTAL_W = KEY_SIZE * 3 + GAP * 2; // 64px
    private static final int MOUSE_W = (TOTAL_W - GAP) / 2;    // 31px
    private static final int MOUSE_H_CPS = 20;
    private static final int MOUSE_H_SIMPLE = 16;
    private static final int SPACE_H = 14;

    private static final int DIR_UP = 0;
    private static final int DIR_LEFT = 1;
    private static final int DIR_DOWN = 2;
    private static final int DIR_RIGHT = 3;

    private static final String[] CPS_LABELS = buildCpsLabels();

    private int cachedWCode = Integer.MIN_VALUE;
    private int cachedACode = Integer.MIN_VALUE;
    private int cachedSCode = Integer.MIN_VALUE;
    private int cachedDCode = Integer.MIN_VALUE;
    private String cachedWLabel = "W";
    private String cachedALabel = "A";
    private String cachedSLabel = "S";
    private String cachedDLabel = "D";

    private static String[] buildCpsLabels() {
        String[] arr = new String[65];
        for (int i = 0; i < 64; i++) {
            arr[i] = i + " CPS";
        }
        arr[64] = "64+ CPS";
        return arr;
    }

    private static String cpsLabel(int cps) {
        if (cps <= 0) {
            return CPS_LABELS[0];
        }
        return cps >= 64 ? CPS_LABELS[64] : CPS_LABELS[cps];
    }

    public static int computeHeight(ProfileConfig profile) {
        int h = KEY_H * 2 + GAP;
        if (profile.keystrokesShowMouse) {
            h += GAP + (profile.keystrokesShowCps ? MOUSE_H_CPS : MOUSE_H_SIMPLE);
        }
        if (profile.keystrokesShowSpace) {
            h += GAP + SPACE_H;
        }
        return h;
    }

    public void render(Minecraft mc, Window window) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (!profile.hudKeystrokes || mc.player == null || mc.options == null || mc.textRenderer == null) {
            return;
        }
        syncKeyLabels(mc);

        int totalH = computeHeight(profile);
        float scale = HudScale.widgetScale(mc, window);
        int effW = Math.round(TOTAL_W * scale);
        int effH = Math.round(totalH * scale);
        int scaledW = (int) window.getScaledWidth();
        int scaledH = (int) window.getScaledHeight();
        int x = clamp(Math.round(profile.keystrokesAnchorX * (float) scaledW), 2, Math.max(2, scaledW - effW - 2));
        int y = clamp(Math.round(profile.keystrokesAnchorY * (float) scaledH), 2, Math.max(2, scaledH - effH - 2));

        drawWidgetScaled(mc, profile, x, y, scale, false, false);
    }

    public int[] measureAndRenderPreview(Minecraft mc, Window window, int x, int y, boolean selected) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (mc.options != null) {
            syncKeyLabels(mc);
        }
        int totalH = computeHeight(profile);
        float scale = HudScale.widgetScale(mc, window);
        int effW = Math.round(TOTAL_W * scale);
        int effH = Math.round(totalH * scale);
        if (x >= -effW && y >= -effH) {
            drawWidgetScaled(mc, profile, x, y, scale, selected, true);
        }
        return new int[]{effW, effH};
    }

    private void syncKeyLabels(Minecraft mc) {
        if (mc.options == null) {
            return;
        }
        int wc = mc.options.forwardKey != null ? mc.options.forwardKey.getKeyCode() : 17;
        int ac = mc.options.leftKey != null ? mc.options.leftKey.getKeyCode() : 30;
        int sc = mc.options.backKey != null ? mc.options.backKey.getKeyCode() : 31;
        int dc = mc.options.rightKey != null ? mc.options.rightKey.getKeyCode() : 32;

        if (wc != cachedWCode) {
            cachedWCode = wc;
            cachedWLabel = formatKeyLabel(mc, wc, "W");
        }
        if (ac != cachedACode) {
            cachedACode = ac;
            cachedALabel = formatKeyLabel(mc, ac, "A");
        }
        if (sc != cachedSCode) {
            cachedSCode = sc;
            cachedSLabel = formatKeyLabel(mc, sc, "S");
        }
        if (dc != cachedDCode) {
            cachedDCode = dc;
            cachedDLabel = formatKeyLabel(mc, dc, "D");
        }
    }

    private void drawWidgetScaled(Minecraft mc, ProfileConfig profile, int x, int y, float scale, boolean selected, boolean preview) {
        GlStateManager.pushMatrix();
        GlStateManager.translatef((float) x, (float) y, 0.0f);
        if (scale != 1.0f) {
            GlStateManager.scalef(scale, scale, 1.0f);
        }
        drawWidget(mc, profile, selected, preview);
        GlStateManager.popMatrix();
    }

    private void drawWidget(Minecraft mc, ProfileConfig profile, boolean selected, boolean preview) {
        boolean w = !preview && mc.options != null && isPressed(mc.options.forwardKey);
        boolean a = !preview && mc.options != null && isPressed(mc.options.leftKey);
        boolean s = !preview && mc.options != null && isPressed(mc.options.backKey);
        boolean d = !preview && mc.options != null && isPressed(mc.options.rightKey);
        boolean lmb = !preview && mc.options != null && isPressed(mc.options.attackKey);
        boolean rmb = !preview && mc.options != null && isPressed(mc.options.useKey);
        boolean space = !preview && mc.options != null && isPressed(mc.options.jumpKey);

        String mode = ModuleDescriptor.normalizeKeystrokesMode(profile.keystrokesLabelMode);
        boolean arrows = "ARROWS".equals(mode);
        boolean auto = "AUTO".equals(mode);

        String wText = auto ? cachedWLabel : "W";
        String aText = auto ? cachedALabel : "A";
        String sText = auto ? cachedSLabel : "S";
        String dText = auto ? cachedDLabel : "D";

        int cursorY = 0;

        // Row 1: Forward key
        if (arrows) {
            drawArrowKeyBox(KEY_SIZE + GAP, cursorY, KEY_SIZE, KEY_H, DIR_UP, w, selected);
        } else {
            drawTextKeyBox(mc, KEY_SIZE + GAP, cursorY, KEY_SIZE, KEY_H, wText, w, selected);
        }
        cursorY += KEY_H + GAP;

        // Row 2: Left, Back, Right keys
        if (arrows) {
            drawArrowKeyBox(0, cursorY, KEY_SIZE, KEY_H, DIR_LEFT, a, selected);
            drawArrowKeyBox(KEY_SIZE + GAP, cursorY, KEY_SIZE, KEY_H, DIR_DOWN, s, selected);
            drawArrowKeyBox((KEY_SIZE + GAP) * 2, cursorY, KEY_SIZE, KEY_H, DIR_RIGHT, d, selected);
        } else {
            drawTextKeyBox(mc, 0, cursorY, KEY_SIZE, KEY_H, aText, a, selected);
            drawTextKeyBox(mc, KEY_SIZE + GAP, cursorY, KEY_SIZE, KEY_H, sText, s, selected);
            drawTextKeyBox(mc, (KEY_SIZE + GAP) * 2, cursorY, KEY_SIZE, KEY_H, dText, d, selected);
        }
        cursorY += KEY_H + GAP;

        // Optional Row 3: LMB / RMB
        if (profile.keystrokesShowMouse) {
            int mouseH = profile.keystrokesShowCps ? MOUSE_H_CPS : MOUSE_H_SIMPLE;
            if (profile.keystrokesShowCps) {
                int lCps = preview ? 0 : DeostoneClientMod.telemetry().currentLmbCps();
                int rCps = preview ? 0 : DeostoneClientMod.telemetry().currentRmbCps();
                drawMouseBoxWithCps(mc, 0, cursorY, MOUSE_W, mouseH, "LMB", cpsLabel(lCps), lmb, selected);
                drawMouseBoxWithCps(mc, MOUSE_W + GAP, cursorY, MOUSE_W, mouseH, "RMB", cpsLabel(rCps), rmb, selected);
            } else {
                drawTextKeyBox(mc, 0, cursorY, MOUSE_W, mouseH, "LMB", lmb, selected);
                drawTextKeyBox(mc, MOUSE_W + GAP, cursorY, MOUSE_W, mouseH, "RMB", rmb, selected);
            }
            cursorY += mouseH + GAP;
        }

        // Optional Row 4: Spacebar horizontal bar
        if (profile.keystrokesShowSpace) {
            drawSpaceBarBox(0, cursorY, TOTAL_W, SPACE_H, space, selected);
        }
    }

    private static void drawTextKeyBox(Minecraft mc, int x, int y, int w, int h, String label, boolean active, boolean selected) {
        drawKeyFrame(x, y, w, h, active, selected);
        int tw = mc.textRenderer.getWidth(label);
        mc.textRenderer.drawWithShadow(label, x + (w - tw) / 2, y + (h - 7) / 2, active ? COL_TEXT : COL_MUTED);
    }

    private static void drawArrowKeyBox(int x, int y, int w, int h, int dir, boolean active, boolean selected) {
        drawKeyFrame(x, y, w, h, active, selected);
        int cx = x + w / 2;
        int cy = y + h / 2;
        int col = active ? COL_TEXT : COL_MUTED;
        switch (dir) {
            case DIR_UP -> {
                GuiElement.fill(cx, cy - 2, cx + 1, cy - 1, col);
                GuiElement.fill(cx - 1, cy - 1, cx + 2, cy, col);
                GuiElement.fill(cx - 2, cy, cx + 3, cy + 1, col);
                GuiElement.fill(cx - 3, cy + 1, cx + 4, cy + 2, col);
            }
            case DIR_DOWN -> {
                GuiElement.fill(cx - 3, cy - 2, cx + 4, cy - 1, col);
                GuiElement.fill(cx - 2, cy - 1, cx + 3, cy, col);
                GuiElement.fill(cx - 1, cy, cx + 2, cy + 1, col);
                GuiElement.fill(cx, cy + 1, cx + 1, cy + 2, col);
            }
            case DIR_LEFT -> {
                GuiElement.fill(cx - 2, cy, cx - 1, cy + 1, col);
                GuiElement.fill(cx - 1, cy - 1, cx, cy + 2, col);
                GuiElement.fill(cx, cy - 2, cx + 1, cy + 3, col);
                GuiElement.fill(cx + 1, cy - 3, cx + 2, cy + 4, col);
            }
            case DIR_RIGHT -> {
                GuiElement.fill(cx - 2, cy - 3, cx - 1, cy + 4, col);
                GuiElement.fill(cx - 1, cy - 2, cx, cy + 3, col);
                GuiElement.fill(cx, cy - 1, cx + 1, cy + 2, col);
                GuiElement.fill(cx + 1, cy, cx + 2, cy + 1, col);
            }
            default -> {
            }
        }
    }

    private static void drawMouseBoxWithCps(Minecraft mc, int x, int y, int w, int h, String label, String cps, boolean active, boolean selected) {
        drawKeyFrame(x, y, w, h, active, selected);
        int lw = mc.textRenderer.getWidth(label);
        int cw = mc.textRenderer.getWidth(cps);
        mc.textRenderer.drawWithShadow(label, x + (w - lw) / 2, y + 3, active ? COL_TEXT : COL_MUTED);
        mc.textRenderer.drawWithShadow(cps, x + (w - cw) / 2, y + 11, active ? COL_TEXT : COL_MUTED);
    }

    private static void drawSpaceBarBox(int x, int y, int w, int h, boolean active, boolean selected) {
        drawKeyFrame(x, y, w, h, active, selected);
        int barW = 26;
        int barH = 2;
        int bx = x + (w - barW) / 2;
        int by = y + (h - barH) / 2;
        GuiElement.fill(bx, by, bx + barW, by + barH, active ? COL_TEXT : COL_MUTED);
    }

    private static void drawKeyFrame(int x, int y, int w, int h, boolean active, boolean selected) {
        int bg = active ? COL_BG_ACTIVE : (selected ? 0xC81E1414 : COL_BG);
        int border = active || selected ? COL_ACCENT : COL_BORDER;
        GuiElement.fill(x, y, x + w, y + h, bg);
        drawBorder(x, y, w, h, border);
    }

    private static String formatKeyLabel(Minecraft mc, int keyCode, String fallback) {
        String raw = GameOptions.getKeyName(keyCode);
        if (raw == null || raw.isEmpty()) {
            return fallback;
        }
        String trimmed = raw.trim();
        if (mc.textRenderer != null && mc.textRenderer.getWidth(trimmed) <= KEY_SIZE - 4) {
            return trimmed;
        }
        if ("SPACE".equalsIgnoreCase(trimmed)) {
            return "SP";
        }
        if (trimmed.length() > 3) {
            return trimmed.substring(0, 3).toUpperCase();
        }
        return trimmed.toUpperCase();
    }

    private static boolean isPressed(KeyBinding key) {
        return key != null && key.isPressed();
    }

    private static void drawBorder(int x, int y, int w, int h, int color) {
        GuiElement.fill(x, y, x + w, y + 1, color);
        GuiElement.fill(x, y + h - 1, x + w, y + h, color);
        GuiElement.fill(x, y, x + 1, y + h, color);
        GuiElement.fill(x + w - 1, y, x + w, y + h, color);
    }

    private static int clamp(int val, int min, int max) {
        if (val < min) {
            return min;
        }
        return Math.min(val, max);
    }
}
